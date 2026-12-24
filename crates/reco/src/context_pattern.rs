//! Lays a batch out in the proportions of the finished collection. Port of `reco/ContextPattern.kt`.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::types::{counts, key};

const MIN_PATTERN_SHARE: f64 = 0.10;
const ARTIST_WINDOW: usize = 2;

/// The lanes that matter, largest first, with shares that add up to one.
pub fn pattern_shares(shares: &HashMap<String, f64>) -> Vec<(String, f64)> {
    let positive: Vec<_> = shares.iter().filter(|(_, s)| **s > 0.0).collect();
    let mut strong: Vec<_> =
        positive.iter().filter(|(_, s)| **s >= MIN_PATTERN_SHARE).copied().collect();
    if strong.is_empty() {
        strong = positive;
    }
    let total: f64 = strong.iter().map(|(_, s)| **s).sum();
    strong.sort_by(|a, b| b.1.total_cmp(a.1).then_with(|| a.0.cmp(b.0)));
    strong.into_iter().map(|(l, s)| (l.clone(), s / total)).collect()
}

/// Deals lanes out one at a time so each keeps to its share at every point.
struct Dealer {
    lanes: Vec<(String, f64)>,
    credit: Vec<f64>,
}

impl Dealer {
    fn new(lanes: Vec<(String, f64)>) -> Self {
        Self { credit: vec![0.0; lanes.len()], lanes }
    }

    fn next(&mut self) -> usize {
        let mut best = 0;
        for i in 0..self.lanes.len() {
            self.credit[i] += self.lanes[i].1;
            if self.credit[i] > self.credit[best] + 1e-9 {
                best = i;
            }
        }
        self.credit[best] -= 1.0;
        best
    }
}

/// The lanes to take radio seeds from, in order.
pub fn seed_lanes(shares: &HashMap<String, f64>, n: usize) -> Vec<String> {
    let mut dealer = Dealer::new(pattern_shares(shares));
    if dealer.lanes.is_empty() {
        return Vec::new();
    }
    (0..n)
        .map(|_| {
            let i = dealer.next();
            dealer.lanes[i].0.clone()
        })
        .collect()
}

pub fn arrange<T>(
    ranked: Vec<T>,
    shares: &HashMap<String, f64>,
    lane_of: impl Fn(&T) -> Option<String>,
    is_context_artist: impl Fn(&T) -> bool,
    artist_of: impl Fn(&T) -> Option<String>,
) -> Vec<T> {
    let mut dealer = Dealer::new(pattern_shares(shares));
    if ranked.len() < 2 || dealer.lanes.is_empty() {
        return ranked;
    }
    // One bucket per lane, then the collection's own artists, then everything else.
    let lanes = dealer.lanes.len();
    let place: Vec<usize> = ranked
        .iter()
        .map(|item| {
            let lane = lane_of(item);
            match dealer.lanes.iter().position(|(l, _)| Some(l) == lane.as_ref()) {
                Some(i) => i,
                None if is_context_artist(item) => lanes,
                None => lanes + 1,
            }
        })
        .collect();
    let scheduled = place.iter().filter(|p| **p <= lanes).count();
    if scheduled == 0 {
        return ranked;
    }
    let total = ranked.len();
    let mut buckets: Vec<Vec<T>> = (0..lanes + 2).map(|_| Vec::new()).collect();
    for (item, at) in ranked.into_iter().zip(place) {
        buckets[at].push(item);
    }
    let mut recent: VecDeque<String> = VecDeque::new();
    let mut out = Vec::with_capacity(total);
    let mut take = |from: &mut Vec<T>, out: &mut Vec<T>| {
        let at = from
            .iter()
            .position(|i| artist_of(i).is_none_or(|a| !recent.contains(&a)))
            .unwrap_or(0);
        let pick = from.remove(at);
        if let Some(a) = artist_of(&pick) {
            recent.push_back(a);
            if recent.len() > ARTIST_WINDOW {
                recent.pop_front();
            }
        }
        out.push(pick);
    };
    while out.len() < scheduled {
        let wanted = dealer.next();
        let from = [wanted, lanes]
            .into_iter()
            .chain(0..lanes)
            .find(|i| !buckets[*i].is_empty())
            .expect("a scheduled song is in one of these buckets");
        take(&mut buckets[from], &mut out);
    }
    while !buckets[lanes + 1].is_empty() {
        take(&mut buckets[lanes + 1], &mut out);
    }
    out
}

/// A song of unknown genre is placed in the lane of the seed that brought it.
pub fn inherited_lanes(
    seed_lanes: &[Option<String>],
    pages: &[Vec<String>],
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut claimed = HashSet::new();
    let longest = pages.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for (p, page) in pages.iter().enumerate() {
            let Some(id) = page.get(i) else { continue };
            if !claimed.insert(id) {
                continue;
            }
            if let Some(Some(lane)) = seed_lanes.get(p) {
                out.insert(id.clone(), lane.clone());
            }
        }
    }
    out
}

/// The collection's main artists, the ones it has most of first.
pub fn study_artists(primary: &[String], limit: usize) -> Vec<String> {
    let mut sized = counts(primary.iter().map(|p| key(p)).filter(|k| !k.is_empty()));
    sized.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    sized
        .into_iter()
        .take(limit)
        .filter_map(|(k, _)| primary.iter().find(|p| key(p) == k).map(|p| p.trim().to_owned()))
        .collect()
}
