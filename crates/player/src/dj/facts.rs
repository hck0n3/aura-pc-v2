//! What a song's own sound says about where and how to mix it. Port of `DjAudioProbe.kt`,
//! `DjEdgeAnalysis.kt` and `FadeOutTracker.kt` from Aura for Android, which measure while a song
//! plays; here its two ends are read apart from the player, so the first mix already knows them.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::beats::{self, Beat, Bend, Pulse};
use super::ear::{self, Heard};
use super::rhythm::{self, Figure};
use super::sections::{self, Edge};
use super::tropical;

const HOP_SECS: f64 = 0.01;
const INTRO_SECS: f64 = 30.0;
const END_SECS: f64 = 60.0;
/// Of each end, for DJ Pro.
const PRO_SECS: f64 = 90.0;
/// About -72 dBFS: below it a sample is digital silence or dither, never music.
const DIGITAL_SILENCE: f64 = 8.0 / 32_768.0;
const BEAT_BAND_HZ: f64 = 150.0;
const HIGH_BAND_HZ: f64 = 2_000.0;
const FLOOR_DB: f32 = -100.0;
const SILENCE_DB: f32 = -70.0;
const BODY_PERCENTILE: f64 = 0.8;
const TAIL_BELOW_BODY_DB: f32 = 30.0;
const MIN_AUDIBLE_HOPS: usize = 500;

/// Milliseconds and beats per minute. `None` is not measured, or not there.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Facts {
    /// Digital silence before the first sound.
    pub lead_ms: Option<f64>,
    /// Where a long soft start gives way to the full song.
    pub loud_ms: Option<f64>,
    /// From the last of the music to the end of the file.
    pub tail_ms: Option<f64>,
    /// It stops dead, instead of fading or ringing out.
    pub hard_ending: bool,
    /// How long before the end of the file a mastered fade-out is under way.
    pub fade_out_ms: Option<f64>,
    /// How long before the end of the file its music was last whole, when from there on it only
    /// goes down, little by little: a mix that waited for its end would find next to nothing left.
    pub falls_ms: Option<f64>,
    pub intro: Option<Grid>,
    pub ending: Option<Grid>,
    /// Only measured for DJ Pro, which reads more of the song.
    pub pro: Option<Pro>,
}

/// Where DJ Pro leaves a song and where it comes into one.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pro {
    /// The beat near the end. Its `beat_ms`, before the end of the file, is where a phrase ends.
    /// Without `bar`, here and in `enter`, only its tempo is known, that of the other end.
    pub exit: Option<Grid>,
    /// How long before the end of the file the music is still whole.
    pub solid_ms: f64,
    /// The beat around `takeoff_ms`, which is on the first of a bar of it.
    pub enter: Option<Grid>,
    /// Where a strong part of the song begins, from its start.
    pub takeoff_ms: f64,
    /// What its drums draw from `takeoff_ms` on, and before it is left.
    pub takes: Option<Figure>,
    pub leaves: Option<Figure>,
    /// How much it is heard as tropical music, 0 to 1.
    pub tropical: Option<f64>,
    /// How loud it is heard from `takeoff_ms` on, and before it is left, as [`loudness`] tells it.
    pub came_db: Option<f64>,
    pub left_db: Option<f64>,
}

/// A steady beat: one falls at `beat_ms`, after the start of the song for its intro and before the
/// end of the file for its ending. With `bar`, that beat is the first of a bar. With `bent`, the song
/// speeds up and slows down, and this is its beat only around there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub bpm: f64,
    pub beat_ms: f64,
    pub bar: bool,
    pub bent: bool,
}

/// Of what is kept: a song measured in an older way is measured again.
const VERSION: &str = "6";
/// Of what DJ Pro adds to it, which comes last.
const PRO: &str = "pro6";

impl Facts {
    /// One line for the app to keep.
    pub fn encode(&self) -> String {
        let num = |v: Option<f64>| v.map_or("-".to_owned(), |v| format!("{v:.1}"));
        let grid = |g: Option<Grid>| {
            g.map_or("-".to_owned(), |g| {
                let (bar, bent) = (u8::from(g.bar), u8::from(g.bent));
                format!("{:.3}/{:.1}/{bar}/{bent}", g.bpm, g.beat_ms)
            })
        };
        [
            VERSION.to_owned(),
            num(self.lead_ms),
            num(self.loud_ms),
            num(self.tail_ms),
            u8::from(self.hard_ending).to_string(),
            num(self.fade_out_ms),
            num(self.falls_ms),
            grid(self.intro),
            grid(self.ending),
        ]
        .into_iter()
        .chain(self.pro.map(|p| {
            let (solid, takeoff) = (num(Some(p.solid_ms)), num(Some(p.takeoff_ms)));
            let figure = |f: Option<Figure>| f.map_or("-".to_owned(), |f| f.encode());
            let (takes, leaves) = (figure(p.takes), figure(p.leaves));
            let tropical = p.tropical.map_or("-".to_owned(), |t| format!("{t:.3}"));
            let (exit, enter) = (grid(p.exit), grid(p.enter));
            let (came, left) = (num(p.came_db), num(p.left_db));
            let ends = format!("{exit};{solid};{enter};{takeoff};{takes};{leaves}");
            format!("{PRO};{ends};{tropical};{came};{left}")
        }))
        .collect::<Vec<_>>()
        .join(",")
    }

