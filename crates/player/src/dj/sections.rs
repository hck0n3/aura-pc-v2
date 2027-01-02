//! Where a song changes: the strong part DJ Pro brings a new one in on, and the end of the phrase
//! the old one leaves at. First its beats are counted as a listener does, from the one of every bar.
//! From the level, the bass and the highs of every hop, as measured, and the notes of every beat.

use std::f64::consts::TAU;

use super::beats::{Beat, Bend};

const BEATS: usize = 4;
/// A phrase, in bars.
const PHRASE: usize = 4;
/// Faster than this, a song is counted at half its beat.
pub(super) const FASTEST: f64 = 140.0;
/// How long after its rhythm has begun a new song takes off at the soonest, in seconds: it is let in
/// about half a mix before, and its drums play by then. And how much later than that it still may.
const TAKEOFF_AFTER: f64 = 14.0;
const TAKEOFF_ROOM: f64 = 16.0;
/// The rhythm of a song has begun where all it is made of comes this near to how strong it is most
/// of the time.
const BEGUN_DB: f64 = 5.0;
/// How much quieter than the song is most of the time its music may be, to still be whole.
const WHOLE_DB: f64 = 6.0;
/// A song without a beat is looked at in steps this long.
const STEP_MS: f64 = 500.0;

/// One end of a song: its samples, and the levels of the whole, of the bass and of the highs.
pub(super) struct Edge<'a> {
    pub samples: &'a [i16],
    pub rate: f64,
    pub bands: [&'a [f32]; 3],
    pub hop_ms: f64,
    /// Its levels are those of a stretch made even, and its samples as they were played.
    pub bend: Option<&'a Bend>,
}

