//! The order of the answer: the source's own, pulled by the person's taste. Port of
//! `MusicRequestRanking.kt`.

pub const TASTE_WEIGHT: f64 = 5.5;
pub const PULL_CAP: f64 = 8.0;
pub const LOOKUP_TOP: usize = 10;

/// `tier_of`: lower tiers always go first. Songs far below the person's taste are left out unless nothing
/// else is left.
pub fn pick<T: Clone>(
    candidates: &[T],
    target: usize,
    artist_of: impl Fn(&T) -> Option<String>,
    taste_of: impl Fn(&T) -> f64,
    avoid_score: f64,
    tier_of: impl Fn(&T) -> u8,
) -> Vec<T> {
    let liked: Vec<&T> = candidates.iter().filter(|c| taste_of(c) > avoid_score / 2.0).collect();
    let pool = if liked.is_empty() { candidates.iter().collect() } else { liked };
    let mut ranked: Vec<(u8, f64, &T)> = pool
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let pull = (taste_of(c) * TASTE_WEIGHT).clamp(-PULL_CAP, PULL_CAP);
            (tier_of(c), i as f64 - pull, c)
        })
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out = Vec::new();
    for tier in ranked.chunk_by(|a, b| a.0 == b.0) {
        let items: Vec<T> = tier.iter().map(|(_, _, c)| (*c).clone()).collect();
        out.extend(spaced_by_artist(items, &artist_of));
    }
    out.truncate(target);
    out
}

/// Whose genre to look up first: the ones at the top that are still in doubt.
pub fn lookup_order<T: Clone>(items: &[T], pending: impl Fn(&T) -> bool) -> Vec<T> {
    let mut order: Vec<(u8, &T)> = items
        .iter()
        .enumerate()
        .map(|(i, item)| (u8::from(!pending(item)) + if i < LOOKUP_TOP { 0 } else { 2 }, item))
        .collect();
    order.sort_by_key(|(rank, _)| *rank);
    order.into_iter().map(|(_, item)| item.clone()).collect()
}

/// Never the same artist twice in a row while there is another one to put between.
pub fn spaced_by_artist<T>(items: Vec<T>, artist_of: impl Fn(&T) -> Option<String>) -> Vec<T> {
    if items.len() < 3 {
        return items;
    }
    let key = |item: &T| artist_of(item).map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty());
    let mut rest = items;
    let mut out = Vec::with_capacity(rest.len());
    let mut last: Option<String> = None;
    while !rest.is_empty() {
        let i = rest.iter().position(|x| key(x).is_none_or(|a| Some(a) != last)).unwrap_or(0);
        let item = rest.remove(i);
        last = key(&item);
        out.push(item);
    }
    out
}
