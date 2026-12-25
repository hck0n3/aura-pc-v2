//! What a request really asks for. Port of `MusicRequestIntent.kt`.

use super::{constraints, era, moods, query, region};
use crate::genre_lane;
use crate::music_style::{self, styles_in, Styles};
use crate::rx;
use crate::style_continuity;
use crate::tables::intent as t;
use crate::text::{captures, fold, has, has_any, hit, padded, words};
use crate::title_language as lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Era {
    Old,
    New,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Intent {
    pub styles: Styles,
    pub excluded_styles: Styles,
    pub excluded_terms: Vec<String>,
    pub christian: bool,
    pub language: Option<&'static str>,
    pub year: Option<i32>,
    pub era: Option<Era>,
    pub best: bool,
    pub count: Option<i32>,
    pub like_artist: Option<String>,
    /// The request without what the other fields already say.
    pub clean_prompt: String,
    pub era_range: Option<era::Range>,
    pub secular: bool,
    pub faith_from_name: bool,
}

impl Intent {
    /// Whether a song can be checked against the request.
    pub fn checkable(&self) -> bool {
        !self.styles.is_empty()
            || self.christian
            || self.secular
            || self.language.is_some()
            || !self.excluded_styles.is_empty()
            || !self.excluded_terms.is_empty()
            || self.era_range.is_some()
    }

    /// The years asked for cannot be proven on songs that carry none (a radio, an artist's catalogue).
    pub fn asks_for_years(&self) -> bool {
        self.era_range.is_some() || self.year.is_some() || self.era.is_some()
    }
}

const MINUTES_PER_SONG: i32 = 3;

/// The request's words, looked up by position without going out of range.
struct Words {
    folded: Vec<String>,
}

impl Words {
    fn get(&self, i: usize) -> &str {
        self.folded.get(i).map(String::as_str).unwrap_or("")
    }

    fn before(&self, i: usize) -> &str {
        i.checked_sub(1).map_or("", |p| self.get(p))
    }

    fn len(&self) -> usize {
        self.folded.len()
    }

    fn phrase_at(&self, i: usize, phrase: &str) -> bool {
        phrase.split(' ').enumerate().all(|(k, w)| i + k < self.len() && self.get(i + k) == w)
    }

    /// Words in the longest phrase of `list` that starts at `i`.
    fn longest_at(&self, i: usize, list: &[&str]) -> Option<usize> {
        list.iter().filter(|p| self.phrase_at(i, p)).map(|p| p.split(' ').count()).max()
    }

    fn starts_style_at(&self, from: usize) -> bool {
        let article = ["el", "la", "los", "las", "un", "una"].contains(&self.get(from));
        let i = from + usize::from(article);
        if i >= self.len() {
            return false;
        }
        let one = self.get(i);
        music_style::names_a_style(one)
            || (i + 1 < self.len()
                && music_style::names_a_style(&format!("{one} {}", self.get(i + 1))))
    }

    /// Something that can be asked for was named before `at`, so a "sin" there takes something away.
    fn requestable_before(&self, at: usize, album_word: &[bool]) -> bool {
        (0..at).any(|k| {
            let w = self.get(k);
            !album_word[k]
                && (t::FRAMING.contains(&w)
                    || t::CHRISTIAN_WORDS.contains(&w)
                    || music_style::names_a_style(w)
                    || (k + 1 < at
                        && !album_word[k + 1]
                        && music_style::names_a_style(&format!("{w} {}", self.get(k + 1))))
                    || !music_style::umbrella_styles_in(w).is_empty())
        })
    }

    /// "sin", "no", "menos" also open song titles ("Sin Bandera"): whether here they refuse something.
    fn negates_at(&self, at: usize, object_at: usize, album_word: &[bool]) -> bool {
        let o = object_at + usize::from(self.get(object_at) == "de");
        if o >= self.len() {
            return false;
        }
        let w = self.get(o);
        if self.starts_style_at(o) || t::FRAMING.contains(&w) || t::CHRISTIAN_WORDS.contains(&w) {
            return true;
        }
        !t::NAME_GLUE.contains(&self.before(at)) && self.requestable_before(at, album_word)
    }

    /// How many words the refusal that starts at `i` takes, if one does.
    fn negation_at(&self, i: usize, dropped: bool, album_word: &[bool]) -> Option<usize> {
        let w = self.get(i);
        if let Some(n) = self.longest_at(i, t::NEGATION_PAIRS) {
            return Some(n);
        }
        if t::NEGATIONS_EXTRA.contains(&w)
            || (t::NEGATIONS.contains(&w) && !t::GUARDED_NEGATIONS.contains(&w))
        {
            return Some(1);
        }
        if dropped {
            return None;
        }
        let one = |list: &[&str]| list.contains(&w).then_some(1);
        let strict = self
            .longest_at(i, t::STYLE_ONLY_NEGATION_PAIRS)
            .or_else(|| one(t::STYLE_ONLY_NEGATIONS))
            .filter(|n| self.starts_style_at(i + n));
        let pair = t::GUARDED_NEGATION_PAIRS.iter().find(|p| self.phrase_at(i, p));
        strict.or_else(|| {
            pair.map(|p| p.split(' ').count())
                .or_else(|| one(t::GUARDED_NEGATIONS))
                .filter(|n| self.negates_at(i, i + n, album_word))
        })
    }
}

/// Files what was refused under styles or plain words.
fn flush(item: &mut Vec<String>, styles: &mut Styles, terms: &mut Vec<String>) {
    if item.is_empty() {
        return;
    }
    let text = item.join(" ");
    item.clear();
    let named = styles_in(&text);
    // "sin sonidera" refuses the sonidera, not every cumbia.
    let sub_style_only = music_style::without_styles(&text) == text
        && text.split(' ').all(music_style::is_sub_style_word);
    if named.is_empty() || sub_style_only {
        terms.push(text);
    } else {
        styles.extend(named);
    }
}

pub fn parse(prompt: &str, current_year: i32) -> Intent {
    let normalized = era::normalize(prompt);
    let tokens = words(&normalized);
    let w = Words { folded: tokens.iter().map(|x| fold(x)).collect() };
    let n = tokens.len();
    let mut drop = vec![false; n];
    let mut excluded_styles = Styles::new();
    let mut excluded_terms = Vec::new();

    // "el disco de ...", "su último disco": an album, not the style.
    let album_word: Vec<bool> = (0..n)
        .map(|k| {
            let of = ["de", "del"].contains(&w.get(k + 1)) && k + 2 < n && {
                let next = w.get(k + 2);
                !t::DECADE_CUES.contains(&next) && !next.chars().all(char::is_numeric)
            };
            w.get(k) == "disco" && (t::ALBUM_DETERMINERS.contains(&w.before(k)) || of)
        })
        .collect();

    let mut secular = false;
    for k in 0..n {
        let after_style = k > 0
            && (music_style::names_a_style(w.get(k - 1))
                || (k > 1
                    && music_style::names_a_style(&format!("{} {}", w.get(k - 2), w.get(k - 1)))));
        let word = w.get(k);
        if t::SECULAR_WORDS.contains(&word) || (t::SECULAR_MISHEARD.contains(&word) && after_style)
        {
            secular = true;
            drop[k] = true;
        } else if (word == "no" || word == "non") && t::FAITH_ADJECTIVES.contains(&w.get(k + 1)) {
            secular = true;
            drop[k] = true;
            drop[k + 1] = true;
        }
    }

    // What is refused.
    let mut i = 0;
    while i < n {
        let Some(taken) = w.negation_at(i, drop[i], &album_word) else {
            i += 1;
            continue;
        };
        let start = i;
        let mut j = i + taken;
        let mut item: Vec<String> = Vec::new();
        while j < n && item.len() < 4 {
            let word = w.get(j);
            if word.is_empty() {
                break;
            }
            if ["ni", "nor", "or"].contains(&word) {
                flush(&mut item, &mut excluded_styles, &mut excluded_terms);
                j += 1;
                continue;
            }
            let next_is_verb = t::REQUEST_VERBS.contains(&w.get(j + 1));
            if ["y", "e", "and"].contains(&word)
                && !item.is_empty()
                && !next_is_verb
                && w.starts_style_at(j + 1)
            {
                flush(&mut item, &mut excluded_styles, &mut excluded_terms);
                j += 1;
                continue;
            }
            let another = t::NEGATIONS.contains(&word)
                || t::NEGATIONS_EXTRA.contains(&word)
                || t::NEGATION_PAIRS.iter().any(|p| w.phrase_at(j, p))
                || ((t::STYLE_ONLY_NEGATIONS.contains(&word)
                    || t::STYLE_ONLY_NEGATION_PAIRS.iter().any(|p| w.phrase_at(j, p)))
                    && w.starts_style_at(j + 1))
                || (t::GUARDED_NEGATIONS.contains(&word) && w.negates_at(j, j + 1, &album_word));
            let ends = t::STOP.contains(&word) || t::FRAMING.contains(&word);
            if another || (ends && !item.is_empty()) {
                break;
            }
            let glue = ["de", "el", "la", "los", "las", "nada", "del", "a"].contains(&word);
            if glue && item.is_empty() {
                j += 1;
                continue;
            }
            item.push(word.to_string());
            j += 1;
            let comma = tokens[j - 1].ends_with(',');
            if comma
                && music_style::names_a_style(&item.join(" "))
                && !t::REQUEST_VERBS.contains(&w.get(j))
                && w.starts_style_at(j)
            {
                // "sin salsa, bachata": both are refused when a style was asked before, or nothing follows.
                let only_styles_left =
                    music_style::without_styles(&w.folded[j..].join(" ")).split(' ').all(|x| {
                        ["", "ni", "nor", "por", "favor", "please", "gracias", "porfa"].contains(&x)
                    });
                if music_style::names_a_style(&w.folded[..start].join(" ")) || only_styles_left {
                    flush(&mut item, &mut excluded_styles, &mut excluded_terms);
                    continue;
                }
            }
            if comma || tokens[j - 1].ends_with('.') {
                break;
            }
        }
        flush(&mut item, &mut excluded_styles, &mut excluded_terms);
        drop[start..j].fill(true);
        i = j;
    }
    secular |= excluded_terms.iter().any(|term| {
        let faith = |x: &str| t::FAITH_ADJECTIVES.contains(&x);
        term.split(' ').any(faith) && term.split(' ').all(|x| faith(x) || t::FRAMING.contains(&x))
    });

    // "parecido a ...".
    let mut like_artist = None;
    i = 0;
    while i < n && like_artist.is_none() {
        let trigger = t::LIKE_TRIGGERS.iter().find(|p| !drop[i] && w.phrase_at(i, p));
        let Some(trigger) = trigger else {
            i += 1;
            continue;
        };
        let mut j = i + trigger.split(' ').count();
        let mut name: Vec<&str> = Vec::new();
        while j < n && name.len() < 4 && !drop[j] {
            let word = w.get(j);
            let years_start = ["de", "del"].contains(&word) && {
                let ahead = &w.folded[j..(j + 3).min(n)];
                era::find(ahead, &vec![false; ahead.len()], current_year).is_some()
            };
            if !name.is_empty()
                && (t::STOP.contains(&word) || t::LIKE_NAME_END.contains(&word) || years_start)
            {
                break;
            }
            name.push(tokens[j].trim_matches([',', '.', ';', '!', '?']));
            j += 1;
            if tokens[j - 1].ends_with(',') {
                break;
            }
        }
        let name = name.join(" ");
        if j > i + trigger.split(' ').count() && !music_style::names_a_style(&name) {
            like_artist = Some(name);
            drop[i..j].fill(true);
        }
        i = j;
    }

    // Years and how many songs.
    let era_hit = era::find(&w.folded, &drop, current_year);
    let mut year = None;
    if let Some(found) = &era_hit {
        found.drop_indexes.iter().for_each(|k| drop[*k] = true);
        year = found.range.single_year().then_some(found.range.from);
    }
    let mut count = None;
    for k in 0..n {
        if drop[k] {
            continue;
        }
        let word = w.get(k);
        let prev = w.before(k);
        if hit(rx!(r"^(19[5-9]\d|20[0-4]\d)$"), word) {
            let decade_like = word.ends_with('0')
                && (["los", "las", "the", "anos", "ano"].contains(&prev)
                    || tokens[k].to_lowercase().ends_with('s'));
            if !decade_like {
                year = word.parse().ok();
                drop[k] = true;
            }
            continue;
        }
        let number = if hit(rx!(r"^\d{1,3}$"), word) {
            word.parse::<i32>().ok()
        } else {
            t::NUMBER_WORDS.iter().find(|(x, _)| *x == word).map(|(_, v)| *v)
        };
        let Some(value) = number.filter(|_| count.is_none()) else { continue };
        let (next, next2) = (w.get(k + 1), w.get(k + 2));
        let after_verb = t::REQUEST_VERBS.contains(&prev);
        let month = |x: &str| crate::tables::era::MONTHS.contains(&x);
        if prev == "el" || month(next) || (next == "de" && month(next2)) {
            continue;
        }
        let minute_noun = t::MINUTE_NOUNS.contains(&next);
        let hour_noun = t::HOUR_NOUNS.contains(&next);
        let minutes = if minute_noun { Some(value) } else { hour_noun.then_some(value * 60) };
        if let Some(minutes) = minutes.filter(|m| (10..=600).contains(m)) {
            let others: Vec<(usize, &str)> = (0..n)
                .filter(|j| !drop[*j] && *j != k && *j != k + 1)
                .map(|j| (j, w.get(j)))
                .collect();
            let names_more = others.iter().any(|(j, _)| !(after_verb && *j + 1 == k));
            let rest = others.iter().map(|(_, x)| *x).collect::<Vec<_>>().join(" ");
            let is_length = next2 == "de"
                || next2 == "of"
                || (names_more
                    && (after_verb
                        || query::is_theme_only(&rest)
                        || !query::has_substance(&query::residual_beyond_category(&rest))));
            if is_length {
                count = Some((minutes + MINUTES_PER_SONG - 1) / MINUTES_PER_SONG);
                drop[k] = true;
                drop[k + 1] = true;
                if after_verb {
                    drop[k - 1] = true;
                }
                continue;
            }
        }
        let before_de = next == "de"
            && !["los", "las", "anos", "ano", "the", "de"].contains(&prev)
            && value >= 5;
        let count_like = (1..=200).contains(&value)
            && !minute_noun
            && !hour_noun
            && (t::COUNT_NOUNS.contains(&next)
                || t::COUNT_NOUNS.contains(&next2)
                || prev == "top"
                || next == "mejores"
                || next == "mejor"
                || after_verb
                || before_de);
        if count_like {
            count = Some(value);
            drop[k] = true;
            if after_verb {
                drop[k - 1] = true;
            }
        }
    }

    // What is left, without a "pero" or a "de" hanging next to what was taken out.
    let mut kept: Vec<usize> = (0..n).filter(|k| !drop[*k]).collect();
    while kept
        .first()
        .is_some_and(|k| *k > 0 && drop[k - 1] && t::LEADING_DANGLING.contains(&w.get(*k)))
    {
        kept.remove(0);
    }
    while kept.last().is_some_and(|k| k + 1 < n && drop[k + 1] && t::DANGLING.contains(&w.get(*k)))
    {
        kept.pop();
    }
    let clean = kept.iter().map(|k| tokens[*k]).collect::<Vec<_>>().join(" ");
    let clean = clean.trim_end_matches([',', ';', ':']).trim().to_string();
    let clean_padded = padded(&clean);
    let sayable: Vec<&str> =
        (0..n).filter(|k| !drop[*k] && !album_word[*k]).map(|k| tokens[k]).collect();
    let concrete = styles_in(&sayable.join(" "));
    let named =
        if concrete.is_empty() { music_style::umbrella_styles_in(&clean) } else { concrete };
    let styles: Styles = named.into_iter().filter(|s| !excluded_styles.contains(s)).collect();

    // "Jesús Adrián Romero" is a name; "Jesús es mi pastor" is faith.
    let named_padded = format!(" {} ", moods::without_faith_names(&fold(&clean)));
    let name_text = constraints::extract_solo_artist(&clean)
        .map(|a| fold(&a))
        .unwrap_or_else(|| query::residual_beyond_category(&clean));
    let surname = captures(rx!(r"^jesus\s+(\p{L}+)"), &name_text)
        .map(|c| c[1].to_string())
        .filter(|s| !t::JESUS_FAITH_NEXT.contains(&s.as_str()));
    let jesus_name = surname.as_deref().is_some_and(|surname| {
        rx!(r"(?i)(?<![\p{L}])jes[uú]s\s+(\p{L}+)")
            .captures_iter(&clean)
            .flatten()
            .any(|c| fold(&c[1]) == surname && c[1].chars().next().is_some_and(char::is_uppercase))
    });
    let faith_in = |text: &str| {
        has_any(text, t::CHRISTIAN_WORDS)
            || has_any(text, t::REQUEST_FAITH_PHRASES)
            || genre_lane::says_christian(&[Some(text)])
    };
    let faith_text = match &surname {
        Some(s) if jesus_name => named_padded.replace(&format!(" jesus {s} "), " "),
        _ => named_padded.clone(),
    };
    let christian = !secular && faith_in(&faith_text);
    let faith_from_name = !secular && !christian && jesus_name && faith_in(&named_padded);

    let language =
        t::LANGUAGE_WORDS.iter().find(|(x, _)| has(&clean_padded, x)).map(|(_, l)| *l).or_else(
            || {
                if has_any(&clean_padded, &["ingles", "english"]) {
                    Some(lang::EN)
                } else if has_any(&clean_padded, &["espanol", "spanish"]) {
                    Some(lang::ES)
                } else {
                    has(&clean_padded, "portugues").then_some(lang::PT)
                }
            },
        );
    let era_padded = format!(" {} ", music_style::without_styles(&clean));
    let old_after_style = |k: usize| {
        let back = if t::FAITH_ADJECTIVES.contains(&w.before(k)) { 2 } else { 1 };
        k.checked_sub(back).is_some_and(|at| {
            !drop[k]
                && !drop[at]
                && t::OLD_AFTER_STYLE.contains(&w.get(k))
                && music_style::names_a_style(w.get(at))
        })
    };
    let era = if has_any(&era_padded, t::OLD_WORDS) || (0..n).any(old_after_style) {
        Some(Era::Old)
    } else {
        has_any(&era_padded, t::NEW_WORDS).then_some(Era::New)
    };
    let clean_prompt = if !clean.is_empty() {
        clean
    } else if like_artist.is_some() {
        String::new()
    } else {
        prompt.trim().to_string()
    };
    Intent {
        styles,
        excluded_styles,
        excluded_terms,
        christian,
        language,
        year,
        era,
        best: has_any(&padded(prompt), t::BEST_WORDS),
        count,
        like_artist,
        clean_prompt,
        era_range: era_hit.map(|h| h.range),
        secular,
        faith_from_name,
    }
}

/// The search for lists of one of the styles asked for.
pub fn style_query(intent: &Intent, style: &str, qualifiers: &[String]) -> Option<String> {
    let extra = crate::text::distinct(qualifiers.iter().map(|q| region::search_word(q)));
    let base = style_continuity::search_query(style, intent.language, intent.christian, &extra)?;
    let suffix = match (intent.era_range, intent.year, intent.era) {
        (Some(range), _, _) => Some(range.search_word()),
        (_, Some(year), _) => Some(year.to_string()),
        (_, _, Some(Era::Old)) => Some("clasicos".to_string()),
        (_, _, Some(Era::New)) => Some("nuevo".to_string()),
        _ => intent.best.then(|| "exitos".to_string()),
    };
    Some(suffix.map_or(base.clone(), |s| format!("{base} {s}")))
}

/// Whether a list's title says the style, the faith and each qualifier asked for.
pub fn playlist_matches(
    title: &str,
    style: &str,
    christian: bool,
    qualifier_groups: &[Vec<String>],
) -> bool {
    let text = padded(title);
    styles_in(title).contains(style)
        && qualifier_groups.iter().all(|g| g.iter().any(|x| has(&text, x)))
        && (!christian || names_faith(title))
}

/// Whether a list's title says its songs are in that language.
pub fn names_language(title: &str, language: &str) -> bool {
    let latin = [" latino ", " latina ", " latinos ", " latinas ", " latin "];
    let text = padded(title);
    super::query::build(title).language == Some(language)
        || (language == "es" && latin.iter().any(|w| text.contains(w)))
}

pub fn names_faith(text: &str) -> bool {
    has_any(&padded(text), t::CHRISTIAN_WORDS) || genre_lane::says_christian(&[Some(text)])
}

pub fn mentions_excluded(intent: &Intent, text: &str) -> bool {
    if intent.excluded_terms.is_empty() {
        return false;
    }
    let text = padded(text);
    intent.excluded_terms.iter().any(|term| has(&text, term))
}
#[cfg(test)]
mod tests {
    use super::names_language;

    #[test]
    fn a_list_says_its_language_or_does_not() {
        assert!(names_language("Rock en Español de los 90s", "es"));
        assert!(names_language("Pop Latino del año 2000 al 2009", "es"));
        assert!(names_language("Las 100 Mejores Canciones de Rock en Ingles", "en"));
        assert!(!names_language("Éxitos del pop rock: los noventa", "es"));
        assert!(!names_language("Baladas en Ingles de los 80", "es"));
    }
}
