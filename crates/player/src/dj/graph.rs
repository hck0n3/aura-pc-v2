//! What each deck does to its sound during a mix, as filters for mpv: the sweeps, the bass and the
//! effects follow the song's own clock, so they need nobody to move them. The curves are those of
//! `CrossfadeDjSweep.kt`, `DjMixCurves.kt` and `DjFx.kt` from Aura for Android.

use std::fmt::Write;
use std::path::Path;

use super::style::{Flavor, Style};

/// The sound a deck is playing, as mpv names it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sound {
    pub rate: u32,
    pub channels: u32,
    pub format: &'static str,
}

impl Sound {
    /// `None` for a format ffmpeg's filters would have to change.
    pub fn new(rate: i64, channels: i64, format: &str) -> Option<Self> {
        let format = match format {
            "s16" => "s16",
            "s16p" => "s16p",
            "s32" => "s32",
            "s32p" => "s32p",
            "float" => "flt",
            "floatp" => "fltp",
            _ => return None,
        };
        let (rate, channels) = (u32::try_from(rate).ok()?, u32::try_from(channels).ok()?);
        ((8_000..=768_000).contains(&rate) && channels > 0).then_some(Self {
            rate,
            channels,
            format,
        })
    }

    fn cutoff(&self, hz: f64) -> f64 {
        hz.min(f64::from(self.rate) * 0.45)
    }
}

/// The filters settle in for this long, so nothing clicks when they come and go. An open low-pass
/// is close to nothing already; a high-pass turns the phase of the bass even at 20 Hz.
const BLEND_LOW: f64 = 0.1;
pub(crate) const BLEND_HIGH: f64 = 1.0;
/// Frames between one move of a filter and the next: 5 ms at 48 kHz.
const STEP: u32 = 240;

/// `expr` sent to `target` on every step from `from` to `to`, in seconds of the song; `TI` runs
/// from 0 to 1 in it. No commas: they part one command from the next.
struct Moves(String);

impl Moves {
    fn new() -> Self {
        Self(String::new())
    }

    fn add(&mut self, from: f64, to: f64, targets: &[&str], expr: &str) {
        let list: Vec<String> = targets.iter().map(|t| format!("[expr] {t} {expr}")).collect();
        let _ = write!(self.0, "{from:.6}-{to:.6} {};", list.join(","));
    }

    fn set(&mut self, at: f64, targets: &[&str], value: f64) {
        let list: Vec<String> = targets.iter().map(|t| format!("{t} {value:.6}")).collect();
        let _ = write!(self.0, "{at:.6} {};", list.join(","));
    }

    /// Then the last value stays.
    fn ramp(&mut self, from: f64, to: f64, targets: &[&str], expr: &str, last: f64) {
        self.add(from, to, targets, expr);
        self.set(to, targets, last);
    }
}

const SMOOTH: &str = "(TI*TI*(3-2*TI))";

/// The first frame a filter sees is cut here, and the last one is given back as it came in.
fn wrap(sound: &Sound, moves: &Moves, middle: &str) -> String {
    let moves = moves.0.trim_end_matches(';');
    format!(
        "aformat=sample_fmts=fltp,asetnsamples=n={STEP}:p=0,asendcmd=c='{moves}',{middle},\
         aformat=sample_fmts={}",
        sound.format
    )
}

fn shelf(g: f64) -> String {
    format!("lowshelf@bass=f=150:t=s:w=1:g={g}")
}

/// The bass changes hands around the middle of the fade.
fn swap_bass(moves: &mut Moves, start: f64, fade: f64, leaves: bool) {
    let (from, to) = (start + 0.42 * fade, start + 0.58 * fade);
    if leaves {
        moves.ramp(from, to, &["lowshelf@bass g"], &format!("-24*{SMOOTH}"), -24.0);
    } else {
        moves.ramp(from, to, &["lowshelf@bass g"], &format!("-24*(1-{SMOOTH})"), 0.0);
    }
}

/// The new song's side: from `start`, for `fade` seconds of it. Without its high-pass it only holds
/// its bass back.
pub(crate) fn incoming(sound: &Sound, start: f64, fade: f64, style: Style) -> String {
    let mut moves = Moves::new();
    swap_bass(&mut moves, start, fade, false);
    if !style.opens_incoming() {
        return wrap(sound, &moves, &shelf(-24.0));
    }
    let cutoffs = ["highpass@h1 f", "highpass@h2 f"];
    let end = start + fade;
    moves.add(start, end, &cutoffs, "200*0.1^(1/(1+exp(-6*(TI-0.5))))");
    moves.ramp(end, end + BLEND_HIGH, &["highpass@h1 mix", "highpass@h2 mix"], "1-TI", 0.0);
    let from = 200.0 * 0.1f64.powf(1.0 / (1.0 + 3f64.exp()));
    let filters = format!(
        "highpass@h1=f={from:.3}:t=q:w=0.7071,highpass@h2=f={from:.3}:t=q:w=0.7071,{}",
        shelf(-24.0)
    );
    wrap(sound, &moves, &filters)
}

