//! When a mix starts and how the two beats are put together. Port of the decisions of
//! `CrossfadePlanning.kt`, `DjMixPlanning.kt` and `DjBeatPlanning.kt` from Aura for Android. All in
//! seconds; the position in a song is its media time.

use super::facts::{Facts, Grid, Pro};
use super::live::Live;
use super::rhythm::{self, Figure};
use super::sections::Plays;
use super::style::{Genre, Kind};

/// No merengue has beats this long, in seconds: it was counted at half its speed ([`super::sections`]).
const HALVED: f64 = 0.6;
/// Alone, the new song is stretched by this share at most, and not at all under the second.
const MAX_STRETCH: f64 = 0.15;
const MIN_STRETCH: f64 = 0.002;
/// When both songs can be moved, tempos up to this many times apart are matched. The mix starts at
/// the tempo of the old song and ends at that of the new one: each is at most about 17 % off as they
/// change hands, and neither when it is alone.
const RIDE_MOST: f64 = 1.35;
/// Nearer than this only the new one is moved.
const RIDE_FROM: f64 = 1.045;
/// Closer than this to the mix, or to the end of the song, the start is not moved any more.
const MIN_ALIGN: f64 = 2.0;
/// Every song keeps at least this much before its own mix, or a wrong tail would eat it.
const MIN_PLAY: f64 = 3.0;
/// Where in the mix a song that goes down by itself stops being whole, and how much sooner than at
/// its end it may be left for that, in seconds.
pub(crate) const FALLS_AT: f64 = 0.65;
pub(crate) const FALLS_MOST: f64 = 25.0;
/// How far from the ends of a song the beats measured there are trusted, when the two ends do not
/// say that it keeps one tempo all along.
const NEAR_START: f64 = 35.0;
const NEAR_END: f64 = 65.0;
/// The same for one that speeds up and slows down.
const NEAR_BENT: f64 = 16.0;
/// Where in the mix the full song comes in after a soft start, and the least and the most given
/// up of it.
const LOUD_AT: f64 = 0.6;
const MIN_SOFT_SKIP: f64 = 5.0;
const MAX_SOFT_SKIP: f64 = 16.5;
/// The old song is silent this long before its file ends.
const END_HEADROOM: f64 = 0.25;

/// What is known of one of the two songs.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Side {
    pub facts: Facts,
    pub genre: Genre,
    pub kind: Kind,
    /// Its picture is being watched: it goes at its own speed.
    pub seen: bool,
}

/// Both songs on one beat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BeatMatch {
    /// How many times as fast as the old song the new one goes while they are together.
    pub ratio: f64,
    /// The old one goes little by little to the tempo of the new one: see [`BeatMatch::speed`].
    pub ride: bool,
    out_anchor: f64,
    pub out_beat: f64,
    in_anchor: f64,
    pub in_beat: f64,
}

/// A mix at the end of a song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Plan {
    /// Where in the old song it starts.
    pub start: f64,
    /// Where in the new one: past its silence.
    pub incoming_start: f64,
    /// As long as it is heard, when nobody has changed the speed of the player.
    pub fade: f64,
    pub beats: Option<BeatMatch>,
    /// How DJ Pro mixes them. `None` for the mixes of the DJ transition.
    pub pro: Option<Live>,
}

/// `now` is where the old song is, `duration` how long it is and `fade` the length asked for.
/// `natural`: neither song is slowed down, sped up or shifted, so the beats may be matched.
pub(crate) fn natural(
    now: f64,
    duration: f64,
    fade: f64,
    out: &Side,
    incoming: &Side,
    natural: bool,
) -> Plan {
    let fade = fade.min(duration / 2.0);
    let incoming_start = lead_skip(&incoming.facts);
    let mut tail = out.facts.tail_ms.unwrap_or(0.0) / 1000.0;
    if tail < 2.0 || tail > duration / 2.0 {
        tail = 0.0;
    }
    tail = tail.min(duration * 0.4);
    if duration - tail - fade < MIN_PLAY {
        tail = 0.0;
    }
    let mut start = duration - tail - fade;
    // One that goes down by itself long before is left while there is still something to mix.
    if let Some(falls) = out.facts.falls_ms {
        let early = duration - falls / 1000.0 - FALLS_AT * fade;
        start = start.min(early.max(start - FALLS_MOST)).max(MIN_PLAY.min(start));
    }
    let mut beats = None;
    if natural && start - now >= MIN_ALIGN {
        if let Some((at, found)) = align(now, start, duration, out, incoming, incoming_start) {
            start = at;
            beats = Some(found);
        }
    }
    // Whole bars more: the beats still fall together.
    let ratio = beats.map_or(1.0, |b| b.ratio);
    let soft =
        if natural { soft_start(&incoming.facts, incoming_start, fade * ratio) } else { 0.0 };
    Plan { start, incoming_start: incoming_start + soft, fade, beats, pro: None }
}

/// What is left of the bars of a DJ Pro mix for somebody who jumped near the end of the song.
const PRO_SHORTER: [(f64, f64); 3] = [(4.0, 4.0), (3.0, 2.5), (2.0, 1.0)];
/// The same for two songs without a beat in common, in bars of [`PRO_APART_BAR`] seconds.
const PRO_APART: [(f64, f64); 5] = [(6.0, 6.0), (4.0, 4.0), (3.0, 2.5), (2.0, 1.0), (1.5, 0.75)];
/// The longest of those between two songs that are together only for a moment.
const PRO_APART_BRIEF: (f64, f64) = (3.25, 3.25);
pub(crate) const PRO_APART_BAR: f64 = 2.0;
/// Over how many bars the new song goes back to its own tempo.
pub(crate) const PRO_EASE: f64 = 8.0;
/// A new song goes on for at least this long after DJ Pro has let it in.
pub(crate) const PRO_PLAY: f64 = 45.0;
/// Where a song comes in when nobody has found its strong part, and at most this much of it is
/// left out.
const PRO_ENTER: f64 = 30.0;
const PRO_ENTER_SHARE: f64 = 0.25;
/// About this much of the end of the old song is not played: the mix is over by then, give or take
/// half a phrase. Whoever jumped later than that in it gets a mix all the same.
const PRO_LEAVE: f64 = 20.0;
/// Nearer than this, there is no time left to get a mix ready.
const PRO_READY: f64 = 3.0;
/// A phrase, in bars.
const PHRASE: f64 = 4.0;

