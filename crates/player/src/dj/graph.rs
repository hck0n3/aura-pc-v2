//! What each deck does to its sound during a mix, as filters for mpv: the sweeps, the bass and the
//! effects follow the song's own clock, so they need nobody to move them. The curves are those of
//! `CrossfadeDjSweep.kt`, `DjMixCurves.kt` and `DjFx.kt` from Aura for Android.

use std::fmt::Write;
use std::path::Path;

use super::live::{
    Dark, Fx, Live, BASS_HZ, HALL, THIN_HZ, VOICE_HZ as LIVE_VOICE_HZ, VOICE_OCTAVES,
};
use super::style::{
    into, Flavor, Shape, Style, BACKSPIN_AT, CUT_LENGTH, DECK_BRAKE, ECHO_CUT, LIFT_DB, LONG_BRAKE,
    OPENS, REVERB_CUT, SEA, SPIN_UP, TAPE_AT,
};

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

    /// `value` of every bar from the first of `bars` on, in short straight lines, or in even steps up
    /// and down the scale for what is `heard` so: a frequency. Then the last value stays.
    fn follow(&mut self, clock: &Clock, target: &str, heard: bool, value: impl Fn(f64) -> f64) {
        let mut last = value(clock.bars[0]);
        for pair in clock.bars.windows(2) {
            let next = value(pair[1]);
            if (next - last).abs() > 1e-4 * last.abs().max(1e-3) {
                let expr = if heard {
                    format!("{last:.4}*{:.6}^TI", next / last)
                } else {
                    format!("{last:.5}+({:.5})*TI", next - last)
                };
                self.add(clock.at(pair[0]), clock.at(pair[1]), &[target], &expr);
                last = next;
            }
        }
        self.set(clock.at(clock.bars[clock.bars.len() - 1]), &[target], last);
    }

    /// Then the last value stays.
    fn ramp(&mut self, from: f64, to: f64, targets: &[&str], expr: &str, last: f64) {
        self.add(from, to, targets, expr);
        self.set(to, targets, last);
    }
}

/// When in a song each bar of a DJ Pro mix is.
struct Clock {
    start: f64,
    bar: f64,
    before: f64,
    /// The bars its curves are drawn through, closer together around the change.
    bars: Vec<f64>,
}

impl Clock {
    fn new(live: &Live, start: f64, fade: f64) -> Self {
        let mut bars: Vec<f64> = (0..=(live.bars() * 5.0).round() as usize)
            .map(|i| i as f64 / 5.0 - live.before)
            .chain((-10..=10).map(|i| f64::from(i) * 0.05))
            .chain([-0.03, 0.03, live.after])
            .collect();
        bars.sort_by(f64::total_cmp);
        bars.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        Self { start, bar: fade / live.bars(), before: live.before, bars }
    }

    fn at(&self, v: f64) -> f64 {
        self.start + (v + self.before) * self.bar
    }
}

