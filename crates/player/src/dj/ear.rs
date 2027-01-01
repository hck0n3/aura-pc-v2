//! The beats of a song and the first of every bar, as a trained listener hears them: the small model
//! of «Beat This!» (Foscarin, Schlüter and Widmer, ISMIR 2024; code and weights MIT, see
//! THIRD-PARTY-NOTICES.md). What [`super::beats`] finds in the levels of a song is its stand-in.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use tract_linalg::multithread::{multithread_tract_scope, Executor};
use tract_onnx::prelude::*;

use super::beats::{self, Beat, Bend, Pulse};

static MODEL: &[u8] = include_bytes!("../../assets/beat-this-small.onnx");

/// What the model takes: this many frames, 20 ms apart, of this many bands each.
const FRAMES: usize = 750;
const MELS: usize = 128;
const FRAME_MS: f64 = 20.0;
/// Of a sound at 11 kHz, half of what the model was taught with: the window is as long in time, and
/// there is nothing in the bands above.
const RATE: f64 = 11_025.0;
const WINDOW: usize = 512;

/// Where the beats fall, in ms of a stretch, and how much each moment of it, [`FRAME_MS`] long, is
/// like the first of a bar: above 0 when more so than not.
pub(super) struct Heard {
    beats: Vec<f64>,
    ones: Vec<f32>,
    /// Where the first of `ones` is.
    ones_from_ms: f64,
}

fn model() -> Option<&'static Arc<TypedRunnableModel>> {
    static READY: OnceLock<Option<Arc<TypedRunnableModel>>> = OnceLock::new();
    let load = || {
        tract_onnx::onnx()
            .model_for_read(&mut &MODEL[..])?
            .with_input_fact(0, f32::fact([1, FRAMES, MELS]).into())?
            .into_optimized()?
            .into_runnable()
    };
    let ready = READY
        .get_or_init(|| load().inspect_err(|e| tracing::warn!(error = %e, "no trained ear")).ok());
    ready.as_ref()
}

/// Make the model ready, for the first time somebody waits for it.
pub(super) fn wake() {
    if let Err(e) = std::thread::Builder::new().name("dj-ear".into()).spawn(|| model().is_some()) {
        tracing::warn!(error = %e, "no thread for the trained ear");
    }
}

/// Those who listen soon share these: two songs at once, and the music goes on meanwhile.
fn threads() -> Executor {
    static POOL: OnceLock<Executor> = OnceLock::new();
    let many = || std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    POOL.get_or_init(|| Executor::multithread(many())).clone()
}

/// Listen to a stretch. `soon`: somebody waits for it, so with more than one thread. `None` when it
/// cannot be done here, or `cancel` was set meanwhile.
pub(super) fn listen(samples: &[i16], rate: f64, soon: bool, cancel: &AtomicBool) -> Option<Heard> {
    let mel = mel(samples, rate);
    // The last moment, when a whole number of parts ends just before it, is not worth one more.
    let whole = mel.len() / MELS;
    let frames =
        if whole % FRAMES < 5 { (whole / FRAMES * FRAMES).max(whole.min(FRAMES)) } else { whole };
    let model = model()?;
    let mut said: Vec<[f32; 2]> = Vec::with_capacity(frames);
    while said.len() < frames {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        // The last part looks back as far as it has to, to be whole.
        let from = said.len().min(frames.saturating_sub(FRAMES));
        // What is missing of a short one goes on as in a mirror: silence would throw it off.
        let there = (frames - from).min(FRAMES);
        let mirror = |n: usize| {
            let n = n % (2 * there);
            from + if n < there { n } else { 2 * there - 1 - n }
        };
        let part: Vec<f32> =
            (0..FRAMES).flat_map(|n| mel[mirror(n) * MELS..][..MELS].to_vec()).collect();
        let input = Tensor::from_shape(&[1, FRAMES, MELS], &part).ok()?;
        let run = || model.run(tvec!(input.into()));
        let out = if soon { multithread_tract_scope(threads(), run) } else { run() };
        let out = out.inspect_err(|e| tracing::warn!(error = %e, "the trained ear failed")).ok()?;
        let view = out[0].to_plain_array_view::<f32>().ok()?;
        let all = view.as_slice()?;
        let new = said.len() - from..there;
        said.extend(all[new.start * 2..new.end * 2].as_chunks().0.iter().copied());
    }
    let ones = said.iter().map(|s| s[1]).collect();
    Some(Heard { beats: beats_in(&said), ones, ones_from_ms: 0.0 })
}