    pub fn decode(row: &str) -> Option<Self> {
        let (row, pro) = match row.split_once(&format!(",{PRO};")) {
            Some((row, pro)) => (row, Some(pro)),
            None => (row, None),
        };
        let parts: Vec<&str> = row.split(',').collect();
        let [version, lead, loud, tail, hard, fade, falls, intro, ending] = parts[..] else {
            return None;
        };
        let num = |v: &str| v.parse::<f64>().ok().filter(|v| v.is_finite());
        let grid = |v: &str| {
            let mut g = v.split('/');
            let (bpm, beat_ms) = (num(g.next()?)?, num(g.next()?)?);
            let (bar, bent) = (g.next() == Some("1"), g.next() == Some("1"));
            (bpm > 0.0).then_some(Grid { bpm, beat_ms, bar, bent })
        };
        let pro = pro.and_then(|pro| {
            let mut parts = pro.split(';');
            let (exit, solid) = (parts.next()?, num(parts.next()?)?);
            let (enter, takeoff) = (parts.next()?, num(parts.next()?)?);
            Some(Pro {
                exit: grid(exit),
                solid_ms: solid,
                enter: grid(enter),
                takeoff_ms: takeoff,
                takes: Figure::decode(parts.next()?),
                leaves: Figure::decode(parts.next()?),
                tropical: num(parts.next()?),
                came_db: num(parts.next()?),
                left_db: num(parts.next()?),
            })
        });
        (version == VERSION).then(|| Self {
            lead_ms: num(lead),
            loud_ms: num(loud),
            tail_ms: num(tail),
            hard_ending: hard == "1",
            fade_out_ms: num(fade),
            falls_ms: num(falls),
            intro: grid(intro),
            ending: grid(ending),
            pro,
        })
    }
}

/// Read both ends of a song and measure them. Blocks for as long as the download of a minute and a
/// half of audio takes (three with `pro`); what is playing is not touched. `scratch` is written and
/// removed again.
pub fn measure(
    url: &str,
    headers: &HashMap<String, String>,
    scratch: &Path,
    cancel: &AtomicBool,
    pro: bool,
) -> anyhow::Result<Facts> {
    let edge = |secs, from_end| crate::decode_edge(url, scratch, headers, cancel, secs, from_end);
    let rate = f64::from(crate::EDGE_RATE);
    let hear = |part: &[i16]| ear::listen(part, rate, false, cancel);
    if !pro {
        let (intro, ending) = (edge(INTRO_SECS, false)?, edge(END_SECS, true)?);
        let heard = [hear(&intro), hear(&ending)];
        anyhow::ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
        return Ok(of_samples(&intro, &ending, rate, heard));
    }
    let (intro, ending) = (edge(PRO_SECS, false)?, edge(PRO_SECS, true)?);
    let part = |secs: f64| (secs * rate) as usize;
    let first = intro.len().min(part(INTRO_SECS));
    let last = ending.len().saturating_sub(part(END_SECS));
    let (start, end) = (hear(&intro), hear(&ending));
    anyhow::ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
    let ms = |samples: usize| samples as f64 * 1000.0 / rate;
    let parts = [
        start.as_ref().map(|h| h.part(0.0, ms(first))),
        end.as_ref().map(|h| h.part(ms(last), ms(ending.len()))),
    ];
    let ends = of_samples(&intro[..first], &ending[last..], rate, parts);
    let pro = of_pro(&intro, &ending, rate, [start, end])
        .map(|pro| Pro { tropical: tropical::listen([&intro, &ending], rate, cancel), ..pro });
    anyhow::ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
    Ok(Facts { pro, ..ends })
}

/// How much of a song is heard to find its beat there, in seconds.
pub(super) const AROUND: f64 = 15.0;

/// The beat of a song near one place, from [`AROUND`] seconds of it that begin at `start`. `first`
/// gets what its levels say, at once, for when there is no time for who knows better.
pub(super) fn around(
    url: &str,
    headers: &HashMap<String, String>,
    scratch: &Path,
    cancel: &AtomicBool,
    (start, near): (f64, f64),
    first: impl FnOnce(super::plan::Pulse),
) -> Option<super::plan::Pulse> {
    let heard = crate::decode::decode_around(url, scratch, headers, cancel, start, AROUND);
    let heard = heard.inspect_err(|e| tracing::debug!(error = %e, "could not listen")).ok()?;
    let rate = f64::from(crate::EDGE_RATE);
    let hops = Hops::of(&heard, rate);
    let rough = hops.near(start, near, (&heard, rate));
    if let Some(rough) = rough {
        first(rough);
    }
    match ear::listen(&heard, rate, true, cancel) {
        Some(ear) => hops.heard(Some(ear)).near(start, near, (&heard, rate)),
        None => rough,
    }
}

/// With this much of a start, in seconds, its rhythm is known to have begun.
pub(super) const ENTRANCE_LEAST: f64 = 60.0;

/// Where in a song, in seconds, a strong part begins once its rhythm has, from its first minute and a
/// half and only from its levels: somebody waits for it. With how loud it is there.
pub(super) fn entrance(
    url: &str,
    headers: &HashMap<String, String>,
    scratch: &Path,
    cancel: &AtomicBool,
) -> Option<(f64, Option<f64>)> {
    let intro = crate::decode_edge(url, scratch, headers, cancel, PRO_SECS, false);
    let intro = intro.inspect_err(|e| tracing::debug!(error = %e, "could not listen")).ok()?;
    let rate = f64::from(crate::EDGE_RATE);
    if (intro.len() as f64) < (ENTRANCE_LEAST - 1.0) * rate {
        return None;
    }
    let start = Hops::of(&intro, rate);
    let enter = start.beat(&ENTER_SPANS);
    let (start, bend) = start.made_even(enter.as_ref());
    let first = Edge { bend, ..start.edge(&intro, rate) };
    let beat = enter.as_ref().map(|p| first.count(&p.beat));
    let ms = sections::takeoff(&first, beat.as_ref())?;
    let secs = first.bend.map_or(ms, |b| b.real(ms, first.hop_ms)) / 1000.0;
    Some((secs, loudness(&intro, rate, secs)))
}

/// This much of a song, in seconds, says how loud it is there, and the least that does.
const LOUD_SECS: f64 = 20.0;
const LOUD_LEAST: f64 = 8.0;

