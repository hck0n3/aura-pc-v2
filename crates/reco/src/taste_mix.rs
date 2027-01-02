//! «Mix of your taste»: fifty of the listener's own songs, not the ones of the last mixes, with one in
//! five hardly ever heard. Port of `reco/TasteMixPlanner.kt`.

use std::collections::{HashMap, HashSet, VecDeque};

use rand::seq::SliceRandom;
use rand::Rng;

use crate::affinity_engine::AVOID;
use crate::no_repeat_key;
use crate::text::sort_desc;

const SIZE: usize = 50;
/// One in every five.
const EXPLORE_EVERY: usize = 5;
const ARTIST_GAP: usize = 3;
const UNFAMILIAR_MS: i64 = 30_000;
const AFFINITY_SLOPE: f64 = 1.5;
const LIKED_BOOST: f64 = 1.6;
const PLAYTIME_BOOST: f64 = 0.35;

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub affinity: f64,
    pub liked: bool,
    /// All it was ever heard.
    pub play_ms: i64,
}

impl Candidate {
    fn key(&self) -> String {
        no_repeat_key::of(&self.title, self.artist.as_deref())
    }

    fn unfamiliar(&self) -> bool {
        !self.liked && self.play_ms < UNFAMILIAR_MS
    }

    fn weight(&self) -> f64 {
        let minutes = self.play_ms.max(0) as f64 / 60_000.0;
        let heard = 1.0 + minutes.ln_1p() * PLAYTIME_BOOST;
        let liked = if self.liked { LIKED_BOOST } else { 1.0 };
        (AFFINITY_SLOPE * self.affinity.clamp(-1.0, 2.0)).exp() * heard * liked
    }
}

#[derive(Debug, Default)]
pub struct Plan {
    pub ids: Vec<String>,
    /// Everything has been in a mix: the memory starts again.
    pub start_over: bool,
}

/// `served`: when each song was last in a mix.
pub fn plan(candidates: Vec<Candidate>, served: &HashMap<String, i64>, rng: &mut impl Rng) -> Plan {
    // One upload of each song: the liked one, then the most heard.
    let mut songs: HashMap<String, Vec<Candidate>> = HashMap::new();
    let mut seen = HashSet::new();
    for c in candidates {
        if !c.id.trim().is_empty() && c.affinity > AVOID / 2.0 && seen.insert(c.id.clone()) {
            songs.entry(c.key()).or_default().push(c);
        }
    }
    let mut fresh = Vec::new();
    let mut heard = Vec::new();
    for mut uploads in songs.into_values() {
        let at = uploads.iter().filter_map(|c| served.get(&c.id)).max().copied();
        uploads.sort_by(|a, b| {
            (b.liked.cmp(&a.liked))
                .then(b.play_ms.cmp(&a.play_ms))
                .then(b.affinity.total_cmp(&a.affinity))
                .then(a.id.cmp(&b.id))
        });
        let best = uploads.swap_remove(0);
        match at {
            None => fresh.push(best),
            Some(at) => heard.push((at, best)),
        }
    }
    // The map gave them in no order at all.
    fresh.sort_by(|a, b| a.id.cmp(&b.id));
    heard.sort_by(|(x, a), (y, b)| x.cmp(y).then(a.id.cmp(&b.id)));

    let target = SIZE.min(fresh.len() + heard.len());
    if target == 0 {
        return Plan::default();
    }
    let explore = target / EXPLORE_EVERY;
    let start_over = fresh.len() < target;
    let (taste, explorers) = if start_over {
        let missing = target - fresh.len();
        fresh.extend(heard.into_iter().take(missing).map(|(_, c)| c));
        let explorers = unfamiliar(&mut fresh, explore, rng);
        (weighted(fresh, usize::MAX, rng).0, explorers)
    } else {
        let (mut taste, mut rest) = weighted(fresh, target - explore, rng);
        let explorers = unfamiliar(&mut rest, explore, rng);
        let missing = target - taste.len() - explorers.len();
        taste.extend(weighted(rest, missing, rng).0);
        (taste, explorers)
    };
    let mut taste = VecDeque::from(taste);
    let mut explorers = VecDeque::from(explorers);
    let mut merged = Vec::with_capacity(target);
    while merged.len() < target {
        let turn = (merged.len() + 1) % EXPLORE_EVERY == 0;
        let next = if turn {
            explorers.pop_front().or_else(|| taste.pop_front())
        } else {
            taste.pop_front().or_else(|| explorers.pop_front())
        };
        let Some(next) = next else { break };
        merged.push(next);
    }
    Plan { ids: space_artists(merged).into_iter().map(|c| c.id).collect(), start_over }
}

/// Takes `n` of the hardly heard ones out of `pool`.
fn unfamiliar(pool: &mut Vec<Candidate>, n: usize, rng: &mut impl Rng) -> Vec<Candidate> {
    let (mut picked, rest): (Vec<_>, Vec<_>) =
        std::mem::take(pool).into_iter().partition(Candidate::unfamiliar);
    *pool = rest;
    picked.shuffle(rng);
    pool.extend(picked.split_off(n.min(picked.len())));
    picked
}