/// A DJ Pro mix: the old song leaves when a phrase of it ends, and the new one, let in on its way,
/// takes off right there with a strong part, both at one tempo. What was not measured is made up
/// for: the new song comes in around its second 30 and the old one leaves near its end. With little
/// left of the old song the mix is as short as it takes. `None` when there is no longer time for
/// any, or the new song is too short. `next_secs`: how long that one is, when it is known.
pub(crate) fn pro(
    now: f64,
    duration: f64,
    next_secs: Option<f64>,
    out: &Side,
    incoming: &Side,
    natural: bool,
) -> Option<Plan> {
    let end = duration - out.facts.tail_ms.unwrap_or(0.0) / 1000.0;
    let end = end.min(duration - END_HEADROOM);
    let falls = out.facts.falls_ms.unwrap_or(duration * 1000.0 - end * 1000.0);
    let solid = duration - out.facts.pro.map_or(falls, |p| p.solid_ms) / 1000.0;
    let leaves = Leaves::of(&out.facts, duration, end.min(solid));
    let lasts = |takeoff: f64, fade: f64| next_secs.is_none_or(|s| s - takeoff >= PRO_PLAY + fade);
    let fits = |start: f64, incoming_start: f64| {
        // Never half of a song.
        start >= duration / 2.0 && now <= start - PRO_READY && incoming_start > 0.0
    };

    let brief = rhythm::brief((&out.facts, out.kind), (&incoming.facts, incoming.kind));
    let longest = move |bar| if brief { Live::brief(bar) } else { Live::of(bar) };

    let counted = natural.then(|| exit(&out.facts, duration)).flatten();
    let both = counted.and_then(|(x, grain)| {
        let (y, takeoff) = enter(&incoming.facts, next_secs)?;
        let (ratio, ride) = stretch_ratio(60.0 / x.beat, 60.0 / y.beat, !out.seen)?;
        let takeoff = match (takeoff, x.figure.zip(y.figure)) {
            // Its drums on those of the old one.
            (Takeoff::At(at, phrase), Some((a, b)))
                if (y.beat / (x.beat * ratio) - 1.0).abs() < 0.01
                    && rhythm::by_halves(
                        (&out.facts, out.kind),
                        (&incoming.facts, incoming.kind),
                    ) =>
            {
                let merengue =
                    rhythm::one_drum((&out.facts, out.kind), (&incoming.facts, incoming.kind));
                let halved = merengue && x.beat.min(y.beat) > HALVED;
                Takeoff::At(at + a.turn_by(&b, if halved { 1 } else { 2 }) as f64 * y.beat, phrase)
            }
            (takeoff, _) => takeoff,
        };
        Some((x, grain, y, takeoff, ratio, ride))
    });
    if let Some((x, grain, y, takeoff, ratio, ride)) = both {
        let bar = 4.0 * x.beat;
        let full = longest(bar);
        let shorter = PRO_SHORTER.into_iter().filter(|l| l.0 < full.before);
        let shorter = shorter.map(|(before, after)| Live { before, after, ..full });
        for live in std::iter::once(full).chain(shorter) {
            let (before, after) = (live.before * bar, live.after * bar);
            let fade = live.bars() * bar;
            let takeoff = takeoff.of(live.before * bar * ratio);
            if !lasts(takeoff, fade) {
                continue;
            }
            let incoming_start = takeoff - live.before * bar * ratio;
            let whole = (end - after).min(solid - after + 0.1);
            let early = |grain: f64| whole.min(duration - PRO_LEAVE - after + grain * bar / 2.0);
            for (latest, grain) in [
                (early(grain), grain),
                (early(1.0), 1.0),
                (whole, grain),
                (whole, 1.0),
                (end - after, grain),
                (end - after, 1.0),
            ] {
                let leave =
                    x.anchor + ((latest - x.anchor) / (grain * bar) + 1e-3).floor() * grain * bar;
                if fits(leave - before, incoming_start) {
                    let fits = |leave: f64| fits(leave - before, incoming_start);
                    let (leave, bare) = leaves.with_rhythm(leave, bar, (&live, after), fits);
                    let live = Live { bare, ..live };
                    let beats = BeatMatch {
                        ratio,
                        ride,
                        out_anchor: leave,
                        out_beat: x.beat,
                        in_anchor: takeoff,
                        in_beat: y.beat,
                    };
                    return Some(Plan {
                        start: leave - before,
                        incoming_start,
                        fade,
                        beats: Some(beats),
                        pro: Some(live),
                    });
                }
            }
        }
    }
    // No beat in common: the old song still leaves when a phrase of it ends.
    let own = counted.into_iter().flat_map(|(x, grain)| {
        let bar = 4.0 * x.beat;
        let full = longest(bar);
        let shorter = PRO_SHORTER.into_iter().filter(move |l| l.0 < full.before);
        std::iter::once((full.before, full.after))
            .chain(shorter)
            .map(move |l| (l, bar, Some((x.anchor, grain * bar))))
    });
    let most = if brief { PRO_APART_BRIEF } else { PRO_APART[0] };
    let any = PRO_APART.into_iter().filter(|l| l.0 < most.0);
    let any = std::iter::once(most).chain(any).map(|l| (l, PRO_APART_BAR, None));
    own.chain(any).find_map(|((before, after), bar, phrases)| {
        let live = Live { before, after, apart: true, ..Live::default() };
        let (before, after) = (before * bar, after * bar);
        let strong = incoming.facts.pro.map(|p| later(p.takeoff_ms / 1000.0, before, LATER));
        let takeoff =
            strong.filter(|at| lasts(*at, before + after)).unwrap_or(pro_enter(next_secs) + before);
        let on_phrase =
            |l: f64| phrases.map_or(l, |(at, long)| at + ((l - at) / long + 1e-3).floor() * long);
        // While its music is still whole, or later when that has gone by.
        let whole = (end - after).min(solid - after);
        let early = duration - PRO_LEAVE - after + phrases.map_or(0.0, |(_, long)| long / 2.0);
        let leave = [whole.min(early), whole, end - after].map(on_phrase);
        let fits = |leave: f64| fits(leave - before, takeoff - before);
        let leave = leave.into_iter().find(|l| fits(*l))?;
        let (leave, bare) = match phrases {
            Some(_) => leaves.with_rhythm(leave, bar, (&live, after), fits),
            None => (leave, false),
        };
        let (start, live) = (leave - before, Live { bare, ..live });
        lasts(takeoff, before + after).then_some(Plan {
            start,
            incoming_start: takeoff - before,
            fade: before + after,
            beats: None,
            pro: Some(live),
        })
    })
}

/// Where else the old song could be left, looked for by its rhythm.
struct Leaves {
    /// In which of its bars it plays, the end of the phrase they are counted from, and how long they
    /// are.
    plays: Option<(Plays, f64, f64)>,
    /// Until where its music is whole.
    whole: f64,
}

impl Leaves {
    /// At most this many phrases sooner, or later, than it would be otherwise.
    const SOONER: i32 = 4;
    const LATER: i32 = 2;

    fn of(facts: &Facts, duration: f64, whole: f64) -> Self {
        let plays = facts.pro.and_then(|p| {
            let (plays, exit) = (p.plays?, p.exit.filter(|g| g.bar)?);
            Some((plays, duration - exit.beat_ms / 1000.0, 240.0 / exit.bpm))
        });
        Self { plays, whole }
    }

    /// As a DJ does, it is left while its rhythm still plays, and never in the middle of a break: a
    /// whole phrase sooner or later than `leave` when more of the bars before have their drums there,
    /// one for each phrase and one more. And whether even so most of them go without.
    /// `after`: how long it is heard once they have changed hands.
    fn with_rhythm(
        &self,
        leave: f64,
        bar: f64,
        (live, after): (&Live, f64),
        fits: impl Fn(f64) -> bool,
    ) -> (f64, bool) {
        let Some((plays, phrase, own)) = self.plays else { return (leave, false) };
        let missing = |at: f64| plays.missing((phrase - at) / own, live.before * bar / own);
        let other = |n: i32| (leave + f64::from(n) * PHRASE * bar, n);
        let others = (-Self::SOONER..=Self::LATER).map(other);
        let others = others
            .filter(|(at, n)| *n == 0 || fits(*at) && (*n < 0 || *at + after <= self.whole + 0.1));
        // Of two as good, the one that leaves more of it heard.
        let cost =
            |(at, n): &(f64, i32)| (missing(*at) + n.unsigned_abs(), n.unsigned_abs(), *n < 0);
        let at = others.min_by_key(cost).map_or(leave, |(at, _)| at);
        (at, f64::from(missing(at)) > live.before * bar / own / 2.0)
    }
}

/// Where a song takes off when `before` seconds of it are to be heard until then: at `takeoff`, or, when
/// that comes too soon for it, as many phrases later as it takes.
pub(crate) fn later(takeoff: f64, before: f64, phrase: f64) -> f64 {
    takeoff + ((before - takeoff) / phrase + 1e-3).ceil().max(0.0) * phrase
}

