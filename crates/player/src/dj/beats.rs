//! The tempo and the beat grid of a stretch of a song, from its bass level every hop. Port of
//! `DjBeatAnalysis.kt` from Aura for Android.

const MIN_BPM: f64 = 70.0;
const MAX_BPM: f64 = 180.0;
/// How far the best placing of the beats must stand over the average one.
const MIN_PEAK_RATIO: f64 = 2.0;
/// The two halves of the stretch may differ in tempo by this share.
const MAX_HALF_DRIFT: f64 = 0.004;
const HALF_SEARCH: f64 = 0.03;
const BAR_MARGIN: f64 = 1.15;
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
    find(&bass, bass_db, hop_ms).or_else(|| {
        let [all, high] = others.map(onsets);
        let sum = bass.iter().zip(all.iter().zip(&high)).map(|(b, (a, h))| b + a + h);
        find(&sum.collect::<Vec<_>>(), bass_db, hop_ms)
    })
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
    [1.5, 4.0 / 3.0].iter().any(|r| (ratio / r - 1.0).abs() < 0.01)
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

fn find(onset: &[f64], bass_db: &[f32], hop_ms: f64) -> Option<Beat> {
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
    // Of the four beats of a bar, the first is the one with the most bass.
    let mut energy = [0.0; 4];
    for k in 0.. {
        let i = (whole.phase + k as f64 * whole.period) as usize;
        if i + 1 >= n {
            break;
        }
        energy[k % 4] += 10f64.powf(f64::from(bass_db[i].max(bass_db[i + 1])) / 10.0);
    }
    let top = (0..4).fold(0, |top, m| if energy[m] > energy[top] { m } else { top });
    let second = (0..4).filter(|m| *m != top).map(|m| energy[m]).fold(0.0, f64::max);
    let bar = energy[top] >= BAR_MARGIN * second;
    let first = whole.phase + if bar { top as f64 * whole.period } else { 0.0 };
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
    while x < (onset.len() - 1) as f64 {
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