/// `n` drawn by weight, and the ones left.
fn weighted(
    pool: Vec<Candidate>,
    n: usize,
    rng: &mut impl Rng,
) -> (Vec<Candidate>, Vec<Candidate>) {
    let mut drawn: Vec<(f64, Candidate)> =
        pool.into_iter().map(|c| ((1.0 - rng.gen::<f64>()).ln() / c.weight(), c)).collect();
    sort_desc(&mut drawn, |(luck, _)| *luck);
    let mut drawn: Vec<Candidate> = drawn.into_iter().map(|(_, c)| c).collect();
    let rest = drawn.split_off(n.min(drawn.len()));
    (drawn, rest)
}

/// Three others between two songs by one artist, while there are enough others.
fn space_artists(ordered: Vec<Candidate>) -> Vec<Candidate> {
    let key = |c: &Candidate| no_repeat_key::normalize_artist(c.artist.as_deref().unwrap_or(""));
    let mut left: Vec<(String, Candidate)> = ordered.into_iter().map(|c| (key(&c), c)).collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    for (artist, _) in left.iter().filter(|(a, _)| !a.is_empty()) {
        *count.entry(artist.clone()).or_default() += 1;
    }
    let mut out: Vec<(String, Candidate)> = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let at = (0..=ARTIST_GAP)
            .rev()
            .find_map(|gap| {
                let recent = &out[out.len().saturating_sub(gap)..];
                let free = |a: &str| a.is_empty() || recent.iter().all(|(r, _)| r != a);
                // An artist with this many songs left would end up next to themselves.
                let crowded =
                    |n: usize| n > 1 && (n - 1) * (ARTIST_GAP + 1) + 1 + ARTIST_GAP >= left.len();
                let mut urgent: Option<(usize, usize)> = None;
                for (i, (artist, _)) in left.iter().enumerate().filter(|(_, (a, _))| free(a)) {
                    let n = count.get(artist).copied().unwrap_or(0);
                    if crowded(n) && urgent.is_none_or(|(_, most)| n > most) {
                        urgent = Some((i, n));
                    }
                }
                urgent.map(|(i, _)| i).or_else(|| left.iter().position(|(a, _)| free(a)))
            })
            .unwrap_or(0);
        let picked = left.remove(at);
        if let Some(n) = count.get_mut(&picked.0) {
            *n -= 1;
        }
        out.push(picked);
    }
    out.into_iter().map(|(_, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn songs(n: usize) -> Vec<Candidate> {
        (0..n)
            .map(|i| Candidate {
                id: format!("s{i:03}"),
                title: format!("Song number {i}"),
                artist: Some(format!("Artist {}", i % 12)),
                affinity: if i % 2 == 0 { 0.8 } else { 0.0 },
                liked: i % 4 == 0,
                play_ms: if i % 2 == 0 { 600_000 } else { 0 },
            })
            .collect()
    }

    #[test]
    fn a_mix_does_not_repeat_the_last_ones_until_there_is_nothing_left() {
        let mut rng = StdRng::seed_from_u64(1);
        let mut served = HashMap::new();
        for round in 0..2 {
            let plan = plan(songs(120), &served, &mut rng);
            assert_eq!(plan.ids.len(), SIZE);
            assert!(!plan.start_over);
            for id in plan.ids {
                assert_eq!(served.insert(id, round), None);
            }
        }
        let last = plan(songs(120), &served, &mut rng);
        assert!(last.start_over);
        assert_eq!(last.ids.iter().collect::<HashSet<_>>().len(), SIZE);
        assert_eq!(last.ids.iter().filter(|id| !served.contains_key(*id)).count(), 20);
    }

    #[test]
    fn one_in_five_is_hardly_heard_and_artists_keep_apart() {
        let all = songs(200);
        let ids = plan(all.clone(), &HashMap::new(), &mut StdRng::seed_from_u64(3)).ids;
        let of = |id: &String| all.iter().find(|c| c.id == *id).unwrap();
        assert!(ids.iter().filter(|id| of(id).unfamiliar()).count() >= SIZE / EXPLORE_EVERY);
        for four in ids.windows(ARTIST_GAP + 1) {
            let artists: HashSet<_> = four.iter().map(|id| of(id).artist.clone()).collect();
            assert_eq!(artists.len(), four.len());
        }
    }

    #[test]
    fn hidden_songs_and_other_uploads_stay_out() {
        let mut two = songs(2);
        two[1].title = two[0].title.clone();
        two[1].artist = two[0].artist.clone();
        two.push(Candidate { id: "no".into(), affinity: AVOID, ..songs(3).remove(2) });
        let ids = plan(two, &HashMap::new(), &mut StdRng::seed_from_u64(1)).ids;
        assert_eq!(ids, ["s000"], "the liked upload");
    }
}