/// Where a beat stands out in what the model says, between its frames.
fn beats_in(said: &[[f32; 2]]) -> Vec<f64> {
    const AROUND: usize = 3;
    let at = |i: usize| f64::from(said[i][0]);
    let mut found = Vec::new();
    for i in 1..said.len().saturating_sub(1) {
        let near = i.saturating_sub(AROUND)..(i + AROUND + 1).min(said.len());
        if at(i) > 0.0 && at(i) > at(i - 1) && near.into_iter().all(|n| at(n) <= at(i)) {
            let bend = at(i - 1) - 2.0 * at(i) + at(i + 1);
            let off = if bend < 0.0 { 0.5 * (at(i - 1) - at(i + 1)) / bend } else { 0.0 };
            found.push((i as f64 + off) * FRAME_MS);
        }
    }
    found
}

/// The tempo of a beat this long, in ms. A very slow one is counted at twice its beat, as the
/// levels of a song are: the first of its bars still is one.
fn bpm(beat: f64) -> f64 {
    let bpm = 60_000.0 / beat;
    if bpm < beats::MIN_BPM {
        2.0 * bpm
    } else {
        bpm
    }
}

impl Heard {
    /// What was heard from `from_ms` to `to_ms`, counted from there.
    pub fn part(&self, from_ms: f64, to_ms: f64) -> Self {
        let inside = self.beats.iter().filter(|ms| (from_ms..to_ms).contains(*ms));
        let frame = |ms: f64| {
            (((ms - self.ones_from_ms) / FRAME_MS).ceil().max(0.0) as usize).min(self.ones.len())
        };
        let (from, to) = (frame(from_ms), frame(to_ms));
        Self {
            beats: inside.map(|ms| ms - from_ms).collect(),
            ones: self.ones[from..to.max(from)].to_vec(),
            ones_from_ms: self.ones_from_ms + from as f64 * FRAME_MS - from_ms,
        }
    }

    /// The beat of the first of `spans`, in seconds, that keeps one; else that of all of the stretch,
    /// with how it moves. `hops` and `hop_ms`: of the levels that go with it.
    pub fn pulse(&self, spans: &[(f64, f64)], hops: usize, hop_ms: f64) -> Option<Pulse> {
        let steady = |&(from, to): &(f64, f64)| {
            let run = Run::of(&self.beats, from * 1_000.0, to * 1_000.0)?;
            let (beat, first) = run.steady()?;
            let (first, bar) = self.one(first, beat, (from * 1_000.0, to * 1_000.0), |ms| ms);
            Some(Pulse { beat: Beat { bpm: bpm(beat), first_beat_ms: first, bar }, bend: None })
        };
        spans.iter().find_map(steady).or_else(|| {
            let run = Run::of(&self.beats, 0.0, f64::MAX)?;
            let bend =
                Bend::of(&run.every().iter().map(|ms| ms / hop_ms).collect::<Vec<_>>(), hops)?;
            let (beat, first) = bend.beat(hop_ms);
            // Of the stretch made even.
            let end = hops as f64 * hop_ms;
            let (first, bar) = self.one(first, beat, (0.0, end), |ms| bend.real(ms, hop_ms));
            let beat = Beat { bpm: bpm(beat), first_beat_ms: first, bar };
            Some(Pulse { beat, bend: Some(bend) })
        })
    }