impl Edge<'_> {
    fn hop(&self, ms: f64) -> usize {
        ((ms / self.hop_ms).round().max(0.0) as usize).min(self.bands[0].len())
    }

    fn mean(&self, band: usize, from_ms: f64, to_ms: f64) -> f64 {
        mean_db(&self.bands[band][self.hop(from_ms)..self.hop(to_ms).max(self.hop(from_ms))])
    }

    /// The loudest a band gets as a beat falls.
    fn hit(&self, band: usize, ms: f64) -> f64 {
        let (from, to) = (self.hop(ms - 30.0), self.hop(ms + 80.0));
        self.bands[band][from..to].iter().fold(-100.0, |top, db| f64::from(*db).max(top))
    }

    /// The beats counted from the first of a bar, at a speed between 70 and 140 of them a minute.
    pub fn count(&self, beat: &Beat) -> Beat {
        if beat.bar && beat.bpm <= FASTEST {
            return Beat { ..*beat };
        }
        let mut step = 60_000.0 / beat.bpm;
        let first = beat.first_beat_ms.rem_euclid(step);
        let mut firsts = vec![first];
        if beat.bar {
            // Two of its bars make one: which of the two comes first is all there is to tell.
            let (one, _) = self.one(2.0 * step, beat.first_beat_ms);
            let first_beat_ms = beat.first_beat_ms + (one & !1) as f64 * 2.0 * step;
            return Beat { bpm: beat.bpm / 2.0, first_beat_ms, bar: true };
        }
        if beat.bpm > FASTEST {
            // Counted at half its beat, from either of the first two.
            firsts.push(first + step);
            step *= 2.0;
        }
        let found = firsts.into_iter().map(|first| {
            let (one, score) = self.one(step, first);
            (first + one as f64 * step, score)
        });
        let top = found.fold((0.0, f64::MIN), |top, f| if f.1 > top.1 { f } else { top });
        Beat { bpm: 60_000.0 / step, first_beat_ms: top.0, bar: true }
    }

    /// Which of the first four beats is the first of a bar. The bass falls on it, the snare or the
    /// clap on the second and the fourth (or on the third, in a song that is felt at half its beat)
    /// and the chords change on it. With how clearly it stands out.
    fn one(&self, step: f64, first: f64) -> (usize, f64) {
        let end = self.bands[0].len() as f64 * self.hop_ms;
        let count = ((end - first) / step - 1.0).max(0.0) as usize;
        if count < 8 * BEATS {
            return (0, 0.0);
        }
        let at = |k: usize| first + k as f64 * step;
        let levels: Vec<f64> = (0..count).map(|k| self.mean(0, at(k), at(k + 1))).collect();
        let body = common(&levels);
        // Where the drums play: a quiet part has no beat to be told by.
        let mut full: Vec<bool> = (0..count)
            .map(|k| {
                let near = &levels[k.saturating_sub(BEATS)..(k + BEATS + 1).min(count)];
                near.iter().filter(|l| **l > body - WHOLE_DB).count() * 5 > near.len() * 3
            })
            .collect();
        if full.iter().filter(|f| **f).count() < 8 * BEATS {
            full.fill(true);
        }
        let each = |full: &[bool], value: &dyn Fn(usize) -> Option<f64>| -> [f64; BEATS] {
            [0, 1, 2, 3].map(|beat| {
                let of = (beat..count).step_by(BEATS).filter(|k| full[*k]).filter_map(value);
                let (sum, n) = of.fold((0.0, 0), |(sum, n), v| (sum + v, n + 1));
                sum / f64::from(n.max(1))
            })
        };
        let power = |db: f64| 10f64.powf(db / 10.0);
        let bass = each(&vec![true; count], &|k| Some(self.hit(1, at(k))));
        // The bass that comes in on the beat, and not the one that was already there.
        let added = each(&full, &|k| {
            let (from, to) = (self.hop(at(k) - 100.0), self.hop(at(k) - 30.0));
            let before = &self.bands[1][from..to.max(from)];
            let before =
                before.iter().map(|db| f64::from(*db)).sum::<f64>() / before.len().max(1) as f64;
            Some((power(self.hit(1, at(k))) - power(before)).max(0.0))
        })
        .map(|added| 10.0 * (added + 1e-9).log10());
        let snare = each(&full, &|k| Some(self.hit(2, at(k))));
        let notes: Vec<[f64; 12]> = (0..count).map(|k| self.notes(at(k))).collect();
        let chord = each(&full, &|k| {
            (2..count - 1).contains(&k).then(|| {
                1.0 - likeness(&sum(&notes[k - 2], &notes[k - 1]), &sum(&notes[k], &notes[k + 1]))
            })
        });
        let mean = |of: &[f64; BEATS]| of.iter().sum::<f64>() / BEATS as f64;
        let most = added.iter().copied().fold(f64::MIN, f64::max);
        let score = |beat: usize| {
            let after = |n: usize| snare[(beat + n) % BEATS];
            let back = (after(1) + after(3) - after(0) - after(2)) / 2.0;
            let half = after(2) - after(0).max(after(1)).max(after(3));
            0.5 * (bass[beat] - mean(&bass))
                + 0.5 * (added[beat] - most).max(-8.0)
                + back.max(half).clamp(0.0, 4.0)
                + (6.0 * (chord[beat] / mean(&chord).max(1e-6) - 1.0)).clamp(-3.0, 3.0)
        };
        let scores = (0..BEATS).map(|beat| (beat, score(beat)));
        scores.fold((0, f64::MIN), |top, s| if s.1 > top.1 { s } else { top })
    }

    /// How strong each of the twelve notes is within the beat at `ms`.
    fn notes(&self, ms: f64) -> [f64; 12] {
        const SECS: f64 = 0.37;
        /// The C under the middle one, and four octaves from it.
        const LOWEST_HZ: f64 = 130.813;
        let ms = self.bend.map_or(ms, |b| b.real(ms, self.hop_ms));
        let from = (((ms + 40.0) / 1000.0 * self.rate) as usize).min(self.samples.len());
        let to = (from + (SECS * self.rate) as usize).min(self.samples.len());
        let part = &self.samples[from..to];
        let part: Vec<f64> = (0..part.len())
            .map(|i| {
                let edge = 0.5 - 0.5 * (TAU * i as f64 / part.len() as f64).cos();
                f64::from(part[i]) / 32_768.0 * edge
            })
            .collect();
        let mut notes = [0.0; 12];
        for note in 0..48 {
            let turn = TAU * LOWEST_HZ * 2f64.powf(note as f64 / 12.0) / self.rate;
            let k = 2.0 * turn.cos();
            let (mut a, mut b) = (0.0, 0.0);
            for s in &part {
                (a, b) = (s + k * a - b, a);
            }
            notes[note % 12] += (a * a + b * b - k * a * b).max(0.0).sqrt().sqrt();
        }
        let mean = notes.iter().sum::<f64>() / 12.0;
        let notes = notes.map(|n| n - mean);
        let size = notes.iter().map(|n| n * n).sum::<f64>().sqrt() + 1e-9;
        notes.map(|n| n / size)
    }
}