/// The phrase of a song without a beat, in seconds: it has none to wait for.
pub(crate) const LATER: f64 = 1.0;

/// Where in a song of `secs` nobody has measured DJ Pro lets it in.
pub(crate) fn pro_enter(secs: Option<f64>) -> f64 {
    secs.map_or(PRO_ENTER, |s| PRO_ENTER.min(s * PRO_ENTER_SHARE))
}

/// The bars of the two ends of a song as DJ Pro counted them, put together when it keeps one tempo
/// all along: they are clearer at its start, and an end without a clear beat follows the other one.
/// Each on the first of a phrase.
fn counted(facts: &Facts, duration: Option<f64>) -> (Option<Pulse>, Option<Pulse>) {
    /// How far the two may be from a whole number of bars, in bars.
    const NEAR: f64 = 0.06;
    let Some(p) = facts.pro else { return (None, None) };
    let pulse =
        |g: Grid, anchor: f64, figure| Pulse { anchor, beat: 60.0 / g.bpm, bar: g.bar, figure };
    let start = p.enter.map(|g| pulse(g, p.takeoff_ms / 1000.0, p.takes));
    let end = p.exit.zip(duration).map(|(g, secs)| pulse(g, secs - g.beat_ms / 1000.0, p.leaves));
    let (Some(a), Some(b)) = (start, end) else {
        return (start.filter(|p| p.bar), end.filter(|p| p.bar));
    };
    if !b.bar {
        return (Some(a), Some(Pulse { bar: true, ..a }));
    }
    let bar = 4.0 * b.beat;
    if !a.bar {
        let away = ((b.anchor - a.anchor) / bar).round() * bar;
        return (Some(Pulse { anchor: b.anchor - away, ..b }), Some(b));
    }
    let bars = (b.anchor - a.anchor) / (2.0 * (a.beat + b.beat));
    if (bars - bars.round()).abs() <= NEAR {
        let more = bars.round().rem_euclid(PHRASE);
        return (Some(a), Some(Pulse { anchor: b.anchor - more * bar, ..b }));
    }
    (Some(a), Some(b))
}

/// The beat the old song leaves on, one that ends a phrase, and how many bars its phrases are
/// counted in: with only its beat known, one bar is as good as another.
fn exit(facts: &Facts, duration: f64) -> Option<(Pulse, f64)> {
    let whole = counted(facts, Some(duration)).1.map(|x| (x, PHRASE));
    whole.or_else(|| pulse(facts, duration, duration).map(|beat| (beat.slow(), 1.0)))
}

/// Where the new song takes off.
enum Takeoff {
    At(f64, f64),
    /// On a bar of this beat, the mix coming in at the instant given.
    Near(Pulse, f64),
}

impl Takeoff {
    /// `before`: how much of the new song is heard until then.
    fn of(&self, before: f64) -> f64 {
        match self {
            Self::At(at, phrase) => later(*at, before, *phrase),
            Self::Near(y, from) => {
                let bar = 4.0 * y.beat;
                y.anchor + ((from + before - y.anchor) / bar).round() * bar
            }
        }
    }
}

/// The beat of the new song and where it takes off.
fn enter(facts: &Facts, secs: Option<f64>) -> Option<(Pulse, Takeoff)> {
    if let Some(y) = counted(facts, secs).0 {
        if secs.is_none_or(|s| s - y.anchor >= PRO_PLAY) {
            return Some((y, Takeoff::At(y.anchor, 16.0 * y.beat)));
        }
    }
    let at = pro_enter(secs);
    let y = pulse(facts, secs.unwrap_or(f64::MAX), at)?.slow();
    Some((y, Takeoff::Near(y, at)))
}

/// The start moved so that the beats of both songs fall together, on a bar when both are known.
fn align(
    now: f64,
    start: f64,
    duration: f64,
    out: &Side,
    incoming: &Side,
    in_start: f64,
) -> Option<(f64, BeatMatch)> {
    let (a, b): (Grid, Grid) = (out.facts.ending?, incoming.facts.intro?);
    let (ratio, ride) = stretch_ratio(a.bpm, b.bpm, !out.seen)?;
    let (out_beat, in_beat) = (60.0 / a.bpm, 60.0 / b.bpm);
    let out_anchor = duration - a.beat_ms / 1000.0;
    let in_anchor = b.beat_ms / 1000.0;
    let same_octave = (a.bpm / (b.bpm * ratio) - 1.0).abs() < 0.01;
    let bars = same_octave && a.bar && b.bar;
    let period = if bars { 4.0 * out_beat } else { out_beat.min(in_beat / ratio) };
    let in_period = if bars { 4.0 * in_beat } else { in_beat };
    let first_in = in_anchor + ((in_start - in_anchor) / in_period).ceil() * in_period;
    // How long after the mix starts the new song's first beat is heard.
    let until_beat = (first_in - in_start) / ratio;
    let mut shift = wrap(out_anchor - (start + until_beat), period);
    if start + shift < now {
        shift += period;
    }
    if start + shift > duration - MIN_ALIGN {
        return None;
    }
    let found = BeatMatch { ratio, ride, out_anchor, out_beat, in_anchor, in_beat };
    Some((start + shift, found))
}

/// The beats around some place of a song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pulse {
    pub anchor: f64,
    pub beat: f64,
    /// The anchor is the first of a bar.
    pub bar: bool,
    /// What its drums draw from there on, when it was heard for DJ Pro.
    pub figure: Option<Figure>,
}

impl Pulse {
    /// A fast song is counted at half its beat, as where DJ Pro measures it.
    fn slow(self) -> Self {
        let fast = 60.0 / self.beat > super::sections::FASTEST;
        Self { beat: if fast { 2.0 * self.beat } else { self.beat }, ..self }
    }
}

fn plain(anchor: f64, g: Grid) -> Pulse {
    Pulse { anchor, beat: 60.0 / g.bpm, bar: g.bar, figure: None }
}

/// From where, in what beat, and what the drums of a song draw where it comes in and where it is left.
fn figures(p: &Pro, duration: f64) -> [Option<(f64, f64, Figure)>; 2] {
    let of = |at: f64, g: Grid, figure: Option<Figure>| figure.map(|f| (at, 60.0 / g.bpm, f));
    [
        p.enter.and_then(|g| of(p.takeoff_ms / 1000.0, g, p.takes)),
        p.exit.and_then(|g| of(duration - g.beat_ms / 1000.0, g, p.leaves)),
    ]
}

/// `at` is anywhere in the song. A song whose two ends agree has the same beat in between; one that
/// speeds up and slows down, only near where it was measured.
pub(crate) fn pulse(facts: &Facts, duration: f64, at: f64) -> Option<Pulse> {
    let found = beat_at(facts, duration, at)?;
    // The drums DJ Pro heard, of the end of the song that is closer, told from this anchor on.
    let Some(pro) = facts.pro else { return Some(found) };
    let closer = |a: &(f64, f64, Figure), b: &(f64, f64, Figure)| {
        (a.0 - at).abs().total_cmp(&(b.0 - at).abs())
    };
    let figure = figures(&pro, duration).into_iter().flatten().min_by(closer).and_then(
        |(from, beat, it)| {
            let beats = (found.anchor - from) / beat;
            let same =
                (beat / found.beat - 1.0).abs() < 0.01 && (beats - beats.round()).abs() < 0.2;
            same.then(|| it.turned(beats.round().rem_euclid(4.0) as usize))
        },
    );
    Some(Pulse { figure, ..found })
}

