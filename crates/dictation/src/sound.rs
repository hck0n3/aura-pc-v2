//! From what the microphone gives to what Whisper reads: 16 kHz, and then 80 mel bands of 30 s.

use std::f64::consts::PI;

use realfft::RealFftPlanner;

pub const RATE: usize = 16_000;
pub const BANDS: usize = 80;
pub const FRAMES: usize = 3000;
const WINDOW: usize = 400;
const HOP: usize = 160;
const BINS: usize = WINDOW / 2 + 1;

/// To [`RATE`], leaving out what is too high for it (a windowed sinc of 32 crossings).
pub fn resample(samples: &[f32], rate: usize) -> Vec<f32> {
    if rate == RATE || samples.is_empty() {
        return samples.to_vec();
    }
    let step = rate as f64 / RATE as f64;
    let cutoff = (1.0 / step).min(1.0) * 0.95;
    let reach = 16.0 / cutoff;
    (0..(samples.len() as f64 / step) as usize)
        .map(|i| {
            let at = i as f64 * step;
            let first = (at - reach).ceil().max(0.0) as usize;
            let last = ((at + reach) as usize).min(samples.len() - 1);
            let sum: f64 = (first..=last)
                .map(|n| {
                    let x = n as f64 - at;
                    let sinc = if x.abs() < 1e-9 {
                        1.0
                    } else {
                        (PI * x * cutoff).sin() / (PI * x * cutoff)
                    };
                    f64::from(samples[n]) * sinc * (0.5 + 0.5 * (PI * x / reach).cos())
                })
                .sum();
            (sum * cutoff) as f32
        })
        .collect()
}

/// Slaney's mel scale: straight up to 1 kHz, logarithmic from there.
fn hertz(mel: f64) -> f64 {
    if mel < 15.0 {
        mel * 200.0 / 3.0
    } else {
        1000.0 * ((mel - 15.0) * 6.4_f64.ln() / 27.0).exp()
    }
}

/// The triangle of each band over the bins, as the first bin and the weights from there.
fn bands() -> Vec<(usize, Vec<f32>)> {
    let top = 15.0 + 8.0_f64.ln() / (6.4_f64.ln() / 27.0);
    let edges: Vec<f64> =
        (0..BANDS + 2).map(|i| hertz(top * i as f64 / (BANDS + 1) as f64)).collect();
    let bin = |k: usize| k as f64 * RATE as f64 / WINDOW as f64;
    edges
        .windows(3)
        .map(|e| {
            let weight = |k: usize| {
                let up = (bin(k) - e[0]) / (e[1] - e[0]);
                let down = (e[2] - bin(k)) / (e[2] - e[1]);
                up.min(down).max(0.0) * 2.0 / (e[2] - e[0])
            };
            let first = (0..BINS).find(|&k| weight(k) > 0.0).unwrap_or(0);
            let weights = (first..BINS).map(weight).take_while(|w| *w > 0.0);
            (first, weights.map(|w| w as f32).collect())
        })
        .collect()
}

/// Whisper's log-mel spectrogram of the first 30 s, `BANDS` rows of `FRAMES`.
pub fn spectrogram(samples: &[f32]) -> Vec<f32> {
    let bands = bands();
    let hann: Vec<f32> = (0..WINDOW)
        .map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / WINDOW as f64).cos()) as f32)
        .collect();
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let mut time = fft.make_input_vec();
    let mut freq = fft.make_output_vec();
    let mut power = [0f32; BINS];
    let mut out = vec![-10f32; BANDS * FRAMES];
    // The frames are centred, with the sound mirrored before its start; past its end is silence.
    let sample = |i: isize| samples.get(i.unsigned_abs()).copied().unwrap_or(0.0);
    let heard = (samples.len() / HOP + 2).min(FRAMES);
    for frame in 0..heard {
        let start = (frame * HOP) as isize - (WINDOW / 2) as isize;
        for (i, t) in time.iter_mut().enumerate() {
            *t = sample(start + i as isize) * hann[i];
        }
        fft.process(&mut time, &mut freq).expect("buffers of the plan's own size");
        for (p, c) in power.iter_mut().zip(&freq) {
            *p = c.norm_sqr();
        }
        for (band, (first, weights)) in bands.iter().enumerate() {
            let sum: f32 = weights.iter().zip(&power[*first..]).map(|(w, p)| w * p).sum();
            out[band * FRAMES + frame] = sum.max(1e-10).log10();
        }
    }
    let loudest = out.iter().copied().fold(f32::MIN, f32::max);
    for v in &mut out {
        *v = (v.max(loudest - 8.0) + 4.0) / 4.0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: usize, seconds: f64) -> Vec<f32> {
        (0..(rate as f64 * seconds) as usize)
            .map(|i| (2.0 * PI * hz * i as f64 / rate as f64).sin() as f32)
            .collect()
    }

    fn loudness(s: &[f32]) -> f32 {
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    }

    #[test]
    fn resampling_keeps_a_voice_and_drops_what_does_not_fit() {
        for rate in [44_100, 48_000] {
            let voice = resample(&tone(440.0, rate, 0.5), rate);
            assert!((voice.len() as i64 - 8000).abs() <= 1, "{}", voice.len());
            let same = tone(440.0, RATE, 0.5);
            let off = voice[200..7800].iter().zip(&same[200..]).map(|(a, b)| (a - b).abs());
            assert!(off.fold(0.0, f32::max) < 0.02);
            assert!(loudness(&resample(&tone(12_000.0, rate, 0.5), rate)[200..7800]) < 0.02);
        }
    }

    #[test]
    fn a_tone_lights_its_own_band() {
        let mel = spectrogram(&tone(1000.0, RATE, 1.0));
        assert_eq!(mel.len(), BANDS * FRAMES);
        let at = |band: usize, frame: usize| mel[band * FRAMES + frame];
        let brightest = (0..BANDS).max_by(|a, b| at(*a, 50).total_cmp(&at(*b, 50))).unwrap();
        // 1 kHz is mel 15 of 45.2, in 81 steps.
        assert!((25..=27).contains(&brightest), "{brightest}");
        assert!(at(brightest, 50) > at(brightest, 200) + 1.9, "the rest is silence");
    }
}