/// How loud a song is heard from `from` seconds on, in LUFS: its power, weighted as an ear does (ITU-R
/// BS.1770). Of one channel, which is enough to tell one song from another.
fn loudness(samples: &[i16], rate: f64, from: f64) -> Option<f64> {
    let at = |secs: f64| ((secs.max(0.0) * rate) as usize).min(samples.len());
    let part = &samples[at(from)..at(from + LOUD_SECS)];
    if (part.len() as f64) < LOUD_LEAST * rate {
        return None;
    }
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
    let mut power = 0.0;
    for sample in part {
        let mut x = f64::from(*sample) / 32_768.0;
        for ([b0, b1, b2, a1, a2], z) in [head, low].into_iter().zip(&mut kept) {
            let y = b0 * x + z[0];
            *z = [b1 * x - a1 * y + z[1], b2 * x - a2 * y];
            x = y;
        }
        power += x * x;
    }
    // Both channels sound alike.
    let power = 2.0 * power / part.len() as f64;
    (power > 1e-7).then(|| 10.0 * power.log10() - 0.691)
}

/// Where in the start of a song its beat is looked for, in seconds: one that is played with, or that
/// stops for a moment, only keeps it for a while.
const ENTER_SPANS: [(f64, f64); 4] = [(15.0, 90.0), (30.0, 75.0), (45.0, 85.0), (20.0, 60.0)];

/// Both ends as DJ Pro looks at them. `None` for a song too short to leave either out.
fn of_pro(intro: &[i16], ending: &[i16], rate: f64, heard: [Option<Heard>; 2]) -> Option<Pro> {
    let secs = |samples: &[i16]| samples.len() as f64 / rate;
    if secs(intro) < PRO_SECS - 1.0 || secs(ending) < PRO_SECS - 1.0 {
        return None;
    }
    // As in `of_samples`: what comes out can stop short of the end.
    let end_ms =
        if (secs(ending) - PRO_SECS).abs() < 0.1 { PRO_SECS } else { secs(ending) } * 1000.0;
    let [first, last] = heard;
    let (start, end) = (Hops::of(intro, rate).heard(first), Hops::of(ending, rate).heard(last));
    let enter = start.beat(&ENTER_SPANS);
    let exit = end.beat(&[(0.0, 90.0), (30.0, 90.0), (45.0, 85.0), (30.0, 70.0)]);
    // One played by hand is looked at as if its beat had never moved.
    let (start, came_bend) = start.made_even(enter.as_ref());
    let (end, left_bend) = end.made_even(exit.as_ref());
    let first = Edge { bend: came_bend, ..start.edge(intro, rate) };
    let last = Edge { bend: left_bend, ..end.edge(ending, rate) };
    let (mut enter, mut exit) =
        (enter.as_ref().map(|p| first.count(&p.beat)), exit.as_ref().map(|p| last.count(&p.beat)));
    if let (Some(a), Some(b)) = (&enter, &exit) {
        if beats::clash(a.bpm, b.bpm) {
            // The clearer one is right, when the other end keeps it.
            let strength = |edge: &Edge, bpm| beats::strength(edge.bands, edge.hop_ms, bpm);
            if strength(&first, a.bpm) >= strength(&last, b.bpm) {
                exit = exit.filter(|_| !beats::keeps(last.bands, last.hop_ms, a.bpm));
            } else {
                enter = enter.filter(|_| !beats::keeps(first.bands, first.hop_ms, b.bpm));
            }
        }
    }
    let takeoff_ms = sections::takeoff(&first, enter.as_ref())?;
    let (solid_ms, phrase_ms) = sections::exit(&last, exit.as_ref())?;
    // An end without a clear beat may still keep the tempo of the other one, which then says where
    // it falls.
    let kept = |edge: &Edge, other: &Option<Beat>| {
        let bpm = other.as_ref()?.bpm;
        let kept = beats::keeps(edge.bands, edge.hop_ms, bpm);
        kept.then_some(Grid { bpm, beat_ms: 0.0, bar: false, bent: false })
    };
    // The tempo where the songs are together.
    let bpm = |edge: &Edge, bpm: f64, at: f64| {
        edge.bend.map_or(bpm, |b| b.bpm(bpm, (at - HALF_MIX_MS, at + HALF_MIX_MS), edge.hop_ms))
    };
    let real = |edge: &Edge, ms: f64| edge.bend.map_or(ms, |b| b.real(ms, edge.hop_ms));
    let left = exit.as_ref().zip(phrase_ms).map(|(b, ms)| Grid {
        bpm: bpm(&last, b.bpm, ms),
        beat_ms: end_ms - real(&last, ms),
        bar: true,
        bent: last.bend.is_some(),
    });
    let came = enter.as_ref().map(|b| Grid {
        bpm: bpm(&first, b.bpm, takeoff_ms),
        beat_ms: real(&first, takeoff_ms),
        bar: true,
        bent: first.bend.is_some(),
    });
    // Four of them in a beat, `bars` bars after the first of one.
    let figure = |edge: &Edge, beat: &Beat, ms: f64, bars: f64| {
        let step = 15_000.0 / beat.bpm;
        let at = |n: usize| real(edge, ms + (16.0 * bars + n as f64) * step) / 1000.0;
        Figure::of(edge.samples, rate, at)
    };
    let takes = enter.as_ref().and_then(|b| figure(&first, b, takeoff_ms, 0.0));
    let leaves = exit.as_ref().zip(phrase_ms);
    let leaves = leaves.and_then(|(b, ms)| figure(&last, b, ms, -(rhythm::BARS as f64)));
    let (takeoff_ms, solid_ms) = (real(&first, takeoff_ms), real(&last, solid_ms));
    Some(Pro {
        exit: left.or_else(|| kept(&last, &enter)),
        solid_ms: (end_ms - solid_ms).max(0.0),
        enter: came.or_else(|| kept(&first, &exit)),
        takeoff_ms,
        takes,
        leaves,
        tropical: None,
        came_db: loudness(intro, rate, takeoff_ms / 1000.0),
        left_db: loudness(ending, rate, solid_ms / 1000.0 - LOUD_SECS),
    })
}

