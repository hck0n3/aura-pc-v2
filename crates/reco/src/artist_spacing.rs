//! The same singer never plays twice within three songs, when there is anyone else to play. Port of
//! `playback/ArtistSpacing.kt` and the exploration quota of `playback/RadioQueueShaping.kt`.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::types::name_key;

pub const WINDOW: usize = 2;
pub const MAX_PER_ARTIST: usize = 2;
/// Songs left ahead when the next batch is asked for.
pub const SMART_RESERVE: usize = 3;

pub fn space<T>(
    items: Vec<T>,
    artist_of: impl Fn(&T) -> Option<String>,
    leading: &[String],
) -> Vec<T> {
    let mut recent: VecDeque<String> = leading.iter().filter_map(|a| name_key(Some(a))).collect();
    while recent.len() > WINDOW {
        recent.pop_front();
    }
    if items.len() < 2 || (items.len() < 3 && recent.is_empty()) {
        return items;
    }
    let mut left = items;
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let at = left
            .iter()
            .position(|i| artist_of(i).is_none_or(|a| !recent.contains(&a)))
            .unwrap_or(0);
        let pick = left.remove(at);
        if let Some(a) = artist_of(&pick) {
            recent.push_back(a);
            if recent.len() > WINDOW {
                recent.pop_front();
            }
        }
        out.push(pick);
    }
    out
}

pub fn cap_per_artist<T>(
    items: Vec<T>,
    artist_of: impl Fn(&T) -> Option<String>,
    exempt: &HashSet<String>,
) -> Vec<T> {
    if items.len() <= MAX_PER_ARTIST {
        return items;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    items
        .into_iter()
        .filter(|i| match name_key(artist_of(i).as_deref()) {
            Some(a) if !exempt.contains(&a) => {
                let n = seen.entry(a).or_default();
                *n += 1;
                *n <= MAX_PER_ARTIST
            }
            _ => true,
        })
        .collect()
}

/// One song in fifteen is by someone new, as long as there are both new and known singers.
pub fn with_exploration_quota<T>(items: Vec<T>, is_fresh: impl Fn(&T) -> bool) -> Vec<T> {
    if items.len() < 8 {
        return items;
    }
    let fresh_count = items.iter().filter(|i| is_fresh(i)).count();
    if fresh_count == 0 || fresh_count == items.len() {
        return items;
    }
    let total = items.len();
    let (fresh, known): (Vec<T>, Vec<T>) = items.into_iter().partition(|i| is_fresh(i));
    let (mut fresh, mut known) = (fresh.into_iter(), known.into_iter());
    let mut out = Vec::with_capacity(total);
    for pos in 0..total {
        let next = if pos % 15 == 14 {
            fresh.next().or_else(|| known.next())
        } else {
            known.next().or_else(|| fresh.next())
        };
        out.extend(next);
    }
    out
}