fn sum(a: &[f64; 12], b: &[f64; 12]) -> [f64; 12] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn likeness(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let dot = |a: &[f64; 12], b: &[f64; 12]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    dot(a, b) / ((dot(a, a) * dot(b, b)).sqrt() + 1e-9)
}

/// What a song holds most of the time.
fn common(levels: &[f64]) -> f64 {
    let mut levels = levels.to_vec();
    levels.sort_by(f64::total_cmp);
    levels.get(levels.len() * 7 / 10).copied().unwrap_or(-100.0)
}

/// The levels of the three bands in every bar of a song, or in every step of one without a beat.
struct Steps {
    db: Vec<[f64; 3]>,
    first_ms: f64,
    step_ms: f64,
    /// They are bars.
    bars: bool,
    /// What is seen on each side of a change.
    around: usize,
}

impl Steps {
    /// `beat` as [`Edge::count`] gives it.
    fn of(edge: &Edge, beat: Option<&Beat>) -> Self {
        let step_ms = beat.map_or(STEP_MS, |b| 60_000.0 / b.bpm * BEATS as f64);
        let first_ms = beat.map_or(0.0, |b| b.first_beat_ms.rem_euclid(step_ms));
        let hops = edge.bands[0].len();
        let at = |step: usize| ((first_ms + step as f64 * step_ms) / edge.hop_ms).round() as usize;
        let mut db = Vec::new();
        while at(db.len() + 1) <= hops {
            let (from, to) = (at(db.len()), at(db.len() + 1));
            db.push([0, 1, 2].map(|band| mean_db(&edge.bands[band][from..to])));
        }
        let bars = beat.is_some();
        Self { db, first_ms, step_ms, bars, around: if bars { PHRASE } else { 2 * PHRASE } }
    }

    fn ms(&self, step: usize) -> f64 {
        self.first_ms + step as f64 * self.step_ms
    }

    fn mean(&self, from: usize, to: usize) -> [f64; 3] {
        let part = &self.db[from..to.min(self.db.len())];
        [0, 1, 2].map(|band| part.iter().map(|s| s[band]).sum::<f64>() / part.len().max(1) as f64)
    }

    /// How much every band changes at a step, against the way it was before.
    fn change(&self, step: usize) -> [f64; 3] {
        let before = self.mean(step.saturating_sub(self.around), step);
        let after = self.mean(step, step + self.around);
        [0, 1, 2].map(|band| (after[band] - before[band]).clamp(-15.0, 15.0))
    }

    /// How much the bass comes back, in dB, after the bar without it that often ends a phrase.
    fn back(&self, step: usize) -> f64 {
        if step < 5 || step >= self.db.len() {
            return 0.0;
        }
        let mut before: Vec<f64> = self.db[step - 5..step - 1].iter().map(|s| s[1]).collect();
        before.sort_by(f64::total_cmp);
        let whole = ((before[1] + before[2]) / 2.0).min(self.mean(step, step + 2)[1]);
        let back = whole - self.db[step - 1][1];
        if back > 2.5 {
            back.min(8.0)
        } else {
            0.0
        }
    }