fn of_samples(intro: &[i16], ending: &[i16], rate: f64, heard: [Option<Heard>; 2]) -> Facts {
    let [first, last] = heard;
    let (start, end) = (Hops::of(intro, rate).heard(first), Hops::of(ending, rate).heard(last));
    let lead = intro.iter().position(|s| f64::from(*s).abs() / 32_768.0 > DIGITAL_SILENCE);
    let hops_ms = end.level.len() as f64 * end.hop_ms;
    // It was read from exactly this long before the end of the file, as the player counts it. What
    // comes out can stop short of that end, by 7 ms in an Opus file.
    let read_ms = ending.len() as f64 * 1000.0 / rate;
    let whole_ms = END_SECS * 1000.0;
    let end_ms = if (read_ms - whole_ms).abs() < 100.0 { whole_ms } else { read_ms };
    let rest_ms = end_ms - hops_ms;
    let body = body_db(&end.level);
    Facts {
        lead_ms: lead.map(|n| n as f64 * 1000.0 / rate),
        loud_ms: loud_start(&start.level).map(|hop| hop as f64 * start.hop_ms),
        tail_ms: body.map(|b| (tail_hops(&end.level, b) as f64 * end.hop_ms + rest_ms).max(0.0)),
        hard_ending: body.is_some_and(|b| hard_ending(&end.level, b)),
        fade_out_ms: fade_out(&end.level).map(|hop| hops_ms - hop as f64 * end.hop_ms + rest_ms),
        falls_ms: body
            .and_then(|b| falls(&end.level, b))
            .map(|hop| hops_ms - hop as f64 * end.hop_ms + rest_ms),
        intro: start.beat(&[WHOLE]).map(|p| match &p.bend {
            None => Grid {
                bpm: p.beat.bpm,
                beat_ms: p.beat.first_beat_ms,
                bar: p.beat.bar,
                bent: false,
            },
            Some(bend) => {
                let from = p.beat.first_beat_ms;
                Grid {
                    bpm: bend.bpm(p.beat.bpm, (from, from + 2.0 * HALF_MIX_MS), start.hop_ms),
                    beat_ms: bend.real(from, start.hop_ms),
                    bar: p.beat.bar,
                    bent: true,
                }
            }
        }),
        ending: end.beat(&[WHOLE]).map(|p| match &p.bend {
            None => Grid {
                bpm: p.beat.bpm,
                beat_ms: last_beat_before_end(&p.beat, hops_ms, rest_ms),
                bar: p.beat.bar,
                bent: false,
            },
            Some(bend) => {
                // Told where it is mixed: at the last of its music, or before, when it goes down by
                // itself and is left sooner.
                let tail = body.map_or(0.0, |b| tail_hops(&end.level, b) as f64 * end.hop_ms);
                let music = hops_ms - tail;
                let falls = body.and_then(|b| falls(&end.level, b));
                let left = falls.map_or(music, |hop| hop as f64 * end.hop_ms + LEFT_AFTER_MS);
                let until = left.max(music - super::plan::FALLS_MOST * 1000.0).min(music);
                let last = until - last_beat_before_end(&p.beat, until, 0.0);
                Grid {
                    bpm: bend.bpm(p.beat.bpm, (until - 2.0 * HALF_MIX_MS, until), end.hop_ms),
                    beat_ms: hops_ms + rest_ms - bend.real(last, end.hop_ms),
                    bar: p.beat.bar,
                    bent: true,
                }
            }
        }),
        pro: None,
    }
}

fn last_beat_before_end(beat: &Beat, hops_ms: f64, rest_ms: f64) -> f64 {
    let step = 60_000.0 / beat.bpm * if beat.bar { 4.0 } else { 1.0 };
    let last = beat.first_beat_ms + ((hops_ms - beat.first_beat_ms) / step).floor() * step;
    hops_ms + rest_ms - last
}

/// All of a stretch, as a span in seconds.
const WHOLE: (f64, f64) = (0.0, f64::MAX);
/// Half of a mix, about: the tempo of a song played by hand is that of where it is mixed.
const HALF_MIX_MS: f64 = 8_000.0;
/// How long after a song starts to go down by itself its mix is over, about.
const LEFT_AFTER_MS: f64 = (1.0 - super::plan::FALLS_AT) * 2.0 * HALF_MIX_MS;

/// The level, the bass level and that of the highs of every hundredth of a second, in dBFS.
struct Hops {
    level: Vec<f32>,
    bass: Vec<f32>,
    high: Vec<f32>,
    hop_ms: f64,
    /// Its beats, when somebody who knows listened to it.
    heard: Option<Heard>,
}

impl Hops {
    fn of(samples: &[i16], rate: f64) -> Self {
        let size = ((rate * HOP_SECS) as usize).max(1);
        let one_pole = |hz: f64| 1.0 - (-std::f64::consts::TAU * hz / rate).exp();
        let (k, k_high) = (one_pole(BEAT_BAND_HZ), one_pole(HIGH_BAND_HZ));
        let db = |energy: f64| {
            let mean = energy / size as f64;
            if mean > 1e-10 {
                (10.0 * mean.log10()) as f32
            } else {
                FLOOR_DB
            }
        };
        let (mut low, mut under) = (0.0, 0.0);
        let (mut level, mut bass, mut high) = (Vec::new(), Vec::new(), Vec::new());
        for hop in samples.chunks_exact(size) {
            let (mut all, mut deep, mut bright) = (0.0, 0.0, 0.0);
            for s in hop {
                let x = f64::from(*s) / 32_768.0;
                low += k * (x - low);
                all += x * x;
                deep += low * low;
                under += k_high * (x - under);
                bright += (x - under) * (x - under);
            }
            level.push(db(all));
            bass.push(db(deep));
            high.push(db(bright));
        }
        Self { level, bass, high, hop_ms: size as f64 * 1000.0 / rate, heard: None }
    }

    fn heard(self, heard: Option<Heard>) -> Self {
        Self { heard, ..self }
    }

    fn edge<'a>(&'a self, samples: &'a [i16], rate: f64) -> Edge<'a> {
        let bands = [&self.level[..], &self.bass, &self.high];
        Edge { samples, rate, bands, hop_ms: self.hop_ms, bend: None }
    }

