//! The fingerprint Shazam names a song by: the loudest points of its spectrum over time, packed the
//! way its server reads them. A port of Aura for Android's own generator.

use std::f64::consts::PI;

use base64::Engine;

pub const RATE: usize = 16_000;
const SIZE: usize = 2048;
const BINS: usize = SIZE / 2 + 1;
const HOP: usize = 128;
const RING: usize = 256;
const MAX_PEAKS: usize = 255;
const MAX_SECONDS: usize = 12;

struct Peak {
    pass: u32,
    magnitude: u16,
    bin: u16,
}

type Ring = Vec<[f64; BINS]>;

/// `None` when the sound has no peak at all.
pub fn of(pcm: &[i16]) -> Option<String> {
    let window: Vec<f64> =
        (0..SIZE).map(|i| 0.5 * (1.0 - (2.0 * PI * (i + 1) as f64 / 2049.0).cos())).collect();
    let fft = Fft::new();
    let mut samples = [0i16; SIZE];
    let mut spectra: Ring = vec![[0.0; BINS]; RING];
    let mut spread: Ring = vec![[0.0; BINS]; RING];
    let mut bands: [Vec<Peak>; 4] = Default::default();
    let mut total = 0;
    let mut heard = 0;

    for (pass, hop) in pcm.chunks_exact(HOP).enumerate() {
        if heard >= MAX_SECONDS * RATE && total >= MAX_PEAKS {
            break;
        }
        heard += HOP;
        samples.copy_within(HOP.., 0);
        samples[SIZE - HOP..].copy_from_slice(hop);
        let mut re = [0.0; SIZE];
        for (out, (sample, w)) in re.iter_mut().zip(samples.iter().zip(&window)) {
            *out = f64::from(*sample) * w;
        }
        let at = pass % RING;
        spectra[at] = fft.power(&mut re);
        spread_peaks(&mut spread, &spectra[at], at);
        if pass + 1 >= 47 {
            total += find_peaks(&spectra, &spread, pass + 1, &mut bands);
        }
    }
    (total > 0).then(|| encode(&bands, heard))
}

/// Each point takes the loudest of its neighbours, and of the next passes at the same pitch.
fn spread_peaks(spread: &mut Ring, spectrum: &[f64; BINS], at: usize) {
    let mut now = *spectrum;
    for i in 0..BINS - 2 {
        now[i] = now[i].max(now[i + 1]).max(now[i + 2]);
    }
    spread[at] = now;
    for (i, now) in now.into_iter().enumerate() {
        let mut loudest = now;
        for back in [1, 3, 6] {
            let earlier = &mut spread[(at + RING - back) % RING][i];
            loudest = loudest.max(*earlier);
            *earlier = loudest;
        }
    }
}

/// The points of 46 passes ago louder than everything around them. `next` is the pass to come.
fn find_peaks(spectra: &Ring, spread: &Ring, next: usize, bands: &mut [Vec<Peak>; 4]) -> usize {
    const NEAR: [isize; 8] = [-10, -7, -4, -3, 1, 2, 5, 8];
    const LATER: [isize; 14] =
        [-53, -45, 165, 172, 179, 186, 193, 200, 214, 221, 228, 235, 242, 249];
    let ago = |n: isize| (next as isize + n).rem_euclid(RING as isize) as usize;
    let spectrum = &spectra[ago(-46)];
    let around = &spread[ago(-49)];
    let magnitude = |v: f64| v.max(1.0 / 64.0).ln() * 1477.3 + 6144.0;
    let mut found = 0;
    for bin in 10..BINS - 8 {
        let v = spectrum[bin];
        if v < 1.0 / 64.0 || v < around[bin] {
            continue;
        }
        let near = NEAR.iter().map(|o| around[bin.wrapping_add_signed(*o)]);
        let later = LATER.iter().map(|o| spread[ago(*o)][bin - 1]);
        if v <= near.chain(later).fold(0.0, f64::max) {
            continue;
        }
        let (peak, before, after) =
            (magnitude(v), magnitude(spectrum[bin - 1]), magnitude(spectrum[bin + 1]));
        let shift = (after - before) * 32.0 / (peak * 2.0 - before - after);
        let bin = bin as f64 * 64.0 + shift;
        let band = match bin * (RATE as f64 / 2.0 / 1024.0 / 64.0) {
            hz if hz < 250.0 => continue,
            hz if hz < 520.0 => 0,
            hz if hz < 1450.0 => 1,
            hz if hz < 3500.0 => 2,
            hz if hz <= 5500.0 => 3,
            _ => continue,
        };
        let pass = (next - 46) as u32;
        bands[band].push(Peak { pass, magnitude: peak as u16, bin: bin as u16 });
        found += 1;
    }
    found
}

