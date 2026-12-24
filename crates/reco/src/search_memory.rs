//! What the listener searches for and opens, so the next search starts there. Port of
//! `reco/SearchMemory.kt` and of the text keys of `viewmodels/LiveSearchRules.kt`.

use std::collections::{HashMap, HashSet};

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use crate::dislikes::Disliked;
use crate::text::{distinct, sort_desc, squeeze};
use crate::types::{Prefs, DAY_MS};

const HALF_LIFE_MS: f64 = 90.0 * DAY_MS as f64;
/// An artist opened often enough to come first.
const HABIT: f64 = 1.5;
const QUERY_MIN: f64 = 1.0;
const ARTIST_MIN: f64 = 0.25;
const MAX_PER_KIND: usize = 300;
const RECENT_KEPT: usize = 50;
const PREDICTIONS: usize = 3;
const MAX_TEXT: usize = 120;
const FIELD: char = '\u{1F}';

/// How two searches are compared: lower case, no accents or signs, single spaces.
pub fn key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut gap = false;
    // The marks of other scripts (Thai, Hindi…) are part of the word.
    let mut keeps_marks = false;
    for c in raw.nfkd() {
        if is_combining_mark(c) {
            if keeps_marks {
                out.push(c);
            }
        } else if c.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            keeps_marks = !matches!(c, '\0'..='\u{52F}' | '\u{1C80}'..='\u{1C8F}' | '\u{1D00}'..='\u{2DFF}' | '\u{A640}'..='\u{A7FF}');
            out.extend(c.to_lowercase());
        } else {
            gap = true;
            keeps_marks = false;
        }
    }
    out
}

/// `query` names `name` as whole words; both are keys.
fn names(query: &str, name: &str) -> bool {
    !name.is_empty() && format!(" {query} ").contains(&format!(" {name} "))
}

/// Whether `entry` is how a half-written `query` could go on; both are keys.
fn completes(entry: &str, query: &str) -> bool {
    entry.starts_with(query) || (query.chars().count() >= 3 && entry.contains(&format!(" {query}")))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// An artist, or a search as it was written.
    pub artist: bool,
    pub key: String,
    pub text: String,
    pub id: Option<String>,
    pub thumbnail: Option<String>,
    score: f64,
    last_ms: i64,
}

impl Entry {
    fn score_at(&self, now: i64) -> f64 {
        self.score * 0.5f64.powf((now - self.last_ms).max(0) as f64 / HALF_LIFE_MS)
    }

    fn store_key(&self) -> String {
        let id = self.id.as_deref().map(|id| format!("{FIELD}{id}")).unwrap_or_default();
        if self.artist {
            format!("a:{}{id}", self.key)
        } else {
            format!("q:{}", self.key)
        }
    }

    fn encode(&self) -> String {
        let plain = |s: Option<&str>| s.unwrap_or("").replace(FIELD, "");
        [
            plain(Some(&self.text)),
            plain(self.id.as_deref()),
            plain(self.thumbnail.as_deref()),
            self.score.to_string(),
            self.last_ms.to_string(),
        ]
        .join(&FIELD.to_string())
    }

    fn decode(store_key: &str, value: &str) -> Option<Self> {
        let (kind, rest) = store_key.split_at_checked(2)?;
        let key = rest.split(FIELD).next()?.to_owned();
        let artist = match kind {
            "a:" => true,
            "q:" => false,
            _ => return None,
        };
        let parts: Vec<&str> = value.split(FIELD).collect();
        let [text, id, thumbnail, score, last_ms] = parts[..] else { return None };
        let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        let score: f64 = score.parse().ok()?;
        (score.is_finite() && score > 0.0 && !key.is_empty()).then_some(())?;
        Some(Self {
            artist,
            key,
            text: some(text)?,
            id: some(id),
            thumbnail: some(thumbnail),
            score,
            last_ms: last_ms.parse().ok()?,
        })
    }
}

fn read(prefs: &Prefs) -> Vec<Entry> {
    prefs.iter().filter_map(|(k, v)| Entry::decode(k, v)).collect()
}

