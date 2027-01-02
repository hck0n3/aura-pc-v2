//! The tempo of a stretch of music, from how its bass comes and goes. Port of the measuring half of
//! `playback/audio/DjAudioProbe.kt` and of `playback/audio/DjBeatAnalysis.kt`.

use std::f64::consts::PI;

const HOP_SECONDS: f64 = 0.01;
const BASS_HZ: f64 = 150.0;
const SILENCE_DB: f32 = -100.0;
const FLOOR_DB: f64 = -90.0;

const MIN_BPM: f64 = 70.0;
const MAX_BPM: f64 = 180.0;
const MIN_PEAK_RATIO: f64 = 2.0;
/// The two halves of the stretch may differ in tempo by this share.
const MAX_HALF_DRIFT: f64 = 0.004;
const HALF_SEARCH: f64 = 0.03;
const SMOOTH_HOPS: usize = 3;
/// Shorter stretches say nothing.
const MIN_HOPS: usize = 1_200;

/// How loud the bass is every hundredth of a second.
pub struct Bass {
    k: f64,
    low: f64,
    energy: f64,
    hop: usize,
    filled: usize,
    hop_ms: f64,
    levels: Vec<f32>,
}

impl Bass {
    pub fn new(rate: u32) -> Self {
        let rate = f64::from(rate.max(1));
        let hop = ((rate * HOP_SECONDS) as usize).max(1);
        Self {
            k: 1.0 - (-2.0 * PI * BASS_HZ / rate).exp(),
            low: 0.0,
            energy: 0.0,
            hop,
            filled: 0,
            hop_ms: hop as f64 * 1_000.0 / rate,
            levels: Vec::new(),
        }
    }

    /// One moment of the music, its channels already averaged.
    pub fn push(&mut self, sample: f64) {
        self.low += self.k * (sample - self.low);
        self.energy += self.low * self.low;
        self.filled += 1;
        if self.filled == self.hop {
            let mean = self.energy / self.hop as f64;
            let level = if mean > 1e-10 { (10.0 * mean.log10()) as f32 } else { SILENCE_DB };
            self.levels.push(level);
            self.energy = 0.0;
            self.filled = 0;
        }
    }

    /// Beats per minute. `None`: too short, or no steady beat.
    pub fn tempo(&self) -> Option<f64> {
        tempo(&self.levels, self.hop_ms)
    }
}

/// Beats per minute, from the level of the bass in decibels every `hop_ms`.
pub fn tempo(bass: &[f32], hop_ms: f64) -> Option<f64> {
    let n = bass.len();
    if n < MIN_HOPS || hop_ms <= 0.0 {
        return None;
    }
    let level = |i: usize| f64::from(bass[i]).max(FLOOR_DB);
    let rises: Vec<f64> =
        (0..n).map(|i| if i == 0 { 0.0 } else { (level(i) - level(i - 1)).max(0.0) }).collect();
    let onset = smooth(&rises);
    let shortest = ((60_000.0 / MAX_BPM / hop_ms) as usize).max(2);
    let longest = (60_000.0 / MIN_BPM / hop_ms) as usize + 1;
    if longest * 8 > n {
        return None;
    }
    let mean = onset.iter().sum::<f64>() / n as f64;
    let alike = |lag: usize| -> f64 {
        let pairs = onset.iter().zip(&onset[lag..]);
        pairs.fold(0.0, |sum, (a, b)| sum + (a - mean) * (b - mean)) / (n - lag) as f64
    };
    let mut best: Option<(usize, f64)> = None;
    for lag in shortest..=longest {
        // The beat, the half bar and the bar.
        let score = alike(lag) + alike(2 * lag) + alike(4 * lag);
        if score > best.map_or(0.0, |b| b.1) {
            best = Some((lag, score));
        }
    }
    let lag = best?.0 as f64;
    let (whole, clear) = refine(&onset, 0, n, lag - 1.0, lag + 1.0)?;
    if clear < MIN_PEAK_RATIO {
        return None;
    }
    let span = whole * HALF_SEARCH;
    let (first, _) = refine(&onset, 0, n / 2, whole - span, whole + span)?;
    let (second, _) = refine(&onset, n / 2, n, whole - span, whole + span)?;
    if (first - second).abs() / whole > MAX_HALF_DRIFT {
        return None;
    }
    Some(60_000.0 / (whole * hop_ms))
}

