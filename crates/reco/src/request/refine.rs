//! "más movida", "sin reggaetón", "de los 90": a follow-up that adjusts the last request instead of
//! starting over. Port of `MusicRequestRefine.kt`.

use super::{intent, moods, query, spelling};
use crate::music_style;
use crate::rx;
use crate::tables::refine as t;
use crate::text::{fold, hit, words};

const UP_WORD: &str = "movida";
const DOWN_WORD: &str = "tranquila";
const OLD_WORD: &str = "viejitas";
const NEW_WORD: &str = "nuevas";
const BEST_WORD: &str = "mas conocidas";

fn is_years(text: &str) -> bool {
    hit(rx!(r"^(?:solo )?(?:de los|de la decada de|del|de los anos|anos) \d"), text)
}

/// The request that results, or `None` when `said` is a request of its own.
pub fn combine(
    previous: Option<&str>,
    said: &str,
    playing_artist: Option<&str>,
    one_artist: bool,
    current_year: i32,
) -> Option<String> {
    let base = previous.map(str::trim).filter(|b| !b.is_empty())?;
    let typed = spelling::correct(said);
    let folded = fold(&typed);
    let all = words(&folded);
    let lead =
        all.iter().take(all.len().saturating_sub(1)).take_while(|w| t::LEADS.contains(w)).count();
    let w = &all[lead..];
    let r = w.join(" ");
    if r.is_empty() || folded == fold(base) {
        return None;
    }
    if t::AGAIN.contains(&r.as_str()) {
        return Some(base.to_string());
    }
    let first = w[0];
    let glue = ["las", "los", "la", "lo", "el", "de", "tan", "tanta", "tantas", "tanto", "tantos"];
    let rest: Vec<&str> = w[1..].iter().copied().skip_while(|x| glue.contains(x)).collect();
    let more = first == "mas" || first == "more";
    let less = first == "menos" || first == "less";
    let nada_de = first == "nada" && w.get(1) == Some(&"de");
    let negated = t::NEGATION.contains(&first) || nada_de;
    let one = if rest.len() == 1 { rest[0] } else { "" };
    let is = |list: &[&str]| list.contains(&one);
    let artist = playing_artist.filter(|a| !a.trim().is_empty());
    let ages = [t::OLD, t::NEW].concat();

    if (more && is(t::UP))
        || ((less || negated) && is(t::DOWN))
        || r == "con mas energia"
        || r == "con mas ritmo"
    {
        return mood(base, UP_WORD, one_artist, current_year);
    }
    if (more && is(t::DOWN)) || ((less || negated) && is(t::UP)) {
        return mood(base, DOWN_WORD, one_artist, current_year);
    }
    let with = |base: &str, extra: &str| Some(with(base, extra, current_year));
    if more && is(t::OLD) {
        return with(&without(base, &ages), OLD_WORD);
    }
    if more && is(t::NEW) {
        return with(&without(base, &ages), NEW_WORD);
    }
    if (more && is(t::BEST)) || r == "solo exitos" {
        return with(base, BEST_WORD);
    }
    let like_this = rx!(
        r"^(?:mas )?(?:parecidas?|parecidos?|similares|como) (?:a )?(?:esta|este|la que suena|lo que suena|esta cancion)$"
    );
    if hit(like_this, &r) {
        return artist.map(|a| format!("parecida a {a}"));
    }
    if more && w.get(1).is_some_and(|x| ["de", "by"].contains(x)) {
        let target = w[2..].join(" ");
        if is_years(&format!("de {target}")) {
            return with(base, &format!("de {target}"));
        }
        if t::THIS_ARTIST.contains(&target.as_str()) {
            return artist.map(String::from);
        }
        let original = after_lead(&typed, &["mas", "more"], &["de", "by"]);
        let own = !target.is_empty() && target != "lo mismo" && !original.is_empty();
        return own.then_some(original);
    }
    let framed = lead > 0 || ["solo ", "de los ", "de la decada"].iter().any(|p| r.starts_with(p));
    if framed && is_years(&r) {
        return with(base, r.strip_prefix("solo ").unwrap_or(&r));
    }
    let mut named = w.iter().filter(|x| !["solo", "en", "in", "only"].contains(x));
    if let (Some(word), None) = (named.next(), named.next()) {
        let language = t::LANGUAGES.iter().find(|(k, _)| k == word);
        if let Some((_, phrase)) = language.filter(|_| w.len() <= 3) {
            return with(base, phrase);
        }
    }
    if negated && !rest.is_empty() {
        let verbs = [t::NEGATION, &["nada"]].concat();
        let original = after_lead(&typed, &verbs, &["de", "a", "las", "los", "la", "el"]);
        let style_only = t::STYLE_ONLY_NEGATION.contains(&first);
        if !original.is_empty() && (!style_only || music_style::names_a_style(&original)) {
            return Some(format!("{base}, sin {original}"));
        }
    }
    None
}

/// Whether "más movida" and "más tranquila" make sense for this request.
pub fn offers_mood(previous: &str, one_artist: bool, current_year: i32) -> bool {
    mood(previous, UP_WORD, one_artist, current_year).is_some()
}

fn mood(base: &str, word: &str, one_artist: bool, current_year: i32) -> Option<String> {
    if one_artist {
        return None;
    }
    let prompt = with(&without_moments(base), word, current_year);
    let intent = intent::parse(&prompt, current_year);
    let named = query::has_substance(&query::residual_beyond_category(&intent.clean_prompt));
    (!intent.styles.is_empty() && !named).then_some(prompt)
}

/// What follows the verb, as it was typed.
fn after_lead(typed: &str, verbs: &[&str], joiners: &[&str]) -> String {
    let mut parts = words(typed);
    let starts = |parts: &[&str], list: &[&str]| {
        parts.first().is_some_and(|p| list.contains(&fold(p).as_str()))
    };
    while parts.len() > 1 && starts(&parts, t::LEADS) {
        parts.remove(0);
    }
    if starts(&parts, verbs) {
        parts.remove(0);
    }
    if parts.len() > 1 && starts(&parts, joiners) {
        parts.remove(0);
    }
    parts.join(" ").trim_matches([' ', ',', '.']).to_string()
}

fn joined(kept: &[&str], base: &str) -> String {
    let text = kept.join(" ");
    let text = text.trim_matches([' ', ',']);
    if text.is_empty() { base } else { text }.to_string()
}

fn without_moments(base: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for p in words(base) {
        let f = fold(p);
        let f = f.as_str();
        if f.is_empty() || !(t::UP.contains(&f) || t::DOWN.contains(&f) || moods::is_moment_word(f))
        {
            kept.push(p);
            continue;
        }
        while kept.last().is_some_and(|k| {
            ["mas", "menos", "muy", "para", "pa", "de", "algo"].contains(&fold(k).as_str())
        }) {
            kept.pop();
        }
    }
    joined(&kept, base)
}

fn without(base: &str, drop: &[&str]) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for p in words(base) {
        if !drop.contains(&fold(p).as_str()) {
            kept.push(p);
        } else if kept.last().is_some_and(|k| ["mas", "menos", "muy"].contains(&fold(k).as_str())) {
            kept.pop();
        }
    }
    joined(&kept, base)
}

fn with(base: &str, addition: &str, current_year: i32) -> String {
    if crate::text::padded(base).contains(&crate::text::padded(addition)) {
        return base.to_string();
    }
    let intent = intent::parse(base, current_year);
    let excludes = !intent.excluded_styles.is_empty() || !intent.excluded_terms.is_empty();
    // After a "sin salsa" the addition needs its own clause.
    format!("{base}{} {addition}", if excludes { "," } else { "" })
}