/// A song's side of a DJ Pro mix, that leaves or that comes: see [`Live`]. `start` and `fade` in
/// seconds of the song. `hall` and `echo`: their files, for [`Style::Space`] and [`Live::rings`]; with
/// [`Fx::Classic`] the first is that of the effect, see [`response`].
pub(crate) fn live(
    sound: &Sound,
    live: &Live,
    style: Style,
    leaves: bool,
    (start, fade): (f64, f64),
    hall: Option<(&Path, &str)>,
    echo: Option<(&Path, &str)>,
) -> String {
    let clock = Clock::new(live, start, fade);
    let end = start + fade;
    let mut moves = Moves::new();
    let mut chain = Vec::new();
    let q = |v: f64| live.effect(v, leaves);
    let own = live.fx.by_style();
    let dark = |v: f64| Live::dark(style, q(v), v).filter(|_| own);
    if dark(0.0).is_some() {
        let of = |v: f64| dark(v).unwrap_or(Dark { hz: 20_000.0, db: 0.0, peak_db: 0.0 });
        let hz = |v: f64| sound.cutoff(of(v).hz);
        for shelf in ["highshelf@s1", "highshelf@s2"] {
            moves.follow(&clock, &format!("{shelf} f"), true, hz);
            moves.follow(&clock, &format!("{shelf} g"), false, |v| of(v).db / 2.0);
            chain.push(format!("{shelf}=f={:.3}:t=s:w=1:g=0", hz(-live.before)));
        }
        let below = |v: f64| sound.cutoff(of(v).hz / 1.34 * 0.8);
        moves.follow(&clock, "equalizer@peak f", true, below);
        moves.follow(&clock, "equalizer@peak g", false, |v| of(v).peak_db);
        chain.push(format!("equalizer@peak=f={:.3}:t=o:w=0.8:g=0", below(-live.before)));
    }
    let turns: Option<&dyn Fn(f64) -> Vec<(f64, f64)>> = match live.fx {
        Fx::Own | Fx::Slow | Fx::Echo | Fx::Classic => None,
        Fx::Air => Some(&|v| live.air(q(v)).to_vec()),
        Fx::Swirl => Some(&|v| live.swirl(q(v), v).to_vec()),
    };
    if let Some(turns) = turns {
        go_round(sound, &mut moves, &mut chain, &clock, live.fx == Fx::Air, turns);
    }
    // The bass: the old song's leaves little by little, and the new one's comes on the beat.
    if leaves {
        let (from, to) = THIN_HZ;
        let hz = |v: f64| from * (to / from).powf(super::smooth((live.bass_bar(v) + 1.7) / 1.2));
        moves.follow(&clock, "lowshelf@bass f", true, hz);
        moves.follow(&clock, "lowshelf@bass g", false, |v| {
            -24.0 * super::smooth((live.bass_bar(v) + 1.9) / 0.4)
        });
        chain.push(format!("lowshelf@bass=f={from}:t=s:w=1:g=0"));
    } else {
        moves.follow(&clock, "lowshelf@bass g", false, |v| -24.0 * (1.0 - live.bass_in(v)));
        chain.push(format!("lowshelf@bass=f={BASS_HZ}:t=s:w=1:g=-24"));
    }
    moves.follow(&clock, "equalizer@voice g", false, |v| live.voice_db(v, leaves));
    let voice = live.voice_db(-live.before, leaves);
    chain.push(format!("equalizer@voice=f={LIVE_VOICE_HZ}:t=o:w={VOICE_OCTAVES}:g={voice}"));
    if live.apart {
        // The drums of one would only stumble over those of the other.
        let top = sound.cutoff(20_000.0);
        let hz = |v: f64| {
            let open = if leaves {
                1.0 - super::smooth((v + 0.5) / 2.0)
            } else {
                super::smooth((v + 1.5) / 2.0)
            };
            PRO_NO_DRUMS_HZ * (top / PRO_NO_DRUMS_HZ).powf(open)
        };
        for pass in ["lowpass@o1", "lowpass@o2"] {
            moves.follow(&clock, &format!("{pass} f"), true, hz);
            let (f, mix) = (hz(-live.before), u8::from(!leaves));
            chain.push(format!("{pass}=f={f:.3}:t=q:w=0.7071:mix={mix}"));
        }
        let mixes = ["lowpass@o1 mix", "lowpass@o2 mix"];
        if leaves {
            // Before it starts to close.
            let from = (-1.5f64).max(-live.before);
            moves.ramp(clock.at(from), clock.at((-0.75f64).max(from + 0.1)), &mixes, SMOOTH, 1.0);
        } else {
            moves.ramp(end, end + BLEND_LOW, &mixes, "1-TI", 0.0);
        }
    }
    if own && style == Style::Curtain && sound.channels == 2 {
        moves.follow(&clock, "volume@mid volume", false, |v| Live::sides(q(v)).0);
        moves.follow(&clock, "volume@side volume", false, |v| Live::sides(q(v)).1);
        chain.push(format!(
            "asplit[m][s];[m]{MIDDLE},volume@mid=1[mid];\
             [s]pan=stereo|c0=0.5*c0-0.5*c1|c1=0.5*c1-0.5*c0,volume@side=1[side];\
             [mid][side]amix=inputs=2:normalize=0:duration=first"
        ));
    }
    let mut middle = chain.join(",");
    let classic = (leaves && live.fx == Fx::Classic).then(|| {
        let (from, bars) = live.classic();
        Leaving {
            style,
            start: clock.at(from),
            fade: bars * clock.bar,
            roll: None,
            shape: None,
            spin: 1.0,
            beat: None,
            beat_at: None,
            gentle: live.gentle,
            response: hall,
        }
    });
    if let Some(l) = classic {
        let (start, fade) = (l.start, l.fade);
        let mut first = String::new();
        match style {
            Style::LowPass => {
                low_pass(sound, &mut moves, &mut first, start + 0.25 * fade, 0.6 * fade);
            }
            Style::Space => {
                low_pass(sound, &mut moves, &mut first, start + 0.2 * fade, 0.65 * fade);
            }
            Style::Wave => {
                first += FOLLOWED;
                under_water(sound, &mut moves, &mut first, start, fade);
            }
            _ => {}
        }
        middle.insert_str(0, &first);
        if let Some(response) = hall {
            leave_behind(&mut moves, &mut middle, &l, response);
        }
        if style == Style::Wave {
            sea(sound, &mut moves, &mut middle, start, fade);
        }
    }
    if let Some((path, option)) = hall.filter(|_| own) {
        moves.follow(&clock, "volume@song volume", false, |v| Live::dry(q(v), leaves));
        moves.follow(&clock, "volume@send volume", false, q);
        let back = if leaves { HALL.0 } else { HALL.1 };
        middle += &convolved(path, option, "", "volume@send=0", back);
    }
    let level = |v: f64| 10f64.powf(live.level_db(style, v, leaves) / 20.0) * live.edge(v, leaves);
    moves.follow(&clock, "volume@level volume", false, level);
    let _ = write!(middle, ",volume@level={:.5}", level(-live.before));
    if let Some((path, option)) = echo.filter(|_| leaves && live.rings()) {
        // What it was is heard again under it as it fades, without its bass. A held note piles up
        // in it, and never gets louder than a soft echo.
        moves.follow(&clock, "volume@sent volume", false, |v| live.echo(v).0);
        moves.follow(&clock, "volume@tail volume", false, |v| live.echo(v).1);
        let _ = write!(
            middle,
            ",asplit[gone][left];[left]volume@sent=0,highpass=f=350,lowpass=f=3800[said];\
             amovie=filename={}[wall];\
             [said][wall]afir=dry=1:wet=1:irfmt=input:irgain=1:{option}:minp=1024:maxp=8192,\
             alimiter=level=0:limit=0.25:attack=1:release=100,volume@tail=1[again];[gone][again]amix=inputs=2:normalize=0:duration=first",
            crate::filter_path(path)
        );
    }
    middle += LIMITER;
    wrap(sound, "", &moves, &middle)
}

/// The filters of an air or a swirl, at what `turns` says of each in every bar.
fn go_round(
    sound: &Sound,
    moves: &mut Moves,
    chain: &mut Vec<String>,
    clock: &Clock,
    air: bool,
    turns: &dyn Fn(f64) -> Vec<(f64, f64)>,
) {
    let filters: &[(&str, usize, &str)] = if air {
        &[
            ("lowshelf@a1", 0, "t=s:w=1"),
            ("lowshelf@a2", 0, "t=s:w=1"),
            ("equalizer@a3", 1, "t=o:w=0.437"),
        ]
    } else {
        &[
            ("equalizer@w1", 0, "t=o:w=0.5"),
            ("equalizer@w2", 1, "t=o:w=0.903"),
            ("highshelf@w3", 2, "t=s:w=1"),
        ]
    };
    for (filter, i, width) in filters {
        let hz = |v: f64| sound.cutoff(turns(v)[*i].0);
        moves.follow(clock, &format!("{filter} f"), true, hz);
        moves.follow(clock, &format!("{filter} g"), false, |v| turns(v)[*i].1);
        chain.push(format!("{filter}=f={:.3}:{width}:g=0", hz(clock.bars[0])));
    }
}

