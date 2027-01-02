//! The little the engine needs to know about a song, a play and the clock. Nothing here touches the
//! network, the disk or the system time: the caller passes all of it in.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

/// One memory's key/value store, as Android's `SharedPreferences`. Values keep Android's text format.
pub type Prefs = BTreeMap<String, String>;

pub const HOUR_MS: i64 = 3_600_000;
pub const DAY_MS: i64 = 24 * HOUR_MS;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artist {
    /// The channel browseId (`UC…`), when the row linked one.
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artists: Vec<Artist>,
    pub album_id: Option<String>,
    pub album_title: Option<String>,
    /// Seconds; 0 when unknown.
    pub duration_secs: i64,
    pub liked: bool,
    /// When it was saved or liked, if known.
    pub saved_at_ms: Option<i64>,
}

impl Song {
    pub fn primary(&self) -> Option<&str> {
        self.artists.first().map(|a| a.name.as_str())
    }

    pub fn artist_names(&self) -> Vec<String> {
        self.artists.iter().map(|a| a.name.clone()).collect()
    }

    /// Title and album, the text the style and language rules read.
    pub fn text(&self) -> String {
        match &self.album_title {
            Some(album) => format!("{} {}", self.title, album),
            None => self.title.clone(),
        }
    }

    pub fn by_any_of(&self, artists: &HashSet<String>) -> bool {
        self.artists.iter().any(|a| artists.contains(&key(&a.name)))
    }
}

/// One finished listen. `play_ms` is what was actually heard.
#[derive(Debug, Clone)]
pub struct Play {
    pub song: Song,
    pub at_ms: i64,
    pub play_ms: i64,
}

/// The moment a decision is made, with the local offset the hour-of-day rules need.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub now_ms: i64,
    pub offset_ms: i64,
}

impl Clock {
    pub fn hour_of(&self, ms: i64) -> i64 {
        (ms + self.offset_ms).div_euclid(3_600_000).rem_euclid(24)
    }

    pub fn hour(&self) -> i64 {
        self.hour_of(self.now_ms)
    }

    /// Local calendar day, as days since the epoch.
    pub fn day_of(&self, ms: i64) -> i64 {
        (ms + self.offset_ms).div_euclid(DAY_MS)
    }
}

/// How names are compared everywhere in the engine.
pub fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// [`key`], with a blank name as `None`.
pub fn name_key(name: Option<&str>) -> Option<String> {
    name.map(key).filter(|k| !k.is_empty())
}

pub(crate) fn non_blank(s: Option<&str>) -> Option<&str> {
    s.filter(|s| !s.trim().is_empty())
}

/// Tabs and line breaks would break the one-line-per-entry logs.
pub(crate) fn one_line(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

/// Group sizes in first-seen order, so ties resolve the way Kotlin's `groupingBy` does.
pub(crate) fn counts<T: Clone + Eq>(items: impl IntoIterator<Item = T>) -> Vec<(T, usize)> {
    let mut out: Vec<(T, usize)> = Vec::new();
    for item in items {
        match out.iter_mut().find(|(k, _)| *k == item) {
            Some((_, n)) => *n += 1,
            None => out.push((item, 1)),
        }
    }
    out
}

/// The first of the largest groups (Kotlin's `maxByOrNull`; Rust's `max_by_key` keeps the last).
pub(crate) fn largest<T: Clone + Eq>(counts: &[(T, usize)]) -> Option<(T, usize)> {
    let mut best: Option<&(T, usize)> = None;
    for c in counts {
        if best.is_none_or(|b| c.1 > b.1) {
            best = Some(c);
        }
    }
    best.cloned()
}

/// The keys with the oldest dates, once there are more than `cap`.
pub(crate) fn oldest_beyond(mut last_seen: Vec<(String, i64)>, cap: usize) -> Vec<String> {
    if last_seen.len() <= cap {
        return Vec::new();
    }
    let drop = last_seen.len() - cap;
    last_seen.sort_by_key(|(_, at)| *at);
    last_seen.into_iter().take(drop).map(|(k, _)| k).collect()
}