fn beat_at(facts: &Facts, duration: f64, at: f64) -> Option<Pulse> {
    let start = facts.intro.map(|g| plain(g.beat_ms / 1000.0, g));
    let end = facts
        .ending
        .filter(|_| duration < f64::MAX)
        .map(|g| plain(duration - g.beat_ms / 1000.0, g));
    let bent = |g: Option<Grid>| g.is_some_and(|g| g.bent);
    let either = bent(facts.intro) || bent(facts.ending);
    if let Some((a, b)) = start.zip(end).filter(|_| !either) {
        // Each end counts them on its own: a song that wanders in between seldom says so twice.
        let count = |beat: f64| (b.anchor - a.anchor) / beat;
        let whole = count(a.beat).round();
        let agree = |beat: f64| (count(beat) - whole).abs() < 0.25;
        if whole >= 1.0 && agree(a.beat) && agree(b.beat) {
            let beat = (b.anchor - a.anchor) / whole;
            return Some(Pulse { beat, bar: a.bar && b.bar && whole % 4.0 == 0.0, ..a });
        }
    }
    let close = |p: &Pulse, g| !bent(g) || (at - p.anchor).abs() <= NEAR_BENT;
    // Or around the strong part DJ Pro found.
    let strong = facts
        .pro
        .and_then(|p| p.enter.filter(|g| g.bar).map(|g| (p.takeoff_ms / 1000.0, g)))
        .map(|(anchor, g)| Pulse { bar: true, ..plain(anchor, g) });
    start
        .filter(|p| at <= NEAR_START && close(p, facts.intro))
        .or(end.filter(|p| at >= duration - NEAR_END && close(p, facts.ending)))
        .or(strong.filter(|p| {
            (at - p.anchor).abs() <= NEAR_START && close(p, facts.pro.and_then(|p| p.enter))
        }))
}

/// A change by hand put on the beat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cue {
    pub beats: BeatMatch,
    /// Where the new song starts: up to a beat, or a bar, after `in_start`.
    pub incoming_start: f64,
    /// If that moment is missed, it can start a beat or a bar later, in seconds of the old song.
    pub every: f64,
}

/// The old song is at `at` when the mix starts, and the new one was to start at `in_start`. Nobody
/// waits for the beat: the new song gives up as much of its start as it takes. `both`: the speed of
/// the old song can be moved too. `halves`: of DJ Pro, that also puts the drums of one on those of the other, and whether that goes for
/// bars that are known too ([`rhythm::by_halves`]).
pub(crate) fn cue(
    (a, at): (Pulse, f64),
    (b, in_start): (Pulse, f64),
    both: bool,
    halves: Option<bool>,
) -> Option<Cue> {
    let (ratio, ride) = stretch_ratio(60.0 / a.beat, 60.0 / b.beat, both)?;
    let same_octave = (b.beat / (a.beat * ratio) - 1.0).abs() < 0.01;
    let bars = same_octave && a.bar && b.bar;
    let drums = a.figure.zip(b.figure).filter(|_| same_octave);
    let turn = halves
        .filter(|halves| *halves || !bars)
        .and(drums)
        .and_then(|(old, new)| old.turn(&new, bars));
    let period = if bars || turn.is_some() { 4.0 * b.beat } else { b.beat };
    let anchor = b.anchor + turn.unwrap_or(0) as f64 * b.beat;
    let on_beat = anchor + (at - a.anchor) * ratio;
    let beats = BeatMatch {
        ratio,
        ride,
        out_anchor: a.anchor,
        out_beat: a.beat,
        in_anchor: anchor,
        in_beat: b.beat,
    };
    Some(Cue {
        beats,
        incoming_start: in_start + (on_beat - in_start).rem_euclid(period),
        // A beat later the drums would not be together any more.
        every: if turn.is_some() { period } else { b.beat } / ratio,
    })
}

/// `plan`, which was made without knowing how the beats meet, with the songs put on them. The old
/// song will be at `soon` by the time the mix is ready.
pub(crate) fn meet(
    plan: &Plan,
    a: Pulse,
    b: Pulse,
    soon: f64,
    both: bool,
    halves: bool,
) -> Option<Plan> {
    let (ratio, _) = stretch_ratio(60.0 / a.beat, 60.0 / b.beat, both)?;
    let mut start = plan.start.max(soon);
    let mut enters = plan.incoming_start;
    if let Some(live) = plan.pro {
        // They change hands on a bar of the old song, and the new one is then where it was to be.
        let before = plan.fade * live.before / live.bars();
        let early = (start + before - a.anchor).rem_euclid(if a.bar { 4.0 } else { 1.0 } * a.beat);
        if start - early >= soon {
            start -= early;
        }
        enters = (enters - before * (ratio - 1.0)).max(0.0);
    }
    let cue = cue((a, start), (b, enters), both, plan.pro.map(|_| halves))?;
    Some(Plan { start, incoming_start: cue.incoming_start, beats: Some(cue.beats), ..*plan })
}

/// Where the new song starts: just before its first sound, when it is worth a jump.
pub(crate) fn lead_skip(facts: &Facts) -> f64 {
    match facts.lead_ms {
        Some(lead) if (300.0..=10_000.0).contains(&lead) => (lead - 100.0) / 1000.0,
        _ => 0.0,
    }
}

/// How much of a long soft start is given up, in whole bars: the full song then comes in where the
/// old one leaves, and the mix does not sink. `fade` in seconds of the new song.
fn soft_start(facts: &Facts, start: f64, fade: f64) -> f64 {
    let Some(loud) = facts.loud_ms else { return 0.0 };
    let more = loud / 1000.0 - start - LOUD_AT * fade;
    let bar = facts.intro.map_or(0.0, |g| 240.0 / g.bpm);
    let more = if bar > 0.0 {
        (more / bar).round().min((MAX_SOFT_SKIP / bar).floor()) * bar
    } else {
        more.min(MAX_SOFT_SKIP)
    };
    if more >= MIN_SOFT_SKIP {
        more
    } else {
        0.0
    }
}

/// How many times as fast the new song has to go to be at the old one's tempo, or at its half or
/// double, and whether the old one goes to meet it, which takes `both` being free to move.
pub(crate) fn stretch_ratio(bpm_out: f64, bpm_in: f64, both: bool) -> Option<(f64, bool)> {
    let near = |r: f64| r.ln().abs();
    let ratio = [1.0, 2.0, 0.5]
        .map(|octave| bpm_out / (bpm_in * octave))
        .into_iter()
        .filter(|r| (r - 1.0).abs() <= MAX_STRETCH || both && near(*r) <= RIDE_MOST.ln())
        .min_by(|a, b| near(*a).total_cmp(&near(*b)))?;
    let ratio = if (ratio - 1.0).abs() < MIN_STRETCH { 1.0 } else { ratio };
    Some((ratio, both && near(ratio) > RIDE_FROM.ln()))
}

/// Under this nobody hears two drums instead of one.
const PHASE_OK: f64 = 0.008;
const NUDGE_SHARE: f64 = 0.03;
const NUDGE_QUIET: f64 = 0.06;
const NUDGE_MAX: f64 = 2.0;
/// The tempo of a mix moves in steps of this, which nobody hears.
const RIDE_STEP: f64 = 0.004;
/// Where in the mix the new song is back at its own speed.
const RIDE_END: f64 = 0.93;

/// What to do about the beats, heard to be this far apart.
#[derive(Debug, PartialEq)]
pub(crate) enum Phase {
    Together,
    /// This speed for this many seconds brings them together.
    Nudge(f64, f64),
    /// Too far: better each at its own tempo.
    Apart,
}