    /// Until where the music is whole.
    fn solid(&self) -> Option<usize> {
        let last = if self.bars { 1 } else { BEATS };
        let body = self.body();
        let mut ends = (last..=self.db.len()).rev();
        ends.find(|end| self.mean(end - last, *end)[0] >= body - WHOLE_DB)
    }

    /// Whether its rhythm plays from a step on: its bass, its highs and all of it stay about as
    /// strong as they are most of the time.
    fn strong(&self) -> impl Fn(usize) -> bool + '_ {
        let usual = |band: usize| common(&self.db.iter().map(|s| s[band]).collect::<Vec<_>>());
        let usual = [0, 1, 2].map(usual);
        let half = self.around / 2;
        let holds = move |from: usize| {
            let mean = self.mean(from, from + half);
            (0..3).all(|band| mean[band] >= usual[band] - BEGUN_DB)
        };
        move |step| holds(step) && holds(step + half)
    }

    /// Whether its rhythm plays in a bar.
    fn plays(&self) -> impl Fn(usize) -> bool + '_ {
        let usual = |band: usize| common(&self.db.iter().map(|s| s[band]).collect::<Vec<_>>());
        let usual = [1, 2].map(|band| (band, usual(band)));
        move |bar| usual.iter().all(|(band, usual)| self.db[bar][*band] >= usual - WHOLE_DB)
    }

    /// On which of every four bars its parts begin. `start`: these are the first bars of the song,
    /// and most songs are counted from there.
    fn phrase(&self, start: bool) -> usize {
        /// What that is worth, against the parts that are heard to begin somewhere else.
        const FROM_START: f64 = 8.0;
        let size = |step: usize| {
            let known = step >= PHRASE && step + PHRASE <= self.solid().unwrap_or(0);
            let change = if known { self.change(step) } else { [0.0; 3] };
            change.iter().map(|c| c * c).sum::<f64>().sqrt()
        };
        let sizes: Vec<f64> = (0..=self.db.len()).map(size).collect();
        let mut sums = [0.0; PHRASE];
        for step in 1..self.db.len() {
            let near = &sizes[step - 1..=step + 1];
            let top = near.iter().all(|s| *s <= sizes[step]);
            sums[step % PHRASE] += if top { sizes[step] } else { 0.0 } + self.back(step);
        }
        if start {
            let body = self.body();
            let first = self.db.iter().position(|s| s[0] > body - 30.0).unwrap_or(0);
            sums[first % PHRASE] += FROM_START;
        }
        (1..PHRASE).fold(0, |top, bar| if sums[bar] > sums[top] { bar } else { top })
    }

    fn body(&self) -> f64 {
        common(&self.db.iter().map(|s| s[0]).collect::<Vec<_>>())
    }
}