    /// The first beat of a stretch, and whether it is known to be the first of a bar: of every four
    /// beats in `span`, one is more like it than the other three on the whole, in a song that counts
    /// to four. `real`: where in the stretch a moment of the even beat is.
    fn one(
        &self,
        first: f64,
        beat: f64,
        span: (f64, f64),
        real: impl Fn(f64) -> f64,
    ) -> (f64, bool) {
        /// How much more.
        const CLEARLY: f64 = 0.6;
        /// No single beat says more than this.
        const MOST: f32 = 6.0;
        let first = first.rem_euclid(beat);
        let end = self.ones_from_ms + self.ones.len() as f64 * FRAME_MS;
        let mut like = Vec::new();
        for n in 0.. {
            let even = first + f64::from(n) * beat;
            if even > span.1.min(end) + beat {
                break;
            }
            let frame = ((real(even) - self.ones_from_ms) / FRAME_MS).round();
            if !(span.0..=span.1).contains(&even) || frame < 0.0 {
                continue;
            }
            // The model is off by a frame or two.
            let near = (frame as usize).saturating_sub(2)..frame as usize + 3;
            let Some(near) = self.ones.get(near.start..near.end.min(self.ones.len())) else {
                continue;
            };
            let most = near.iter().copied().fold(-MOST, f32::max).min(MOST);
            like.push((n as usize, f64::from(most)));
        }
        if like.len() < 12 {
            return (first, false);
        }
        // For every `count` beats: which, by how much over the next, and by how much over them all.
        let best = |count: usize| {
            let on = |of: usize| {
                let those = like.iter().filter(|(n, _)| n % count == of).map(|(_, like)| like);
                those.clone().sum::<f64>() / those.count() as f64
            };
            let mut all: Vec<(usize, f64)> = (0..count).map(|of| (of, on(of))).collect();
            all.sort_by(|a, b| b.1.total_cmp(&a.1));
            let mean = all.iter().map(|a| a.1).sum::<f64>() / count as f64;
            (all[0].0, all[0].1 - all[1].1, all[0].1 - mean)
        };
        let (one, over_next, in_four) = best(4);
        if over_next > CLEARLY && in_four > best(3).2 {
            (first + one as f64 * beat, true)
        } else {
            (first, false)
        }
    }
}

/// Beats in a row, each with how many of them it is after the first: some may have been missed.
struct Run {
    at: Vec<(i64, f64)>,
    /// Of those there were, how many kept the time of the others.
    kept: f64,
}

impl Run {
    fn of(beats: &[f64], from: f64, to: f64) -> Option<Self> {
        let beats: Vec<f64> = beats.iter().copied().filter(|b| (from..=to).contains(b)).collect();
        if beats.len() < 10 {
            return None;
        }
        // How far most of the ones next to each other are apart.
        let gaps: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
        let like = |g: f64| gaps.iter().copied().filter(move |x| (x / g - 1.0).abs() < 0.08);
        let most = gaps.iter().copied().max_by_key(|g| like(*g).count())?;
        let mut same: Vec<f64> = like(most).collect();
        same.sort_by(f64::total_cmp);
        let mut beat = same[same.len() / 2];
        if !(250.0..1_600.0).contains(&beat) {
            return None;
        }
        // From the middle out, each where the ones before it say, for a song that moves.
        let middle = beats.len() / 2;
        let mut at = vec![(0_i64, beats[middle])];
        for forward in [true, false] {
            let usual = beat;
            let mut last = (0_i64, beats[middle]);
            let rest: Vec<f64> = if forward {
                beats[middle + 1..].to_vec()
            } else {
                beats[..middle].iter().rev().copied().collect()
            };
            for b in rest {
                let n = (b - last.1) / beat;
                let whole = n.round();
                if whole != 0.0 && (n - whole).abs() < 0.18 + 0.02 * whole.abs() {
                    beat += 0.1 * ((b - last.1) / whole - beat);
                    last = (last.0 + whole as i64, b);
                    at.push(last);
                }
            }
            beat = usual;
        }
        at.sort_by_key(|a| a.0);
        let (first, last) = (at[0].0, at[at.len() - 1].0);
        at.iter_mut().for_each(|a| a.0 -= first);
        let kept = at.len() as f64 / beats.len() as f64;
        (at.len() as f64 >= 0.5 * (last - first) as f64 && kept >= 0.6).then_some(Self { at, kept })
    }

