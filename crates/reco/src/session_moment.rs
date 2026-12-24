//! Exercise, party, focus or relax, read from the last songs, and a smooth order for the batch. Port
//! of `playback/SessionMoment.kt`, `playback/QueueEnergy.kt` and the class table of
//! `playback/DjStylePicker.kt`. Android also measures each song's tempo for its DJ mixes; without
//! that measure both work, as they do here, from the song's style alone.

use std::collections::VecDeque;

use crate::artist_spacing::WINDOW as ARTIST_WINDOW;
use crate::types::name_key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    Fast,
    Calm,
}

const SOFT_STYLES: [&str; 24] = [
    "balada",
    "bolero",
    "bachata",
    "trova",
    "fado",
    "bossa",
    "mpb",
    "lofi",
    "ambient",
    "lounge",
    "gospel",
    "classical",
    "opera",
    "soundtrack",
    "musical",
    "jazz",
    "blues",
    "swing",
    "motown",
    "rnb",
    "doowop",
    "folk",
    "folklore",
    "country",
];
const ENERGETIC_STYLES: [&str; 11] = [
    "kpop",
    "hyperpop",
    "eurodance",
    "tropipop",
    "disco",
    "funk",
    "funkbr",
    "samba",
    "forro",
    "dancehall",
    "phonk",
];

