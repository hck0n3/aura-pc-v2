//! The songs Aura looks for by itself, beside YouTube's radio. Port of `playback/AuraCandidates.kt`
//! and `playlistimport/RequestBudget.kt`.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::types::key;

pub const SONGS_PER_ARTIST: usize = 4;
const MAX_ARTISTS_PER_BATCH: usize = 8;
pub const MAX_OWN_PER_BATCH: usize = 24;
/// An artist rests for this many others before coming back.
const ROTATION: usize = 8;

pub fn artists_for(target: usize) -> usize {
    target.div_ceil(SONGS_PER_ARTIST).min(MAX_ARTISTS_PER_BATCH)
}

/// The related artists to look at now: the liked ones first, the recent ones last.
pub fn pick_artists(
    related: &[String],
    seeds: &[String],
    weight: impl Fn(&str) -> f64,
    recent: &[String],
    count: usize,
    excluded: &HashSet<String>,
) -> Vec<String> {
    let seeds: HashSet<String> = seeds.iter().map(|s| key(s)).collect();
    let mut pool = crate::text::distinct(
        related
            .iter()
            .map(|r| key(r))
            .filter(|r| !r.is_empty() && !seeds.contains(r) && !excluded.contains(r)),
    );
    let in_pool: HashSet<String> = pool.iter().cloned().collect();
    crate::text::sort_desc(&mut pool, |a| weight(a).max(0.0));
    let recent: Vec<String> =
        recent[recent.len().saturating_sub(ROTATION)..].iter().map(|r| key(r)).collect();
    pool.retain(|p| !recent.contains(p));
    pool.extend(crate::text::distinct(recent.into_iter().filter(|r| in_pool.contains(r))));
    pool.truncate(count);
    pool
}

/// One from each list in turn, without repeats.
pub fn interleave<T>(lists: Vec<Vec<T>>, id: impl Fn(&T) -> &str) -> Vec<T> {
    let mut seen = HashSet::new();
    let mut lists: Vec<_> = lists.into_iter().map(Vec::into_iter).collect();
    let mut out = Vec::new();
    loop {
        let round: Vec<T> = lists.iter_mut().filter_map(Iterator::next).collect();
        if round.is_empty() {
            return out;
        }
        out.extend(round.into_iter().filter(|t| seen.insert(id(t).to_string())));
    }
}

/// At most `limit` requests in any `window_ms`.
#[derive(Debug)]
pub struct Budget {
    limit: usize,
    window_ms: i64,
    times: VecDeque<i64>,
}

impl Budget {
    pub fn new(limit: usize, window_ms: i64) -> Self {
        Self { limit, window_ms, times: VecDeque::new() }
    }

    pub fn try_take(&mut self, now_ms: i64) -> bool {
        while self.times.front().is_some_and(|t| now_ms - t >= self.window_ms) {
            self.times.pop_front();
        }
        let free = self.times.len() < self.limit;
        if free {
            self.times.push_back(now_ms);
        }
        free
    }
}

/// How many of the listener's favourite songs each song is related to. `graph`: favourite to the songs
/// YouTube puts after it.
pub fn co_related(
    graph: &HashMap<String, Vec<String>>,
    anchors: &[String],
) -> HashMap<String, i32> {
    let mut out = HashMap::new();
    for ids in anchors.iter().filter_map(|a| graph.get(a)) {
        for id in ids.iter().collect::<HashSet<_>>() {
            *out.entry(id.clone()).or_insert(0) += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_artist_just_used_waits_for_the_others() {
        let l = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let weight = |a: &str| if a == "c" { 2.0 } else { 0.0 };
        let got = pick_artists(
            &l(&["A", "b", "C", "seed"]),
            &l(&["Seed"]),
            weight,
            &l(&["a"]),
            3,
            &HashSet::new(),
        );
        assert_eq!(got, ["c", "b", "a"]);
    }

    #[test]
    fn the_budget_frees_up_with_time() {
        let mut b = Budget::new(2, 100);
        assert!(b.try_take(0) && b.try_take(10) && !b.try_take(99) && b.try_take(100));
    }
}
