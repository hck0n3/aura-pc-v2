//! The tempo and the beat grid of a stretch of a song, from its bass level every hop. Port of
//! `DjBeatAnalysis.kt` from Aura for Android.

pub(super) const MIN_BPM: f64 = 70.0;
const MAX_BPM: f64 = 180.0;
/// How far the best placing of the beats must stand over the average one.
const MIN_PEAK_RATIO: f64 = 2.0;
/// The two halves of the stretch may differ in tempo by this share.
const MAX_HALF_DRIFT: f64 = 0.004;
const HALF_SEARCH: f64 = 0.03;
const BAR_MARGIN: f64 = 1.15;
/// How much stronger the drums must be half a beat away for that to be the beat.
const OFF_BEAT: f64 = 1.05;
const FLOOR_DB: f32 = -90.0;
const SMOOTH_HOPS: isize = 3;
/// 12 s at 10 ms: less is not enough to trust a tempo.
const MIN_HOPS: usize = 1_200;

pub(super) struct Beat {
    pub bpm: f64,
    /// After the start of the stretch. The first of a bar when `bar`.
    pub first_beat_ms: f64,
    pub bar: bool,
}

/// `None` without a steady, clear beat: a live, free or beatless passage. The bass alone says it
/// best; where it is busy or missing, all the drums together do: `others` are the levels of the
/// whole song and of its highs.
pub(super) fn analyse(bass_db: &[f32], others: [&[f32]; 2], hop_ms: f64) -> Option<Beat> {
    let bass = onsets(bass_db);
    let [all, high] = others.map(onsets);
    let sum: Vec<f64> =
        bass.iter().zip(all.iter().zip(&high)).map(|(b, (a, h))| b + a + h).collect();
    find(&bass, &sum, bass_db, hop_ms).or_else(|| find(&sum, &sum, bass_db, hop_ms))
}

/// How far the strokes of a stretch that fall every `bpm`, wherever that is, stand out from the rest.
pub(super) fn strength(bands: [&[f32]; 3], hop_ms: f64, bpm: f64) -> f64 {
    const NEAR: f64 = 0.004;
    let [a, b, c] = bands.map(onsets);
    let sum: Vec<f64> = a.iter().zip(b.iter().zip(&c)).map(|(a, (b, c))| a + b + c).collect();
    let period = 60_000.0 / bpm / hop_ms;
    let found = refine(&sum, period * (1.0 - NEAR), period * (1.0 + NEAR));
    found.filter(|_| sum.len() >= MIN_HOPS).map_or(0.0, |f| f.peak_ratio)
}

/// Whether a stretch without a clear beat of its own still keeps that of another part of the song.
pub(super) fn keeps(bands: [&[f32]; 3], hop_ms: f64, bpm: f64) -> bool {
    strength(bands, hop_ms, bpm) >= 1.4
}

/// Two beats of one song that cannot both be right: one was read at two thirds or three quarters.
pub(super) fn clash(a: f64, b: f64) -> bool {
    let ratio = a.max(b) / a.min(b);
    [1.5, 4.0 / 3.0].iter().any(|r| (ratio / r - 1.0).abs() < 0.02)
}

/// Where a stretch played by hand was at every hop, had its beat never moved.
pub(super) struct Bend {
    at: Vec<f64>,
    /// Of the stretch made even, in hops.
    first: f64,
    period: f64,
}

/// The beat of a stretch and, when it moves, how: the beat is then that of the stretch made even.
pub(super) struct Pulse {
    pub beat: Beat,
    pub bend: Option<Bend>,
}

/// How long a beat is and where the one counted 0 falls, from some of them.
pub(super) fn through(at: &[(i64, f64)]) -> (f64, f64) {
    let n = at.len() as f64;
    let middle = at.iter().map(|a| a.0 as f64).sum::<f64>() / n;
    let mean = at.iter().map(|a| a.1).sum::<f64>() / n;
    let (mut rise, mut run) = (0.0, 0.0);
    for a in at {
        rise += (a.0 as f64 - middle) * (a.1 - mean);
        run += (a.0 as f64 - middle).powi(2);
    }
    (rise / run, mean - rise / run * middle)
}

impl Bend {
    /// Follow the beat of a stretch, that slows down and speeds up a little as the ones who play it
    /// do. `bands` as in [`strength`]. Whether it is clear enough is for [`analyse`] to tell, from the
    /// stretch made even.
    pub fn follow(bands: [&[f32]; 3], hop_ms: f64) -> Option<Self> {
        let [a, b, c] = bands.map(onsets);
        let onset: Vec<f64> = a.iter().zip(b.iter().zip(&c)).map(|(a, (b, c))| a + b + c).collect();
        let beats = follow(&onset, hop_ms)?;
        Self::of(&beats.iter().map(|b| *b as f64).collect::<Vec<_>>(), onset.len())
    }