/// How loud the sea is against the song at the top of the wave, at 44.1 kHz.
const SEA_LEVEL: f64 = 0.2;

const SMOOTH: &str = "(TI*TI*(3-2*TI))";

/// The first frame a filter sees is cut here, and the last one is given back as it came in.
/// `first` comes before everything that follows the clock.
fn wrap(sound: &Sound, first: &str, moves: &Moves, middle: &str) -> String {
    let moves = moves.0.trim_end_matches(';');
    format!(
        "aformat=sample_fmts=fltp,{first}asetnsamples=n={STEP}:p=0,asendcmd=c='{moves}',{middle},\
         aformat=sample_fmts={}",
        sound.format
    )
}

fn shelf(g: f64) -> String {
    format!("lowshelf@bass=f=150:t=s:w=1:g={g}")
}

/// The bass changes hands around the middle of the fade, or where the new song comes in.
fn swap_bass(moves: &mut Moves, start: f64, fade: f64, shape: Option<Shape>, leaves: bool) {
    let (from, to) = shape.map_or((0.42, 0.58), |s| s.bass());
    let (from, to) = (start + from * fade, start + to * fade);
    if leaves {
        moves.ramp(from, to, &["lowshelf@bass g"], &format!("-24*{SMOOTH}"), -24.0);
    } else {
        moves.ramp(from, to, &["lowshelf@bass g"], &format!("-24*(1-{SMOOTH})"), 0.0);
    }
}

/// How muffled a song is whose beat cannot meet the other's: it is heard, but not its drums.
const NO_DRUMS_HZ: f64 = 700.0;
/// In DJ Pro it has to be noticed as it comes in: only the brightest of its drums are left out.
const PRO_NO_DRUMS_HZ: f64 = 3_000.0;
/// Where voices and tunes are, and how wide that is.
const VOICE_HZ: f64 = 1000.0;
const VOICE_Q: f64 = 0.3;

/// The new song's side: from `start`, for `fade` seconds of it. Without its high-pass it only holds
/// its bass back. `apart`: its beat cannot meet that of the old song, and waits for it to leave.
pub(crate) fn incoming(
    sound: &Sound,
    start: f64,
    fade: f64,
    style: Style,
    shape: Option<Shape>,
    apart: bool,
) -> String {
    let mut moves = Moves::new();
    swap_bass(&mut moves, start, fade, shape, false);
    let mut bass = shelf(-24.0);
    if let Some((held, (from, to))) = shape.and_then(|s| Some((s.voice_cut, s.voice()?))) {
        let (from, to) = (start + from * fade, start + to * fade);
        moves.ramp(from, to, &["equalizer@voice g"], &format!("{held}*(1-{SMOOTH})"), 0.0);
        bass += &format!(",equalizer@voice=f={VOICE_HZ}:t=q:w={VOICE_Q}:g={held}");
    }
    if let Some(shape) = shape.filter(|_| apart) {
        let top = sound.cutoff(20_000.0);
        let (from, to) =
            (start + (shape.drop() - 0.08) * fade, start + (shape.drop() + 0.08) * fade);
        let opening = format!("{NO_DRUMS_HZ}*{:.6}^{SMOOTH}", top / NO_DRUMS_HZ);
        moves.ramp(from, to, &["lowpass@o1 f", "lowpass@o2 f"], &opening, top);
        moves.ramp(to, to + BLEND_LOW, &["lowpass@o1 mix", "lowpass@o2 mix"], "1-TI", 0.0);
        let closed = format!("f={NO_DRUMS_HZ}:t=q:w=0.7071");
        bass += &format!(",lowpass@o1={closed},lowpass@o2={closed}");
    }
    if let Some(spans) = shape.and_then(|s| s.lift()) {
        bass += &lift(&mut moves, start, fade, spans);
        bass += LIMITER;
    }
    if style == Style::Wave {
        // It comes out from under the water.
        let top = sound.cutoff(20_000.0);
        let (from, to) = (start + 0.5 * fade, start + 0.7 * fade);
        moves.ramp(from, to, &["lowpass@w f"], &format!("500+{}*{SMOOTH}", top - 500.0), top);
        moves.ramp(to, to + BLEND_LOW, &["lowpass@w mix"], "1-TI", 0.0);
        bass += ",lowpass@w=f=500:t=q:w=0.7071";
    }
    if style == Style::Decks {
        let spin = turntable(sound, start + SPIN_UP.0 * fade, start + SPIN_UP.1 * fade, false);
        return wrap(sound, &spin, &moves, &bass);
    }
    if !style.opens_incoming() {
        return wrap(sound, "", &moves, &bass);
    }
    let cutoffs = ["highpass@h1 f", "highpass@h2 f"];
    let end = start + fade;
    moves.add(start, end, &cutoffs, "200*0.1^(1/(1+exp(-6*(TI-0.5))))");
    moves.ramp(end, end + BLEND_HIGH, &["highpass@h1 mix", "highpass@h2 mix"], "1-TI", 0.0);
    let from = 200.0 * 0.1f64.powf(1.0 / (1.0 + 3f64.exp()));
    let filters = format!(
        "highpass@h1=f={from:.3}:t=q:w=0.7071,highpass@h2=f={from:.3}:t=q:w=0.7071,{}",
        bass
    );
    wrap(sound, "", &moves, &filters)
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
    pub shape: Option<Shape>,
    /// How long a backspin lasts.
    pub spin: f64,
    /// The beat of the song and an instant one falls on, when they are known.
    pub beat: Option<f64>,
    pub beat_at: Option<f64>,
    /// As in [`Live`]: less is taken by [`Style::Air`] and [`Style::Swirl`].
    pub gentle: bool,
    /// The room or the echo, and how this ffmpeg is told to leave it as loud as it is.
    pub response: Option<(&'a Path, &'a str)>,
}