/// One more use of `text`, over what was known of it.
fn used(prefs: &mut Prefs, old: Option<Entry>, artist: bool, text: &str, now: i64) -> Entry {
    if let Some(old) = &old {
        prefs.remove(&old.store_key());
    }
    let before = old.as_ref().map_or(0.0, |o| o.score_at(now));
    Entry {
        artist,
        key: key(text),
        text: squeeze(text),
        id: old.as_ref().and_then(|o| o.id.clone()),
        thumbnail: old.and_then(|o| o.thumbnail),
        score: before + 1.0,
        last_ms: now,
    }
}

fn save(prefs: &mut Prefs, entry: Entry, now: i64) {
    let artist = entry.artist;
    prefs.insert(entry.store_key(), entry.encode());
    let mut kind: Vec<Entry> = read(prefs).into_iter().filter(|e| e.artist == artist).collect();
    if kind.len() > MAX_PER_KIND {
        let over = kind.len() - MAX_PER_KIND;
        kind.sort_by_key(|e| std::cmp::Reverse(e.last_ms));
        let mut old = kind.split_off(RECENT_KEPT);
        old.sort_by(|a, b| a.score_at(now).total_cmp(&b.score_at(now)));
        old.iter().take(over).for_each(|e| {
            prefs.remove(&e.store_key());
        });
    }
}

fn worth_keeping(text: &str) -> bool {
    text.chars().count() <= MAX_TEXT && !text.contains("://") && !key(text).is_empty()
}

/// The listener searched for this.
pub fn searched(prefs: &mut Prefs, text: &str, now: i64) {
    if worth_keeping(text) {
        let k = key(text);
        let old = read(prefs).into_iter().find(|e| !e.artist && e.key == k);
        let entry = used(prefs, old, false, text, now);
        save(prefs, entry, now);
    }
}

/// The listener opened this artist from a search, or something of theirs.
pub fn opened(prefs: &mut Prefs, name: &str, id: Option<&str>, thumbnail: Option<&str>, now: i64) {
    if !worth_keeping(name) {
        return;
    }
    let id = id.filter(|id| id.starts_with("UC"));
    let k = key(name);
    let same: Vec<Entry> = read(prefs).into_iter().filter(|e| e.artist && e.key == k).collect();
    let old = match id {
        None => same.into_iter().max_by(|a, b| a.score_at(now).total_cmp(&b.score_at(now))),
        Some(id) => {
            let by_id = same.iter().position(|e| e.id.as_deref() == Some(id));
            let at = by_id.or_else(|| same.iter().position(|e| e.id.is_none()));
            at.map(|i| same[i].clone())
        }
    };
    let mut entry = used(prefs, old, true, name, now);
    entry.id = id.map(str::to_owned).or(entry.id);
    entry.thumbnail =
        thumbnail.filter(|t| !t.trim().is_empty()).map(str::to_owned).or(entry.thumbnail);
    save(prefs, entry, now);
}

/// One search the listener took out of their list.
pub fn forget_search(prefs: &mut Prefs, text: &str) {
    prefs.remove(&format!("q:{}", key(text)));
}

pub fn forget_artist(prefs: &mut Prefs, name: &str) {
    let k = key(name);
    if k.is_empty() {
        return;
    }
    for e in read(prefs) {
        if if e.artist { e.key == k } else { names(&e.key, &k) } {
            prefs.remove(&e.store_key());
        }
    }
}

/// A result of a search, as far as this memory looks at it.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub title: String,
    /// Name and channel; an artist's own card carries itself.
    pub artists: Vec<(String, Option<String>)>,
}

#[derive(Debug, Clone, Default)]
pub struct Learned {
    entries: Vec<Entry>,
    now: i64,
}

impl Learned {
    /// Without the artists the listener hid.
    pub fn read(prefs: &Prefs, disliked: &Disliked, hidden: &HashSet<String>, now: i64) -> Self {
        let entries = read(prefs);
        let mut gone: HashSet<String> = hidden.iter().map(|n| key(n)).collect();
        gone.extend(entries.iter().filter_map(|e| {
            let id = e.id.as_ref().filter(|_| e.artist)?;
            disliked.artists.contains(id).then(|| e.key.clone())
        }));
        let kept = entries.into_iter().filter(|e| {
            if e.artist {
                !disliked.hides_artist(hidden, e.id.as_deref(), Some(&e.text))
            } else {
                !gone.iter().any(|name| names(&e.key, name))
            }
        });
        Self { entries: kept.collect(), now }
    }

