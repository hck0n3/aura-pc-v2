//! Rearranges what is still to play when the listener's taste changes. Port of
//! `playback/TailRerank.kt`.

use std::collections::{HashMap, HashSet};

pub const TASTE_WEIGHT: f64 = 5.5;
pub const CO_REL_WEIGHT: f64 = 2.5;
pub const PULL_CAP: f64 = 10.0;
/// How much YouTube's own order still weighs.
pub const YT_RANK_WEIGHT: f64 = 0.25;
pub const SOFT_DEMOTION: f64 = 6.0;

pub fn pull(taste: f64, co_rel: i32) -> f64 {
    (taste * TASTE_WEIGHT + f64::from(co_rel) * CO_REL_WEIGHT).min(PULL_CAP)
}

pub fn pull_delta(
    old_taste: Option<f64>,
    new_taste: Option<f64>,
    old_co_rel: i32,
    new_co_rel: i32,
) -> f64 {
    let (Some(old), Some(new)) = (old_taste, new_taste) else { return 0.0 };
    let bounded = |taste, co_rel: i32| pull(taste, co_rel.min(3)).max(-PULL_CAP);
    bounded(new, new_co_rel) - bounded(old, old_co_rel)
}

#[derive(Debug, Clone, Copy)]
pub struct Slot {
    pub index: usize,
    /// Added by the smart queue, so it may be moved or dropped.
    pub smart: bool,
    pub fixed: bool,
    pub drop: bool,
    pub shift: f64,
}

#[derive(Debug, PartialEq)]
pub struct Plan {
    /// New queue, as old indices.
    pub target: Vec<usize>,
    pub reordered: usize,
    pub dropped: usize,
}

pub fn plan(size: usize, upcoming: &[Slot], reorder: bool) -> Option<Plan> {
    let dropped: HashSet<usize> =
        upcoming.iter().filter(|s| s.smart && s.drop && s.index < size).map(|s| s.index).collect();
    let movable: Vec<&Slot> = upcoming
        .iter()
        .filter(|s| reorder && s.smart && !s.fixed && s.index < size && !dropped.contains(&s.index))
        .collect();
    let mut places: Vec<usize> = movable.iter().map(|s| s.index).collect();
    places.sort_unstable();
    let rank_of: HashMap<usize, usize> =
        places.iter().enumerate().map(|(rank, i)| (*i, rank)).collect();
    let mut ordered = movable;
    ordered.sort_by(|a, b| {
        let (ra, rb) = (rank_of[&a.index], rank_of[&b.index]);
        (ra as f64 + a.shift).total_cmp(&(rb as f64 + b.shift)).then(ra.cmp(&rb))
    });
    let fill: HashMap<usize, usize> =
        places.iter().zip(&ordered).map(|(p, s)| (*p, s.index)).collect();
    let reordered = fill.iter().filter(|(place, from)| place != from).count();
    if reordered == 0 && dropped.is_empty() {
        return None;
    }
    let target =
        (0..size).filter(|i| !dropped.contains(i)).map(|i| *fill.get(&i).unwrap_or(&i)).collect();
    Some(Plan { target, reordered, dropped: dropped.len() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_only_smart_songs_and_drops_the_hidden() {
        let slot = |index, smart, drop, shift| Slot { index, smart, fixed: false, drop, shift };
        let upcoming = [
            slot(1, true, false, 6.0),
            slot(2, false, false, 0.0),
            slot(3, true, true, 0.0),
            slot(4, true, false, 0.0),
        ];
        let p = plan(5, &upcoming, true).unwrap();
        assert_eq!(p, Plan { target: vec![0, 4, 2, 1], reordered: 2, dropped: 1 });
        assert_eq!(plan(5, &upcoming[1..2], true), None);
    }
}