    /// How long a beat is and where the first falls, of a song that does not move.
    fn steady(&self) -> Option<(f64, f64)> {
        /// Off its place by this much on the whole, a beat was played by hand.
        const MOST_OFF_MS: f64 = 22.0;
        let mut at = self.at.clone();
        let mut line = beats::through(&at);
        for _ in 0..2 {
            let off = |a: &(i64, f64)| (a.1 - line.1 - a.0 as f64 * line.0).abs();
            let spread = (at.iter().map(|a| off(a).powi(2)).sum::<f64>() / at.len() as f64).sqrt();
            let most = (2.5 * spread).max(30.0);
            at = at.iter().copied().filter(|a| off(a) < most).collect();
            if at.len() < 8 {
                return None;
            }
            line = beats::through(&at);
        }
        let off = |a: &(i64, f64)| (a.1 - line.1 - a.0 as f64 * line.0).powi(2);
        let spread = (at.iter().map(off).sum::<f64>() / at.len() as f64).sqrt();
        let whole = at.len() as f64 >= 0.9 * self.at.len() as f64;
        (spread < MOST_OFF_MS && whole && self.kept >= 0.6).then_some(line)
    }

    /// Every beat, the missed ones where those around them say.
    fn every(&self) -> Vec<f64> {
        let mut all = vec![self.at[0].1];
        for w in self.at.windows(2) {
            let n = w[1].0 - w[0].0;
            all.extend((1..=n).map(|i| w[0].1 + (w[1].1 - w[0].1) * i as f64 / n as f64));
        }
        all
    }
}

/// How strong each of the bands the model knows is, every 20 ms.
fn mel(samples: &[i16], rate: f64) -> Vec<f32> {
    // Torch: a window of 1024 at 22050 Hz, as long as this one, divided by the root of its length.
    const SCALE: f64 = 2.0 / 32.0;
    let step = rate / RATE;
    let long = (samples.len() as f64 / step) as usize;
    // As if the sound went on backwards at both ends.
    let sample = |n: isize| -> f64 {
        let last = long as isize - 1;
        let n = if n < 0 {
            -n
        } else if n > last {
            2 * last - n
        } else {
            n
        }
        .clamp(0, last);
        let x = n as f64 * step;
        let i = (x as usize).min(samples.len() - 1);
        let (a, b) = (samples[i], samples[(i + 1).min(samples.len() - 1)]);
        (f64::from(a) + (f64::from(b) - f64::from(a)) * (x - i as f64)) / 32_768.0
    };
    if long < WINDOW {
        return Vec::new();
    }
    let window: Vec<f64> =
        (0..WINDOW).map(|i| 0.5 - 0.5 * (TAU * i as f64 / WINDOW as f64).cos()).collect();
    let bands = bands();
    let frames = (long as f64 / (RATE * FRAME_MS / 1_000.0)) as usize + 1;
    let mut out = Vec::with_capacity(frames * MELS);
    let (mut re, mut im) = (vec![0.0; WINDOW], vec![0.0; WINDOW]);
    for frame in 0..frames {
        let middle = (frame as f64 * RATE * FRAME_MS / 1_000.0).round() as isize;
        for i in 0..WINDOW {
            re[i] = window[i] * sample(middle - WINDOW as isize / 2 + i as isize);
            im[i] = 0.0;
        }
        fourier(&mut re, &mut im);
        for band in &bands {
            let sum: f64 = band
                .iter()
                .map(|(bin, part)| part * (re[*bin].powi(2) + im[*bin].powi(2)).sqrt() * SCALE)
                .sum();
            out.push((1_000.0 * sum).ln_1p() as f32);
        }
    }
    out
}

/// Slaney's bands from 30 to 11000 Hz, as torch makes them: triangles, not evened out.
fn bands() -> Vec<Vec<(usize, f64)>> {
    const PER_MEL: f64 = 200.0 / 3.0;
    let step = 6.4_f64.ln() / 27.0;
    let to_mel =
        |hz: f64| if hz < 1_000.0 { hz / PER_MEL } else { 15.0 + (hz / 1_000.0).ln() / step };
    let to_hz =
        |mel: f64| if mel < 15.0 { mel * PER_MEL } else { 1_000.0 * ((mel - 15.0) * step).exp() };
    let (low, high) = (to_mel(30.0), to_mel(11_000.0));
    let edge = |n: usize| to_hz(low + (high - low) * n as f64 / (MELS + 1) as f64);
    let hz = |bin: usize| bin as f64 * RATE / WINDOW as f64;
    (0..MELS)
        .map(|m| {
            let (from, top, to) = (edge(m), edge(m + 1), edge(m + 2));
            (0..=WINDOW / 2)
                .map(|bin| {
                    (bin, ((hz(bin) - from) / (top - from)).min((to - hz(bin)) / (to - top)))
                })
                .filter(|(_, part)| *part > 0.0)
                .collect()
        })
        .collect()
}

