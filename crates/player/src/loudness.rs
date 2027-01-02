//! How loud a song is heard, for the ones nobody says it of: the user's own files without a
//! ReplayGain tag. YouTube tells it of every song.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// How much is heard at each of [`PLACES`], in seconds.
const SPAN: f64 = 20.0;
/// Where a song is listened to, of its whole length. Together they are within a decibel or so of all of it.
const PLACES: [f64; 3] = [0.25, 0.5, 0.75];
/// Below this, next to the loudest of them, a place is a pause and not how the song sounds.
const PAUSE: f64 = 0.1;

/// Mean power of one channel, weighted as an ear does (ITU-R BS.1770).
pub(crate) fn power(samples: impl ExactSizeIterator<Item = f64>, rate: f64) -> f64 {
    // The head, and then the low end nobody hears.
    let (k, q) = ((std::f64::consts::PI * 1_681.974 / rate).tan(), 0.707_175);
    let (high, mid) = (10f64.powf(3.999_84 / 20.0), 10f64.powf(3.999_84 / 20.0 * 0.499_667));
    let a0 = 1.0 + k / q + k * k;
    let head = [
        (high + mid * k / q + k * k) / a0,
        2.0 * (k * k - high) / a0,
        (high - mid * k / q + k * k) / a0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    ];
    let (k, q) = ((std::f64::consts::PI * 38.135_47 / rate).tan(), 0.500_327);
    let a0 = 1.0 + k / q + k * k;
    let low = [1.0, -2.0, 1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];
    let mut kept = [[0.0f64; 2]; 2];
    let (mut sum, count) = (0.0, samples.len());
    for mut x in samples {
        for ([b0, b1, b2, a1, a2], z) in [head, low].into_iter().zip(&mut kept) {
            let y = b0 * x + z[0];
            *z = [b1 * x - a1 * y + z[1], b2 * x - a2 * y];
            x = y;
        }
        sum += x * x;
    }
    sum / count.max(1) as f64
}

/// The power of both channels in LUFS. `None` for silence.
pub(crate) fn lufs(power: f64) -> Option<f64> {
    (power > 1e-7).then(|| 10.0 * power.log10() - 0.691)
}

/// How loud the song at `path`, of `secs` seconds, is heard, in LUFS. Blocks while it reads a minute
/// of it, on instances of its own. Files named after `scratch` are written and removed again.
pub fn listen(path: &str, scratch: &Path, secs: f64) -> Option<f64> {
    let heard = |i: usize, (start, end): (f64, f64)| {
        let (scratch, go) = (scratch.with_extension(i.to_string()), AtomicBool::new(false));
        let part =
            crate::decode::decode_span(path, &scratch, &HashMap::new(), &go, (start, end), "");
        let part = part.inspect_err(|e| tracing::debug!(error = %e, "could not listen")).ok()?;
        let side = |i: usize| power(part.iter().map(|s| f64::from(s[i])), 44_100.0);
        (!part.is_empty()).then(|| side(0) + side(1))
    };
    if secs < SPAN * 4.0 {
        return song(&[heard(0, (0.0, secs))?]);
    }
    // At once: somebody may be waiting for the song.
    let powers: Vec<f64> = std::thread::scope(|all| {
        let heard = &heard;
        let place = |(i, p)| all.spawn(move || heard(i, (secs * p, secs * p + SPAN)));
        let parts: Vec<_> = PLACES.into_iter().enumerate().map(place).collect();
        parts.into_iter().filter_map(|part| part.join().ok().flatten()).collect()
    });
    song(&powers)
}

fn song(powers: &[f64]) -> Option<f64> {
    let most = powers.iter().copied().fold(0.0, f64::max);
    let played: Vec<f64> = powers.iter().copied().filter(|p| *p >= most * PAUSE).collect();
    lufs(played.iter().sum::<f64>() / played.len().max(1) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, peak: f64) -> f64 {
        let w = std::f64::consts::TAU * hz / 44_100.0;
        power((0..44_100).map(|i| peak * (w * f64::from(i)).sin()), 44_100.0)
    }

    #[test]
    fn a_tone_is_as_loud_as_the_standard_says() {
        // BS.1770: 997 Hz at full scale in both channels is 0 LUFS.
        let one = tone(997.0, 1.0);
        assert!(lufs(2.0 * one).unwrap().abs() < 0.1);
        assert!((lufs(2.0 * tone(997.0, 0.5)).unwrap() + 6.02).abs() < 0.1);
        assert!(tone(40.0, 1.0) < one * 0.5, "the low end counts less");
        assert_eq!(lufs(0.0), None);
    }

    #[test]
    fn a_pause_is_not_how_a_song_sounds() {
        assert_eq!(song(&[0.1, 0.1, 0.001]), song(&[0.1]));
        assert!(song(&[0.1, 0.05]).unwrap() < song(&[0.1]).unwrap());
        assert_eq!(song(&[]), None);
    }
}
