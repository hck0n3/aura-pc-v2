//! The singers the listener keeps skipping: in this session, and in continuations over the last
//! month. Port of `playback/QueueSignals.kt` and `reco/ContinuationSkipMemory.kt`.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

use crate::types::{name_key, oldest_beyond, Prefs, DAY_MS};

pub const SKIPS_TO_DEMOTE: u32 = 2;
pub const DEMOTION: f64 = 8.0;
const CAP: usize = 200;

#[derive(Debug, Default)]
pub struct SessionSkips(HashMap<String, u32>);

impl SessionSkips {
    /// `true` on the skip that starts the demotion.
    pub fn record(&mut self, artist: Option<&str>) -> bool {
        let Some(key) = name_key(artist) else { return false };
        if self.0.len() >= CAP && !self.0.contains_key(&key) {
            return false;
        }
        let n = self.0.entry(key).or_default();
        *n += 1;
        *n == SKIPS_TO_DEMOTE
    }

    pub fn forgive(&mut self, artist: Option<&str>) {
        if let Some(key) = name_key(artist) {
            self.0.remove(&key);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn penalty(&self, artists: &[String]) -> f64 {
        let demoted = artists
            .iter()
            .filter_map(|a| name_key(Some(a)))
            .any(|k| self.0.get(&k).is_some_and(|n| *n >= SKIPS_TO_DEMOTE));
        if demoted {
            DEMOTION
        } else {
            0.0
        }
    }
}

pub const VERSION_DEMOTION: f64 = 12.0;

static DERIVATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?<![\p{L}\p{N}])(karaoke|instrumental|backing track|pista instrumental|pista para cantar|sin voz|sped up|speed up|speedup|slowed|nightcore|8d audio|8d|bass boosted)(?![\p{L}\p{N}])",
    )
    .unwrap()
});

/// Karaoke, sped up, slowed… anything that is the song but not the song.
pub fn is_derivative(texts: &[Option<&str>]) -> bool {
    texts.iter().flatten().any(|raw| {
        let folded: String = raw.to_lowercase().nfd().filter(|c| !is_combining_mark(*c)).collect();
        DERIVATIVE.is_match(&folded).unwrap_or(false)
    })
}

const SKIPS_TO_REJECT: u32 = 2;
const WINDOW_MS: i64 = 30 * DAY_MS;
const MAX_ARTISTS: usize = 400;

fn parse(value: &str) -> Option<(u32, i64)> {
    let (count, last) = value.split_once(',')?;
    Some((count.parse().ok()?, last.parse().ok()?))
}

/// Skipped twice in continuations within a month.
pub fn rejected_artists(prefs: &Prefs, now_ms: i64) -> HashSet<String> {
    prefs
        .iter()
        .filter(|(_, v)| {
            parse(v).is_some_and(|(n, last)| n >= SKIPS_TO_REJECT && now_ms - last < WINDOW_MS)
        })
        .map(|(k, _)| k.clone())
        .collect()
}

pub fn record_continuation_skip(prefs: &mut Prefs, artist_key: &str, now_ms: i64) {
    if artist_key.trim().is_empty() {
        return;
    }
    let count = match prefs.get(artist_key).and_then(|v| parse(v)) {
        Some((n, last)) if now_ms - last < WINDOW_MS => n + 1,
        _ => 1,
    };
    prefs.insert(artist_key.into(), format!("{count},{now_ms}"));
    let seen = prefs.iter().map(|(k, v)| (k.clone(), parse(v).map_or(0, |p| p.1))).collect();
    for old in oldest_beyond(seen, MAX_ARTISTS) {
        prefs.remove(&old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_skips_demote_until_forgiven() {
        let mut s = SessionSkips::default();
        assert!(!s.record(Some("Ana")));
        assert_eq!(s.penalty(&["ana ".into()]), 0.0);
        assert!(s.record(Some(" ANA")));
        assert!(!s.record(Some("Ana")));
        assert_eq!(s.penalty(&["ana ".into()]), DEMOTION);
        s.forgive(Some("Ana"));
        assert_eq!(s.penalty(&["Ana".into()]), 0.0);
    }

    #[test]
    fn derivatives_need_the_whole_word() {
        assert!(is_derivative(&[Some("Canción (Karaoke)"), None]));
        assert!(is_derivative(&[Some("Song - 8D")]));
        assert!(!is_derivative(&[Some("Instrumentalidad"), Some("Slowedown")]));
    }

    #[test]
    fn a_month_later_the_skips_start_over() {
        let mut p = Prefs::new();
        record_continuation_skip(&mut p, "ana", 0);
        record_continuation_skip(&mut p, "ana", 1);
        assert!(rejected_artists(&p, 2).contains("ana"));
        assert!(rejected_artists(&p, 1 + WINDOW_MS).is_empty());
        record_continuation_skip(&mut p, "ana", 1 + WINDOW_MS);
        assert_eq!(p["ana"], format!("1,{}", 1 + WINDOW_MS));
    }
}
