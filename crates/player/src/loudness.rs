//! How loud a whole song is, as ITU-R BS.1770 counts it (LUFS), for the files that don't say.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::decode::{decode, Part};

/// Above 20 kHz of sound nothing counts towards loudness, and little does above 11.
const RATE: u32 = 24_000;
/// A mix of hours is judged by its first quarter of an hour.
const MOST_SECS: f64 = 900.0;

/// The integrated loudness of a file, or `None` for silence. It is read by an mpv of its own, so
/// what is playing is never touched. `scratch` is written and removed again.
pub fn measure_loudness(
    input: &str,
    scratch: &Path,
    cancel: &AtomicBool,
) -> anyhow::Result<Option<f64>> {
    let part = Part {
        start: None,
        secs: Some(MOST_SECS),
        rate: i64::from(RATE),
        channels: "stereo",
        format: &["s16"],
        header: false,
        filters: "",
    };
    decode(input, scratch, &Default::default(), cancel, &part, &mut |_| {})?;
    let bytes = std::fs::read(scratch);
    let _ = std::fs::remove_file(scratch);
    let bytes = bytes?;
    let samples =
        bytes.chunks_exact(4).map(|b| [[b[0], b[1]], [b[2], b[3]]]).map(|f| f.map(sample));
    Ok(integrated(samples, f64::from(RATE)))
}

fn sample(b: [u8; 2]) -> f64 {
    f64::from(i16::from_ne_bytes(b)) / 32_768.0
}

/// One second-order filter, and what it remembers.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    /// What the head does to the sound: more above 1.5 kHz.
    fn head(rate: f64) -> Self {
        let k = (std::f64::consts::PI * 1681.974450955533 / rate).tan();
        let q = 0.7071752369554196;
        let vh = 10f64.powf(3.999843853973347 / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        Self {
            b: [
                (vh + vb * k / q + k * k) / a0,
                2.0 * (k * k - vh) / a0,
                (vh - vb * k / q + k * k) / a0,
            ],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            z: [0.0; 2],
        }
    }

    /// The low end, which is heard less than it measures.
    fn low_cut(rate: f64) -> Self {
        let k = (std::f64::consts::PI * 38.13547087602444 / rate).tan();
        let q = 0.5003270373238773;
        let a0 = 1.0 + k / q + k * k;
        Self {
            b: [1.0, -2.0, 1.0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            z: [0.0; 2],
        }
    }
}

fn lufs(power: f64) -> f64 {
    -0.691 + 10.0 * power.log10()
}

/// Blocks of 400 ms every 100 ms; the silent ones, and those 10 LU below the rest, don't count.
fn integrated(frames: impl Iterator<Item = [f64; 2]>, rate: f64) -> Option<f64> {
    let mut ears = [[Biquad::head(rate), Biquad::low_cut(rate)]; 2];
    let step = (rate / 10.0) as usize;
    let (mut steps, mut sum, mut n) = (Vec::new(), 0.0, 0);
    for frame in frames {
        for (x, [head, cut]) in frame.into_iter().zip(&mut ears) {
            let y = cut.run(head.run(x));
            sum += y * y;
        }
        n += 1;
        if n == step {
            steps.push(sum / step as f64);
            (sum, n) = (0.0, 0);
        }
    }
    let mut blocks: Vec<f64> = steps
        .windows(4)
        .map(|w| w.iter().sum::<f64>() / 4.0)
        .filter(|p| lufs(*p) > -70.0)
        .collect();
    let mean = |b: &[f64]| (!b.is_empty()).then(|| b.iter().sum::<f64>() / b.len() as f64);
    let floor = lufs(mean(&blocks)?) - 10.0;
    blocks.retain(|p| lufs(*p) > floor);
    mean(&blocks).map(lufs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(peak: f64, hz: f64, secs: f64) -> impl Iterator<Item = [f64; 2]> {
        let rate = f64::from(RATE);
        (0..(secs * rate) as usize).map(move |i| {
            let x = peak * (std::f64::consts::TAU * hz * i as f64 / rate).sin();
            [x, x]
        })
    }

    #[test]
    fn a_reference_tone_measures_what_the_standard_says() {
        // EBU Tech 3341, case 1: a stereo 1 kHz sine at -23 dBFS is -23 LUFS.
        let level = integrated(tone(10f64.powf(-23.0 / 20.0), 1000.0, 20.0), RATE.into());
        assert!((level.unwrap() + 23.0).abs() < 0.1, "{level:?}");
    }

    #[test]
    fn quiet_passages_and_silence_do_not_count() {
        let loud = 10f64.powf(-20.0 / 20.0);
        let quiet = 10f64.powf(-45.0 / 20.0);
        let song = tone(quiet, 1000.0, 20.0)
            .chain(tone(loud, 1000.0, 20.0))
            .chain(tone(0.0, 1000.0, 20.0));
        assert!((integrated(song, RATE.into()).unwrap() + 20.0).abs() < 0.2);
        assert_eq!(integrated(tone(0.0, 1000.0, 5.0), RATE.into()), None);
        assert_eq!(integrated(tone(loud, 1000.0, 0.1), RATE.into()), None);
    }

    #[test]
    fn a_file_is_measured_whole_and_leaves_nothing_behind() {
        let scratch =
            std::env::temp_dir().join(format!("aura-lvl-test-{}.pcm", std::process::id()));
        let tone = "av://lavfi:sine=frequency=1000:sample_rate=48000:duration=20";
        let level = measure_loudness(tone, &scratch, &AtomicBool::new(false)).unwrap().unwrap();
        // ffmpeg's sine peaks at 1/8 of full scale, -18.06 dBFS, and one channel is heard as two
        // 3 dB down, as it is when it plays.
        assert!((level + 21.07).abs() < 0.3, "{level}");
        assert!(!scratch.exists());
    }
}