    /// From where every beat of a stretch of `hops` was heard, in hops.
    pub fn of(beats: &[f64], hops: usize) -> Option<Self> {
        // Nobody plays every stroke in its place: a beat is where the ones around it say.
        let last = beats.len() - 1;
        let even: Vec<f64> = (0..=last)
            .map(|i| line(beats, i.saturating_sub(AROUND), (i + AROUND).min(last), i as f64))
            .collect();
        let mut off: Vec<f64> = beats.iter().zip(&even).map(|(b, e)| (b - e).abs()).collect();
        off.sort_by(f64::total_cmp);
        if off[last / 2] > MOST_OFF {
            return None;
        }
        let period = (even[last] - even[0]) / last as f64;
        let at = (0..hops).map(|hop| {
            let beat = (hop as f64 - even[0]) / period;
            let i = (beat.max(0.0) as usize).min(last - 1);
            let step =
                if beat < 0.0 || beat > last as f64 { period } else { even[i + 1] - even[i] };
            let from = if beat > last as f64 { (last, even[last]) } else { (i, even[i]) };
            from.1 + (beat - from.0 as f64) * step
        });
        Some(Self { at: at.collect(), first: even[0], period })
    }

    /// How long a beat of the stretch made even is and where the first one falls, in ms.
    pub fn beat(&self, hop_ms: f64) -> (f64, f64) {
        (self.period * hop_ms, self.first * hop_ms)
    }

    /// Where what was at `ms` is in the stretch made even.
    pub fn even_ms(&self, ms: f64, hop_ms: f64) -> f64 {
        let x = ms / hop_ms;
        let i = self.at.partition_point(|at| *at <= x).clamp(1, self.at.len() - 1);
        let (a, b) = (self.at[i - 1], self.at[i]);
        ((i - 1) as f64 + (x - a) / (b - a)) * hop_ms
    }

    /// Where it was, in ms, what is at `ms` of the stretch made even.
    pub fn real(&self, ms: f64, hop_ms: f64) -> f64 {
        let x = ms / hop_ms;
        let i = (x.max(0.0) as usize).min(self.at.len() - 2);
        (self.at[i] + (self.at[i + 1] - self.at[i]) * (x - i as f64)) * hop_ms
    }

    /// The levels of the stretch made even.
    pub fn even(&self, levels: &[f32]) -> Vec<f32> {
        let last = levels.len() - 1;
        let level = |x: &f64| {
            let x = x.clamp(0.0, last as f64);
            let i = (x as usize).min(last - 1);
            levels[i] + (levels[i + 1] - levels[i]) * (x - i as f64) as f32
        };
        self.at.iter().map(level).collect()
    }

    /// The tempo it was played at from `from_ms` to `to_ms`, for the one of the stretch made even.
    pub fn bpm(&self, bpm: f64, (from_ms, to_ms): (f64, f64), hop_ms: f64) -> f64 {
        let end = (self.at.len() - 1) as f64 * hop_ms;
        let (from, to) = (from_ms.clamp(0.0, end - 1_000.0), to_ms.clamp(1_000.0, end));
        bpm * (to - from) / (self.real(to, hop_ms) - self.real(from, hop_ms))
    }
}

/// How far from its place, in hops, a beat is most of the time, at most: strokes that keep no time
/// can be followed too, but never land where the ones around them say.
const MOST_OFF: f64 = 1.1;
/// How many beats on each side say where one falls.
const AROUND: usize = 8;

/// The line through some of `beats`, at `x`.
fn line(beats: &[f64], from: usize, to: usize, x: f64) -> f64 {
    let n = (to - from + 1) as f64;
    let middle = (from + to) as f64 / 2.0;
    let mean = beats[from..=to].iter().sum::<f64>() / n;
    let (mut rise, mut run) = (0.0, 0.0);
    for (i, beat) in (from..).zip(&beats[from..=to]) {
        rise += (i as f64 - middle) * (beat - mean);
        run += (i as f64 - middle).powi(2);
    }
    mean + rise / run * (x - middle)
}