    /// The beat of this stretch, which begins at `start`, with the one that falls closest to `near`, and
    /// what its drums draw from there on.
    fn near(
        &self,
        start: f64,
        near: f64,
        (samples, rate): (&[i16], f64),
    ) -> Option<super::plan::Pulse> {
        let Pulse { beat, bend } = self.beat(&[WHOLE])?;
        let near = (near - start) * 1000.0;
        let step = 60_000.0 / beat.bpm * if beat.bar { 4.0 } else { 1.0 };
        let last = ((self.level.len() as f64 * self.hop_ms - beat.first_beat_ms) / step).floor();
        let at = |n: f64| {
            let even = beat.first_beat_ms + n * step;
            bend.as_ref().map_or(even, |b| b.real(even, self.hop_ms))
        };
        let closest = (0..=last.max(0.0) as u32)
            .map(|n| at(f64::from(n)))
            .min_by(|a, b| (a - near).abs().total_cmp(&(b - near).abs()))?;
        let span = (near - HALF_MIX_MS, near + HALF_MIX_MS);
        let bpm = bend.as_ref().map_or(beat.bpm, |b| b.bpm(beat.bpm, span, self.hop_ms));
        let drums = || {
            // One that moves is not told by a straight bar.
            let first = bend.is_none().then(|| closest.rem_euclid(4.0 * 60_000.0 / beat.bpm))?;
            Figure::of(samples, rate, |n| (first + n as f64 * 15_000.0 / beat.bpm) / 1000.0)
        };
        Some(super::plan::Pulse {
            anchor: start + closest / 1000.0,
            beat: 60.0 / bpm,
            bar: beat.bar,
            figure: drums(),
        })
    }

    /// The beat of the first of `spans`, in seconds, that has one. One that slows down and speeds
    /// up is followed, when that tells it clearly better.
    fn beat(&self, spans: &[(f64, f64)]) -> Option<Pulse> {
        if let Some(heard) = &self.heard {
            return heard.pulse(spans, self.level.len(), self.hop_ms);
        }
        /// A beat that never moves stands out this much more at most, for being followed.
        const BETTER: f64 = 1.3;
        let find = |h: &Hops, (from, to): (f64, f64)| {
            let hop = |secs: f64| ((secs * 1000.0 / h.hop_ms) as usize).min(h.level.len());
            let (from, to) = (hop(from), hop(to));
            let part = [&h.bass, &h.level, &h.high].map(|band| &band[from..to]);
            let beat = beats::analyse(part[0], [part[1], part[2]], h.hop_ms)?;
            Some(Beat { first_beat_ms: beat.first_beat_ms + from as f64 * h.hop_ms, ..beat })
        };
        let strength = |h: &Hops, bpm| beats::strength([&h.level, &h.bass, &h.high], h.hop_ms, bpm);
        let steady = spans.iter().find_map(|span| find(self, *span));
        let bent = Bend::follow([&self.level, &self.bass, &self.high], self.hop_ms).and_then(|b| {
            let even = self.even(&b);
            let beat = find(&even, spans[0])?;
            let least = steady.as_ref().map_or(0.0, |steady| BETTER * strength(self, steady.bpm));
            (strength(&even, beat.bpm) >= least).then_some(Pulse { beat, bend: Some(b) })
        });
        bent.or(steady.map(|beat| Pulse { beat, bend: None }))
    }

    fn even(&self, bend: &Bend) -> Self {
        let [level, bass, high] = [&self.level, &self.bass, &self.high].map(|b| bend.even(b));
        Self { level, bass, high, hop_ms: self.hop_ms, heard: None }
    }

    fn made_even(self, pulse: Option<&Pulse>) -> (Self, Option<&Bend>) {
        let bend = pulse.and_then(|p| p.bend.as_ref());
        (bend.map(|b| self.even(b)).unwrap_or(self), bend)
    }
}

/// The hop at which a start that was soft all along becomes the full song, and stays so for four
/// seconds: 5 dB over all that came before it, and 3 over its loudest two seconds.
fn loud_start(levels: &[f32]) -> Option<usize> {
    const BLOCK: usize = 50;
    const SOFT: usize = 16;
    const FULL: usize = 8;
    const TWO_SECS: usize = 4;
    let db = |hops: &[f32]| {
        let power: f64 = hops.iter().map(|db| 10f64.powf(f64::from(*db) / 10.0)).sum();
        10.0 * (power / hops.len() as f64).log10()
    };
    let part = |from: usize, to: usize| &levels[from * BLOCK..to * BLOCK];
    let blocks = levels.len() / BLOCK;
    let first = (0..blocks).find(|b| db(part(*b, b + 1)) > f64::from(SILENCE_DB))?;
    let rise = |b: usize| {
        let full = db(part(b, b + FULL));
        let loudest = (first..=b - TWO_SECS)
            .map(|from| db(part(from, from + TWO_SECS)))
            .fold(f64::MIN, f64::max);
        let rise = full - db(part(first, b));
        (rise >= 5.0 && loudest <= full - 3.0).then_some((b, rise))
    };
    (first + SOFT..(blocks + 1).saturating_sub(FULL))
        .filter_map(rise)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(b, _)| b * BLOCK)
}

/// The level the song holds most of the time.
fn body_db(levels: &[f32]) -> Option<f32> {
    let mut bins = [0usize; 100];
    let mut audible = 0;
    for db in levels.iter().filter(|db| **db > SILENCE_DB) {
        bins[((db - FLOOR_DB) as usize).min(99)] += 1;
        audible += 1;
    }
    if audible < MIN_AUDIBLE_HOPS {
        return None;
    }
    let rank = (audible as f64 * BODY_PERCENTILE) as usize;
    let mut seen = 0;
    bins.iter()
        .position(|n| {
            seen += n;
            seen > rank
        })
        .map(|bin| FLOOR_DB + bin as f32 + 0.5)
}

/// Hops after the last one that is still music.
fn tail_hops(levels: &[f32], body: f32) -> usize {
    levels.iter().rev().position(|db| *db > body - TAIL_BELOW_BODY_DB).unwrap_or(0)
}