fn encode(bands: &[Vec<Peak>; 4], samples: usize) -> String {
    let mut contents: Vec<u8> = Vec::new();
    for (band, peaks) in bands.iter().enumerate().filter(|(_, peaks)| !peaks.is_empty()) {
        let mut bytes = Vec::new();
        let mut last = 0;
        for peak in peaks {
            if peak.pass - last >= 255 {
                bytes.push(0xff);
                bytes.extend(peak.pass.to_le_bytes());
                last = peak.pass;
            }
            bytes.push((peak.pass - last) as u8);
            bytes.extend(peak.magnitude.to_le_bytes());
            bytes.extend(peak.bin.to_le_bytes());
            last = peak.pass;
        }
        contents.extend((0x6003_0040 + band as u32).to_le_bytes());
        contents.extend((bytes.len() as u32).to_le_bytes());
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        contents.extend(bytes);
    }

    let size = contents.len() as u32 + 8;
    let span = (samples as f64 + RATE as f64 * 0.24) as u32;
    let header =
        [0xcafe_2580, 0, size, 0x9411_9c00, 0, 0, 0, 3 << 27, 0, 0, span, (15 << 19) + 0x40000];
    let mut out: Vec<u8> = header.iter().flat_map(|n: &u32| n.to_le_bytes()).collect();
    out.extend(0x4000_0000u32.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(contents);
    let sum = crc32(&out[8..]);
    out[4..8].copy_from_slice(&sum.to_le_bytes());
    let packed = base64::engine::general_purpose::STANDARD.encode(out);
    format!("data:audio/vnd.shazam.sig;base64,{packed}")
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |mut crc: u32, byte| {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
        crc
    })
}

struct Fft {
    /// (cos, sin) for each butterfly of each stage, the stage of half-length `n` at `n..2n`.
    twiddles: Vec<(f64, f64)>,
}

impl Fft {
    fn new() -> Self {
        let mut twiddles = vec![(1.0, 0.0); SIZE];
        let mut half = 1;
        while half < SIZE {
            for k in 0..half {
                let (sin, cos) = (-PI * k as f64 / half as f64).sin_cos();
                twiddles[half + k] = (cos, sin);
            }
            half *= 2;
        }
        Self { twiddles }
    }

    fn power(&self, re: &mut [f64; SIZE]) -> [f64; BINS] {
        let mut im = [0.0; SIZE];
        let bits = SIZE.trailing_zeros();
        for i in 0..SIZE {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if i < j {
                re.swap(i, j);
            }
        }
        let mut half = 1;
        while half < SIZE {
            for start in (0..SIZE).step_by(half * 2) {
                for k in 0..half {
                    let (cos, sin) = self.twiddles[half + k];
                    let (a, b) = (start + k, start + k + half);
                    let odd = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                    (re[b], im[b]) = (re[a] - odd.0, im[a] - odd.1);
                    (re[a], im[a]) = (re[a] + odd.0, im[a] + odd.1);
                }
            }
            half *= 2;
        }
        let scale = 1.0 / f64::from(1 << 17);
        std::array::from_fn(|i| ((re[i] * re[i] + im[i] * im[i]) * scale).max(1e-10))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_out_like_everybody_elses_crc() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn a_tone_peaks_at_its_own_pitch() {
        let mut wave = [0.0; SIZE];
        for (i, s) in wave.iter_mut().enumerate() {
            *s = 1000.0 * (2.0 * PI * 1000.0 * i as f64 / RATE as f64).sin();
        }
        let power = Fft::new().power(&mut wave);
        let loudest = (0..BINS).max_by(|a, b| power[*a].total_cmp(&power[*b])).unwrap();
        assert_eq!(loudest, 1000 * SIZE / RATE);
    }

    #[test]
    fn silence_has_no_fingerprint_and_a_melody_does() {
        assert_eq!(of(&[0; RATE * 3]), None);
        let melody: Vec<i16> = (0..RATE * 4)
            .map(|i| {
                let pitch = [440.0, 660.0, 880.0, 1760.0][i / (RATE / 4) % 4];
                (8000.0 * (2.0 * PI * pitch * i as f64 / RATE as f64).sin()) as i16
            })
            .collect();
        let packed = of(&melody).unwrap();
        let raw = packed.strip_prefix("data:audio/vnd.shazam.sig;base64,").unwrap();
        let raw = base64::engine::general_purpose::STANDARD.decode(raw).unwrap();
        let word = |at: usize| u32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
        assert_eq!(word(0), 0xcafe_2580);
        assert_eq!(word(4), crc32(&raw[8..]));
        assert_eq!(word(8) as usize, raw.len() - 48);
    }
}
