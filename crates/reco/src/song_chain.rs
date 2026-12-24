//! What the listener themselves plays after what: song after song and singer after singer. Port of
//! `reco/SongChainMemory.kt`.

use std::collections::{HashMap, HashSet};

use crate::types::{name_key, non_blank, oldest_beyond, Prefs, DAY_MS};

/// Listening this long counts as hearing a song.
pub const MIN_HEARD_MS: i64 = 30_000;
const MIN_COUNT: u32 = 2;
const MAX_KEYS: usize = 500;
const TOP_NEXT: usize = 5;
const HALF_LIFE_MS: i64 = 90 * DAY_MS;
pub const SONG_RANKS: f64 = 3.0;
pub const ARTIST_RANKS: f64 = 2.5;
const SONG: &str = "s:";
const ARTIST: &str = "a:";
const FIELD: char = '\u{1F}';
const ENTRY: char = '\u{1E}';

#[derive(Debug, Clone, PartialEq)]
pub struct Next {
    pub key: String,
    pub id: Option<String>,
    pub count: u32,
    pub last_ms: i64,
}

impl Next {
    /// The count, halved for every 90 days since the last time.
    fn effective(&self, now_ms: i64) -> u32 {
        let periods = ((now_ms - self.last_ms).max(0) / HALF_LIFE_MS).min(31);
        self.count >> periods
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Learned {
    pub songs: HashSet<String>,
    pub artists: HashSet<String>,
    /// Name key and channel id of the singers that follow, strongest first.
    pub artist_ids: Vec<(String, String)>,
}

impl Learned {
    pub fn ranks(&self, song_id: &str, artists: &[String]) -> f64 {
        let mut ranks = 0.0;
        if self.songs.contains(song_id) {
            ranks += SONG_RANKS;
        }
        if artists.iter().filter_map(|a| name_key(Some(a))).any(|k| self.artists.contains(&k)) {
            ranks += ARTIST_RANKS;
        }
        ranks
    }
}

pub fn heard(heard_ms: i64, ended_naturally: bool) -> bool {
    ended_naturally || heard_ms >= MIN_HEARD_MS
}

fn with_next(list: Vec<Next>, key: &str, id: Option<&str>, now_ms: i64) -> Vec<Next> {
    let old = list.iter().find(|n| n.key == key);
    let updated = Next {
        key: key.into(),
        id: id.map(str::to_owned).or_else(|| old.and_then(|n| n.id.clone())),
        count: old.map_or(0, |n| n.effective(now_ms)) + 1,
        last_ms: now_ms,
    };
    let mut out: Vec<Next> = list.into_iter().filter(|n| n.key != key).collect();
    out.push(updated);
    out.sort_by_key(|n| (std::cmp::Reverse(n.effective(now_ms)), std::cmp::Reverse(n.last_ms)));
    out.truncate(TOP_NEXT);
    out
}

fn encode(list: &[Next]) -> String {
    let clean = |s: &str| s.replace([FIELD, ENTRY], "");
    let entries: Vec<String> = list
        .iter()
        .map(|n| {
            [
                clean(&n.key),
                clean(n.id.as_deref().unwrap_or_default()),
                n.count.to_string(),
                n.last_ms.to_string(),
            ]
            .join(&FIELD.to_string())
        })
        .collect();
    entries.join(&ENTRY.to_string())
}

fn decode(value: Option<&String>) -> Vec<Next> {
    let Some(value) = value else { return Vec::new() };
    value
        .split(ENTRY)
        .filter_map(|e| {
            let p: Vec<&str> = e.split(FIELD).collect();
            if p.len() != 4 || p[0].is_empty() {
                return None;
            }
            Some(Next {
                key: p[0].into(),
                id: Some(p[1]).filter(|s| !s.is_empty()).map(str::to_owned),
                count: p[2].parse().ok()?,
                last_ms: p[3].parse().ok()?,
            })
        })
        .collect()
}

pub struct Heard<'a> {
    pub id: &'a str,
    pub artist: Option<&'a str>,
    pub artist_id: Option<&'a str>,
}

/// `next` was chosen and heard right after `before`.
pub fn record(prefs: &mut Prefs, before: &Heard, next: &Heard, now_ms: i64) {
    if before.id.trim().is_empty() || next.id.trim().is_empty() || before.id == next.id {
        return;
    }
    let mut add = |from: String, to: &str, id: Option<&str>| {
        let list = with_next(decode(prefs.get(&from)), to, id, now_ms);
        prefs.insert(from, encode(&list));
    };
    add(format!("{SONG}{}", before.id), next.id, None);
    if let (Some(x), Some(y)) = (name_key(before.artist), name_key(next.artist)) {
        if x != y {
            add(format!("{ARTIST}{x}"), &y, next.artist_id);
        }
    }
    for prefix in [SONG, ARTIST] {
        let last_seen = prefs
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .map(|(k, v)| (k.clone(), decode(Some(v)).iter().map(|n| n.last_ms).max().unwrap_or(0)))
            .collect();
        for old in oldest_beyond(last_seen, MAX_KEYS) {
            prefs.remove(&old);
        }
    }
}

pub fn learned_after(
    prefs: &Prefs,
    song_id: Option<&str>,
    artist: Option<&str>,
    now_ms: i64,
) -> Learned {
    let Some(song_id) = non_blank(song_id) else { return Learned::default() };
    let strong = |list: Vec<Next>| -> Vec<Next> {
        let mut kept: Vec<Next> =
            list.into_iter().filter(|n| n.effective(now_ms) >= MIN_COUNT).collect();
        kept.sort_by_key(|n| std::cmp::Reverse(n.effective(now_ms)));
        kept
    };
    let songs = strong(decode(prefs.get(&format!("{SONG}{song_id}"))));
    let artists = name_key(artist)
        .map_or_else(Vec::new, |a| strong(decode(prefs.get(&format!("{ARTIST}{a}")))));
    Learned {
        songs: songs.into_iter().map(|n| n.key).collect(),
        artist_ids: artists
            .iter()
            .filter_map(|n| Some((n.key.clone(), non_blank(n.id.as_deref())?.to_owned())))
            .collect(),
        artists: artists.into_iter().map(|n| n.key).collect(),
    }
}

pub fn forget_artist(prefs: &mut Prefs, artist: Option<&str>) {
    let Some(artist) = name_key(artist) else { return };
    prefs.remove(&format!("{ARTIST}{artist}"));
    let mut changed: HashMap<String, Vec<Next>> = HashMap::new();
    for (k, v) in prefs.iter().filter(|(k, _)| k.starts_with(ARTIST)) {
        let list = decode(Some(v));
        let kept: Vec<Next> = list.iter().filter(|n| n.key != artist).cloned().collect();
        if kept.len() != list.len() {
            changed.insert(k.clone(), kept);
        }
    }
    for (k, list) in changed {
        if list.is_empty() {
            prefs.remove(&k);
        } else {
            prefs.insert(k, encode(&list));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard<'a>(id: &'a str, artist: &'a str) -> Heard<'a> {
        Heard { id, artist: Some(artist), artist_id: Some("UC1") }
    }

    #[test]
    fn twice_in_a_row_is_learned_and_fades_after_ninety_days() {
        let mut p = Prefs::new();
        record(&mut p, &heard("a", "Uno"), &heard("b", "Dos"), 0);
        assert_eq!(learned_after(&p, Some("a"), Some("UNO"), 0), Learned::default());
        record(&mut p, &heard("a", "Uno"), &heard("b", "Dos"), 1);
        let l = learned_after(&p, Some("a"), Some("UNO"), 1);
        assert_eq!(l.ranks("b", &["Dos".into()]), SONG_RANKS + ARTIST_RANKS);
        assert_eq!(l.artist_ids, vec![("dos".to_owned(), "UC1".to_owned())]);
        assert_eq!(learned_after(&p, Some("a"), Some("Uno"), 1 + HALF_LIFE_MS), Learned::default());
        forget_artist(&mut p, Some("Dos"));
        assert!(learned_after(&p, Some("a"), Some("Uno"), 1).artists.is_empty());
    }
}
