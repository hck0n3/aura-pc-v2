//! Which songs make the weekly discovery and the daily list. Port of `reco/WeeklyDiscoveryPlan.kt`
//! and `reco/DailyListPlan.kt`.

use std::collections::{HashMap, HashSet};

use crate::no_repeat_key;
use crate::types::Song;

/// The weekly list's length.
pub const WEEKLY: usize = 30;
const PER_ARTIST: usize = 2;
const HISTORY_WEEKS: usize = 4;

pub fn song_key(song: &Song) -> String {
    no_repeat_key::of(&song.title, song.primary())
}

/// The artist, or the song itself when nobody signs it.
fn artist_key(song: &Song) -> String {
    let artist = no_repeat_key::normalize_artist(song.primary().unwrap_or(""));
    if artist.is_empty() {
        format!("#{}", song.id)
    } else {
        artist
    }
}

/// The places in `candidates` of the songs to keep, in order: never heard, two by artist at most,
/// and at most as many by artists already known as by new ones.
pub fn weekly(
    candidates: &[Song],
    known_ids: &HashSet<String>,
    known_keys: &HashSet<String>,
    is_known_artist: impl Fn(&str) -> bool,
) -> Vec<usize> {
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    let mut by_artist: HashMap<String, usize> = HashMap::new();
    let mut familiar = Vec::new();
    let mut fresh = Vec::new();
    for (i, song) in candidates.iter().enumerate() {
        if song.id.trim().is_empty() || known_ids.contains(&song.id) || !ids.insert(&song.id) {
            continue;
        }
        let key = song_key(song);
        if known_keys.contains(&key) || !keys.insert(key) {
            continue;
        }
        let n = by_artist.entry(artist_key(song)).or_default();
        if *n >= PER_ARTIST {
            continue;
        }
        *n += 1;
        let known = song.artists.iter().any(|a| is_known_artist(&a.name));
        if known { &mut familiar } else { &mut fresh }.push(i);
    }
    fresh.truncate(WEEKLY);
    familiar.truncate(fresh.len().min(WEEKLY - fresh.len()));
    fresh.extend(familiar);
    fresh.sort_unstable();
    fresh
}

/// The songs of the last four weeks' lists, with this one first.
pub fn push_history(stored: &str, batch: &[String]) -> String {
    let before = stored.split(';').filter(|b| !b.trim().is_empty()).map(str::to_owned);
    let all: Vec<String> = std::iter::once(batch.join(",")).chain(before).collect();
    all[..all.len().min(HISTORY_WEEKS)].join(";")
}

pub fn history_ids(stored: &str) -> HashSet<String> {
    stored.split([';', ',']).filter(|id| !id.trim().is_empty()).map(str::to_owned).collect()
}

/// `chosen` filled up to `limit` from `from`: two by artist, then three, until there are enough.
pub fn fill<T: Clone>(
    chosen: Vec<T>,
    from: &[T],
    limit: usize,
    song: impl Fn(&T) -> Song,
) -> Vec<T> {
    let mut out = chosen;
    let mut keys = HashSet::new();
    let mut count: HashMap<String, usize> = HashMap::new();
    for item in &out {
        let song = song(item);
        keys.insert(song_key(&song));
        *count.entry(artist_key(&song)).or_default() += 1;
    }
    let mut cap = PER_ARTIST;
    while out.len() < limit {
        let mut capped = false;
        for item in from {
            if out.len() >= limit {
                break;
            }
            let song = song(item);
            let n = count.entry(artist_key(&song)).or_default();
            let key = song_key(&song);
            if keys.contains(&key) {
                continue;
            }
            if *n >= cap {
                capped = true;
                continue;
            }
            *n += 1;
            keys.insert(key);
            out.push(item.clone());
        }
        if !capped {
            break;
        }
        cap += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Artist;

    fn song(id: &str, artist: &str) -> Song {
        let artists = vec![Artist { id: None, name: artist.into() }];
        Song { id: id.into(), title: format!("Song {id}"), artists, ..Song::default() }
    }

    #[test]
    fn the_week_is_new_music() {
        let list = [
            song("heard", "New"),
            song("a", "New"),
            song("b", "New"),
            song("c", "New"),
            song("k1", "Known"),
            song("k2", "Known"),
            song("a", "Other"),
        ];
        let heard = HashSet::from(["heard".to_owned()]);
        let got = weekly(&list, &heard, &HashSet::new(), |a| a == "Known");
        assert_eq!(got, [1, 2, 4, 5], "two each, and no more known ones than new ones");
        let only_known = weekly(&list[4..6], &heard, &HashSet::new(), |a| a == "Known");
        assert!(only_known.is_empty());
    }

    #[test]
    fn four_weeks_are_remembered() {
        let week = |n: &str| vec![n.to_owned(), format!("{n}{n}")];
        let kept = ["1", "2", "3", "4", "5"]
            .iter()
            .fold(String::new(), |stored, n| push_history(&stored, &week(n)));
        assert_eq!(kept, "5,55;4,44;3,33;2,22");
        assert!(history_ids(&kept).contains("22") && !history_ids(&kept).contains("1"));
    }

    #[test]
    fn a_short_list_takes_more_of_an_artist() {
        let from: Vec<Song> = (0..5).map(|i| song(&i.to_string(), "One")).collect();
        let mixed: Vec<Song> = from.iter().cloned().chain([song("x", "Two")]).collect();
        let ids = |limit| {
            let got = fill(Vec::new(), &mixed, limit, Song::clone);
            got.into_iter().map(|s| s.id).collect::<Vec<_>>()
        };
        assert_eq!(ids(3), ["0", "1", "x"]);
        assert_eq!(ids(5), ["0", "1", "x", "2", "3"]);
        assert_eq!(ids(50).len(), 6);
    }
}