/// The old song's side.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Leaving<'a> {
    pub style: Style,
    /// In seconds of the song, as is `fade`.
    pub start: f64,
    pub fade: f64,
    /// The beat a loop roll starts on and its length.
    pub roll: Option<(f64, f64)>,
    /// The room or the echo, and how this ffmpeg is told to leave it as loud as it is.
    pub response: Option<(&'a Path, &'a str)>,
}

pub(crate) fn outgoing(sound: &Sound, l: Leaving) -> String {
    let mut moves = Moves::new();
    let mut middle = String::new();
    let sweep = l.fade * 2.0 / 3.0;
    if let (Style::LoopRoll, Some((at, beat))) = (l.style, l.roll) {
        middle += &roll(sound, at, beat);
        middle.push(',');
    }
    match l.style {
        Style::LowPass | Style::LowPassEcho => {
            low_pass(sound, &mut moves, &mut middle, l.start, sweep)
        }
        Style::HighPass => {
            moves.ramp(
                l.start,
                l.start + sweep,
                &["highpass@h1 f", "highpass@h2 f"],
                "20*50^(TI*TI)",
                1000.0,
            );
            blend_in(&mut moves, "highpass", l.start, BLEND_HIGH.min(sweep / 2.0));
            middle += "highpass@h1=f=20:t=q:w=0.7071:mix=0,highpass@h2=f=20:t=q:w=0.7071:mix=0,";
        }
        _ => {}
    }
    swap_bass(&mut moves, l.start, l.fade, true);
    middle += &shelf(0.0);
    if let Some((path, option)) = l.response {
        // How much of the effect, when, how loud it comes back and how far the song steps back. The
        // echo only repeats what came after it began; the room has been filling up all along.
        let (from, to, level, duck, gate) = if l.style == Style::Reverb {
            (0.2, 0.6, 0.9, 0.7, false)
        } else {
            (0.4, 0.7, 0.5, 0.6, true)
        };
        let (from, to) = (l.start + from * l.fade, l.start + to * l.fade);
        moves.ramp(from, to, &["volume@song volume"], &format!("1-{duck}*{SMOOTH}"), 1.0 - duck);
        moves.ramp(from, to, &["volume@back volume"], &format!("{level}*{SMOOTH}"), level);
        if gate {
            moves.ramp(from, to, &["volume@send volume"], SMOOTH, 1.0);
        }
        let _ = write!(
            middle,
            ",asplit[song][fx];[song]volume@song=1[dry];[fx]volume@send={}[send];\
             amovie=filename={}[ir];\
             [send][ir]afir=dry=1:wet=1:irfmt=input:irgain=1:{option}:minp=1024:maxp=8192,\
             volume@back=0[wet];[dry][wet]amix=inputs=2:normalize=0:duration=first",
            u8::from(!gate),
            crate::filter_path(path)
        );
    }
    // Only for what the effects add: a song that fits passes untouched.
    middle += ",alimiter=limit=1:level=disabled:latency=1";
    wrap(sound, &moves, &middle)
}

fn blend_in(moves: &mut Moves, filter: &str, start: f64, secs: f64) {
    let stages = [1, 2].map(|n| format!("{filter}@{}{n} mix", &filter[..1]));
    let stages: Vec<&str> = stages.iter().map(String::as_str).collect();
    moves.ramp(start, start + secs, &stages, "TI", 1.0);
}

/// From 20 kHz to 200 Hz, fast at first, with a peak at the cutoff that grows from 8 to 2 kHz.
fn low_pass(sound: &Sound, moves: &mut Moves, middle: &mut String, start: f64, sweep: f64) {
    let top = sound.cutoff(20_000.0);
    // Where the sweep is within what this rate can hold, as a share of it.
    let at = |hz: f64| 1.0 - (1.0 - (20_000.0 / hz).ln() / 100f64.ln()).max(0.0).sqrt();
    let open = at(top);
    let cutoffs = ["lowpass@l1 f", "lowpass@l2 f"];
    let widths = ["lowpass@l1 w", "lowpass@l2 w"];
    let part = |from: f64, to: f64| format!("({from:.6}+{:.6}*TI)", to - from);
    let sunk = |p: &str| format!("(1-(1-{p})*(1-{p}))");
    moves.ramp(
        start + open * sweep,
        start + sweep,
        &cutoffs,
        &format!("20000*0.01^{}", sunk(&part(open, 1.0))),
        200.0,
    );
    let (from, to) = (at(8_000.0).max(open), at(2_000.0));
    let grown = format!("({}-0.198970)/0.301030", sunk(&part(from, to)));
    moves.ramp(
        start + from * sweep,
        start + to * sweep,
        &widths,
        &format!("0.707107+0.892893*{grown}"),
        1.6,
    );
    blend_in(moves, "lowpass", start, BLEND_LOW);
    let _ = write!(
        middle,
        "lowpass@l1=f={top}:t=q:w=0.707107:mix=0,lowpass@l2=f={top}:t=q:w=0.707107:mix=0,"
    );
}