pub(crate) fn outgoing(sound: &Sound, l: Leaving) -> String {
    let mut moves = Moves::new();
    let mut middle = String::new();
    let brake = match l.style {
        Style::BrakeEcho => Some(LONG_BRAKE),
        Style::Decks => Some(DECK_BRAKE),
        _ => None,
    };
    let brake = brake.map_or_else(String::new, |(from, to)| {
        turntable(sound, l.start + from * l.fade, l.start + to * l.fade, true)
    });
    let sweep = l.fade * 2.0 / 3.0;
    // First both songs sound together as they are.
    let mixed = |share: f64| l.start + if l.shape.is_some() { share * l.fade } else { 0.0 };
    if let (Style::LoopRoll, Some((at, beat))) = (l.style, l.roll) {
        middle += &roll(sound, at, beat);
        middle.push(',');
    }
    if l.style == Style::Backspin {
        middle += &backspin(sound, l.start + BACKSPIN_AT * l.fade, l.spin);
        middle.push(',');
    }
    match l.style {
        Style::LowPass => low_pass(
            sound,
            &mut moves,
            &mut middle,
            mixed(0.25),
            if l.shape.is_some() { 0.6 * l.fade } else { sweep },
        ),
        // It never gets all the way down, or its repeats would be too dull to be heard.
        Style::LowPassEcho => low_pass(
            sound,
            &mut moves,
            &mut middle,
            mixed(0.4),
            if l.shape.is_some() { 0.85 * l.fade } else { sweep / 0.6 },
        ),
        Style::Space => low_pass(sound, &mut moves, &mut middle, mixed(0.2), 0.65 * l.fade),
        Style::Wave => {
            middle += FOLLOWED;
            under_water(sound, &mut moves, &mut middle, l.start, l.fade);
        }
        Style::Air | Style::Swirl => {
            // In bars of the song that leaves, as in DJ Pro; those of most music when nobody knows.
            let bar = 4.0 * l.beat.filter(|b| (0.3..=1.0).contains(b)).unwrap_or(0.5);
            let count = l.fade / bar;
            let bars = (0..=80).map(|i| f64::from(i) * count / 80.0).collect();
            let clock = Clock { start: l.start, bar, before: 0.0, bars };
            let live = Live { gentle: l.gentle, ..Live::default() };
            let q = |v: f64| into(v / count);
            let air = l.style == Style::Air;
            let mut chain = Vec::new();
            go_round(sound, &mut moves, &mut chain, &clock, air, &|v| {
                if air {
                    live.air(q(v)).to_vec()
                } else {
                    live.swirl(q(v), v).to_vec()
                }
            });
            middle += &chain.join(",");
            middle.push(',');
        }
        Style::HighPass | Style::Riser => {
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
    swap_bass(&mut moves, l.start, l.fade, l.shape, true);
    middle += &shelf(0.0);
    let leaves = matches!(
        l.style,
        Style::Space
            | Style::TapeEcho
            | Style::BrakeEcho
            | Style::Decks
            | Style::Curtain
            | Style::Wave
    );
    if let Some(response) = l.response.filter(|_| leaves) {
        leave_behind(&mut moves, &mut middle, &l, response);
    } else if let Some((path, option)) = l.response {
        // How much of the effect, when, how loud it comes back and how far the song steps back. The
        // echo only repeats what came after it began; the room has been filling up all along.
        let (from, to, level, duck, gate) = if l.style == Style::Reverb {
            (0.2, 0.6, 0.9, 0.7, false)
        } else if l.shape.is_some() {
            (0.45, 0.65, 0.5, 0.45, true)
        } else {
            (0.15, 0.45, 0.5, 0.45, true)
        };
        let (from, to) = (l.start + from * l.fade, l.start + to * l.fade);
        moves.ramp(from, to, &["volume@song volume"], &format!("1-{duck}*{SMOOTH}"), 1.0 - duck);
        moves.ramp(from, to, &["volume@back volume"], &format!("{level}*{SMOOTH}"), level);
        if gate {
            moves.ramp(from, to, &["volume@send volume"], SMOOTH, 1.0);
        }
        // Then the song goes, and what is left of it rings on by itself.
        if l.shape.is_some() {
            let at = l.start + if gate { ECHO_CUT } else { REVERB_CUT } * l.fade;
            let end = at + CUT_LENGTH * l.fade;
            let left = 1.0 - duck;
            moves.ramp(at, end, &["volume@song volume"], &format!("{left}*(1-{SMOOTH})"), 0.0);
            moves.ramp(at, end, &["volume@send volume"], &format!("1-{SMOOTH}"), 0.0);
            if gate {
                let lift = format!("{level}+0.35*{SMOOTH}");
                moves.ramp(at, end, &["volume@back volume"], &lift, level + 0.35);
            }
        }
        middle += &convolved(path, option, "", &format!("volume@send={}", u8::from(!gate)), 0.0);
    }
    match l.style {
        Style::Radio => {
            let radio = "highpass=f=500:t=q:w=0.7071,highpass=f=500:t=q:w=0.7071,\
                         lowpass=f=2800:t=q:w=0.7071,lowpass=f=2800:t=q:w=0.7071,volume=1.4";
            turn_into(&mut moves, &mut middle, l.start, l.fade, radio);
        }
        Style::Jet => {
            let jet = "flanger=delay=0.5:depth=5:regen=0:width=100:speed=0.4:phase=0,volume=1.3";
            turn_into(&mut moves, &mut middle, l.start, l.fade, jet);
        }
        Style::Pan => middle += &pan(l.start, l.fade),
        Style::Gate => middle += &gate(l.start, l.fade, l.beat, l.beat_at),
        Style::Riser => riser(sound, &mut moves, &mut middle, l.start, l.fade),
        Style::Wave => sea(sound, &mut moves, &mut middle, l.start, l.fade),
        _ => {}
    }
    if let Some(shape) = l.shape {
        middle += &lift(&mut moves, l.start, l.fade, shape.out_lift());
    }
    // Only for what is added: a song that fits passes untouched.
    middle += LIMITER;
    wrap(sound, &brake, &moves, &middle)
}

const LIMITER: &str = ",alimiter=limit=1:level=disabled:latency=1";

/// A song made up for the room it leaves the other: from where to where it goes up, and back.
fn lift(moves: &mut Moves, start: f64, fade: f64, [up, back]: [(f64, f64); 2]) -> String {
    let at = |share: f64| start + share * fade;
    let whole = 10f64.powf(LIFT_DB / 20.0);
    let more = whole - 1.0;
    let volume = ["volume@lift volume"];
    moves.ramp(at(up.0), at(up.1), &volume, &format!("1+{more:.6}*{SMOOTH}"), whole);
    moves.ramp(at(back.0), at(back.1), &volume, &format!("1+{more:.6}*(1-{SMOOTH})"), 1.0);
    ",volume@lift=1".to_owned()
}

/// The song, and next to it what `path` makes of the part of it that is sent there. `maxir`: a tape
/// echo on a slow beat lasts over the 30 s that afir takes by itself, and it stops the song on more.
/// `dry`: what is done to the song that is not sent.
fn convolved(path: &Path, option: &str, dry: &str, send: &str, back: f64) -> String {
    format!(
        ",asplit[song][fx];[song]{dry}volume@song=1[dry];[fx]{send}[send];\
         amovie=filename={}[ir];\
         [send][ir]afir=dry=1:wet=1:irfmt=input:irgain=1:{option}:minp=1024:maxp=8192:maxir=60,\
         volume@back={back}[wet];[dry][wet]amix=inputs=2:normalize=0:duration=first",
        crate::filter_path(path)
    )
}

/// The song goes little by little, and what it left in the room or on the tape goes on without it.
/// How loud that comes back is already in the response.
fn leave_behind(
    moves: &mut Moves,
    middle: &mut String,
    l: &Leaving,
    (path, option): (&Path, &str),
) {
    const EDGE: f64 = 0.03;
    let at = |share: f64| l.start + share * l.fade;
    let send = ["volume@send volume"];
    let mut sent = "volume@send=0".to_owned();
    let mut dry = String::new();
    let go = |moves: &mut Moves, from: f64, to: f64| {
        let expr = format!("cos(PI/2*{SMOOTH})");
        moves.ramp(from, to, &["volume@song volume"], &expr, 0.0);
    };
    match l.style {
        Style::Space => {
            moves.ramp(at(0.4), at(0.65), &send, SMOOTH, 1.0);
            moves.ramp(at(0.78), at(0.98), &send, &format!("1-{SMOOTH}"), 0.0);
            go(moves, at(0.52), at(0.85));
        }
        Style::TapeEcho => {
            let beat = l.beat.filter(|b| (0.3..=1.0).contains(b)).unwrap_or(0.5);
            let from = at(TAPE_AT);
            sent = format!(
                "afade=t=in:st={from:.6}:d={EDGE},afade=t=out:st={:.6}:d={EDGE}",
                from + beat
            );
            go(moves, from + beat / 2.0, from + beat / 2.0 + 0.24 * l.fade);
        }
        Style::BrakeEcho => {
            moves.ramp(at(LONG_BRAKE.0), at(LONG_BRAKE.0 + 0.15), &send, SMOOTH, 1.0);
        }
        Style::Curtain => {
            let gone = format!("cos(PI/2*{SMOOTH})");
            moves.ramp(at(OPENS.0), at(OPENS.0 + 0.32), &["volume@mid volume"], &gone, 0.0);
            let wider = format!("1+{SMOOTH}");
            moves.ramp(at(OPENS.0), at(OPENS.1), &["volume@side volume"], &wider, 2.0);
            moves.ramp(at(OPENS.0), at(OPENS.1), &send, SMOOTH, 1.0);
            // Its middle is what is sent, and comes back from the sides.
            sent = format!("{MIDDLE},volume@send=0");
            dry = format!(
                "asplit[m][s];[m]{MIDDLE},volume@mid=1[mid];\
                 [s]pan=stereo|c0=0.5*c0-0.5*c1|c1=0.5*c1-0.5*c0,volume@side=1[side];\
                 [mid][side]amix=inputs=2:normalize=0:duration=first,"
            );
        }
        Style::Wave => {
            moves.ramp(at(0.28), at(0.5), &send, SMOOTH, 1.0);
            moves.ramp(at(0.66), at(1.0), &["volume@back volume"], &format!("1-{SMOOTH}"), 0.0);
            go(moves, at(0.5), at(0.94));
        }
        _ => moves.ramp(at(DECK_BRAKE.0), at(DECK_BRAKE.0 + 0.16), &send, SMOOTH, 1.0),
    }
    *middle += &convolved(path, option, &dry, &sent, 1.0);
}

/// A turntable stopped by hand between two instants, and silent from then on; or silent until it
/// is started, and at its own speed, where the song would be, by the end. The song is resampled in
/// short parts, each at its own rate. Every part is cut out of a longer one, so that their ends meet.
fn turntable(sound: &Sound, from: f64, to: f64, stops: bool) -> String {
    /// Parts in a second.
    const PARTS: u32 = 25;
    let rate = f64::from(sound.rate);
    let long = sound.rate / PARTS;
    let count = ((to - from) * f64::from(PARTS)).round().max(1.0) as u32;
    // On whole samples, or two parts would not meet.
    let from = (from * rate).round();
    let end = from + f64::from(count * long);
    // How many samples of the song each part plays, never none.
    let steps: Vec<u32> = (0..count)
        .map(|part| {
            let gone = (f64::from(part) + 0.5) / f64::from(count);
            let speed = if stops { 1.0 - gone } else { gone };
            ((speed * f64::from(long)) as u32).max(long / 25).max(1)
        })
        .collect();
    let played: u32 = steps.iter().sum();
    let mut at = if stops { from } else { end - f64::from(played) };
    let mut graph = String::new();
    for (i, step) in steps.iter().enumerate() {
        let step_len = f64::from(*step);
        let _ = write!(
            graph,
            ";[t{i}]atrim=start={:.6}:end={:.6},asetpts=PTS-STARTPTS,asetrate={},aresample={},\
             atrim=start_sample={long}:end_sample={},asetpts=PTS-STARTPTS[u{i}]",
            (at - step_len) / rate,
            (at + 2.0 * step_len) / rate,
            step * PARTS,
            sound.rate,
            2 * long
        );
        at += step_len;
    }
    let copies: String = (0..count).map(|i| format!("[t{i}]")).collect();
    let outs: String = (0..count).map(|i| format!("[u{i}]")).collect();
    let (before, after) = if stops { (1, 0) } else { (0, 1) };
    let secs = (end - from) / rate;
    let edge = if stops {
        format!("afade=t=out:st={:.6}:d={:.6}", from / rate + 0.85 * secs, 0.15 * secs)
    } else {
        format!("afade=t=in:st={:.6}:d={:.6}", from / rate, 0.25 * secs)
    };
    let n = count + 2;
    format!(
        "asplit={n}[h]{copies}[r];[h]atrim=end={:.6},volume={before}[head]{graph};\
         [r]atrim=start={:.6},asetpts=PTS-STARTPTS,volume={after}[rest];\
         [head]{outs}[rest]concat=n={n}:v=0:a=1,{edge},",
        from / rate,
        end / rate
    )
}

fn blend_in(moves: &mut Moves, filter: &str, start: f64, secs: f64) {
    let stages = [1, 2].map(|n| format!("{filter}@{}{n} mix", &filter[..1]));
    let stages: Vec<&str> = stages.iter().map(String::as_str).collect();
    moves.ramp(start, start + secs, &stages, "TI", 1.0);
}

/// From 20 kHz to 200 Hz, little by little, with a peak at the cutoff that grows from 8 to 2 kHz.
fn low_pass(sound: &Sound, moves: &mut Moves, middle: &mut String, start: f64, sweep: f64) {
    let top = sound.cutoff(20_000.0);
    // Where the sweep is within what this rate can hold, as a share of it.
    let at = |hz: f64| {
        let down = ((20_000.0 / hz).ln() / 100f64.ln()).clamp(0.0, 1.0);
        0.5 - ((1.0 - 2.0 * down).asin() / 3.0).sin()
    };
    let open = at(top);
    let cutoffs = ["lowpass@l1 f", "lowpass@l2 f"];
    let widths = ["lowpass@l1 w", "lowpass@l2 w"];
    let part = |from: f64, to: f64| format!("({from:.6}+{:.6}*TI)", to - from);
    let sunk = |p: &str| format!("({p}*{p}*(3-2*{p}))");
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

/// The song becomes what `filters` make of it, early in the fade.
fn turn_into(moves: &mut Moves, middle: &mut String, start: f64, fade: f64, filters: &str) {
    let (from, to) = (start + 0.05 * fade, start + 0.25 * fade);
    moves.ramp(from, to, &["volume@plain volume"], &format!("1-{SMOOTH}"), 0.0);
    moves.ramp(from, to, &["volume@made volume"], SMOOTH, 1.0);
    let _ = write!(
        middle,
        ",asplit[p][m];[p]volume@plain=1[plain];[m]{filters},volume@made=0[made];\
         [plain][made]amix=inputs=2:normalize=0:duration=first"
    );
}

/// The middle of a stereo song, in both ears.
const MIDDLE: &str = "pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1";

/// The song, and apart from it how loud it is, for [`sea`]: its middle, as [`MIDDLE`] makes it.
const FOLLOWED: &str = "asplit[whole][heard];[heard]pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1,\
     aeval=exprs='abs(val(0))|abs(val(1))':c=same,lowpass=f=0.3:p=1:r=f64[level];[whole]";

/// What goes under a wave: it darkens to 900 Hz and sways.
fn under_water(sound: &Sound, moves: &mut Moves, middle: &mut String, start: f64, fade: f64) {
    let (from, to) = (start + 0.32 * fade, start + 0.7 * fade);
    let top = sound.cutoff(18_000.0);
    let cutoffs = ["lowpass@l1 f", "lowpass@l2 f"];
    moves.ramp(from, to, &cutoffs, &format!("{top}*{:.6}^{SMOOTH}", 900.0 / top), 900.0);
    blend_in(moves, "lowpass", from, BLEND_LOW);
    let _ = write!(
        middle,
        "lowpass@l1=f={top}:t=q:w=0.8:mix=0,lowpass@l2=f={top}:t=q:w=0.8:mix=0,asplit[p][m];\
         [p]volume@plain=1[plain];\
         [m]flanger=delay=7:depth=10:regen=0:width=100:speed=0.5:phase=0,volume@made=0[made];\
         [plain][made]amix=inputs=2:normalize=0:duration=first,"
    );
    let (from, to) = (start + 0.28 * fade, start + 0.5 * fade);
    moves.ramp(from, to, &["volume@plain volume"], &format!("1-{SMOOTH}"), 0.0);
    moves.ramp(from, to, &["volume@made volume"], &format!("1.2*{SMOOTH}"), 1.2);
}

/// The wave: noise that swells and brightens until it covers the song, goes back, and moves from
/// side to side. As loud as the song is: `[level]` follows it, from before anything was done to it.
fn sea(sound: &Sound, moves: &mut Moves, middle: &mut String, start: f64, fade: f64) {
    let at = |share: f64| start + share * fade;
    let (from, top, to) = SEA;
    let (cutoff, volume) = (["lowpass@sea f"], ["volume@sea volume"]);
    moves.add(at(from), at(top), &cutoff, "250+7500*TI^2.04");
    moves.ramp(at(top), at(to), &cutoff, "250+7500*(1-TI)^1.8", 250.0);
    // Noise is spread over the whole band: less of it is below the cutoff at a higher rate.
    let loud = SEA_LEVEL * (f64::from(sound.rate) / 44_100.0).sqrt();
    moves.add(at(from), at(top), &volume, &format!("{loud:.6}*TI^1.7"));
    moves.ramp(at(top), at(to), &volume, &format!("{loud:.6}*(1-TI)^1.5"), 0.0);
    let one = |seed: u8| format!("anoisesrc=r={}:a=1:c=white:seed={seed}", sound.rate);
    let place = format!("(0.5+0.28*sin(2*PI*2.1*((t-{start:.6})/{fade:.6}-0.1)))");
    let _ = write!(
        middle,
        "[old];{}[n1];{}[n2];[n1][n2]join=inputs=2:channel_layout=stereo,asplit[deep][bright];\
         [deep]lowpass=f=500:p=1,volume=6[deep1];[bright]volume=0.35[bright1];\
         [deep1][bright1]amix=inputs=2:normalize=0:duration=first,\
         lowpass@sea=f=250:t=q:w=0.7071,volume@sea=0[noise];\
         [level][noise]amultiply,\
         aeval=exprs='val(0)*cos(PI/2*{place})|val(1)*sin(PI/2*{place})':c=same[water];\
         [old][water]amix=inputs=2:normalize=0:duration=first",
        one(1),
        one(2)
    );
}

/// 0.8 turns a second from one side to the other.
fn pan(start: f64, fade: f64) -> String {
    let from = start + 0.05 * fade;
    let much = format!("clip((t-{from:.6})/{:.6},0,1)", 0.15 * fade);
    let much = format!("0.9*{much}*{much}*(3-2*{much})");
    let turn = format!("sin(2*PI*0.8*(t-{start:.6}))");
    format!(
        ",aeval=exprs='val(0)*(1-{much}*max(0,{turn}))|val(1)*(1-{much}*max(0,-{turn}))':c=same"
    )
}

/// Each half beat, and from the middle on each quarter, is heard for its first half.
fn gate(start: f64, fade: f64, beat: Option<f64>, beat_at: Option<f64>) -> String {
    const EDGE: f64 = 0.004;
    let beat = beat.filter(|b| (0.3..=1.0).contains(b)).unwrap_or(0.5);
    let from = start + 0.25 * fade;
    let from = beat_at.map_or(from, |at| at + ((from - at) / beat).ceil() * beat);
    let faster = from + ((start + 0.5 * fade - from) / beat).ceil().max(0.0) * beat;
    let open = |slice: f64| {
        let at = format!("mod(t-{from:.6},{slice:.6})");
        format!("clip({at}/{EDGE},0,1)*clip(({:.6}-{at})/{EDGE},0,1)", slice / 2.0 + EDGE)
    };
    let gain = format!(
        "if(lt(t,{:.6}),1,if(lt(t,{faster:.6}),{},{}))",
        from + EDGE,
        open(beat / 2.0),
        open(beat / 4.0)
    );
    format!(",aeval=exprs='val(ch)*{gain}':c=same")
}

/// Noise that climbs from 500 Hz to 8 kHz and stops where the new song drops in.
fn riser(sound: &Sound, moves: &mut Moves, middle: &mut String, start: f64, fade: f64) {
    let drop = start + 0.6 * fade;
    moves.ramp(start, drop, &["bandpass@rise f"], "500*16^TI", sound.cutoff(8_000.0));
    moves.add(start, drop, &["volume@rise volume"], "0.5*TI*TI");
    moves.ramp(drop, drop + 0.02 * fade, &["volume@rise volume"], "0.5*(1-TI)", 0.0);
    // Its own noise in each ear: one for both would be spread over them, and quieter.
    let one = |seed: u8| format!("anoisesrc=r={}:a=1:c=white:seed={seed}", sound.rate);
    let noise = if sound.channels == 2 {
        format!("{}[n1];{}[n2];[n1][n2]join=inputs=2:channel_layout=stereo", one(1), one(2))
    } else {
        one(1)
    };
    let _ = write!(
        middle,
        "[old];{noise},bandpass@rise=f=500:t=q:w=1,volume@rise=0[rise];\
         [old][rise]amix=inputs=2:normalize=0:duration=first"
    );
}

/// From `at` the song is played backwards for `secs`, three times as fast at first and slowing to
/// a stop. Then nothing.
fn backspin(sound: &Sound, at: f64, secs: f64) -> String {
    const PARTS: usize = 12;
    const EDGE: f64 = 0.002;
    let each = secs / PARTS as f64;
    let back = |part: usize| {
        let u = part as f64 / PARTS as f64;
        3.0 * secs * (u - u * u / 2.0)
    };
    let mut graph = String::new();
    let mut outs = String::from("[head]");
    for part in 0..PARTS {
        let (from, to) = (at - back(part + 1), at - back(part));
        let rate = (f64::from(sound.rate) * (to - from) / each).round();
        let gain = ((PARTS - part) as f64 / 3.0).min(1.0);
        let _ = write!(
            graph,
            ";[b{part}]atrim=start={from:.6}:end={to:.6},asetpts=PTS-STARTPTS,areverse,\
             asetrate={rate},aresample={},afade=t=in:d={EDGE},afade=t=out:st={:.6}:d={EDGE},\
             volume={gain:.3}[s{part}]",
            sound.rate,
            each - EDGE
        );
        let _ = write!(outs, "[s{part}]");
    }
    let copies: String = (0..PARTS).map(|part| format!("[b{part}]")).collect();
    let end = at + secs;
    format!(
        "asplit={}[h]{copies}[r];[h]atrim=end={at:.6}[head]{graph};\
         [r]atrim=start={end:.6},asetpts=PTS-STARTPTS,volume=0[rest];\
         {outs}[rest]concat=n={}:v=0:a=1",
        PARTS + 2,
        PARTS + 2
    )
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

/// The hall of DJ Pro, as loud as what goes into it, as [`response`].
pub(crate) fn live_hall(rate: u32) -> Vec<u8> {
    wav(rate, &hall(rate, 1.0, &click()))
}

/// The echo of [`Fx::Echo`], every `secs`: each time a little lower and darker.
pub(crate) fn live_echo(rate: u32, secs: f64) -> Vec<u8> {
    const LOUD: f64 = 1.7;
    const AGAIN: f64 = 0.66;
    const TIMES: usize = 15;
    let delay = ((secs * f64::from(rate)) as usize).max(1);
    let damp = 1.0 - (-std::f64::consts::TAU * 3_800.0 / f64::from(rate)).exp();
    let mut line = vec![0.0; delay];
    line[0] = LOUD;
    let mut out = vec![0.0; delay];
    let mut dark = 0.0;
    for _ in 0..TIMES {
        for x in &mut line {
            dark += damp * (*x - dark);
            *x = AGAIN * dark;
            out.push(*x as f32);
        }
    }
    wav(rate, &[out.clone(), out])
}

/// What an echo or a room does to a single click, as a stereo float WAV: played through it, any
/// song gets that echo or that room.
pub(crate) fn response(rate: u32, flavor: &Flavor, style: Style, echo_secs: f64) -> Vec<u8> {
    let sides = match style {
        Style::Reverb => [0, 23].map(|spread| room(rate, spread, flavor.reverb_feedback)),
        Style::Space => hall(rate, 0.8, &click()),
        Style::Wave => hall(rate, 0.5, &click()),
        Style::Curtain => {
            let sides = curtain(rate);
            sum(&sides, 1.0, &hall(rate, 0.6, &sides))
        }
        Style::Decks => hall(rate, 0.8, &click()),
        Style::TapeEcho => {
            let tape = tape(rate, echo_secs, 0.84);
            sum(&tape, 1.4, &hall(rate, 0.4, &tape))
        }
        Style::BrakeEcho => sum(&tape(rate, echo_secs, 0.7), 0.7, &hall(rate, 0.8, &click())),
        _ => {
            let one = echo(rate, echo_secs, flavor.echo_feedback);
            [one.clone(), one]
        }
    };
    wav(rate, &sides)
}

fn wav(rate: u32, sides: &Sides) -> Vec<u8> {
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

type Sides = [Vec<f32>; 2];

fn click() -> Sides {
    [vec![1.0], vec![1.0]]
}

fn sum(a: &Sides, gain: f32, b: &Sides) -> Sides {
    [0, 1].map(|side| {
        let get = |of: &Sides, i: usize| of[side].get(i).copied().unwrap_or(0.0);
        let frames = a[side].len().max(b[side].len());
        (0..frames).map(|i| gain * get(a, i) + get(b, i)).collect()
    })
}

/// The middle of a song taken to both sides: a cloud of sixty clicks in 45 ms, turned over in the
/// right ear, so that nothing of it is left in the middle. Without its bass.
fn curtain(rate: u32) -> Sides {
    let r = f64::from(rate);
    let mut cloud = vec![0.0; (0.045 * r) as usize + 1];
    let mut seed = 1u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(seed >> 16) / 65_536.0
    };
    for _ in 0..60 {
        let at = 0.004 + 0.041 * next();
        let sign = if next() < 0.5 { -1.0 } else { 1.0 };
        cloud[(at * r) as usize] += sign * (-at / 0.02).exp();
    }
    let loud = cloud.iter().map(|x| x * x).sum::<f64>().sqrt();
    let thin = (-std::f64::consts::TAU * 250.0 / r).exp();
    let (mut last, mut high) = (0.0, 0.0);
    let left: Vec<f32> = (0..cloud.len() + (0.01 * r) as usize)
        .map(|i| {
            let x = cloud.get(i).copied().unwrap_or(0.0);
            high = thin * high + (1.0 + thin) / 2.0 * (x - last);
            last = x;
            (0.95 * high / loud) as f32
        })
        .collect();
    let right = left.iter().map(|x| -x).collect();
    [left, right]
}

/// A tape echo: each repeat darker and thinner than the one before, louder in one ear and then in
/// the other.
fn tape(rate: u32, secs: f64, feedback: f64) -> Sides {
    let delay = (secs * f64::from(rate)) as usize;
    let repeats = (GONE.ln() / feedback.ln()).ceil() as usize;
    let pole = |hz: f64| (-std::f64::consts::TAU * hz / f64::from(rate)).exp();
    let (dark, thin) = (pole(3_200.0), pole(170.0));
    let mut line = vec![0.0; delay];
    line[0] = 1.0;
    let mut out = [vec![0.0; delay], vec![0.0; delay]];
    let (mut low, mut last, mut high) = (0.0, 0.0, 0.0);
    for repeat in 0..repeats {
        let (near, far) = if repeat % 2 == 0 { (1, 0) } else { (0, 1) };
        for x in &mut line {
            low += (1.0 - dark) * (*x - low);
            high = thin * high + (1.0 + thin) / 2.0 * (low - last);
            last = low;
            out[near].push((1.15 * high) as f32);
            out[far].push((0.55 * high) as f32);
            *x = feedback * high;
        }
    }
    out
}

/// A huge hall: eight combs side by side and four allpasses, as Freeverb tunes them, a moment after
/// the sound and without its bass. `gain` is its level against the song's.
fn hall(rate: u32, gain: f64, input: &Sides) -> Sides {
    const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
    const PASSES: [usize; 4] = [556, 441, 341, 225];
    const FEEDBACK: f64 = 0.9;
    const DAMP: f64 = 0.35;
    const SECS: f64 = 4.5;
    /// The energy a click leaves in it, measured: over it, the hall is as loud as what goes in.
    const LOUD: f64 = 21.44;
    let r = f64::from(rate);
    let thin = (-std::f64::consts::TAU * 140.0 / r).exp();
    let before = (0.02 * r) as usize;
    [0, 1].map(|side| {
        let scaled = |n: usize| ((n + 23 * side) as f64 * r / 44_100.0).round() as usize;
        let mut combs = COMBS.map(|n| (vec![0.0; scaled(n)], 0.0, 0));
        let mut passes = PASSES.map(|n| (vec![0.0; scaled(n)], 0));
        let (mut last, mut high) = (0.0, 0.0);
        (0..input[side].len() + (SECS * r) as usize)
            .map(|i| {
                let x = i.checked_sub(before).and_then(|i| input[side].get(i));
                let x = f64::from(x.copied().unwrap_or(0.0));
                let mut out = 0.0;
                for (line, store, at) in &mut combs {
                    let y = line[*at];
                    *store = y * (1.0 - DAMP) + *store * DAMP;
                    line[*at] = x + *store * FEEDBACK;
                    *at = (*at + 1) % line.len();
                    out += y;
                }
                for (line, at) in &mut passes {
                    let held: f64 = line[*at];
                    line[*at] = out + held * 0.5;
                    out = held - out;
                    *at = (*at + 1) % line.len();
                }
                high = thin * high + (1.0 + thin) / 2.0 * (out - last);
                last = out;
                (gain * high / LOUD) as f32
            })
            .collect()
    })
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