/// Still at full strength in its last second, and gone within 600 ms.
fn hard_ending(levels: &[f32], body: f32) -> bool {
    const WINDOW: usize = 100;
    let last = |floor: f32| levels.iter().rposition(|db| *db > floor);
    let Some(loud) = last(body - 6.0).filter(|i| *i >= WINDOW) else { return false };
    let audible = last(body - TAIL_BELOW_BODY_DB).unwrap_or(loud);
    let full = levels[loud + 1 - WINDOW..=loud].iter().filter(|db| **db >= body - 12.0).count();
    audible - loud <= 60 && full >= 80
}

/// The hop at which the music was last whole, when it goes down from there to its end, and for long
/// enough to be missed. A quiet farewell that holds its level, or comes back, is not one.
fn falls(levels: &[f32], body: f32) -> Option<usize> {
    const SECOND: usize = 100;
    /// In seconds.
    const LEAST: usize = 5;
    const BLOCK: usize = 3;
    const BACK_DB: f32 = 1.5;
    const HALF_WAY_DB: f32 = 3.0;
    let mean = |levels: &[f32]| {
        let power: f64 = levels.iter().map(|db| 10f64.powf(f64::from(*db) / 10.0)).sum();
        (10.0 * (power / levels.len() as f64).log10()) as f32
    };
    let seconds: Vec<f32> = levels.chunks_exact(SECOND).map(mean).collect();
    let whole = 1 + seconds.iter().rposition(|db| *db >= body - 6.0)?;
    let end = 1 + seconds.iter().rposition(|db| *db > body - TAIL_BELOW_BODY_DB)?;
    if end < whole + LEAST {
        return None;
    }
    let blocks: Vec<f32> =
        levels[whole * SECOND..end * SECOND].chunks_exact(BLOCK * SECOND).map(mean).collect();
    let mut lowest = f32::MAX;
    for level in &blocks {
        if *level > lowest + BACK_DB {
            return None;
        }
        lowest = lowest.min(*level);
    }
    // All along, and not only as the last chord of a quiet farewell dies away.
    let on_its_way = blocks[blocks.len() / 2] <= blocks[0] - HALF_WAY_DB || blocks.len() == 1;
    (on_its_way && lowest <= body - 12.0).then_some(whole * SECOND)
}