/// The beat at `at` is heard, and then its start again and again: two halves, two quarters and
/// eight eighths of it, the last four fading out. Then nothing.
fn roll(sound: &Sound, at: f64, beat: f64) -> String {
    const EDGE: f64 = 0.003;
    let rate = f64::from(sound.rate);
    let frames = (beat * rate).floor();
    let parts = [2.0, 2.0, 4.0, 4.0].into_iter().chain([8.0; 8]);
    let mut graph = String::new();
    let mut delay = frames;
    let mut outs = String::from("[live]");
    for (i, part) in parts.enumerate() {
        let secs = (frames / part).floor() / rate;
        let from = at + delay / rate;
        let gain = 1.0 - 0.2 * (i as f64 - 7.0).max(0.0);
        let _ = write!(
            graph,
            ";[r{i}]adelay=delays={delay:.0}S:all=1,afade=t=in:st={from:.6}:d={EDGE},\
             afade=t=out:st={:.6}:d={EDGE},volume={gain:.1}[p{i}]",
            from + secs - EDGE
        );
        let _ = write!(outs, "[p{i}]");
        delay += (frames / part).floor();
    }
    let copies: String = (0..12).map(|i| format!("[r{i}]")).collect();
    let end = at + frames / rate;
    format!(
        "asplit=13[now]{copies};[now]afade=t=out:st={end:.6}:d={EDGE}[live]{graph};\
         {outs}amix=inputs=13:normalize=0:duration=first"
    )
}

/// What an echo or a room does to a single click, as a stereo float WAV: played through it, any
/// song gets that echo or that room.
pub(crate) fn response(rate: u32, flavor: &Flavor, style: Style, echo_secs: f64) -> Vec<u8> {
    let sides = if style == Style::Reverb {
        [0, 23].map(|spread| room(rate, spread, flavor.reverb_feedback))
    } else {
        let one = echo(rate, echo_secs, flavor.echo_feedback);
        [one.clone(), one]
    };
    let frames = sides[0].len();
    let bytes = (frames * 8) as u32;
    let mut wav = Vec::with_capacity(bytes as usize + 68);
    wav.extend(b"RIFF");
    wav.extend((bytes + 60).to_le_bytes());
    // The long header, the one that says which speaker is which.
    wav.extend(b"WAVEfmt \x28\0\0\0\xfe\xff\x02\0");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 8).to_le_bytes());
    wav.extend(b"\x08\0\x20\0\x16\0\x20\0\x03\0\0\0");
    wav.extend(b"\x03\0\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71data");
    wav.extend(bytes.to_le_bytes());
    for i in 0..frames {
        wav.extend(sides[0][i].to_le_bytes());
        wav.extend(sides[1][i].to_le_bytes());
    }
    wav
}

/// Until a sound has fallen by 60 dB.
const GONE: f64 = 0.001;

/// Each repeat is quieter and darker than the one before.
fn echo(rate: u32, secs: f64, feedback: f64) -> Vec<f32> {
    let delay = (secs * f64::from(rate)) as usize;
    let repeats = (GONE.ln() / feedback.ln()).ceil() as usize;
    let damp = 1.0 - (-std::f64::consts::TAU * 2_500.0 / f64::from(rate)).exp();
    let mut line = vec![0.0; delay];
    line[0] = 1.0;
    let mut out = vec![0.0; delay];
    let mut dark = 0.0;
    for _ in 0..repeats {
        for x in &mut line {
            out.push(*x as f32);
            dark += damp * (*x - dark);
            *x = feedback * dark;
        }
    }
    out
}

/// Four combs side by side and two allpasses, as Freeverb tunes them.
fn room(rate: u32, spread: usize, feedback: f64) -> Vec<f32> {
    const DAMP: f64 = 0.3;
    let scaled = |n: usize| ((n + spread) as f64 * f64::from(rate) / 44_100.0).round() as usize;
    let mut combs = [1116, 1188, 1277, 1356].map(|n| (vec![0.0; scaled(n)], 0.0, 0));
    let mut passes = [556, 441].map(|n| (vec![0.0; scaled(n)], 0));
    // The longest comb decides how long it rings.
    let secs = 1356.0 / 44_100.0 * GONE.ln() / feedback.ln();
    (0..(secs * f64::from(rate)) as usize)
        .map(|i| {
            let input = if i == 0 { 0.05 } else { 0.0 };
            let mut out = 0.0;
            for (line, store, at) in &mut combs {
                let y = line[*at];
                *store = y * (1.0 - DAMP) + *store * DAMP;
                line[*at] = input + *store * feedback;
                *at = (*at + 1) % line.len();
                out += y;
            }
            for (line, at) in &mut passes {
                let held: f64 = line[*at];
                line[*at] = out + held * 0.5;
                out = held - out;
                *at = (*at + 1) % line.len();
            }
            out as f32
        })
        .collect()
}
