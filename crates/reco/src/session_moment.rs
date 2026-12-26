//! Exercise, party, focus or relax, read from the last songs or chosen by the listener, and a smooth
//! order for the batch. Port of `playback/SessionMoment.kt`, `playback/QueueEnergy.kt` and the class
//! table of `playback/DjStylePicker.kt`.

use std::collections::{HashMap, VecDeque};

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

const FAST_BPM: f64 = 118.0;
const CALM_BPM: f64 = 100.0;
const CALM_LIFT_BPM: f64 = 85.0;
/// Two readings of one song further apart than this share are not one tempo.
const TEMPO_AGREE: f64 = 0.04;
const MIN_ARTIST_SONGS: usize = 2;

/// One tempo for a song, from those of its start and its end. Zero or less: not known.
pub fn tempo_of(start: f64, end: f64) -> Option<f64> {
    match (start > 0.0, end > 0.0) {
        (true, true) => {
            ((start - end).abs() <= TEMPO_AGREE * start.max(end)).then_some((start + end) / 2.0)
        }
        (true, false) => Some(start),
        (false, true) => Some(end),
        (false, false) => None,
    }
}

/// The usual tempo of each singer, by key, from their measured songs.
pub fn artist_tempos<'a>(
    measured: impl IntoIterator<Item = (Option<&'a str>, f64)>,
) -> HashMap<String, f64> {
    let mut by_artist: HashMap<String, Vec<f64>> = HashMap::new();
    for (artist, tempo) in measured {
        if let Some(artist) = name_key(artist).filter(|_| tempo > 0.0) {
            by_artist.entry(artist).or_default().push(tempo);
        }
    }
    by_artist.retain(|_, tempos| tempos.len() >= MIN_ARTIST_SONGS);
    let middle = |mut tempos: Vec<f64>| {
        tempos.sort_by(f64::total_cmp);
        let mid = tempos.len() / 2;
        if tempos.len() % 2 == 1 {
            tempos[mid]
        } else {
            (tempos[mid - 1] + tempos[mid]) / 2.0
        }
    };
    by_artist.into_iter().map(|(artist, tempos)| (artist, middle(tempos))).collect()
}

/// The pace a song votes for: its style's, or else its tempo's.
pub fn voted_pace(style: Option<Pace>, tempo: Option<f64>) -> Option<Pace> {
    style.or_else(|| match tempo.filter(|t| *t > 0.0)? {
        t if t >= FAST_BPM => Some(Pace::Fast),
        t if t <= CALM_BPM => Some(Pace::Calm),
        _ => None,
    })
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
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

    pub fn fit(self, pace: Option<Pace>, tempo: Option<f64>) -> f64 {
        let fits = match (pace, tempo.filter(|t| *t > 0.0)) {
            (Some(pace), _) => pace == self.pace(),
            (None, Some(tempo)) if self.pace() == Pace::Fast => tempo >= FAST_BPM,
            (None, Some(tempo)) => tempo <= CALM_LIFT_BPM,
            (None, None) => false,
        };
        f64::from(u8::from(fits))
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
    /// The listener said which one, or that there is none: the songs have no say until they rest.
    settled: bool,
}

impl Tracker {
    pub fn moment(&self) -> Option<Moment> {
        self.moment
    }

    /// Time passes: after a long rest nothing of the last session counts.
    pub fn touch(&mut self, now_ms: i64) {
        if self.last_at_ms.is_some_and(|at| now_ms - at > SESSION_GAP_MS) {
            self.votes.clear();
            self.moment = None;
            self.settled = false;
        }
        self.last_at_ms = Some(now_ms);
    }

    /// `None`: no moment, and none is guessed.
    pub fn choose(&mut self, moment: Option<Moment>, now_ms: i64) {
        self.touch(now_ms);
        self.settled = true;
        self.moment = moment;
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
        self.touch(now_ms);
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
        if !self.settled {
            self.moment = self.decide(hour, speaker);
        }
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

/// A tempo for songs of which only the pace is known, good to compare them with each other.
pub fn pace_step(pace: Option<Pace>) -> Option<f64> {
    pace.map(|p| if p == Pace::Calm { 1.0 } else { 2.0 })
}

/// What comes before a batch, and the hour it is for.
#[derive(Debug, Clone, Copy, Default)]
pub struct Lead<'a> {
    pub artists: &'a [String],
    pub tempo: Option<f64>,
    /// The tempo only winds down.
    pub night: bool,
}

/// Swaps neighbours so the tempo does not jump back and forth, or so it only winds down at night,
/// without ever putting the same singer closer together. `sunk` songs stay behind the others.
pub fn arrange<T>(
    items: Vec<T>,
    tempo_of: impl Fn(&T) -> Option<f64>,
    artist_of: impl Fn(&T) -> Option<String>,
    sunk: impl Fn(&T) -> bool,
    lead: Lead,
) -> Vec<T> {
    let Lead { artists: leading, tempo: before, night } = lead;
    let steps: Vec<Option<f64>> = items.iter().map(tempo_of).collect();
    let sunk: Vec<bool> = items.iter().map(sunk).collect();
    let slots: Vec<usize> = (0..items.len()).filter(|i| steps[*i].is_some()).collect();
    if slots.len() < 2 {
        return items;
    }
    let artists: Vec<Option<String>> = items.iter().map(artist_of).collect();
    let lead: Vec<Option<String>> =
        leading.iter().filter_map(|a| name_key(Some(a))).map(Some).collect();
    let lead = &lead[lead.len().saturating_sub(ARTIST_WINDOW)..];
    let jumps = |order: &[usize]| -> f64 {
        let first = order.first().and_then(|i| Some((steps[*i]? - before?).abs()));
        let rest = order.windows(2).filter_map(|w| Some((steps[w[1]]? - steps[w[0]]?).abs()));
        first.into_iter().chain(rest).sum()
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
            if order[a..=b].iter().any(|i| sunk[*i] != sunk[ia]) {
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
    fn what_the_listener_chose_stays_until_they_rest() {
        let mut t = Tracker::default();
        t.choose(Some(Moment::Focus), 0);
        for i in 1..8 {
            t.on_song(Some(Pace::Fast), true, 12, false, i);
        }
        assert_eq!(t.moment(), Some(Moment::Focus));
        t.choose(None, 8);
        t.on_song(Some(Pace::Fast), true, 12, false, 9);
        assert_eq!(t.moment(), None);
        let later = 10 + SESSION_GAP_MS;
        for i in 0..4 {
            t.on_song(Some(Pace::Fast), true, 12, false, later + i);
        }
        assert_eq!(t.moment(), Some(Moment::Exercise));
    }

    #[test]
    fn groups_the_pace_and_winds_down_at_night() {
        let items =
            vec![('a', Pace::Fast), ('b', Pace::Calm), ('c', Pace::Fast), ('d', Pace::Calm)];
        let go = |night| -> String {
            let lead = Lead { night, ..Lead::default() };
            let tempo = |i: &(char, Pace)| pace_step(Some(i.1));
            arrange(items.clone(), tempo, |i| Some(i.0.to_string()), |_| false, lead)
                .iter()
                .map(|i| i.0)
                .collect()
        };
        assert_eq!(go(false), "acbd");
        assert_eq!(go(true), "bdac");
    }
}