/// The hop at which the song is heard to be on its way out: a full arrangement whose level slides
/// down steadily and keeps its beat, to the end. A decaying last chord or a soft farewell is not
/// one, and a dip the music comes back from is not either.
fn fade_out(levels: &[f32]) -> Option<usize> {
    const BLOCK: usize = 10;
    const HISTORY: usize = 9;
    const FALL: usize = 4;
    const AUDIBLE_DB: f32 = -60.0;
    const MIN_FALL_DB: f32 = 3.0;
    let power = |db: &f32| 10f64.powf(f64::from(*db) / 10.0);
    let blocks: Vec<f32> = levels
        .chunks_exact(BLOCK)
        .map(|b| (10.0 * (b.iter().map(power).sum::<f64>() / BLOCK as f64).log10()) as f32)
        .collect();
    // One second each: its level, and how many of its blocks rose clearly over the one before.
    let segments: Vec<(f32, usize)> = (0..blocks.len() / BLOCK)
        .map(|s| {
            let at = s * BLOCK;
            let rises =
                (at.max(1)..at + BLOCK).filter(|i| blocks[*i] - blocks[i - 1] >= 1.5).count();
            (blocks[at..at + BLOCK].iter().sum::<f32>() / BLOCK as f32, rises)
        })
        .collect();
    let mut reference: Option<f32> = None;
    let mut heard = 0;
    let mut episode: Option<(usize, f32)> = None;
    for (i, (level, _)) in segments.iter().enumerate() {
        let level = *level;
        if level >= AUDIBLE_DB {
            match &mut reference {
                None => (reference, heard) = (Some(level), 1),
                Some(r) if level >= *r - 6.0 => {
                    *r += (level - *r) * 0.1;
                    heard += 1;
                }
                Some(_) => {}
            }
        }
        if let Some((_, lowest)) = &mut episode {
            *lowest = lowest.min(level);
            let settled = level >= AUDIBLE_DB && segments[i - FALL].0 - level < MIN_FALL_DB;
            if level - *lowest >= 4.0 || settled {
                episode = None;
            }
            continue;
        }
        let Some(reference) = reference.filter(|_| i + 1 >= HISTORY && heard >= 10) else {
            continue;
        };
        let full_before =
            segments[i + 1 - HISTORY..=i - FALL].iter().any(|s| s.0 >= reference - 3.0);
        let fall = &segments[i - FALL..=i];
        let steps: Vec<f32> = fall.windows(2).map(|w| w[1].0 - w[0].0).collect();
        let fading = level >= AUDIBLE_DB
            && level <= reference - 6.0
            && full_before
            && fall[0].0 - level >= MIN_FALL_DB
            && steps.iter().all(|s| (-12.0..=1.0).contains(s))
            && steps.iter().filter(|s| **s <= -0.5).count() >= 3
            && fall[1..].iter().map(|s| s.1).sum::<usize>() >= 4;
        if fading {
            episode = Some((i, level));
        }
    }
    episode.map(|(segment, _)| (segment + 1) * BLOCK * BLOCK)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 11_025.0;

    /// A drum over a pad, `gain` of the time in seconds.
    fn song(secs: f64, bpm: f64, gain: impl Fn(f64) -> f64) -> Vec<i16> {
        (0..(secs * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let since = t % (60.0 / bpm);
                let one = if ((t * bpm / 60.0) as usize) % 4 == 0 { 1.0 } else { 0.7 };
                let hit =
                    (since * 60.0 * std::f64::consts::TAU).sin() * (-since * 18.0).exp() * one;
                let pad = (t * 440.0 * std::f64::consts::TAU).sin() * 0.15;
                ((hit * 0.6 + pad) * gain(t) * 32_000.0) as i16
            })
            .collect()
    }

    #[test]
    fn a_song_that_stops_dead_has_a_hard_ending_and_no_tail() {
        let intro = song(30.0, 120.0, |t| if t < 1.5 { 0.0 } else { 1.0 });
        let facts = of_samples(&intro, &song(60.0, 120.0, |_| 1.0), RATE, [None, None]);
        assert!((facts.lead_ms.unwrap() - 1500.0).abs() < 5.0, "{facts:?}");
        assert!(facts.hard_ending && facts.tail_ms.unwrap() < 50.0, "{facts:?}");
        assert_eq!(facts.fade_out_ms, None);
        let ending = facts.ending.unwrap();
        assert!((ending.bpm - 120.0).abs() < 0.2 && ending.bar, "{ending:?}");
        // Beats fall on the half seconds of a 60 s stretch: the last bar began 2 s before its end.
        let off = (ending.beat_ms + 1000.0) % 2000.0 - 1000.0;
        assert!(off.abs() < 25.0, "{ending:?}");
    }

    /// A bass line that wanders under a steady hi-hat: the bass alone gives no beat.
    #[test]
    fn a_beat_without_a_kick_is_found_in_the_strokes() {
        let mut seed = 9;
        let notes: Vec<f64> = (0..400).map(|_| super::super::xorshift(&mut seed)).collect();
        let hats: Vec<i16> = (0..(60.0 * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let since = (t - 0.25).rem_euclid(0.5);
                let hat = (t * 4_000.0 * std::f64::consts::TAU).sin() * (-since * 60.0).exp();
                let (note, at) = ((t / 0.37) as usize, t % 0.37);
                let begins = notes[note] * 0.3;
                let bass = 0.3 + if at > begins { (-(at - begins) * 9.0).exp() } else { 0.0 };
                ((hat * 0.4 + bass * 0.4 * (t * 70.0 * std::f64::consts::TAU).sin()) * 32_000.0)
                    as i16
            })
            .collect();
        let hops = Hops::of(&hats, RATE);
        assert!(beats::analyse(&hops.bass, [&[], &[]], hops.hop_ms).is_none());
        let beat = hops.beat(&[WHOLE]).unwrap().beat;
        let off = beat.first_beat_ms.rem_euclid(500.0) - 250.0;
        assert!((beat.bpm - 120.0).abs() < 0.2 && off.abs() < 15.0, "{} {off}", beat.bpm);
    }

    #[test]
    fn the_beat_of_a_song_played_by_hand_is_followed() {
        // 100 beats a minute, up to 3 % faster and slower, over and over.
        let beat = |t: f64| (t - 0.03 * 8.0 * (t / 8.0).cos()) * 100.0 / 60.0;
        let song: Vec<i16> = (0..(90.0 * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let into = beat(t).rem_euclid(1.0) * 0.6;
                let (low, high) = ((-into * 18.0).exp(), (-into * 60.0).exp());
                let tone = |hz: f64| (std::f64::consts::TAU * hz * t).sin();
                ((low * tone(70.0) * 0.5 + high * tone(4_000.0) * 0.2) * 20_000.0) as i16
            })
            .collect();
        let hops = Hops::of(&song, RATE);
        let found = hops.beat(&[WHOLE]).unwrap();
        let bend = found.bend.as_ref().unwrap();
        for k in 10..130 {
            let even = found.beat.first_beat_ms + f64::from(k) * 60_000.0 / found.beat.bpm;
            let at = beat(bend.real(even, hops.hop_ms) / 1000.0);
            assert!((at - at.round()).abs() < 0.06, "beat {k} falls at {at}");
        }
        // Its tempo is that of where it is asked for: fastest around 12.6 and 62.8 s.
        let near = |secs: f64| {
            let span = ((secs - 2.0) * 1000.0, (secs + 2.0) * 1000.0);
            bend.bpm(found.beat.bpm, span, hops.hop_ms)
        };
        assert!(near(62.8) > near(37.7) + 4.0, "{} {}", near(62.8), near(37.7));
    }

    #[test]
    fn a_song_played_by_hand_that_goes_down_by_itself_has_the_beat_of_where_it_is_left() {
        // Ever slower, by 6 % in a minute.
        let beat = |t: f64| (t - 0.0005 * t * t) * 100.0 / 60.0;
        let song: Vec<i16> = (0..(60.0 * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let into = beat(t).rem_euclid(1.0) * 0.6;
                let (low, high) = ((-into * 18.0).exp(), (-into * 60.0).exp());
                let tone = |hz: f64| (std::f64::consts::TAU * hz * t).sin();
                let gain = 1.0 - ((t - 22.0) / 36.0).clamp(0.0, 1.0);
                ((low * tone(70.0) * 0.5 + high * tone(4_000.0) * 0.2) * gain * 20_000.0) as i16
            })
            .collect();
        let facts = of_samples(&[], &song, RATE, [None, None]);
        let grid = facts.ending.unwrap();
        assert!(grid.bent, "{facts:?}");
        let mix_ends = (60.0 - facts.falls_ms.unwrap() / 1000.0 + 5.6).max(33.0);
        let (at, step) = (60.0 - grid.beat_ms / 1000.0, 60.0 / grid.bpm);
        for k in -40..40 {
            let at = at + f64::from(k) * step;
            if at > mix_ends - 16.0 && at < mix_ends {
                assert!((beat(at) - beat(at).round()).abs() < 0.1, "{at}: {}", beat(at));
            }
        }
    }

    #[test]
    fn strokes_that_keep_no_time_are_not_given_a_beat_by_following_them() {
        for seed in 1..=6_u64 {
            let mut seed = seed;
            let mut chance = || {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963);
                (seed >> 33) as f64 / f64::from(1_u32 << 31)
            };
            let mut song = vec![0_i16; (60.0 * RATE) as usize];
            let mut at = 0.0;
            while at < 59.0 {
                let (from, loud) = ((at * RATE) as usize, 4_000.0 + 16_000.0 * chance());
                for i in 0..(0.15 * RATE) as usize {
                    let t = i as f64 / RATE;
                    song[from + i] = (loud * (-t * 25.0).exp() * (440.0 * t).sin()) as i16;
                }
                at += 0.15 - 0.3 * (1.0 - chance()).ln();
            }
            assert!(Hops::of(&song, RATE).beat(&[WHOLE]).is_none_or(|p| p.bend.is_none()));
        }
    }

    #[test]
    fn a_long_soft_start_ends_where_the_song_gets_loud() {
        let start = |gain: &dyn Fn(f64) -> f64| {
            of_samples(&song(30.0, 120.0, gain), &[], RATE, [None, None])
                .loud_ms
                .map(|ms| ms / 1000.0)
        };
        let found = start(&|t| if t < 16.0 { 0.4 } else { 1.0 }).unwrap();
        assert!((found - 16.0).abs() <= 0.5, "{found}");
        // As loud all along, a little softer, one that had been loud before, and one that only
        // gets loud for a moment.
        assert_eq!(start(&|_| 1.0), None);
        assert_eq!(start(&|t| if t < 16.0 { 0.7 } else { 1.0 }), None);
        assert_eq!(start(&|t| if (4.0..16.0).contains(&t) { 0.3 } else { 1.0 }), None);
        assert_eq!(start(&|t| if (16.0..17.0).contains(&t) { 1.0 } else { 0.4 }), None);
        assert_eq!(start(&|_| 0.0), None);
    }

    #[test]
    fn silence_after_the_music_is_the_tail() {
        let facts =
            of_samples(&[], &song(60.0, 100.0, |t| f64::from(t < 52.0)), RATE, [None, None]);
        assert!((facts.tail_ms.unwrap() - 8000.0).abs() < 400.0, "{facts:?}");
        assert!(facts.intro.is_none() && facts.lead_ms.is_none());
    }

    #[test]
    fn a_mastered_fade_is_told_from_a_ringing_chord() {
        let fading = song(60.0, 120.0, |t| 10f64.powf(-(t - 45.0).max(0.0) * 2.0 / 20.0));
        let facts = of_samples(&[], &fading, RATE, [None, None]);
        assert!((5_000.0..14_000.0).contains(&facts.fade_out_ms.unwrap()), "{facts:?}");
        assert!(!facts.hard_ending);
        let chord: Vec<i16> = (0..(60.0 * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let gain = (-(t - 45.0).max(0.0) * 0.25).exp();
                ((t * 440.0 * std::f64::consts::TAU).sin() * gain * 20_000.0) as i16
            })
            .collect();
        assert_eq!(of_samples(&[], &chord, RATE, [None, None]).fade_out_ms, None);
    }

    #[test]
    fn a_song_that_only_goes_down_is_told_from_a_quiet_farewell() {
        let of = |gain: &dyn Fn(f64) -> f64| {
            of_samples(&[], &song(60.0, 120.0, |t| gain(t)), RATE, [None, None]).falls_ms
        };
        let long = of(&|t| 1.0 - ((t - 38.0) / 20.0).clamp(0.0, 1.0)).unwrap();
        assert!((10_000.0..15_000.0).contains(&long), "{long}");
        assert_eq!(of(&|_| 1.0), None);
        assert_eq!(of(&|t| f64::from(t < 52.0)), None);
        // A farewell that holds its level, and one the music comes back in.
        assert_eq!(of(&|t| if t < 40.0 { 1.0 } else { 0.35 }), None);
        // Nor one whose last chord dies away.
        let farewell = |t: f64| 0.35 * (-(t - 52.0).max(0.0) * 0.7).exp();
        assert_eq!(of(&|t| if t < 35.0 { 1.0 } else { farewell(t) }), None);
        assert_eq!(of(&|t| if t < 40.0 { 1.0 } else { 0.1 + 0.2 * f64::from(t > 50.0) }), None);
    }

    /// The tone the measure is defined on, as loud as it goes and a tenth of it, and a deep one.
    #[test]
    fn loudness_is_told_as_an_ear_hears_it() {
        let tone = |hz: f64, gain: f64| -> Vec<i16> {
            let at = |n: usize| (n as f64 / 8_000.0 * std::f64::consts::TAU * hz).sin();
            (0..30 * 8_000).map(|n| (at(n) * gain * 32_767.0) as i16).collect()
        };
        let db = |samples: &[i16]| loudness(samples, 8_000.0, 2.0).unwrap();
        assert!(db(&tone(997.0, 1.0)).abs() < 0.15, "{}", db(&tone(997.0, 1.0)));
        assert!((db(&tone(997.0, 0.1)) + 20.0).abs() < 0.15);
        assert!(db(&tone(40.0, 1.0)) < -4.0);
        assert_eq!(loudness(&tone(997.0, 1.0), 8_000.0, 25.0), None, "too little of it");
        assert_eq!(loudness(&[0; 30 * 8_000], 8_000.0, 0.0), None);
    }

    #[test]
    fn facts_survive_being_kept() {
        let grid = Grid { bpm: 96.125, beat_ms: 411.5, bar: true, bent: true };
        let facts = Facts {
            lead_ms: Some(320.0),
            loud_ms: Some(15_500.0),
            tail_ms: None,
            hard_ending: true,
            fade_out_ms: Some(9000.0),
            falls_ms: Some(12_500.0),
            intro: Some(grid),
            ending: None,
            pro: None,
        };
        let pro = Pro {
            exit: Some(grid),
            solid_ms: 9_000.0,
            enter: None,
            takeoff_ms: 48_000.0,
            takes: None,
            leaves: Figure::decode(&"0f5a".repeat(12)),
            tropical: Some(0.125),
            came_db: Some(-9.5),
            left_db: None,
        };
        assert!(pro.leaves.is_some());
        let both = Facts { pro: Some(pro), ..facts };
        assert_eq!(Facts::decode(&both.encode()), Some(both));
        assert_eq!(Facts::decode(&facts.encode()), Some(facts));
        assert_eq!(Facts::decode("nonsense"), None);
    }
}
