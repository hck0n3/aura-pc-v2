//! What is usually played at this time of day. Port of `reco/TimeOfDayTaste.kt`.

use std::collections::{HashMap, HashSet};

use crate::artist_taste_edits::Edits;
use crate::types::{name_key, Clock, Play};

pub const DAYS: i64 = 28;
pub(crate) const MIN_SONGS: usize = 4;
pub(crate) const CANDIDATES: usize = 20;
const MIN_ARTIST_DAYS: usize = 2;
const DAY_START_MS: i64 = 5 * 3_600_000;
pub const QUEUE_RANKS: f64 = 2.0;

/// Morning, afternoon, night.
pub fn bucket_of(hour: i64) -> u8 {
    match hour {
        5..=11 => 0,
        12..=18 => 1,
        _ => 2,
    }
}

/// The singers of the songs most played at this time of day, heard on at least two different days.
pub fn hour_artists(plays: &[Play], edits: &Edits, clock: Clock) -> HashSet<String> {
    let bucket = bucket_of(clock.hour());
    let now: Vec<&Play> =
        plays.iter().filter(|p| bucket_of(clock.hour_of(p.at_ms)) == bucket).collect();
    let mut songs: HashMap<&str, (usize, i64, Option<&str>)> = HashMap::new();
    let mut days: HashMap<String, HashSet<i64>> = HashMap::new();
    for p in &now {
        let s = songs.entry(&p.song.id).or_insert((0, i64::MIN, p.song.primary()));
        s.0 += 1;
        s.1 = s.1.max(p.at_ms);
        let Some(artist) = name_key(p.song.primary()) else { continue };
        if edits.forgotten_at(None, Some(&artist)).is_none_or(|at| p.at_ms > at) {
            days.entry(artist).or_default().insert(clock.day_of(p.at_ms - DAY_START_MS));
        }
    }
    if songs.len() < MIN_SONGS {
        return HashSet::new();
    }
    let mut top: Vec<_> = songs.into_values().collect();
    top.sort_by_key(|(n, latest, _)| (std::cmp::Reverse(*n), std::cmp::Reverse(*latest)));
    top.into_iter()
        .take(CANDIDATES)
        .filter_map(|(.., artist)| name_key(artist))
        .filter(|a| days.get(a).is_some_and(|d| d.len() >= MIN_ARTIST_DAYS))
        .collect()
}