impl BeatMatch {
    /// How far ahead of the old song's beat the new one's is, both positions read at once.
    pub fn error(&self, out_pos: f64, in_pos: f64) -> f64 {
        let fine = self.out_beat.min(self.in_beat / self.ratio);
        let (new, old) = (in_pos - self.in_anchor, out_pos - self.out_anchor);
        wrap(new / self.ratio - old, fine)
    }

    /// How fast the old song goes at the share `p` of the mix, for songs that change hands at
    /// `change`; the new one goes `ratio` times as fast, which at the end is its own speed.
    pub fn speed(&self, p: f64, change: f64) -> f64 {
        if !self.ride {
            return 1.0;
        }
        let part = |from: f64, to: f64| super::smooth((p - from) / (to - from));
        let steps = (self.ratio.ln().abs() / RIDE_STEP).ceil();
        let way = (part(0.05, change) + part(change, RIDE_END)) / 2.0;
        self.ratio.powf(-(way * steps).round() / steps)
    }

    /// `quiet`: the new song is hardly heard yet, and takes a stronger pull.
    pub fn correct(&self, error: f64, quiet: bool) -> Phase {
        let most = if quiet { NUDGE_QUIET } else { NUDGE_SHARE };
        if error.abs() < PHASE_OK {
            return Phase::Together;
        }
        // With both songs on the move, the rest of it at the next check.
        let error =
            if self.ride { error.clamp(-most * NUDGE_MAX, most * NUDGE_MAX) } else { error };
        let secs = (error.abs() / most).min(NUDGE_MAX);
        let share = -error / secs;
        if share.abs() > most + 1e-9 {
            return Phase::Apart;
        }
        Phase::Nudge(self.ratio * (1.0 + share), secs)
    }
}

/// The next speed on the way back to the song's own, `step` of it nearer.
pub(crate) fn ease(speed: f64, step: f64) -> f64 {
    speed + (1.0 - speed).clamp(-step, step)
}

/// How long the old song takes to go: it must be gone before its file ends.
pub(crate) fn outgoing_fade(fade: f64, left: f64) -> f64 {
    fade.min((left - END_HEADROOM).max(0.6))
}

/// The beat a loop roll starts on and its length: the first past 45 % of the fade, with room for
/// the beat it takes and its two and a half beats of repeats.
pub(crate) fn roll(
    start: f64,
    fade_out: f64,
    duration: f64,
    ending: Option<Grid>,
) -> Option<(f64, f64)> {
    let grid = ending.filter(|g| (60.0..=200.0).contains(&g.bpm))?;
    let beat = 60.0 / grid.bpm;
    let anchor = duration - grid.beat_ms / 1000.0;
    let wanted = start + 0.45 * fade_out;
    if anchor < wanted {
        return None;
    }
    let at = anchor - ((anchor - wanted) / beat).floor() * beat;
    (at + 3.5 * beat <= duration && duration - at <= 30.0).then_some((at, beat))
}

/// How much quieter, in dB, a louder new song comes in. Loudness as YouTube gives it.
pub(crate) fn trim_db(out: Option<f64>, incoming: Option<f64>) -> f64 {
    let louder = incoming.zip(out).map_or(0.0, |(i, o)| i - o);
    if louder < 1.0 {
        0.0
    } else {
        -louder.min(6.0)
    }
}

/// How far down, in dB, a louder old song goes to meet the new one, so that nothing falls when that one
/// is left alone. The new one is not turned up instead: most songs already go as far as they can.
pub(crate) fn drop_db(out: Option<f64>, incoming: Option<f64>) -> f64 {
    trim_db(incoming, out)
}

/// Into half a period to either side of 0.
fn wrap(x: f64, period: f64) -> f64 {
    let y = x.rem_euclid(period);
    if y > period / 2.0 {
        y - period
    } else {
        y
    }
}

#[cfg(test)]
mod tests {
    use super::super::facts::Pro;
    use super::*;

    fn grid(bpm: f64, beat_ms: f64, bar: bool) -> Option<Grid> {
        Some(Grid { bpm, beat_ms, bar, bent: false })
    }

    #[test]
    fn nothing_known_starts_a_fade_before_the_end() {
        let plan = natural(10.0, 200.0, 6.0, &Side::default(), &Side::default(), true);
        let expected =
            Plan { start: 194.0, incoming_start: 0.0, fade: 6.0, beats: None, pro: None };
        assert_eq!(plan, expected);
        assert_eq!(natural(0.0, 8.0, 6.0, &Side::default(), &Side::default(), true).fade, 4.0);
    }

    #[test]
    fn the_mix_ends_with_the_music_and_skips_the_silence_ahead() {
        let mut out = Side::default();
        out.facts.tail_ms = Some(9_000.0);
        let mut next = Side::default();
        next.facts.lead_ms = Some(2_100.0);
        let plan = natural(10.0, 200.0, 6.0, &out, &next, true);
        assert_eq!((plan.start, plan.incoming_start), (185.0, 2.0));
        // Under two seconds there is no tail worth the name.
        out.facts.tail_ms = Some(1_900.0);
        assert_eq!(natural(10.0, 200.0, 6.0, &out, &next, true).start, 194.0);
    }

    #[test]
    fn a_song_that_goes_down_by_itself_is_left_while_it_is_still_heard() {
        let mut out = Side::default();
        out.facts.tail_ms = Some(2_500.0);
        let start = |out: &Side| natural(10.0, 200.0, 16.0, out, &Side::default(), true).start;
        assert_eq!(start(&out), 181.5);
        // Whole until 175 s: the mix is two thirds through by then.
        out.facts.falls_ms = Some(25_000.0);
        assert!((start(&out) - 164.6).abs() < 1e-9);
        // One that is only short of its end is mixed there, as always.
        out.facts.falls_ms = Some(6_000.0);
        assert_eq!(start(&out), 181.5);
        // And never too much of a song is given up.
        out.facts.falls_ms = Some(55_000.0);
        assert_eq!(start(&out), 156.5);
    }

    #[test]
    fn a_long_soft_start_is_given_up_in_whole_bars() {
        let mut out = Side::default();
        out.facts.ending = grid(120.0, 1_300.0, true);
        let mut next = Side::default();
        next.facts.intro = grid(125.0, 200.0, true);
        let whole = natural(10.0, 200.0, 16.0, &out, &next, true);
        // Bars of 1.92 s; the full song at 15.4 s.
        next.facts.loud_ms = Some(15_500.0);
        let plan = natural(10.0, 200.0, 16.0, &out, &next, true);
        assert!((plan.incoming_start - 3.0 * 1.92).abs() < 1e-9, "{plan:?}");
        assert_eq!((plan.start, plan.fade, plan.beats), (whole.start, whole.fade, whole.beats));
        let heard = (15.4 - plan.incoming_start) / plan.beats.unwrap().ratio / plan.fade;
        assert!((0.53..0.67).contains(&heard), "{heard}");
        // One that is over before the old song leaves is heard whole, and so is any at another speed.
        next.facts.loud_ms = Some(12_000.0);
        assert_eq!(natural(10.0, 200.0, 16.0, &out, &next, true).incoming_start, 0.0);
        next.facts.loud_ms = Some(15_500.0);
        assert_eq!(natural(10.0, 200.0, 16.0, &out, &next, false).incoming_start, 0.0);
        next.facts.loud_ms = Some(29_000.0);
        let plan = natural(10.0, 200.0, 10.0, &out, &next, true);
        assert!((plan.incoming_start - 8.0 * 1.92).abs() < 1e-9, "{plan:?}");
        // Without a beat, just as much as it takes, after the silence ahead.
        next.facts = Facts { lead_ms: Some(1_100.0), loud_ms: Some(20_000.0), ..Facts::default() };
        let plan = natural(10.0, 200.0, 16.0, &out, &next, true);
        assert!((plan.incoming_start - (20.0 - 9.6)).abs() < 1e-9, "{plan:?}");
    }

