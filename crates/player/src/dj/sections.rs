//! Where a song changes: the strong part DJ Pro brings a new one in on, and the end of the phrase
//! the old one leaves at. From the level, the bass and the highs of every hop, as measured.

use super::beats::Beat;

const BEATS: usize = 4;
/// In beats: a change is told from what is this long on each side of it.
const AROUND: usize = 2 * BEATS;
/// Where a new song may take off, in seconds of it, and where it is best.
const TAKEOFF: (f64, f64) = (36.0, 72.0);
const TAKEOFF_BEST: f64 = 46.0;
/// How much quieter than the song is most of the time its music may be, to still be whole.
const WHOLE_DB: f64 = 6.0;
/// A song without a beat is looked at in steps this long.
const STEP_MS: f64 = 500.0;

/// The levels of the three bands in every beat of a song.
struct Steps {
    db: Vec<[f64; 3]>,
    first_ms: f64,
    step_ms: f64,
    /// The first step is the first of a bar.
    bar: bool,
}

impl Steps {
    fn of(bands: &[Vec<f32>; 3], hop_ms: f64, beat: Option<&Beat>) -> Self {
        let step_ms = beat.map_or(STEP_MS, |b| 60_000.0 / b.bpm);
        let (mut first_ms, bar) = beat.map_or((0.0, false), |b| (b.first_beat_ms, b.bar));
        let whole = if bar { step_ms * BEATS as f64 } else { step_ms };
        first_ms -= (first_ms / whole).floor() * whole;
        let hops = bands[0].len();
        let at = |step: usize| ((first_ms + step as f64 * step_ms) / hop_ms).round() as usize;
        let mut db = Vec::new();
        while at(db.len() + 1) <= hops {
            let (from, to) = (at(db.len()), at(db.len() + 1));
            db.push([0, 1, 2].map(|band| mean_db(&bands[band][from..to])));
        }
        Self { db, first_ms, step_ms, bar }
    }

    fn ms(&self, step: usize) -> f64 {
        self.first_ms + step as f64 * self.step_ms
    }

    fn mean(&self, from: usize, to: usize) -> [f64; 3] {
        let part = &self.db[from..to.min(self.db.len())];
        [0, 1, 2].map(|band| part.iter().map(|s| s[band]).sum::<f64>() / part.len().max(1) as f64)
    }

    /// How much every band changes at a step, against the way it was just before.
    fn change(&self, step: usize) -> [f64; 3] {
        let (a, b) = (self.mean(step - AROUND, step), self.mean(step, step + AROUND));
        [0, 1, 2].map(|band| (b[band] - a[band]).clamp(-15.0, 15.0))
    }

    fn inside(&self) -> std::ops::Range<usize> {
        AROUND..(self.db.len() + 1).saturating_sub(AROUND).max(AROUND)
    }

    /// Which of the sixteen beats of a phrase of four bars its parts begin on.
    fn phrase(&self) -> usize {
        let mut sums = [0.0; 4 * BEATS];
        for step in self.inside() {
            sums[step % (4 * BEATS)] += self.change(step).iter().map(|c| c * c).sum::<f64>();
        }
        // First which of the four beats is the one of a bar, from everything that changes on it.
        let bars = |beat: usize| (0..4).map(|bar| sums[beat + bar * BEATS]).sum::<f64>();
        let one = if self.bar { 1 } else { BEATS };
        let beat = (0..one).fold(0, |top, b| if bars(b) > bars(top) { b } else { top });
        (0..4)
            .map(|bar| beat + bar * BEATS)
            .fold(beat, |t, p| if sums[p] > sums[t] { p } else { t })
    }

    /// What the song holds most of the time.
    fn body(&self) -> f64 {
        let mut levels: Vec<f64> = self.db.iter().map(|s| s[0]).collect();
        levels.sort_by(f64::total_cmp);
        levels.get(levels.len() * 7 / 10).copied().unwrap_or(-100.0)
    }
}