pub fn pace_of(style: Option<&str>, family: Option<&str>) -> Option<Pace> {
    if let Some(style) = style {
        if SOFT_STYLES.contains(&style) {
            return Some(Pace::Calm);
        }
        if ENERGETIC_STYLES.contains(&style) {
            return Some(Pace::Fast);
        }
    }
    match family? {
        "urbano" | "electronica" | "tropical" | "afro" => Some(Pace::Fast),
        "jazz-blues" | "worship" | "clasica" | "chill" | "iberica" | "rnb" | "country" => {
            Some(Pace::Calm)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    Exercise,
    Party,
    Focus,
    Relax,
}

const WINDOW: usize = 6;
const ENTER_VOTES: usize = 4;
const ENTER_HEARD: usize = 2;
const LEAVE_VOTES: usize = 4;
const SESSION_GAP_MS: i64 = 45 * 60_000;
pub const QUEUE_RANKS: f64 = 2.0;

pub fn is_night(hour: i64) -> bool {
    !(6..22).contains(&hour)
}

impl Moment {
    pub fn pace(self) -> Pace {
        match self {
            Moment::Exercise | Moment::Party => Pace::Fast,
            Moment::Focus | Moment::Relax => Pace::Calm,
        }
    }

    pub fn fit(self, pace: Option<Pace>) -> f64 {
        f64::from(u8::from(pace == Some(self.pace())))
    }

    fn of(pace: Pace, hour: i64, speaker: bool) -> Self {
        match pace {
            Pace::Fast if speaker && !(4..20).contains(&hour) => Moment::Party,
            Pace::Fast => Moment::Exercise,
            Pace::Calm if is_night(hour) => Moment::Relax,
            Pace::Calm => Moment::Focus,
        }
    }
}

#[derive(Debug, Default)]
pub struct Tracker {
    /// Pace each of the last songs voted for, and whether it was heard to the end.
    votes: VecDeque<(Pace, bool)>,
    last_at_ms: Option<i64>,
    moment: Option<Moment>,
}

impl Tracker {
    pub fn moment(&self) -> Option<Moment> {
        self.moment
    }

    /// Finishing a song votes for its pace, skipping it for the other one.
    pub fn on_song(
        &mut self,
        pace: Option<Pace>,
        heard: bool,
        hour: i64,
        speaker: bool,
        now_ms: i64,
    ) {
        if self.last_at_ms.is_some_and(|at| now_ms - at > SESSION_GAP_MS) {
            self.votes.clear();
            self.moment = None;
        }
        self.last_at_ms = Some(now_ms);
        let Some(pace) = pace else { return };
        let vote = match (pace, heard) {
            (p, true) => p,
            (Pace::Fast, false) => Pace::Calm,
            (Pace::Calm, false) => Pace::Fast,
        };
        self.votes.push_back((vote, heard));
        if self.votes.len() > WINDOW {
            self.votes.pop_front();
        }
        self.moment = self.decide(hour, speaker);
    }

    fn decide(&self, hour: i64, speaker: bool) -> Option<Moment> {
        if let Some(current) = self.moment {
            if self.votes.iter().filter(|(p, _)| *p != current.pace()).count() < LEAVE_VOTES {
                return Some(current);
            }
        }
        [Pace::Fast, Pace::Calm].into_iter().find_map(|pace| {
            let heard: Vec<bool> =
                self.votes.iter().filter(|(p, _)| *p == pace).map(|(_, h)| *h).collect();
            let enough =
                heard.len() >= ENTER_VOTES && heard.iter().filter(|h| **h).count() >= ENTER_HEARD;
            enough.then(|| Moment::of(pace, hour, speaker))
        })
    }
}

/// No song moves further than this.
const MAX_SHIFT: usize = 3;

/// Swaps neighbours so the pace does not jump back and forth, or so it only winds down at night,
/// without ever putting the same singer closer together.
pub fn arrange<T>(
    items: Vec<T>,
    pace_of: impl Fn(&T) -> Option<Pace>,
    artist_of: impl Fn(&T) -> Option<String>,
    leading: &[String],
    night: bool,
) -> Vec<T> {
    let steps: Vec<Option<f64>> =
        items.iter().map(|i| pace_of(i).map(|p| if p == Pace::Calm { 1.0 } else { 2.0 })).collect();
    let slots: Vec<usize> = (0..items.len()).filter(|i| steps[*i].is_some()).collect();
    if slots.len() < 2 {
        return items;
    }
    let artists: Vec<Option<String>> = items.iter().map(artist_of).collect();
    let lead: Vec<Option<String>> =
        leading.iter().filter_map(|a| name_key(Some(a))).map(Some).collect();
    let lead = &lead[lead.len().saturating_sub(ARTIST_WINDOW)..];
    let jumps = |order: &[usize]| -> f64 {
        order.windows(2).filter_map(|w| Some((steps[w[1]]? - steps[w[0]]?).abs())).sum()
    };
    let spacing = |order: &[usize]| -> (usize, usize) {
        let mut placed: Vec<&Option<String>> = lead.iter().collect();
        let (mut adjacent, mut window) = (0, 0);
        for i in order {
            let a = &artists[*i];
            if a.is_some() {
                adjacent += usize::from(placed.last() == Some(&a));
                window +=
                    usize::from(placed[placed.len().saturating_sub(ARTIST_WINDOW)..].contains(&a));
            }
            placed.push(a);
        }
        (adjacent, window)
    };
    let mut order: Vec<usize> = (0..items.len()).collect();
    for _ in 0..items.len() * items.len() {
        let (base_jumps, base) = (jumps(&order), spacing(&order));
        let mut best: Option<(usize, usize, f64)> = None;
        for pair in slots.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (ia, ib) = (order[a], order[b]);
            if ia.abs_diff(b) > MAX_SHIFT || ib.abs_diff(a) > MAX_SHIFT {
                continue;
            }
            let (Some(ta), Some(tb)) = (steps[ia], steps[ib]) else { continue };
            if night && ta <= tb {
                continue;
            }
            order.swap(a, b);
            let gain = if night { ta - tb } else { base_jumps - jumps(&order) };
            let spaced = spacing(&order);
            if gain > 1e-9
                && best.is_none_or(|(.., g)| gain > g)
                && spaced.0 <= base.0
                && spaced.1 <= base.1
            {
                best = Some((a, b, gain));
            }
            order.swap(a, b);
        }
        let Some((a, b, _)) = best else { break };
        order.swap(a, b);
    }
    let mut items: Vec<Option<T>> = items.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| items[i].take()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_fast_songs_heard_start_a_party_and_four_calm_votes_end_it() {
        let mut t = Tracker::default();
        for i in 0..4 {
            assert_eq!(t.moment(), None);
            t.on_song(Some(Pace::Fast), true, 22, true, i);
        }
        assert_eq!(t.moment(), Some(Moment::Party));
        for i in 4..7 {
            t.on_song(Some(Pace::Fast), false, 22, true, i);
        }
        assert_eq!(t.moment(), Some(Moment::Party));
        t.on_song(Some(Pace::Calm), true, 23, true, 8);
        assert_eq!(t.moment(), None);
        t.on_song(Some(Pace::Calm), true, 23, true, 9);
        assert_eq!(t.moment(), Some(Moment::Relax));
        t.on_song(None, true, 23, true, 10 + SESSION_GAP_MS);
        assert_eq!(t.moment(), None);
    }

    #[test]
    fn groups_the_pace_and_winds_down_at_night() {
        let items =
            vec![('a', Pace::Fast), ('b', Pace::Calm), ('c', Pace::Fast), ('d', Pace::Calm)];
        let go = |night| -> String {
            arrange(items.clone(), |i| Some(i.1), |i| Some(i.0.to_string()), &[], night)
                .iter()
                .map(|i| i.0)
                .collect()
        };
        assert_eq!(go(false), "acbd");
        assert_eq!(go(true), "bdac");
    }
}