    #[test]
    fn matched_songs_share_their_bars() {
        let mut out = Side::default();
        out.facts.ending = grid(120.0, 1_300.0, true);
        out.facts.tail_ms = Some(0.0);
        let mut next = Side::default();
        next.facts.intro = grid(124.0, 700.0, true);
        for fade in [3.0, 6.0, 9.0] {
            let plan = natural(10.0, 200.0, fade, &out, &next, true);
            let beats = plan.beats.unwrap();
            assert!((beats.ratio - 120.0 / 124.0).abs() < 1e-9);
            // The first bar of the new song is heard on a bar of the old one.
            let heard = plan.start + 0.7 / beats.ratio;
            let off = wrap(heard - (200.0 - 1.3), 2.0);
            assert!(off.abs() < 1e-9, "{fade}: {off}");
            assert!(plan.start >= 200.0 - 2.0 * fade - 1.0 && plan.start <= 200.0 - fade + 1.0);
            assert!(beats.error(plan.start, 0.0).abs() < 1e-9);
        }
        assert_eq!(natural(10.0, 200.0, 6.0, &out, &next, false).beats, None);
        // Farther apart, both move; one whose picture is watched does not.
        next.facts.intro = grid(100.0, 700.0, true);
        let beats = natural(10.0, 200.0, 6.0, &out, &next, true).beats.unwrap();
        assert!(beats.ride && (beats.ratio - 1.2).abs() < 1e-9);
        let watched = Side { seen: true, ..out };
        assert_eq!(natural(10.0, 200.0, 6.0, &watched, &next, true).beats, None);
        next.facts.intro = grid(170.0, 700.0, true);
        assert_eq!(natural(10.0, 200.0, 6.0, &out, &next, true).beats, None);
    }

    #[test]
    fn a_change_by_hand_lands_on_the_beat_anywhere_in_a_steady_song() {
        let cue = |(out, length, at): (&Facts, f64, f64),
                   (next, secs, start): (&Facts, f64, f64)| {
            cue((pulse(out, length, at)?, at), (pulse(next, secs, start)?, start), true, None)
        };
        // Bars of 2 s from 0.3 s on, to the end.
        let steady = Facts {
            intro: grid(120.01, 300.0, true),
            ending: grid(119.99, 1_700.0, true),
            ..Facts::default()
        };
        let next = Facts { intro: grid(125.0, 200.0, true), ..Facts::default() };
        for at in [12.0, 47.13, 101.9, 190.0] {
            let cue = cue((&steady, 200.0, at), (&next, 180.0, 0.0)).unwrap();
            assert!((0.0..1.92).contains(&cue.incoming_start), "{at}: {cue:?}");
            assert!(cue.beats.error(at, cue.incoming_start).abs() < 1e-6);
            let bar = wrap((cue.incoming_start - 0.2) / cue.beats.ratio - (at - 0.3), 2.0);
            assert!(bar.abs() < 1e-6 && (cue.every - 0.5).abs() < 1e-3, "{at}: {bar} {cue:?}");
        }
        // The new song from where it was left.
        let late = cue((&steady, 200.0, 50.0), (&steady, 200.0, 80.0)).unwrap();
        assert!((80.0..82.0).contains(&late.incoming_start));
        // One that changes tempo is only known near its ends.
        let live = Facts { intro: grid(117.0, 300.0, true), ..steady };
        assert_eq!(cue((&live, 200.0, 100.0), (&next, 180.0, 0.0)), None);
        // One played by hand, only close to where its beat was told.
        let bent = |g: Option<Grid>| g.map(|g| Grid { bent: true, ..g });
        let by_hand = Facts { intro: bent(steady.intro), ending: bent(steady.ending), ..steady };
        let on_beat = |at: f64| cue((&by_hand, 200.0, at), (&next, 180.0, 0.0)).is_some();
        assert!(on_beat(10.0) && on_beat(190.0));
        assert!(!on_beat(30.0) && !on_beat(100.0) && !on_beat(150.0));
        assert!(cue((&live, 200.0, 20.0), (&next, 180.0, 0.0)).is_some());
        assert!(cue((&live, 200.0, 150.0), (&next, 180.0, 0.0)).is_some());
        // Nor is one whose ends say almost the same, but not the same number of beats.
        let played = Facts { intro: grid(120.3, 300.0, true), ..steady };
        assert_eq!(cue((&played, 200.0, 100.0), (&next, 180.0, 0.0)), None);
        // A station has no end to count from.
        assert_eq!(cue((&live, f64::MAX, 150.0), (&next, 180.0, 0.0)), None);
    }

    #[test]
    fn every_mix_is_as_long_wherever_the_music_ends() {
        let mut out = Side::default();
        out.facts.ending = grid(120.0, 300.0, true);
        out.facts.tail_ms = Some(0.0);
        let mut next = Side::default();
        next.facts.intro = grid(120.0, 0.0, true);
        for (tail, fading, genre) in [
            (0.0, None, Genre::Unknown),
            (5_000.0, None, Genre::Energetic),
            (0.0, Some(20_000.0), Genre::Unknown),
            (0.0, Some(10_000.0), Genre::Soft),
        ] {
            (out.facts.tail_ms, out.facts.fade_out_ms, out.genre) = (Some(tail), fading, genre);
            let plan = natural(10.0, 200.0, 16.0, &out, &next, true);
            assert_eq!(plan.fade, 16.0);
            assert!((plan.start - (184.0 - tail / 1000.0)).abs() <= 1.0, "{plan:?}");
        }
    }

    #[test]
    fn beats_a_little_apart_are_pulled_together() {
        let beats = BeatMatch {
            ratio: 1.0,
            ride: false,
            out_anchor: 100.0,
            out_beat: 0.5,
            in_anchor: 0.0,
            in_beat: 0.5,
        };
        assert_eq!(beats.correct(beats.error(101.5, 1.505), false), Phase::Together);
        let error = beats.error(101.5, 1.53);
        assert!((error - 0.03).abs() < 1e-9);
        let Phase::Nudge(speed, secs) = beats.correct(error, false) else { panic!() };
        assert!(((speed - 1.0) * secs + error).abs() < 1e-9 && speed < 1.0);
        assert_eq!(beats.correct(0.09, false), Phase::Apart);
        let mut speed = 1.07;
        for _ in 0..4 {
            speed = ease(speed, 0.02);
        }
        assert_eq!(speed, 1.0);
    }

    #[test]
    fn a_roll_needs_its_beat_inside_the_fade() {
        let (at, beat) = roll(194.0, 5.75, 200.0, grid(120.0, 100.0, false)).unwrap();
        assert_eq!(beat, 0.5);
        assert!((196.5..197.1).contains(&at) && ((199.9 - at) / 0.5).fract().min(1.0) < 1e-6);
        assert_eq!(roll(197.0, 2.75, 200.0, grid(70.0, 100.0, false)), None);
        assert_eq!(roll(194.0, 5.75, 200.0, None), None);
    }

    fn pro_side(bpm: f64, exit_ms: f64, takeoff_ms: f64) -> Side {
        let beat = |beat_ms| Some(Grid { bpm, beat_ms, bar: true, bent: false });
        let pro = Pro {
            exit: beat(exit_ms),
            solid_ms: 4_000.0,
            enter: beat(takeoff_ms),
            takeoff_ms,
            ..Pro::default()
        };
        let facts = Facts { tail_ms: Some(2_000.0), pro: Some(pro), ..Facts::default() };
        Side { facts, ..Side::default() }
    }

