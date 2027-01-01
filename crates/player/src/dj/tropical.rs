//! Whether a song is tropical music, as a trained listener hears it: the small model of
//! «EfficientAT» (Schmid, Koutini and Widmer, ICASSP 2023; code and weights MIT, see
//! THIRD-PARTY-NOTICES.md), which knows «Salsa music» and «Music of Latin America» among the 527
//! sounds it was taught. Only those two are kept of it. It tells a salsa, a merengue or a bachata
//! from everything else, and not from each other.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use tract_onnx::prelude::*;

static MODEL: &[u8] = include_bytes!("../../assets/efficientat-latin.onnx");

/// What the model takes: this many frames, 10 ms apart, of this many bands each.
const FRAMES: usize = 1_000;
const MELS: usize = 128;
const FRAME_SECS: f64 = 0.01;
const WINDOW_SECS: f64 = 0.025;
/// How long it listens at a time, in seconds, and where in each end of a song.
const SECS: f64 = FRAMES as f64 * FRAME_SECS + WINDOW_SECS;
const AT: [f64; 3] = [20.0, 45.0, 70.0];
/// The sound the model was taught with, and how far apart its Fourier transform looks.
const TAUGHT_RATE: f64 = 32_000.0;
const BIN_HZ: f64 = TAUGHT_RATE / 1_024.0;
const TOP_HZ: f64 = 15_000.0;

fn model() -> Option<&'static Arc<TypedRunnableModel>> {
    static READY: OnceLock<Option<Arc<TypedRunnableModel>>> = OnceLock::new();
    let load = || {
        tract_onnx::onnx()
            .model_for_read(&mut &MODEL[..])?
            .with_input_fact(0, f32::fact([1, 1, MELS, FRAMES]).into())?
            .into_optimized()?
            .into_runnable()
    };
    READY
        .get_or_init(|| {
            load().inspect_err(|e| tracing::warn!(error = %e, "no ear for tropical music")).ok()
        })
        .as_ref()
}

/// From 0, not at all, to 1. `ends`: both of the song. `None` when it cannot be told.
pub(super) fn listen(ends: [&[i16]; 2], rate: f64, cancel: &AtomicBool) -> Option<f64> {
    let model = model()?;
    let front = Front::of(rate);
    let mut sum = 0.0;
    for end in ends {
        let mut likely = [0.0; 2];
        for at in AT {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let part = end.get((at * rate) as usize..((at + SECS) * rate).ceil() as usize)?;
            let input = Tensor::from_shape(&[1, 1, MELS, FRAMES], &front.mel(part)).ok()?;
            let out = model.run(tvec!(input.into()));
            let out = out.inspect_err(|e| tracing::warn!(error = %e, "could not tell")).ok()?;
            let view = out[0].to_plain_array_view::<f32>().ok()?;
            let said = view.as_slice()?;
            for (likely, said) in likely.iter_mut().zip(said) {
                *likely += 1.0 / (1.0 + f64::from(-said).exp()) / AT.len() as f64;
            }
        }
        sum += 1.0 - likely.iter().map(|p| 1.0 - p).product::<f64>();
    }
    Some(sum / 2.0)
}

/// How strong each of the bands the model knows is, every 10 ms.
struct Front {
    rate: f64,
    /// Of every bin, the wave it looks for within the window.
    waves: Vec<Vec<(f32, f32)>>,
    /// Of every bin, how much louder the model hears it.
    gain: Vec<f64>,
    /// The bins of every band and how much of each.
    bands: Vec<Vec<(usize, f64)>>,
}

impl Front {
    fn of(rate: f64) -> Self {
        let bins = ((rate / 2.0 / BIN_HZ) as usize).min(512) + 1;
        let hz = |bin: usize| bin as f64 * BIN_HZ;
        let long = (WINDOW_SECS * rate).round() as usize;
        let wave = |bin: usize| {
            let at = |i: usize| {
                let edge = 0.5 - 0.5 * (TAU * i as f64 / (long - 1) as f64).cos();
                let (sin, cos) = (TAU * hz(bin) * i as f64 / rate).sin_cos();
                ((edge * cos) as f32, (edge * sin) as f32)
            };
            (0..long).map(at).collect()
        };
        // The highs are lifted, as where the model was taught: each sample less most of the last.
        let gain = |bin: usize| {
            let turn = TAU * hz(bin) / TAUGHT_RATE;
            (1.0 + 0.97 * 0.97 - 2.0 * 0.97 * turn.cos()) * (TAUGHT_RATE / rate).powi(2)
        };
        let to_mel = |hz: f64| 1_127.0 * (1.0 + hz / 700.0).ln();
        let step = to_mel(TOP_HZ) / (MELS + 1) as f64;
        let band = |band: usize| {
            let part = |bin: usize| {
                let at = to_mel(hz(bin)) / step - band as f64;
                (bin, at.min(2.0 - at))
            };
            (0..bins).map(part).filter(|(_, part)| *part > 0.0).collect()
        };
        Self {
            rate,
            waves: (0..bins).map(wave).collect(),
            gain: (0..bins).map(gain).collect(),
            bands: (0..MELS).map(band).collect(),
        }
    }

    /// Band after band, each with all of its frames.
    fn mel(&self, samples: &[i16]) -> Vec<f32> {
        let sound: Vec<f32> = samples.iter().map(|s| f32::from(*s) / 32_768.0).collect();
        let mut out = vec![0.0; MELS * FRAMES];
        for frame in 0..FRAMES {
            let from = (frame as f64 * FRAME_SECS * self.rate).round() as usize;
            let power = |(wave, gain): (&Vec<(f32, f32)>, &f64)| {
                let (mut re, mut im) = (0.0_f32, 0.0_f32);
                for (x, (cos, sin)) in sound[from..].iter().zip(wave) {
                    re += x * cos;
                    im += x * sin;
                }
                f64::from(re * re + im * im) * gain
            };
            let power: Vec<f64> = self.waves.iter().zip(&self.gain).map(power).collect();
            for (band, bins) in self.bands.iter().enumerate() {
                let sum: f64 = bins.iter().map(|(bin, part)| power[*bin] * part).sum();
                out[band * FRAMES + frame] = (((sum + 1e-5).ln() + 4.5) / 5.0) as f32;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ear_loads_and_a_plain_tone_is_no_tropical_music() {
        let rate = 11_025.0;
        let tone: Vec<i16> = (0..(90.0 * rate) as usize)
            .map(|i| ((TAU * 440.0 * i as f64 / rate).sin() * 9_000.0) as i16)
            .collect();
        let heard = listen([&tone, &tone], rate, &AtomicBool::new(false)).unwrap();
        assert!((0.0..0.05).contains(&heard), "{heard}");
        assert_eq!(listen([&tone[..99], &tone], rate, &AtomicBool::new(false)), None);
    }
}