    fn habits(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.artist && e.score_at(self.now) >= HABIT)
    }

    fn is_habit(&self, name: &str, id: Option<&str>) -> bool {
        let k = key(name);
        self.habits().any(|e| match (id, e.id.as_deref()) {
            (Some(id), Some(own)) => id == own,
            _ => e.key == k,
        })
    }

    /// First the ones that start as `query` does, then the most used.
    fn order(&self, query: &str, entries: &mut [Entry]) {
        entries.sort_by(|a, b| {
            let starts = |e: &Entry| e.key.starts_with(query);
            (starts(b).cmp(&starts(a)))
                .then(b.score_at(self.now).total_cmp(&a.score_at(self.now)))
                .then(b.last_ms.cmp(&a.last_ms))
                .then(a.key.cmp(&b.key))
        });
    }

    /// How a half-written search probably ends.
    pub fn predictions(&self, query: &str) -> Vec<Entry> {
        let q = key(query);
        if q.is_empty() {
            return Vec::new();
        }
        let mut same: HashMap<&str, Vec<&Entry>> = HashMap::new();
        for e in self.entries.iter().filter(|e| completes(&e.key, &q) && e.key != q) {
            let score = e.score_at(self.now);
            if if e.artist { score >= ARTIST_MIN } else { score > QUERY_MIN } {
                same.entry(&e.key).or_default().push(e);
            }
        }
        let mut out: Vec<Entry> = same
            .into_values()
            .filter_map(|mut same| {
                let score = same.iter().map(|e| e.score_at(self.now)).sum();
                sort_desc(&mut same, |e| {
                    f64::from(u8::from(e.artist)) * 1e9 + e.score_at(self.now)
                });
                Some(Entry { score, last_ms: self.now, ..(*same.first()?).clone() })
            })
            .collect();
        self.order(&q, &mut out);
        out.truncate(PREDICTIONS);
        out
    }

    /// YouTube's suggestions with the listener's own first, then the ones that name their artists.
    pub fn suggestions(&self, query: &str, remote: Vec<String>) -> Vec<String> {
        let own: Vec<String> = self.predictions(query).into_iter().map(|e| e.text).collect();
        let own_keys: HashSet<String> = own.iter().map(|t| key(t)).collect();
        let habits: Vec<&str> = self.habits().map(|e| e.key.as_str()).collect();
        let (his, rest): (Vec<_>, Vec<_>) = remote
            .into_iter()
            .filter(|t| !own_keys.contains(&key(t)))
            .partition(|t| habits.iter().any(|h| names(&key(t), h)));
        distinct(own.into_iter().chain(his).chain(rest))
    }

    /// The artist this search is probably about: the one opened often whose name it begins.
    pub fn likely_artist(&self, query: &str, results: &[Found]) -> Option<Entry> {
        let q = key(query);
        if q.chars().count() < 2 {
            return None;
        }
        let mut likely: Vec<Entry> =
            self.habits().filter(|e| e.id.is_some() && completes(&e.key, &q)).cloned().collect();
        self.order(&q, &mut likely);
        let best = likely.into_iter().next()?;
        // Something is called exactly that: it is what was asked for.
        let exact = best.key != q && results.first().is_some_and(|r| key(&r.title) == q);
        (!exact).then_some(best)
    }

    /// The places of `results` with the ones by the listener's artists first. A search that already
    /// names an artist keeps YouTube's order.
    pub fn lift(&self, query: &str, results: &[Found]) -> Vec<usize> {
        let q = key(query);
        let all = || (0..results.len()).collect::<Vec<usize>>();
        let named = |name: &str| names(&q, &key(name));
        if q.is_empty()
            || results.len() < 2
            || self.habits().any(|h| names(&q, &h.key))
            || results.iter().flat_map(|r| &r.artists).any(|(name, _)| named(name))
        {
            return all();
        }
        let his = |r: &Found| {
            let text = r.artists.iter().fold(r.title.clone(), |t, (name, _)| t + " " + name);
            let text = key(&text);
            r.artists.iter().any(|(name, id)| self.is_habit(name, id.as_deref()))
                && q.split(' ').all(|w| text.split(' ').any(|have| have.starts_with(w)))
        };
        let exact = |i: &usize| key(&results[*i].title) == q;
        let (his, rest): (Vec<usize>, Vec<usize>) =
            all().into_iter().partition(|i| his(&results[*i]));
        let Some(first) = his.first().copied() else { return all() };
        // An exact title that was ahead stays ahead of the ones that are only similar.
        let (leading, rest): (Vec<usize>, Vec<usize>) =
            rest.into_iter().partition(|i| *i < first && exact(i));
        let (his_exact, his): (Vec<usize>, Vec<usize>) = his.into_iter().partition(exact);
        [his_exact, leading, his, rest].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn learned(prefs: &Prefs, now: i64) -> Learned {
        Learned::read(prefs, &Disliked::default(), &HashSet::new(), now)
    }

    fn found(title: &str, artist: &str) -> Found {
        Found { title: title.into(), artists: vec![(artist.into(), None)] }
    }

    #[test]
    fn searches_compare_without_accents_or_signs() {
        assert_eq!(key("  Jesús  Adrián-Romero! "), "jesus adrian romero");
        assert_eq!(key("Ñandú"), "nandu");
        assert_eq!(key("¿?"), "");
    }

    #[test]
    fn what_is_used_often_is_predicted() {
        let mut prefs = Prefs::new();
        searched(&mut prefs, "musica para dormir", 0);
        assert!(learned(&prefs, 0).predictions("mus").is_empty(), "once is not a habit");
        searched(&mut prefs, "Música para dormir", 1);
        opened(&mut prefs, "Barak", Some("UC1"), Some("art"), 1);
        let l = learned(&prefs, 1);
        assert_eq!(l.predictions("dorm")[0].text, "Música para dormir");
        assert_eq!(l.predictions("ba")[0].id.as_deref(), Some("UC1"));
        assert_eq!(
            l.suggestions("mu", vec!["musica".into(), "musica para dormir".into()]),
            ["Música para dormir", "musica"]
        );
        let later = learned(&prefs, 400 * DAY_MS);
        assert!(later.predictions("ba").is_empty(), "habits fade");
        searched(&mut prefs, "https://youtu.be/abc", 1);
        assert_eq!(prefs.len(), 2);
    }

    #[test]
    fn the_artists_opened_often_come_first() {
        let mut prefs = Prefs::new();
        opened(&mut prefs, "Barak", Some("UC1"), None, 0);
        opened(&mut prefs, "Barak", None, None, 1);
        assert_eq!(prefs.len(), 1, "the same artist with and without a channel");
        let l = learned(&prefs, 1);
        let results = [
            found("Fuego en el cielo", "Uno"),
            found("Fuego", "Dos"),
            found("Fuego vivo", "Barak"),
        ];
        assert_eq!(l.lift("fuego", &results), [1, 2, 0]);
        assert_eq!(l.lift("fuego dos", &results), [0, 1, 2], "it names an artist");
        assert_eq!(l.likely_artist("bar", &results).unwrap().key, "barak");
        assert_eq!(l.likely_artist("bar", &[found("Bar", "x")]), None);
    }

    #[test]
    fn hidden_and_forgotten_artists_are_not_offered() {
        let mut prefs = Prefs::new();
        for now in 0..3 {
            opened(&mut prefs, "Barak", Some("UC1"), None, now);
            searched(&mut prefs, "barak en vivo", now);
        }
        let mut disliked = Disliked::default();
        disliked.artists.insert("UC1".into());
        let l = Learned::read(&prefs, &disliked, &HashSet::new(), 3);
        assert!(l.predictions("bar").is_empty());
        forget_artist(&mut prefs, "BARAK");
        assert!(prefs.is_empty());
    }

    #[test]
    fn the_memory_has_a_limit() {
        let mut prefs = Prefs::new();
        for i in 0..MAX_PER_KIND as i64 + 20 {
            searched(&mut prefs, &format!("search {i}"), i);
        }
        assert_eq!(prefs.len(), MAX_PER_KIND);
    }
}
