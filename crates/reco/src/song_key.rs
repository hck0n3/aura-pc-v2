//! The musical key of a stretch of a song, from how strong each of the twelve notes is in it. Same
//! numbers as `DjKey.kt` in Aura for Android.

use std::f64::consts::{PI, TAU};

/// Two overlapping windows of this many samples at a time, about 0.75 s each.
const WINDOW: usize = 8_192;
const RATE: f64 = 11_025.0;
const LOWEST_HZ: f64 = 60.0;
const HIGHEST_HZ: f64 = 2_000.0;
/// How strong each note is in a song in major or minor, from its first one (Krumhansl and Kessler).
const MAJOR: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

/// A place on the wheel DJs mix by: 1 to 12 for the major keys, 13 to 24 for the minor ones, each
/// with its relative major twelve before it.
pub type Key = u8;

/// How far apart two keys are on the wheel: 0 and 1 go together.
pub fn distance(a: Key, b: Key) -> u8 {
    let (a, b) = (a - 1, b - 1);
    let apart = (a % 12).abs_diff(b % 12);
    let apart = apart.min(12 - apart);
    apart + u8::from(apart > 0 && a / 12 != b / 12)
}

/// The key of some samples in mono. `None`: too short, or nothing in it has a note.
pub fn key_of(samples: &[i16], rate: u32) -> Option<Key> {
    let step = (f64::from(rate) / RATE).round().max(1.0) as usize;
    let rate = f64::from(rate) / step as f64;
    let slow: Vec<f64> = samples
        .chunks_exact(step)
        .map(|c| c.iter().map(|s| f64::from(*s)).sum::<f64>() / step as f64 / 32_768.0)
        .collect();
    let notes: Vec<Option<(usize, f64)>> =
        (0..=WINDOW / 2).map(|bin| note_of(bin as f64 * rate / WINDOW as f64)).collect();
    let shape: Vec<f64> =
        (0..WINDOW).map(|i| 0.5 - 0.5 * (TAU * i as f64 / (WINDOW - 1) as f64).cos()).collect();
    let mut total = [0.0; 12];
    for start in (0..(slow.len() + 1).saturating_sub(WINDOW)).step_by(WINDOW / 2) {
        let mut re: Vec<f64> =
            slow[start..start + WINDOW].iter().zip(&shape).map(|(s, w)| s * w).collect();
        let mut im = vec![0.0; WINDOW];
        transform(&mut re, &mut im);
        let level: Vec<f64> = (0..=WINDOW / 2).map(|i| re[i].hypot(im[i])).collect();
        let loudest = level.iter().fold(0.0, |a: f64, b| a.max(*b));
        let mut now = [0.0; 12];
        for (level, note) in level.iter().zip(&notes) {
            if let Some((note, weight)) = note {
                now[*note] += (1.0 + 20.0 * level / (loudest + 1e-3)).ln() * weight;
            }
        }
        let most = now.iter().fold(0.0, |a: f64, b| a.max(*b));
        total.iter_mut().zip(now).for_each(|(t, n)| *t += n / (most + 1e-9));
    }
    closest(&total)
}

/// Which note a frequency is, and how close to being in tune.
fn note_of(hz: f64) -> Option<(usize, f64)> {
    (hz > LOWEST_HZ && hz < HIGHEST_HZ).then(|| {
        let note = 69.0 + 12.0 * (hz / 440.0).log2();
        let off = (note - note.round()) / 0.2;
        (note.round() as usize % 12, (-off * off).exp())
    })
}

fn closest(notes: &[f64; 12]) -> Option<Key> {
    let mean = notes.iter().sum::<f64>() / 12.0;
    if notes.iter().all(|n| (n - mean).abs() < 1e-6) {
        return None;
    }
    let likeness = |first: usize, scale: &[f64; 12]| {
        let middle = scale.iter().sum::<f64>() / 12.0;
        let (mut both, mut ours) = (0.0, 0.0);
        for (i, s) in scale.iter().enumerate() {
            both += (notes[(first + i) % 12] - mean) * (s - middle);
            ours += (s - middle) * (s - middle);
        }
        both / ours.sqrt()
    };
    let mut best = (f64::MIN, 0);
    for first in 0..12 {
        let major = (first * 7 + 7) % 12 + 1;
        let minor = ((first + 3) * 7 + 7) % 12 + 13;
        for (scale, key) in [(&MAJOR, major), (&MINOR, minor)] {
            let like = likeness(first, scale);
            if like > best.0 {
                best = (like, key as Key);
            }
        }
    }
    Some(best.1)
}

/// The Fourier transform of a power of two of samples, in place.
fn transform(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut half = 1;
    while half < n {
        for k in 0..half {
            let (sin, cos) = (-PI * k as f64 / half as f64).sin_cos();
            for a in (k..n).step_by(half * 2) {
                let b = a + half;
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                re[a] += x;
                im[a] += y;
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four seconds of each chord, by its notes (MIDI).
    fn song(chords: &[[f64; 3]], rate: u32) -> Vec<i16> {
        let long = rate as usize * 4;
        let hz = |note: f64| 440.0 * 2f64.powf((note - 69.0) / 12.0);
        let at = |chord: &[f64; 3], i: usize| -> f64 {
            chord.iter().map(|n| (TAU * hz(*n) * i as f64 / f64::from(rate)).sin()).sum()
        };
        chords.iter().flat_map(|c| (0..long).map(move |i| (at(c, i) * 8_000.0) as i16)).collect()
    }

    const C_MAJOR: [[f64; 3]; 4] =
        [[60., 64., 67.], [65., 69., 72.], [67., 71., 74.], [60., 64., 67.]];
    const A_MINOR: [[f64; 3]; 4] =
        [[57., 60., 64.], [62., 65., 69.], [64., 68., 71.], [57., 60., 64.]];

    #[test]
    fn the_key_of_plain_chords_is_found_at_any_rate() {
        for rate in [11_025, 44_100, 48_000] {
            assert_eq!(key_of(&song(&C_MAJOR, rate), rate), Some(8));
            assert_eq!(key_of(&song(&A_MINOR, rate), rate), Some(20));
        }
        let up = C_MAJOR.map(|c| c.map(|n| n + 7.0));
        assert_eq!(key_of(&song(&up, 11_025), 11_025), Some(9));
    }

    #[test]
    fn silence_and_a_moment_have_no_key() {
        assert_eq!(key_of(&vec![0; 60_000], 11_025), None);
        assert_eq!(key_of(&[1_000; 500], 11_025), None);
    }

    #[test]
    fn neighbours_on_the_wheel_go_together() {
        assert_eq!(distance(8, 8), 0);
        assert_eq!(distance(8, 20), 0); // C major and A minor
        assert_eq!(distance(12, 1), 1);
        assert_eq!(distance(8, 21), 2);
        assert_eq!(distance(2, 8), 6);
    }
}
