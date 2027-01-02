//! Full listens, the «On repeat» shelf and the rest given to songs heard too much. Port of
//! `reco/OnRepeat.kt` and `reco/SongFatigue.kt`.

use std::collections::{HashMap, HashSet};

use crate::types::{Play, DAY_MS};

pub const DAYS: i64 = 30;
const HALF_LIFE_DAYS: f64 = 7.0;
const FULL_LISTEN_SHARE: f64 = 0.8;
const PARTIAL_WEIGHT: f64 = 0.5;
const LIKED_BOOST: f64 = 1.25;
const MIN_PLAYS: usize = 2;
/// The shelf's length.
pub const SIZE: usize = 25;

pub fn is_full_listen(play_ms: i64, duration_secs: i64) -> bool {
    play_ms > 0
        && duration_secs > 0
        && play_ms as f64 >= FULL_LISTEN_SHARE * duration_secs as f64 * 1000.0
}

/// The songs on repeat, best first.
pub fn rank(plays: &[Play], now_ms: i64) -> Vec<String> {
    #[derive(Default)]
    struct Tally {
        score: f64,
        count: usize,
        latest: i64,
        liked: bool,
    }
    let mut songs: HashMap<&str, Tally> = HashMap::new();
    for p in plays {
        let age_days = (now_ms - p.at_ms).max(0) as f64 / DAY_MS as f64;
        let weight =
            if is_full_listen(p.play_ms, p.song.duration_secs) { 1.0 } else { PARTIAL_WEIGHT };
        let t = songs.entry(&p.song.id).or_default();
        t.score += weight * 0.5f64.powf(age_days / HALF_LIFE_DAYS);
        t.count += 1;
        t.latest = t.latest.max(p.at_ms);
        t.liked |= p.song.liked;
    }
    let mut out: Vec<(&str, f64, i64)> = songs
        .into_iter()
        .filter(|(_, t)| t.count >= MIN_PLAYS)
        .map(|(id, t)| (id, t.score * if t.liked { LIKED_BOOST } else { 1.0 }, t.latest))
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.cmp(&a.2)).then(a.0.cmp(b.0)));
    out.into_iter().map(|(id, ..)| id.to_owned()).collect()
}

pub const FATIGUE_WINDOW_DAYS: i64 = 7;
const TIRED_PLAYS: usize = 8;
const REST_DAYS: i64 = 3;

/// Heard whole eight times in a week: rests three days.
pub fn tired(plays: &[Play], now_ms: i64) -> HashSet<String> {
    let since = now_ms - FATIGUE_WINDOW_DAYS * DAY_MS;
    let mut full: HashMap<&str, (usize, i64)> = HashMap::new();
    for p in plays.iter().filter(|p| p.at_ms > since && p.at_ms <= now_ms) {
        if is_full_listen(p.play_ms, p.song.duration_secs) {
            let e = full.entry(&p.song.id).or_default();
            e.0 += 1;
            e.1 = e.1.max(p.at_ms);
        }
    }
    full.into_iter()
        .filter(|(_, (n, last))| *n >= TIRED_PLAYS && now_ms < last + REST_DAYS * DAY_MS)
        .map(|(id, _)| id.to_owned())
        .collect()
}

/// Leaves the tired songs out, unless that would take more than half the list.
pub fn rest<T: Clone>(items: Vec<T>, tired: &HashSet<String>, id: impl Fn(&T) -> &str) -> Vec<T> {
    let left: Vec<T> = items.iter().filter(|i| !tired.contains(id(i))).cloned().collect();
    if left.len() * 2 < items.len() {
        items
    } else {
        left
    }
}