    #[test]
    fn a_plan_made_without_the_beats_is_put_on_them() {
        let none = Side::default();
        let plan = pro(10.0, 200.0, None, &none, &none, true).unwrap();
        let (a, b) = (
            Pulse { anchor: 180.3, beat: 0.5, bar: true, figure: None },
            Pulse { anchor: 31.0, beat: 0.6, bar: true, figure: None },
        );
        let met = meet(&plan, a, b, 100.0, true, true).unwrap();
        let (beats, live) = (met.beats.unwrap(), met.pro.unwrap());
        let before = met.fade * live.before / live.bars();
        assert!(wrap(met.start + before - a.anchor, 2.0).abs() < 1e-9, "{met:?}");
        assert!(beats.error(met.start, met.incoming_start).abs() < 1e-9);
        let takeoff = met.incoming_start + before * beats.ratio;
        assert!((0.0..2.4).contains(&(takeoff - 30.0 - before)), "{met:?}");
        // With no time left it starts as soon as it can, on the beat all the same.
        let late = meet(&plan, a, b, 190.0, true, true).unwrap();
        assert!(
            late.start == 190.0
                && late.beats.unwrap().error(190.0, late.incoming_start).abs() < 1e-9
        );
    }

    /// "That it gets its speed back little by little, until it goes as fast as it is."
    #[test]
    fn the_tempo_goes_from_one_song_to_the_other() {
        for (bpm_out, bpm_in) in [(90.0, 120.0), (120.0, 90.0), (128.0, 110.0), (70.0, 128.0)] {
            let (ratio, ride) = stretch_ratio(bpm_out, bpm_in, true).unwrap();
            let beats = BeatMatch {
                ratio,
                ride,
                out_anchor: 0.0,
                out_beat: 60.0 / bpm_out,
                in_anchor: 0.0,
                in_beat: 60.0 / bpm_in,
            };
            for change in [0.4, 0.6] {
                let old = |p: f64| beats.speed(p, change);
                // Each starts, or ends, as fast as it is.
                assert!(old(0.0) == 1.0 && (old(1.0) * ratio - 1.0).abs() < 1e-9);
                let halfway = [old(change), old(change) * ratio];
                assert!(halfway.iter().all(|s| (0.85..1.18).contains(s)), "{halfway:?}");
                let steps = (0..500).map(|n| f64::from(n) / 500.0).map(|p| old(p + 0.002) / old(p));
                assert!(steps.into_iter().all(|s| (s - 1.0).abs() < 0.0085));
            }
        }
        // Near enough, or with only one of them free, the old song stays as it is.
        assert!(!stretch_ratio(120.0, 124.0, true).unwrap().1);
        assert!(!stretch_ratio(120.0, 108.0, false).unwrap().1);
        assert_eq!(stretch_ratio(120.0, 100.0, false), None);
    }

    /// "Is it working out the best moment to end the song that plays?": not where its rhythm has
    /// stopped, when a phrase sooner or later still has it.
    #[test]
    fn dj_pro_leaves_a_song_while_its_rhythm_plays() {
        // As above: it would be left at 171 s, and its last phrase ends at 195 s. Bars of 2 s.
        let next = pro_side(125.0, 0.0, 50_000.0);
        let made = |silent: std::ops::Range<f64>, now: f64| {
            let mut out = pro_side(120.0, 5_000.0, 40_000.0);
            let begins = |bit: &i32| 195.0 + f64::from(7 - bit) * 2.0;
            let bits = (0..64).filter(|bit| !silent.contains(&begins(bit)));
            let plays = Plays(bits.fold(0, |all, bit| all | 1 << bit));
            out.facts.pro.as_mut().unwrap().plays = Some(plays);
            let plan = pro(now, 200.0, Some(180.0), &out, &next, true).unwrap();
            meets(&plan, 50.0);
            (plan.start + 12.0, plan.pro.unwrap().bare)
        };
        assert_eq!(made(0.0..0.0, 10.0), (171.0, false));
        // A bar without drums at the end of a phrase is nothing: many end so.
        assert_eq!(made(169.0..171.0, 10.0), (171.0, false));
        // A break of eight bars right before: sooner, where all of it plays.
        assert_eq!(made(155.0..171.0, 10.0), (155.0, false));
        // One that is over by then is heard out, when the old song is still whole that far.
        assert_eq!(made(151.0..165.0, 10.0), (179.0, false));
        // Never where there is no time left to get there, and then the new drums do not wait.
        assert_eq!(made(155.0..195.0, 150.0), (171.0, true));
    }

    /// The bars the new song has been playing for, as long as it stays with the old one.
    fn meets(plan: &Plan, takeoff: f64) {
        let (beats, live) = (plan.beats.unwrap(), plan.pro.unwrap());
        let before = plan.fade * live.before / live.bars();
        assert!((plan.incoming_start + before * beats.ratio - takeoff).abs() < 1e-9, "{plan:?}");
        let leaves = plan.start + before;
        assert!((leaves - beats.out_anchor).abs() < 1e-9, "{plan:?}");
        assert!(beats.error(plan.start, plan.incoming_start).abs() < 1e-9, "{plan:?}");
        assert!((60.0 / beats.out_beat - 60.0 / beats.in_beat * beats.ratio).abs() < 1e-9);
    }

    #[test]
    fn dj_pro_leaves_at_the_end_of_a_phrase_and_takes_off_there() {
        // Bars of 2 s; phrases end 5 s before the end and every 8 s: the one that leaves it over
        // nearest to 20 s before its end.
        let (out, next) = (pro_side(120.0, 5_000.0, 40_000.0), pro_side(125.0, 0.0, 50_000.0));
        let plan = pro(10.0, 200.0, Some(180.0), &out, &next, true).unwrap();
        assert_eq!((plan.start, plan.fade), (159.0, 24.0));
        assert!(!plan.beats.unwrap().ride);
        meets(&plan, 50.0);
        // Farther apart, each goes its part of the way.
        let slower = pro_side(110.0, 0.0, 50_000.0);
        let plan = pro(10.0, 200.0, None, &out, &slower, true).unwrap();
        let beats = plan.beats.unwrap();
        assert!(beats.ride && (beats.ratio - 120.0 / 110.0).abs() < 1e-9);
        meets(&plan, 50.0);
        // Beats that cannot meet: nothing stretched, still at the end of a phrase, and only for a
        // moment.
        let far = pro(10.0, 200.0, None, &out, &pro_side(170.0, 0.0, 50_000.0), true).unwrap();
        assert_eq!((far.start, far.fade, far.beats, far.incoming_start), (165.0, 13.0, None, 44.0));
        assert!(far.pro.unwrap().apart);
    }