fn smooth(x: &[f64]) -> Vec<f64> {
    let sigma = SMOOTH_HOPS as f64 / 2.0;
    let weights: Vec<f64> = (0..=2 * SMOOTH_HOPS)
        .map(|i| {
            let d = (i as f64 - SMOOTH_HOPS as f64) / sigma;
            (-0.5 * d * d).exp()
        })
        .collect();
    let total: f64 = weights.iter().sum();
    let last = x.len() - 1;
    let near = |i: usize, j: usize| x[(i + j).saturating_sub(SMOOTH_HOPS).min(last)];
    (0..x.len())
        .map(|i| weights.iter().enumerate().fold(0.0, |sum, (j, w)| sum + near(i, j) * w) / total)
        .collect()
}

/// The period that best lines up with the onsets, and how much it stands out from the other phases.
fn refine(onset: &[f64], from: usize, to: usize, low: f64, high: f64) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64, f64)> = None;
    let mut best_score = -1.0;
    let mut period = low;
    while period <= high {
        let (mut sum, mut count, mut phase) = (0.0, 0, 0.0);
        let (mut top, mut top_phase) = (-1.0, 0.0);
        while phase < period {
            let score = comb(onset, from, to, period, phase);
            sum += score;
            count += 1;
            if score > top {
                (top, top_phase) = (score, phase);
            }
            phase += 1.0;
        }
        if top > best_score && count > 0 {
            best_score = top;
            let clear = if sum > 0.0 { top / (sum / f64::from(count)) } else { 0.0 };
            best = Some((period, top_phase, clear));
        }
        period += 0.05;
    }
    let (coarse, phase, clear) = best?;
    let (mut fine, mut fine_score) = (coarse, -1.0);
    let mut dp = -0.05;
    while dp <= 0.05 + 1e-9 {
        let mut dphi = -1.0;
        while dphi <= 1.0 + 1e-9 {
            let score = comb(onset, from, to, coarse + dp, phase + dphi);
            if score > fine_score {
                (fine, fine_score) = (coarse + dp, score);
            }
            dphi += 0.1;
        }
        dp += 0.005;
    }
    Some((fine, clear))
}

/// The average onset at every beat of this period and phase.
fn comb(onset: &[f64], from: usize, to: usize, period: f64, phase: f64) -> f64 {
    let mut x = from as f64 + phase;
    while x < from as f64 {
        x += period;
    }
    let (mut sum, mut count) = (0.0, 0);
    while x < (to - 1) as f64 {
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

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 11_025;

    /// Half a minute of a drum at this tempo.
    fn drum(bpm: f64) -> Bass {
        let mut bass = Bass::new(RATE);
        let rate = f64::from(RATE);
        let beat = 60.0 / bpm;
        for i in 0..RATE * 30 {
            let t = f64::from(i) / rate;
            let since = t % beat;
            bass.push((2.0 * PI * 60.0 * t).sin() * (-since * 18.0).exp() * 0.8);
        }
        bass
    }

    #[test]
    fn finds_the_tempo_of_a_drum() {
        for bpm in [84.0, 100.0, 128.0, 171.0] {
            let found = drum(bpm).tempo().unwrap();
            assert!((found - bpm).abs() < 0.5, "{bpm}: {found}");
        }
    }

    #[test]
    fn silence_and_short_stretches_have_none() {
        let mut quiet = Bass::new(RATE);
        (0..RATE * 30).for_each(|_| quiet.push(0.0));
        assert_eq!(quiet.tempo(), None);
        let mut short = Bass::new(RATE);
        (0..RATE * 5).for_each(|_| short.push(0.3));
        assert_eq!(short.tempo(), None);
    }
}
