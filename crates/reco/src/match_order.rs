//! The order of a few songs the endless queue already chose, so each goes well with the one before:
//! close in tempo and in key. Nothing comes in, leaves or repeats. Same numbers as `MatchOrder.kt`
//! in Aura for Android.

use crate::artist_spacing::WINDOW;
use crate::session_moment::tempo_of;
use crate::song_key::{distance, Key};

/// Songs put in order at a time, each one once: so none moves further than three places.
pub const GROUP: usize = 4;
/// Beats per minute that a step further on the wheel of keys is worth.
const KEY_STEP: f64 = 8.0;

/// What was measured of a song. Zero beats per minute: no steady beat.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ends {
    pub start_key: Option<Key>,
    pub end_key: Option<Key>,
    pub start_bpm: f64,
    pub end_bpm: f64,
    pub artist: Option<String>,
}

impl Ends {
    pub fn known(&self) -> bool {
        self.start_key.is_some() && self.end_key.is_some()
    }

    fn cost_into(&self, next: &Ends) -> f64 {
        let first = |a: f64, b: f64| if a > 0.0 { a } else { b };
        let out = first(self.end_bpm, self.start_bpm);
        let into = first(next.start_bpm, next.end_bpm);
        let jump = if out > 0.0 && into > 0.0 { (out - into).abs() } else { 0.0 };
        let apart = match (self.end_key, next.start_key) {
            (Some(a), Some(b)) => f64::from(distance(a, b).saturating_sub(1)),
            _ => 0.0,
        };
        jump + KEY_STEP * apart
    }
}

/// The new order of `songs`, as their old places. `before`: the songs they follow, the last of them
/// next to the first. `after`: who sings what comes behind. A song not measured keeps its place,
/// the same singer never gets closer, and at night (`slower_first`) the tempo rises no more than
/// it did.
pub fn arrange(
    songs: &[Ends],
    before: &[Ends],
    after: &[Option<String>],
    slower_first: bool,
) -> Vec<usize> {
    let as_is: Vec<usize> = (0..songs.len()).collect();
    if songs.len() > GROUP {
        return as_is;
    }
    let line = |order: &[usize]| -> Vec<&Ends> {
        before.last().into_iter().chain(order.iter().map(|i| &songs[*i])).collect()
    };
    let cost = |order: &[usize]| -> f64 {
        line(order).windows(2).map(|pair| pair[0].cost_into(pair[1])).sum()
    };
    let rises = |order: &[usize]| -> f64 {
        let tempos: Vec<f64> =
            line(order).iter().filter_map(|s| tempo_of(s.start_bpm, s.end_bpm)).collect();
        tempos.windows(2).map(|pair| (pair[1] - pair[0]).max(0.0)).sum()
    };
    let near = |order: &[usize]| -> (usize, usize) {
        let singers: Vec<&Option<String>> = before[before.len().saturating_sub(WINDOW)..]
            .iter()
            .chain(order.iter().map(|i| &songs[*i]))
            .map(|s| &s.artist)
            .chain(after.iter().take(WINDOW))
            .collect();
        let same = |gap: usize| {
            singers.windows(gap + 1).filter(|w| w[0].is_some() && w[0] == w[gap]).count()
        };
        let together = same(1);
        (together, together + (2..=WINDOW).map(same).sum::<usize>())
    };
    let (near_now, rises_now) = (near(&as_is), rises(&as_is));
    let mut best = (cost(&as_is), as_is.clone());
    let mut orders = Vec::new();
    each_order(&mut as_is.clone(), 0, &mut orders);
    orders.sort(); // of two just as good, both apps take the same one
    for order in orders {
        let stays = |(place, song): (usize, &usize)| songs[*song].known() || place == *song;
        if !order.iter().enumerate().all(stays) {
            continue;
        }
        let (cost, near) = (cost(&order), near(&order));
        if cost < best.0 - 1e-9
            && near.0 <= near_now.0
            && near.1 <= near_now.1
            && (!slower_first || rises(&order) <= rises_now + 1e-9)
        {
            best = (cost, order);
        }
    }
    best.1
}

fn each_order(order: &mut Vec<usize>, from: usize, out: &mut Vec<Vec<usize>>) {
    if from >= order.len() {
        out.push(order.clone());
    }
    for i in from..order.len() {
        order.swap(from, i);
        each_order(order, from + 1, out);
        order.swap(from, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(key: Key, bpm: f64, artist: &str) -> Ends {
        Ends {
            start_key: Some(key),
            end_key: Some(key),
            start_bpm: bpm,
            end_bpm: bpm,
            artist: Some(artist.into()),
        }
    }

    #[test]
    fn songs_that_go_together_are_put_side_by_side() {
        let songs =
            [song(2, 100., "a"), song(8, 100., "b"), song(3, 100., "c"), song(9, 100., "d")];
        let order = arrange(&songs, &[song(8, 100., "z")], &[], false);
        assert_eq!(order, [1, 3, 0, 2]);
        // The tempo counts too: a leap in it is worse than a step in the key.
        let songs = [song(8, 160., "a"), song(10, 100., "b")];
        assert_eq!(arrange(&songs, &[song(8, 100., "z")], &[], false), [1, 0]);
    }

    #[test]
    fn two_orders_just_as_good_give_the_same_one_in_every_app() {
        let songs = [song(5, 0., "a"), song(17, 0., "b"), song(3, 0., "c"), song(7, 0., "d")];
        assert_eq!(arrange(&songs, &[song(12, 0., "z")], &[], false), [2, 0, 1, 3]);
    }

    #[test]
    fn nothing_is_lost_and_what_goes_well_already_stays() {
        let songs = [song(8, 100., "a"), song(9, 100., "b"), song(10, 100., "c")];
        assert_eq!(arrange(&songs, &[song(8, 100., "z")], &[], false), [0, 1, 2]);
        let songs =
            [song(1, 90., "a"), song(19, 140., "b"), song(7, 91., "c"), song(13, 139., "d")];
        let mut order = arrange(&songs, &[song(7, 90., "z")], &[], false);
        order.sort();
        assert_eq!(order, [0, 1, 2, 3]);
        assert!(arrange(&[], &[], &[], false).is_empty());
    }

    #[test]
    fn a_song_not_measured_keeps_its_place() {
        let mut songs = [song(2, 100., "a"), song(5, 100., "b"), song(8, 100., "c")];
        songs[1].end_key = None;
        assert_eq!(arrange(&songs, &[song(8, 100., "z")], &[], false), [2, 1, 0]);
        songs[2].start_key = None;
        assert_eq!(arrange(&songs, &[song(8, 100., "z")], &[], false), [0, 1, 2]);
    }

    #[test]
    fn the_same_singer_never_gets_closer() {
        let songs = [song(2, 100., "a"), song(8, 100., "z")];
        assert_eq!(arrange(&songs, &[song(8, 100., "z")], &[], false), [0, 1]);
        let songs = [song(8, 100., "a"), song(2, 100., "b")];
        let after = [Some("a".to_owned())];
        assert_eq!(arrange(&songs, &[song(2, 100., "z")], &after, false), [0, 1]);
        assert_eq!(arrange(&songs, &[song(2, 100., "z")], &[], false), [1, 0]);
    }

    #[test]
    fn at_night_the_slower_ones_still_go_later() {
        // By its key the slow one would go first.
        let songs = [song(2, 100., "a"), song(8, 90., "b")];
        assert_eq!(arrange(&songs, &[song(8, 100., "z")], &[], false), [1, 0]);
        assert_eq!(arrange(&songs, &[song(8, 100., "z")], &[], true), [0, 1]);
    }
}