/// The hop of every beat, for a tempo that drifts: first how long it is all along, then the strokes
/// that keep it best.
fn follow(onset: &[f64], hop_ms: f64) -> Option<Vec<usize>> {
    const WINDOW: usize = 1_200;
    const EVERY: usize = 300;
    /// What a change of one hop in the length of the beat costs, from one window to the next.
    const TURN: f64 = 0.05;
    /// How much a beat out of its place costs, against how strong its stroke is.
    const TIGHT: f64 = 300.0;
    let n = onset.len();
    let shortest = ((60_000.0 / MAX_BPM / hop_ms) as usize).max(2);
    let longest = (60_000.0 / MIN_BPM / hop_ms) as usize + 1;
    if n < 2 * WINDOW || 4 * longest + 3 > WINDOW {
        return None;
    }
    let lags = longest - shortest + 1;
    let mut best = vec![0.0; lags];
    let mut from = Vec::new();
    for start in (0..=n - WINDOW).step_by(EVERY) {
        let part = &onset[start..start + WINDOW];
        let mean = part.iter().sum::<f64>() / WINDOW as f64;
        let part: Vec<f64> = part.iter().map(|x| x - mean).collect();
        let like = |lag: usize| {
            part.iter().zip(&part[lag..]).map(|(a, b)| a * b).sum::<f64>() / (WINDOW - lag) as f64
        };
        let all = like(0) + 1e-9;
        let like: Vec<f64> = (0..4 * longest + 3).map(|lag| like(lag) / all).collect();
        let near = |lag: usize, off: usize| {
            like[lag - off..=lag + off].iter().copied().fold(f64::MIN, f64::max)
        };
        let mut back = vec![0; lags];
        best = (0..lags)
            .map(|i| {
                let (j, came) = (i.saturating_sub(2)..=(i + 2).min(lags - 1))
                    .map(|j| (j, best[j] - TURN * i.abs_diff(j) as f64))
                    .fold((i, f64::MIN), |top, x| if x.1 > top.1 { x } else { top });
                back[i] = j;
                let lag = shortest + i;
                came + like[lag] + near(2 * lag, 1) + near(4 * lag, 2)
            })
            .collect();
        from.push(back);
    }
    let mut at = (0..lags).fold(0, |top, i| if best[i] > best[top] { i } else { top });
    let mut periods = vec![0.0; from.len()];
    for (window, back) in from.iter().enumerate().rev() {
        periods[window] = (shortest + at) as f64;
        at = back[at];
    }
    let period = |hop: usize| {
        let x = (hop as f64 - WINDOW as f64 / 2.0) / EVERY as f64;
        let x = x.clamp(0.0, (periods.len() - 1) as f64);
        let i = (x as usize).min(periods.len().saturating_sub(2));
        periods[i] + (periods[(i + 1).min(periods.len() - 1)] - periods[i]) * (x - i as f64)
    };
    let mean = onset.iter().sum::<f64>() / n as f64;
    let spread = (onset.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n as f64).sqrt() + 1e-9;
    let mut score: Vec<f64> = onset.iter().map(|x| x / spread).collect();
    let mut before = vec![usize::MAX; n];
    for hop in 0..n {
        let period = period(hop);
        let (far, close) = ((1.35 * period) as usize, (0.7 * period).ceil() as usize);
        if hop < close {
            continue;
        }
        let (mut top, mut from) = (0.0, usize::MAX);
        let first = hop.saturating_sub(far);
        for (beat, score) in (first..).zip(&score[first..=hop - close]) {
            let off = ((hop - beat) as f64 / period).ln();
            let value = score - TIGHT * off * off;
            if value > top {
                (top, from) = (value, beat);
            }
        }
        score[hop] += top;
        before[hop] = from;
    }
    let tail = n - period(n - 1) as usize;
    let mut hop = (tail..n).fold(tail, |top, i| if score[i] > score[top] { i } else { top });
    let mut beats = vec![hop];
    while before[hop] != usize::MAX {
        hop = before[hop];
        beats.push(hop);
    }
    beats.reverse();
    (beats.len() > 2 * AROUND).then_some(beats)
}

/// How much a level rises from one hop to the next: kicks, bass notes and strokes.
fn onsets(db: &[f32]) -> Vec<f64> {
    let rises: Vec<f64> = (0..db.len())
        .map(|i| match i {
            0 => 0.0,
            _ => f64::from(db[i].max(FLOOR_DB) - db[i - 1].max(FLOOR_DB)).max(0.0),
        })
        .collect();
    smooth(&rises)
}