/// Where a strong part begins, after the start, and the tempo of its beat.
pub(super) fn takeoff(
    bands: &[Vec<f32>; 3],
    hop_ms: f64,
    beat: Option<&Beat>,
) -> Option<(f64, Option<f64>)> {
    let steps = Steps::of(bands, hop_ms, beat);
    let (phrase, body) = (steps.phrase(), steps.body());
    let every = if beat.is_some() { BEATS } else { 1 };
    let score = |step: usize| {
        let secs = steps.ms(step) / 1000.0;
        let rise = steps.change(step).iter().sum::<f64>() / 3.0;
        let weak = (body - steps.mean(step, step + 2 * AROUND)[0]).max(0.0);
        let on_phrase = beat.is_some() && step % (4 * BEATS) == phrase;
        rise + if on_phrase { 2.0 } else { 0.0 } - 1.5 * weak - 0.2 * (secs - TAKEOFF_BEST).abs()
    };
    steps
        .inside()
        .filter(|s| beat.is_none() || s % every == phrase % every)
        .filter(|s| (TAKEOFF.0 * 1000.0..=TAKEOFF.1 * 1000.0).contains(&steps.ms(*s)))
        .map(|s| (s, score(s)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(s, _)| (steps.ms(s), beat.map(|b| b.bpm)))
}

/// Until where the music is whole and, with a beat, its tempo and where its last phrase ends.
pub(super) fn exit(
    bands: &[Vec<f32>; 3],
    hop_ms: f64,
    beat: Option<&Beat>,
) -> Option<(f64, Option<(f64, f64)>)> {
    let steps = Steps::of(bands, hop_ms, beat);
    let body = steps.body();
    let solid = (BEATS..=steps.db.len())
        .rev()
        .find(|end| steps.mean(end - BEATS, *end)[0] >= body - WHOLE_DB)?;
    let phrase = beat.map(|b| {
        let first = steps.phrase();
        let last = first + (solid.max(first) - first) / (4 * BEATS) * (4 * BEATS);
        (b.bpm, steps.ms(last))
    });
    Some((steps.ms(solid), phrase))
}

fn mean_db(levels: &[f32]) -> f64 {
    let power: f64 = levels.iter().map(|db| 10f64.powf(f64::from(*db) / 10.0)).sum();
    10.0 * (power / levels.len().max(1) as f64).max(1e-10).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beats of 0.5 s from 0.2 s on, louder by `db` of the time.
    fn bands(secs: f64, db: impl Fn(f64) -> f32) -> [Vec<f32>; 3] {
        let one: Vec<f32> = (0..(secs * 100.0) as usize)
            .map(|hop| {
                let t = hop as f64 / 100.0;
                let since = ((t - 0.2).rem_euclid(0.5) * 40.0) as f32;
                db(t) - since
            })
            .collect();
        [one.clone(), one.clone(), one]
    }

    fn beat(bar: bool) -> Beat {
        Beat { bpm: 120.0, first_beat_ms: 200.0, bar }
    }

    #[test]
    fn a_song_takes_off_where_its_strong_part_begins() {
        // The third beat is the first of its bars.
        let song =
            bands(90.0, |t| if (17.2..41.2).contains(&t) || t < 9.2 { -24.0 } else { -12.0 });
        let (ms, bpm) = takeoff(&song, 10.0, Some(&beat(false))).unwrap();
        assert!((ms - 41_200.0).abs() < 1.0 && bpm == Some(120.0), "{ms}");
        // Without a beat, half a second is near enough.
        let (ms, bpm) = takeoff(&song, 10.0, None).unwrap();
        assert!((ms - 41_200.0).abs() < 600.0 && bpm.is_none(), "{ms}");
    }

    #[test]
    fn a_song_leaves_when_a_phrase_ends() {
        // Parts every eight bars from 0.2 s on; whole until 80.2 s and then a last chord.
        let song = bands(90.0, |t| match t {
            t if t >= 80.2 => -40.0,
            t if ((t - 0.2) / 16.0) as usize % 2 == 1 => -10.0,
            _ => -15.0,
        });
        let (solid, phrase) = exit(&song, 10.0, Some(&beat(true))).unwrap();
        assert!((solid - 80_200.0).abs() < 1.0, "{solid}");
        let (bpm, ms) = phrase.unwrap();
        assert!(bpm == 120.0 && (ms - 80_200.0).rem_euclid(8_000.0) < 1.0, "{ms}");
    }
}
