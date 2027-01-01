//! The last mix, to be listened to again. mpv hands over no samples, so what is kept while it runs is
//! where each song was heard, how loud, and through which filters. Nothing more is done until the
//! user saves the diagnostics: then the two songs are opened again and put together from that, each
//! at the moments it was really at. What only the sound card knows, as a dropout, is not in it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use libmpv2::Mpv;

use super::position;

const RATE: usize = 44_100;
/// How much is heard before and after the mix, in seconds.
const AROUND: f64 = 8.0;
/// A reading of the position is some ms off: they are taken together this far on both sides.
const SMOOTH: f64 = 0.25;
/// A piece of sound, half of it over the next one.
const PIECE: usize = 2048;
const HOP: usize = PIECE / 2;
/// How far a song may be from where it was, in frames, before it is put right.
const SLACK: f64 = 130.0;
/// How far around it a seam that is not heard is looked for.
const SEEK: usize = 441;
/// The longest mix there is, with room to spare.
const MOST: f64 = 90.0;

/// At `at` seconds of the mix the song was heard at `pos`, `gain` loud.
#[derive(Debug, Clone, Copy)]
struct Point {
    at: f64,
    pos: f64,
    gain: f64,
}

#[derive(Debug, Clone)]
struct Side {
    url: String,
    headers: HashMap<String, String>,
    filters: String,
    points: Vec<Point>,
    /// Slowed down as a record is, its pitch with it.
    braked: bool,
}

/// The mix going on, or the last one.
#[derive(Debug, Clone)]
pub struct Tape {
    old: Side,
    new: Side,
    started: Instant,
}

impl Side {
    fn of(mpv: &Mpv) -> Option<Self> {
        let text = |name: &str| mpv.get_property::<String>(name).unwrap_or_default();
        let mut headers: HashMap<String, String> = text("http-header-fields")
            .split(',')
            .filter_map(|field| field.split_once(": "))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        for (name, property) in [("user-agent", "user-agent"), ("http-proxy", "http-proxy")] {
            headers.extend(Some((name.to_owned(), text(property))).filter(|(_, v)| !v.is_empty()));
        }
        let url = text("path");
        (!url.is_empty()).then(|| Self {
            url,
            headers,
            filters: text("af"),
            points: Vec::new(),
            braked: false,
        })
    }

    /// Where the song was at `at`, on the line through the readings around it.
    fn pos(&self, at: f64) -> f64 {
        let (first, last) = (self.points[0].at, self.points[self.points.len() - 1].at);
        let near = at.clamp(first, last);
        let from = self.points.partition_point(|p| p.at < near - SMOOTH);
        let to = self.points.partition_point(|p| p.at <= near + SMOOTH);
        let part = &self.points[from..to];
        let n = part.len() as f64;
        let (x, y) = part.iter().fold((0.0, 0.0), |(x, y), p| (x + p.at / n, y + p.pos / n));
        let (xx, xy) = part.iter().fold((0.0, 0.0), |(xx, xy), p| {
            (xx + (p.at - x).powi(2), xy + (p.at - x) * (p.pos - y))
        });
        y + if xx > 0.0 { xy / xx } else { 1.0 } * (at - x)
    }

    fn gain(&self, at: f64) -> f64 {
        let next = self.points.partition_point(|p| p.at <= at);
        match (next.checked_sub(1).map(|i| self.points[i]), self.points.get(next)) {
            (Some(a), Some(b)) => a.gain + (b.gain - a.gain) * (at - a.at) / (b.at - a.at),
            (Some(a), None) => a.gain,
            (None, Some(b)) => b.gain,
            (None, None) => 0.0,
        }
    }