/// `strokes`: those of all the drums, which say on which side of a half beat a syncopated bass is.
fn find(onset: &[f64], strokes: &[f64], bass_db: &[f32], hop_ms: f64) -> Option<Beat> {
    let n = onset.len();
    if n < MIN_HOPS {
        return None;
    }
    let shortest = ((60_000.0 / MAX_BPM / hop_ms) as usize).max(2);
    let longest = (60_000.0 / MIN_BPM / hop_ms) as usize + 1;
    if longest * 8 > n {
        return None;
    }
    let mean = onset.iter().sum::<f64>() / n as f64;
    let likeness = |lag: usize| {
        onset.iter().zip(&onset[lag..]).map(|(a, b)| (a - mean) * (b - mean)).sum::<f64>()
            / (n - lag) as f64
    };
    // The beat, the half bar and the bar together, so a syncopated bass is not read at 3/4 of it.
    let score = |lag: &usize| likeness(*lag) + likeness(2 * lag) + likeness(4 * lag);
    let (lag, _) = (shortest..=longest)
        .map(|lag| (lag, score(&lag)))
        .filter(|(_, s)| *s > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let whole = refine(onset, lag as f64 - 1.0, lag as f64 + 1.0)?;
    if whole.peak_ratio < MIN_PEAK_RATIO {
        return None;
    }
    let span = whole.period * HALF_SEARCH;
    let half = |part: &[f64]| refine(part, whole.period - span, whole.period + span);
    let (a, b) = (half(&onset[..n / 2])?, half(&onset[n / 2..])?);
    if (a.period - b.period).abs() / whole.period > MAX_HALF_DRIFT {
        return None;
    }
    let near = |phase: f64| {
        (-2..=2).map(|d| comb(strokes, whole.period, phase + f64::from(d))).fold(0.0, f64::max)
    };
    let other = (whole.phase + whole.period / 2.0).rem_euclid(whole.period);
    let phase = if near(other) > OFF_BEAT * near(whole.phase) { other } else { whole.phase };
    // Of the four beats of a bar, the first is the one with the most bass.
    let mut energy = [0.0; 4];
    for k in 0.. {
        let i = (phase + k as f64 * whole.period) as usize;
        if i + 1 >= n {
            break;
        }
        energy[k % 4] += 10f64.powf(f64::from(bass_db[i].max(bass_db[i + 1])) / 10.0);
    }
    let top = (0..4).fold(0, |top, m| if energy[m] > energy[top] { m } else { top });
    let second = (0..4).filter(|m| *m != top).map(|m| energy[m]).fold(0.0, f64::max);
    let bar = energy[top] >= BAR_MARGIN * second;
    let first = phase + if bar { top as f64 * whole.period } else { 0.0 };
    Some(Beat { bpm: 60_000.0 / (whole.period * hop_ms), first_beat_ms: first * hop_ms, bar })
}

fn smooth(x: &[f64]) -> Vec<f64> {
    let sigma = SMOOTH_HOPS as f64 / 2.0;
    let weights: Vec<f64> =
        (-SMOOTH_HOPS..=SMOOTH_HOPS).map(|d| (-0.5 * (d as f64 / sigma).powi(2)).exp()).collect();
    let total: f64 = weights.iter().sum();
    let last = x.len() as isize - 1;
    (0..=last)
        .map(|i| {
            let near = (-SMOOTH_HOPS..=SMOOTH_HOPS).map(|j| x[(i + j).clamp(0, last) as usize]);
            near.zip(&weights).map(|(x, w)| x * w).sum::<f64>() / total
        })
        .collect()
}

struct Fit {
    period: f64,
    phase: f64,
    peak_ratio: f64,
}

/// The best period between `lo` and `hi` hops and where its beats fall: coarse, then fine.
fn refine(onset: &[f64], lo: f64, hi: f64) -> Option<Fit> {
    let mut best: Option<(f64, Fit)> = None;
    for step in 0..=((hi - lo) / 0.05) as usize {
        let period = lo + step as f64 * 0.05;
        let phases = period.ceil() as usize;
        let scores: Vec<f64> = (0..phases).map(|p| comb(onset, period, p as f64)).collect();
        let (phase, top) =
            scores
                .iter()
                .enumerate()
                .fold((0, -1.0), |t, (i, s)| if *s > t.1 { (i, *s) } else { t });
        if best.as_ref().map_or(true, |(score, _)| top > *score) {
            let sum: f64 = scores.iter().sum();
            let peak_ratio = if sum > 0.0 { top / (sum / phases as f64) } else { 0.0 };
            best = Some((top, Fit { period, phase: phase as f64, peak_ratio }));
        }
    }
    let (_, coarse) = best?;
    let (mut score, mut period, mut phase) = (-1.0, coarse.period, coarse.phase);
    for dp in -10..=10 {
        for dphi in -10..=10 {
            let (p, phi) =
                (coarse.period + f64::from(dp) * 0.005, coarse.phase + f64::from(dphi) * 0.1);
            let s = comb(onset, p, phi);
            if s > score {
                (score, period, phase) = (s, p, phi);
            }
        }
    }
    Some(Fit { period, phase: phase.rem_euclid(period), peak_ratio: coarse.peak_ratio })
}

/// Mean onset on a pulse every `period` hops from `phase`.
fn comb(onset: &[f64], period: f64, phase: f64) -> f64 {
    let mut x = if phase < 0.0 { phase + period } else { phase };
    let (mut sum, mut count) = (0.0, 0);
    while x < onset.len().saturating_sub(1) as f64 {
        let i = x as usize;
        let f = x - i as f64;
        sum += onset[i] * (1.0 - f) + onset[i + 1] * f;
        count += 1;
        x += period;
    }
    if count > 0 {
        sum / f64::from(count)
    } else {
        0.0
    }
}