/// Where a strong part begins, once the rhythm of the song has. `beat` as [`Edge::count`] gives it.
pub(super) fn takeoff(edge: &Edge, beat: Option<&Beat>) -> Option<f64> {
    let steps = Steps::of(edge, beat);
    let (phrase, body) = (steps.phrase(true), steps.body());
    let last = (steps.db.len() + 1).saturating_sub(steps.around);
    let strong = steps.strong();
    let begun = (0..last).find(|s| strong(*s)).map_or(0.0, |s| steps.ms(s));
    let starts: Vec<usize> =
        (steps.around..last).filter(|s| !steps.bars || s % PHRASE == phrase).collect();
    let late = |s: &&usize| steps.ms(**s) >= begun + TAKEOFF_AFTER * 1000.0;
    // The last one, when it begins too near the end of what was measured.
    let first = starts.iter().filter(late).find(|s| strong(**s));
    let first = *first.or_else(|| starts.iter().find(late)).or(starts.last())?;
    let score = |step: usize| {
        let rise = steps.change(step).iter().sum::<f64>() / 3.0;
        let weak = (body - steps.mean(step, step + steps.around)[0]).max(0.0);
        let back = if steps.bars { steps.back(step) / 2.0 } else { 0.0 };
        rise + back - 1.5 * weak - 0.2 * (steps.ms(step) - steps.ms(first)) / 1000.0
    };
    starts
        .into_iter()
        .filter(|s| *s >= first && steps.ms(*s) <= steps.ms(first) + TAKEOFF_ROOM * 1000.0)
        .map(|s| (s, score(s)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(s, _)| steps.ms(s))
}

/// The end of a song: until where its music is whole and, with a beat, where its last phrase ends and
/// in which of the bars around there its rhythm plays.
pub(super) struct Exit {
    pub solid_ms: f64,
    pub phrase_ms: Option<f64>,
    pub plays: Option<Plays>,
}

/// The bars a rhythm plays in, its bass and its drums about as strong as most of the time, the last
/// one first: [`Plays::PAST`] of them begin once the last phrase has ended, and the rest before it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plays(pub u64);

impl Plays {
    const PAST: i64 = 8;

    /// How many of the `bars` before an instant go without it, which is `ahead` bars before the end
    /// of the last phrase. What nobody heard counts as playing.
    pub(super) fn missing(self, ahead: f64, bars: f64) -> u32 {
        let last = Self::PAST + ahead.round() as i64;
        let bars = last..last + bars.round() as i64;
        bars.filter(|bar| (0..64).contains(bar) && self.0 >> bar & 1 == 0).count() as u32
    }
}

pub(super) fn exit(edge: &Edge, beat: Option<&Beat>) -> Option<Exit> {
    let steps = Steps::of(edge, beat);
    let solid = steps.solid()?;
    let phrase = beat.map(|_| {
        let first = steps.phrase(false);
        first + (solid.max(first) - first) / PHRASE * PHRASE
    });
    let plays = phrase.map(|phrase| {
        let plays = steps.plays();
        let bar = |bit: &u64| usize::try_from(phrase as i64 + Plays::PAST - 1 - *bit as i64).ok();
        let silent = |bit: &u64| bar(bit).is_some_and(|b| b < steps.db.len() && !plays(b));
        Plays((0..64).filter(|bit| !silent(bit)).fold(0, |all, bit| all | 1 << bit))
    });
    Some(Exit { solid_ms: steps.ms(solid), phrase_ms: phrase.map(|p| steps.ms(p)), plays })
}

fn mean_db(levels: &[f32]) -> f64 {
    let power: f64 = levels.iter().map(|db| 10f64.powf(f64::from(*db) / 10.0)).sum();
    10.0 * (power / levels.len().max(1) as f64).max(1e-10).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beats of 0.5 s from 0.2 s on, louder by `db` of the time, with the bass on every fourth.
    fn bands(secs: f64, first: f64, db: impl Fn(f64) -> f32) -> [Vec<f32>; 3] {
        let one = |bass: bool| {
            (0..(secs * 100.0) as usize)
                .map(|hop| {
                    let t = hop as f64 / 100.0;
                    let since = ((t - 0.2).rem_euclid(0.5) * 40.0) as f32;
                    let on = ((t - 0.19 - first * 0.5) / 0.5).floor().rem_euclid(4.0) == 0.0;
                    db(t) - since - if bass && !on { 9.0 } else { 0.0 }
                })
                .collect()
        };
        [one(false), one(true), one(false)]
    }

    fn edge<'a>(bands: &'a [Vec<f32>; 3], samples: &'a [i16]) -> Edge<'a> {
        Edge {
            samples,
            rate: 8_000.0,
            bands: bands.each_ref().map(|b| &b[..]),
            hop_ms: 10.0,
            bend: None,
        }
    }

    const BEAT: Beat = Beat { bpm: 120.0, first_beat_ms: 200.0, bar: false };

    #[test]
    fn the_bars_are_counted_from_the_beat_with_the_bass() {
        let samples = vec![0; 40 * 8_000];
        for first in [0.0, 1.0, 2.0, 3.0] {
            let song = bands(40.0, first, |_| -12.0);
            let found = edge(&song, &samples).count(&BEAT);
            assert!(found.bar && found.bpm == 120.0);
            let away = (found.first_beat_ms - 200.0 - first * 500.0).rem_euclid(2_000.0);
            assert!(away < 1.0, "{first}: {away}");
            // A fast song is counted at half its beat.
            let fast = Beat { bpm: 240.0, ..BEAT };
            assert_eq!(edge(&song, &samples).count(&fast).bpm, 120.0);
        }
    }

    #[test]
    fn a_song_takes_off_where_its_strong_part_begins() {
        let samples = vec![0; 90 * 8_000];
        // The third beat is the first of its bars.
        let song = bands(90.0, 2.0, |t| if !(9.2..41.2).contains(&t) { -12.0 } else { -24.0 });
        let edge = edge(&song, &samples);
        let ms = takeoff(&edge, Some(&edge.count(&BEAT))).unwrap();
        assert!((ms - 41_200.0).abs() < 1.0, "{ms}");
        // Without a beat, half a second is near enough.
        let ms = takeoff(&edge, None).unwrap();
        assert!((ms - 41_200.0).abs() < 600.0, "{ms}");
    }

    /// "It always falls on second 30": where each takes off is its own, by when its rhythm begins.
    #[test]
    fn a_song_takes_off_after_its_rhythm_has_begun() {
        let samples = vec![0; 90 * 8_000];
        for begins in [0.0, 9.2, 25.2, 41.2] {
            let song = bands(90.0, 2.0, |t| if t < begins { -30.0 } else { -12.0 });
            let edge = edge(&song, &samples);
            for beat in [Some(edge.count(&BEAT)), None] {
                let after = takeoff(&edge, beat.as_ref()).unwrap() / 1000.0 - begins;
                let most = TAKEOFF_AFTER + 9.0;
                assert!((TAKEOFF_AFTER - 1.0..most).contains(&after), "{begins}: {after}");
            }
        }
    }

    #[test]
    fn a_song_leaves_when_a_phrase_ends() {
        let samples = vec![0; 90 * 8_000];
        // Parts every eight bars from 0.2 s on; whole until 80.2 s and then a last chord.
        let song = bands(90.0, 0.0, |t| match t {
            t if t >= 80.2 => -40.0,
            t if ((t - 0.2) / 16.0) as usize % 2 == 1 => -10.0,
            _ => -15.0,
        });
        let edge = edge(&song, &samples);
        let found = exit(&edge, Some(&edge.count(&BEAT))).unwrap();
        assert!((found.solid_ms - 80_200.0).abs() < 1.0, "{}", found.solid_ms);
        let ms = found.phrase_ms.unwrap();
        assert!((ms - 80_200.0).rem_euclid(8_000.0) < 1.0, "{ms}");
        // Every bar before it plays; once it is over there are only the first bars of its last chord.
        assert_eq!(found.plays.unwrap().missing(0.0, 30.0), 0);
    }

    /// "The singer went on talking and the rhythm came later": the bars without drums are told.
    #[test]
    fn the_bars_where_the_rhythm_stops_are_known() {
        let samples = vec![0; 90 * 8_000];
        let mut song = bands(90.0, 0.0, |_| -12.0);
        // No bass and no drums for eight bars, and a voice that goes on.
        for band in [1, 2] {
            song[band][5_620..7_220].iter_mut().for_each(|db| *db -= 30.0);
        }
        let edge = edge(&song, &samples);
        let found = exit(&edge, Some(&edge.count(&BEAT))).unwrap();
        let ahead = |secs: f64| (found.phrase_ms.unwrap() / 1000.0 - secs) / 2.0;
        let plays = found.plays.unwrap();
        for (until, missing) in [(56.2, 0), (60.2, 2), (72.2, 6), (76.2, 4), (84.2, 0)] {
            assert_eq!(plays.missing(ahead(until), 6.0), missing, "{until}");
        }
    }
}