/// A Fourier transform in place, of a length that is a power of two.
fn fourier(re: &mut [f64], im: &mut [f64]) {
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
    let mut len = 2;
    while len <= n {
        for k in 0..len / 2 {
            let (sin, cos) = (-TAU * k as f64 / len as f64).sin_cos();
            for i in (k..n).step_by(len) {
                let o = i + len / 2;
                let (x, y) = (re[o] * cos - im[o] * sin, re[o] * sin + im[o] * cos);
                (re[o], im[o]) = (re[i] - x, im[i] - y);
                (re[i], im[i]) = (re[i] + x, im[i] + y);
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: f64 = 11_025.0;

    /// A song in four: a kick on every beat, a snare on the second and the fourth, hats between them
    /// and a bass note that changes on the first. Its beats fall where `at` says.
    fn song(secs: f64, at: impl Fn(usize) -> f64) -> Vec<i16> {
        let mut out = vec![0.0; (secs * HZ) as usize];
        let mut noise = 1_u64;
        let mut add = |from: f64, long: f64, sound: &mut dyn FnMut(f64) -> f64| {
            let start = (from * HZ) as usize;
            let end = ((from + long) * HZ) as usize;
            for (n, x) in out.iter_mut().enumerate().take(end).skip(start) {
                *x += sound((n - start) as f64 / HZ);
            }
        };
        for n in (0..).take_while(|n| at(n + 1) < secs) {
            let (beat, next) = (at(n), at(n + 1));
            let mut hiss = || {
                noise ^= noise << 13;
                noise ^= noise >> 7;
                noise ^= noise << 17;
                noise as f64 / u64::MAX as f64 - 0.5
            };
            add(beat, 0.15, &mut |t| 0.5 * (-30.0 * t).exp() * (TAU * 60.0 * t).sin());
            if n % 2 == 1 {
                add(beat, 0.12, &mut |t| 0.5 * (-25.0 * t).exp() * hiss());
            }
            add((beat + next) / 2.0, 0.04, &mut |t| 0.2 * (-80.0 * t).exp() * hiss());
            let note = [55.0, 73.4, 49.0, 65.4][n / 4 % 4];
            add(beat, next - beat, &mut |t| {
                [2.0, 4.0, 5.0, 6.0].iter().map(|h| 0.05 * (TAU * note * h * t).sin()).sum()
            });
        }
        out.into_iter().map(|x| (x * 20_000.0) as i16).collect()
    }

    #[test]
    fn a_trained_ear_hears_the_beat_and_the_one() {
        let heard =
            listen(&song(30.0, |n| 0.3 + 0.6 * n as f64), HZ, true, &AtomicBool::new(false))
                .unwrap();
        let pulse = heard.pulse(&[(0.0, f64::MAX)], 3_000, 10.0).unwrap();
        assert!(pulse.bend.is_none() && (pulse.beat.bpm - 100.0).abs() < 0.2, "{}", pulse.beat.bpm);
        assert!(pulse.beat.bar && (pulse.beat.first_beat_ms - 300.0).abs() < 30.0);
    }

    fn heard(beats: &[f64], ones: &[f64]) -> Heard {
        let mut like = vec![-4.0; 3_100];
        ones.iter().for_each(|ms| like[(ms / FRAME_MS).round() as usize] = 4.0);
        Heard { beats: beats.to_vec(), ones: like, ones_from_ms: 0.0 }
    }

    #[test]
    fn beats_that_were_missed_are_counted_all_the_same() {
        let mut beats: Vec<f64> = (0..60).map(|n| 200.0 + 500.0 * f64::from(n)).collect();
        let ones: Vec<f64> = beats.iter().copied().skip(2).step_by(4).collect();
        beats.remove(30);
        beats.remove(12);
        beats.insert(20, beats[20] - 210.0);
        let pulse = heard(&beats, &ones).pulse(&[(0.0, 30.0)], 3_000, 10.0).unwrap();
        assert!((pulse.beat.bpm - 120.0).abs() < 0.01 && pulse.beat.bar && pulse.bend.is_none());
        assert!((pulse.beat.first_beat_ms - 1_200.0).abs() < 1.0);
        // In three, no bar of the other song fits over its own.
        let three: Vec<f64> = (0..20).map(|n| 200.0 + 1_500.0 * f64::from(n)).collect();
        assert!(!heard(&beats, &three).pulse(&[(0.0, 30.0)], 3_000, 10.0).unwrap().beat.bar);
        // A very slow one is counted at twice its beat.
        let slow: Vec<f64> = (0..20).map(|n| 200.0 + 1_400.0 * f64::from(n)).collect();
        let ones: Vec<f64> = slow.iter().copied().skip(1).step_by(4).collect();
        let beat = heard(&slow, &ones).pulse(&[(0.0, 30.0)], 3_000, 10.0).unwrap().beat;
        assert!((beat.bpm - 60_000.0 / 700.0).abs() < 0.01 && beat.bar);
        assert!((beat.first_beat_ms - 1_600.0).abs() < 1.0);
        // Strokes that keep no time are no beat.
        let wild: Vec<f64> =
            (0..40).map(|n| 700.0 * f64::from(n) + 300.0 * f64::from(n * n % 7)).collect();
        assert!(heard(&wild, &[]).pulse(&[(0.0, 30.0)], 3_000, 10.0).is_none());
    }

    #[test]
    fn the_one_is_told_from_all_four_beats_and_not_only_from_the_clear_ones() {
        let beats: Vec<f64> = (0..60).map(|n| 200.0 + 500.0 * f64::from(n)).collect();
        let bar = |like: [f32; 4]| {
            let mut ones = vec![-5.0; 1_500];
            beats
                .iter()
                .enumerate()
                .for_each(|(n, ms)| ones[(ms / FRAME_MS) as usize] = like[n % 4]);
            let heard = Heard { beats: beats.clone(), ones, ones_from_ms: 0.0 };
            // What is left of a stretch is counted from where it was cut.
            let part = heard.part(1_010.0, 30_000.0).pulse(&[(0.0, 29.0)], 2_899, 10.0).unwrap();
            let beat = heard.pulse(&[(0.0, 30.0)], 3_000, 10.0).unwrap().beat;
            assert_eq!(part.beat.bar, beat.bar);
            let same = (part.beat.first_beat_ms + 1_010.0 - beat.first_beat_ms).rem_euclid(2_000.0);
            assert!(!beat.bar || !(1.0..1_999.0).contains(&same), "{same}");
            beat.bar.then_some(beat.first_beat_ms.round())
        };
        // No beat is clearly the first of a bar, and the third is the likeliest all the same.
        assert_eq!(bar([-3.0, -4.0, -0.5, -4.0]), Some(1_200.0));
        // Two that are as likely: nobody knows.
        assert_eq!(bar([2.0, -4.0, 1.8, -4.0]), None);
    }

    #[test]
    fn a_beat_that_moves_is_followed() {
        // It goes from 100 to 110 beats a minute.
        let mut beats = vec![400.0];
        while beats[beats.len() - 1] < 59_000.0 {
            let now = beats[beats.len() - 1];
            beats.push(now + 60_000.0 / (100.0 + now / 6_000.0));
        }
        let ones: Vec<f64> = beats.iter().copied().step_by(4).collect();
        let Pulse { beat, bend } = heard(&beats, &ones).pulse(&[(0.0, 60.0)], 6_000, 10.0).unwrap();
        let bend = bend.unwrap();
        assert!(beat.bar);
        for bar in 1..20 {
            let even = beat.first_beat_ms + f64::from(bar) * 4.0 * 60_000.0 / beat.bpm;
            assert!((bend.real(even, 10.0) - ones[bar as usize]).abs() < 12.0, "{bar}");
        }
        assert!((bend.bpm(beat.bpm, (45_000.0, 55_000.0), 10.0) - 108.3).abs() < 0.5);
    }
}