    /// The drums of a song that counts to two can be half a bar away from where its bars were thought to
    /// begin: the new one comes in two beats later, at the end of the old song and by hand.
    #[test]
    fn the_drums_of_the_new_song_fall_on_those_of_the_old_one() {
        let one = Figure::decode("b153d1d2b238f192c174a2f27737b1e1f1a7b0747837a1e1").unwrap();
        let with = |mut side: Side, figure| {
            let pro = side.facts.pro.as_mut().unwrap();
            (pro.takes, pro.leaves) = (Some(figure), Some(figure));
            side
        };
        let out = with(pro_side(120.0, 5_000.0, 40_000.0), one);
        let next = |turned| with(pro_side(125.0, 0.0, 50_000.0), one.turned(turned));
        let plan = |turned| pro(10.0, 200.0, Some(180.0), &out, &next(turned), true).unwrap();
        meets(&plan(0), 50.0);
        meets(&plan(2), 50.0 + 2.0 * 0.48);
        assert_eq!(plan(0).start, plan(2).start);
        // A fast merengue is counted at half its speed, and half a bar of it is one beat.
        let fast = |mut side: Side, style| {
            side.kind = Kind { style: Some(style), family: Some("tropical") };
            side
        };
        let plan = |turned, style| {
            let out = fast(with(pro_side(75.0, 5_000.0, 40_000.0), one), style);
            let next = fast(with(pro_side(75.0, 0.0, 50_000.0), one.turned(turned)), style);
            pro(10.0, 200.0, Some(180.0), &out, &next, true).unwrap().incoming_start
        };
        assert!((plan(1, "merengue") - plan(0, "merengue") - 2.4).abs() < 1e-9);
        assert_eq!(plan(1, "bachata"), plan(0, "bachata"));

        let heard = |anchor, beat, bar, turned| Pulse {
            anchor,
            beat,
            bar,
            figure: Some(one.turned(turned)),
        };
        let (a, b) = (heard(100.0, 0.5, true, 0), |bar, turned| heard(30.0, 0.5, bar, turned));
        let by_hand = |b, halves| cue((a, 104.0), (b, 30.0), true, halves).unwrap();
        assert_eq!(by_hand(b(true, 0), Some(true)).incoming_start, 30.0);
        let moved = by_hand(b(true, 2), Some(true));
        assert_eq!((moved.incoming_start, moved.every), (31.0, 2.0));
        for halves in [true, false] {
            assert_eq!(by_hand(b(false, 1), Some(halves)).incoming_start, 31.5);
        }
        // Where the bars are known for sure, they stay together.
        assert_eq!(by_hand(b(true, 2), Some(false)).incoming_start, 30.0);
        let club = |mut side: Side| {
            side.kind.family = Some("electronica");
            side
        };
        let plan = |turned| pro(10.0, 200.0, Some(180.0), &club(out), &club(next(turned)), true);
        assert_eq!(plan(0).unwrap().incoming_start, plan(2).unwrap().incoming_start);
        // The plain DJ transition goes on as it was.
        let plain = by_hand(b(true, 2), None);
        assert_eq!((plain.incoming_start, plain.every), (30.0, 0.5));
    }

    /// Strong from its first seconds on, it has no room for the mix before: a phrase later it does.
    #[test]
    fn a_song_that_begins_at_once_waits_for_a_later_phrase() {
        let (out, next) = (pro_side(120.0, 5_000.0, 40_000.0), pro_side(125.0, 0.0, 3_000.0));
        let plan = pro(10.0, 200.0, Some(180.0), &out, &next, true).unwrap();
        let phrase = 16.0 * 0.48;
        let before = plan.fade * plan.pro.unwrap().before / plan.pro.unwrap().bars();
        assert!((0.0..phrase).contains(&plan.incoming_start), "{plan:?}");
        meets(&plan, 3.0 + ((before * 1.0417 - 3.0) / phrase).ceil() * phrase);
        let far = pro(10.0, 200.0, None, &out, &pro_side(170.0, 0.0, 3_000.0), true).unwrap();
        assert!((0.0..2.0).contains(&far.incoming_start) && far.beats.is_none(), "{far:?}");
    }

    #[test]
    fn dj_pro_acts_without_its_measures() {
        // Nothing at all: the new song comes in at its second 30, and the old one is over 20 s before its end.
        let none = Side::default();
        let plan = pro(10.0, 200.0, None, &none, &none, true).unwrap();
        assert_eq!((plan.start, plan.fade, plan.incoming_start), (156.0, 24.0, 30.0));
        assert!(plan.pro.is_some() && plan.beats.is_none());
        // With only the beat of both ends known, they meet on a bar.
        let (mut out, mut next) = (Side::default(), Side::default());
        out.facts.ending = grid(120.0, 500.0, true);
        next.facts.intro = grid(125.0, 100.0, true);
        let plan = pro(10.0, 200.0, Some(180.0), &out, &next, true).unwrap();
        assert_eq!(plan.fade, 24.0);
        assert!((29.0..31.0).contains(&plan.incoming_start), "{plan:?}");
        let takeoff = plan.beats.unwrap().in_anchor;
        meets(&plan, takeoff);
        let bars = (takeoff - 0.1) / 1.92;
        assert!((bars - bars.round()).abs() < 1e-9, "{bars}");
    }

    #[test]
    fn the_two_ends_of_a_song_agree_on_its_bars() {
        // Three bars into a phrase of its start.
        let Facts { pro: Some(p), .. } = pro_side(120.0, 4_000.0, 38_000.0).facts else { panic!() };
        let facts = |pro| Facts { pro: Some(pro), ..Facts::default() };
        let end = |pro| counted(&facts(pro), Some(200.0)).1.unwrap().anchor;
        assert_eq!(end(p), 190.0);
        // One with a tempo and no bars takes those of the other.
        let loose = |g: Option<Grid>| g.map(|g| Grid { bar: false, ..g });
        assert_eq!(end(Pro { exit: loose(p.exit), ..p }), 38.0);
        let start = counted(&facts(Pro { enter: loose(p.enter), ..p }), Some(200.0)).0.unwrap();
        assert_eq!((start.anchor, start.bar), (38.0, true));
    }

    #[test]
    fn dj_pro_acts_after_a_jump_near_the_end() {
        let (out, next) = (pro_side(120.0, 5_000.0, 40_000.0), pro_side(125.0, 0.0, 50_000.0));
        let none = Side::default();
        let mut last = 25.0;
        for now in [165.0, 172.0, 178.0, 184.0, 188.0] {
            let plan = pro(now, 200.0, Some(180.0), &out, &next, true).unwrap();
            assert!(plan.start >= now + PRO_READY && plan.start + plan.fade <= 198.001, "{plan:?}");
            assert!(plan.fade <= last && plan.incoming_start > 30.0, "{plan:?}");
            last = plan.fade;
            let plan = pro(now, 200.0, None, &none, &none, true).unwrap();
            assert!(plan.start >= now + PRO_READY && plan.incoming_start == 30.0, "{plan:?}");
        }
        // The last seconds are for the usual mix.
        assert_eq!(pro(193.0, 200.0, None, &out, &next, true), None);
    }

    #[test]
    fn a_short_song_gives_up_less_of_its_beginning() {
        let (out, next) = (pro_side(120.0, 5_000.0, 40_000.0), pro_side(125.0, 0.0, 50_000.0));
        let plan = pro(10.0, 200.0, Some(100.0), &out, &next, true).unwrap();
        assert!((20.0..=30.0).contains(&plan.incoming_start), "{plan:?}");
        assert_eq!(pro(10.0, 200.0, Some(55.0), &out, &next, true), None);
        assert_eq!((pro_enter(None), pro_enter(Some(80.0))), (30.0, 20.0));
    }

    #[test]
    fn only_a_louder_song_is_turned_down() {
        assert_eq!(trim_db(Some(-3.0), Some(1.0)), -4.0);
        assert_eq!(trim_db(Some(-9.0), Some(3.0)), -6.0);
        assert_eq!(trim_db(Some(1.0), Some(-3.0)), 0.0);
        assert_eq!(trim_db(None, Some(3.0)), 0.0);
        assert_eq!(drop_db(Some(-7.0), Some(-10.5)), -3.5);
        assert_eq!(drop_db(Some(-10.5), Some(-7.0)), 0.0);
        assert_eq!(drop_db(Some(-7.0), Some(-19.0)), -6.0);
    }
}