    /// Adds what was heard of this song between `from` and `to` to `out`, which starts at `origin`.
    fn add(
        &self,
        out: &mut [[f32; 2]],
        origin: f64,
        (from, to): (f64, f64),
        scratch: &Path,
        cancel: &AtomicBool,
    ) -> anyhow::Result<()> {
        if self.points.len() < 2 || to <= from {
            return Ok(());
        }
        // Some more of it in front, for filters that remember.
        let start = (self.pos(from) - 1.0).max(0.0);
        let end = self.pos(to) + 0.5;
        let (url, filters) = (&self.url, &self.filters);
        let span = (start, end);
        let song = crate::decode::decode_span(url, scratch, &self.headers, cancel, span, filters)?;
        if song.len() < PIECE + 2 * SEEK {
            anyhow::bail!("too little of the song could be opened");
        }
        let rate = RATE as f64;
        let place = |at: f64| (self.pos(at) - start) * rate;
        let first = ((from - origin) * rate).max(0.0) as usize;
        let last = (((to - origin) * rate) as usize).min(out.len());
        if self.braked {
            for (i, out) in out.iter_mut().enumerate().take(last).skip(first) {
                let at = origin + i as f64 / rate;
                let x = place(at);
                let Some([a, b]) =
                    (x >= 0.0).then(|| song.get(x as usize..x as usize + 2)).flatten()
                else {
                    continue;
                };
                let (f, gain) = (x.fract() as f32, self.gain(at) as f32);
                (0..2).for_each(|c| out[c] += (a[c] + (b[c] - a[c]) * f) * gain);
            }
            return Ok(());
        }
        let most = (song.len() - PIECE) as f64;
        // Where the song goes on by itself after the last piece.
        let mut natural: Option<usize> = None;
        for at in (first..last).step_by(HOP) {
            let middle = origin + (at + HOP) as f64 / rate;
            let wanted = place(middle) - HOP as f64;
            let taken = match natural {
                _ if !(0.0..=most).contains(&wanted) => {
                    natural = None;
                    continue;
                }
                Some(on) if (on as f64 - wanted).abs() <= SLACK && on as f64 <= most => on,
                Some(on) if on as f64 <= most => alike(&song, on, wanted as usize),
                _ => wanted as usize,
            };
            // The first piece has none before it to rise over.
            let opens = natural.is_none();
            natural = Some(taken + HOP);
            for (i, frame) in song[taken..taken + PIECE].iter().enumerate() {
                let Some(out) = out.get_mut(at + i).filter(|_| at + i < last) else { break };
                let window = if opens && i < HOP {
                    1.0
                } else {
                    0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / PIECE as f64).cos()
                };
                let gain = (window * self.gain(origin + (at + i) as f64 / rate)) as f32;
                (0..2).for_each(|c| out[c] += frame[c] * gain);
            }
        }
        Ok(())
    }
}

/// The place near `wanted` whose sound follows best on what was just heard, which goes on at `on`.
fn alike(song: &[[f32; 2]], on: usize, wanted: usize) -> usize {
    let mono = |i: usize| song[i][0] + song[i][1];
    let score = |from: usize| {
        let (mut both, mut own) = (0.0, 1e-6);
        for i in (0..HOP).step_by(2) {
            let (a, b) = (mono(on + i), mono(from + i));
            both += a * b;
            own += b * b;
        }
        both / own.sqrt()
    };
    let from = wanted.saturating_sub(SEEK);
    let to = (wanted + SEEK).min(song.len() - PIECE);
    let best = (from..=to).step_by(3).map(|i| (score(i), i)).max_by(|a, b| a.0.total_cmp(&b.0));
    best.map_or(wanted, |(_, i)| i)
}

impl Tape {
    /// Both songs of a mix that begins now.
    pub(super) fn new(old: &Mpv, new: &Mpv) -> Option<Self> {
        Some(Self { old: Side::of(old)?, new: Side::of(new)?, started: Instant::now() })
    }

    /// Called at every step of the mix, with how loud each song is.
    pub(super) fn heard(&mut self, (old, new): (&Mpv, &Mpv), gains: (f64, f64), braked: bool) {
        self.old.braked |= braked;
        for (side, mpv, gain) in [(&mut self.old, old, gains.0), (&mut self.new, new, gains.1)] {
            let Some(pos) = position(mpv) else { continue };
            let at = self.started.elapsed().as_secs_f64();
            if at < MOST && side.points.last().is_none_or(|p| at > p.at) {
                side.points.push(Point { at, pos, gain });
            }
        }
    }

    /// Whether a mix still needs this file.
    pub(super) fn uses(&self, name: &str) -> bool {
        [&self.old, &self.new].iter().any(|side| side.filters.contains(name))
    }

    /// Writes the mix to `out` as it was heard. Both songs are opened again for it. Answers how many
    /// seconds it lasts.
    pub fn save(&self, out: &Path, scratch: &Path, cancel: &AtomicBool) -> anyhow::Result<f64> {
        let (Some(begin), Some(over), Some(enters), Some(end)) = (
            self.old.points.first(),
            self.old.points.last(),
            self.new.points.first(),
            self.new.points.last(),
        ) else {
            anyhow::bail!("nothing was heard of one of the songs");
        };
        let from = begin.at - AROUND.min((begin.pos - 0.05).max(0.0));
        let to = end.at.max(over.at) + AROUND.min(self.started.elapsed().as_secs_f64() - end.at);
        let mut sound = vec![[0f32; 2]; ((to - from) * RATE as f64) as usize];
        self.old.add(&mut sound, from, (from, over.at), scratch, cancel)?;
        self.new.add(&mut sound, from, (enters.at, to), scratch, cancel)?;
        std::fs::write(out, wav(&sound))?;
        Ok(to - from)
    }
}

fn wav(sound: &[[f32; 2]]) -> Vec<u8> {
    let (size, rate) = (sound.len() as u32 * 4, RATE as u32);
    let mut out = Vec::with_capacity(44 + size as usize);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 2].map(u16::to_le_bytes).concat());
    out.extend([rate, rate * 4].map(u32::to_le_bytes).concat());
    out.extend([4u16, 16].map(u16::to_le_bytes).concat());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(sound.iter().flatten().flat_map(|x| ((x * 32_767.0) as i16).to_le_bytes()));
    out
}
