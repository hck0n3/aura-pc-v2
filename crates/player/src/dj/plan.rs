//! When a mix starts and how the two beats are put together. Port of the decisions of
//! `CrossfadePlanning.kt`, `DjMixPlanning.kt` and `DjBeatPlanning.kt` from Aura for Android. All in
//! seconds; the position in a song is its media time.

use super::facts::{Facts, Grid};
use super::style::{Genre, Handover};

/// The new song is stretched by this share at most, and not at all under the second.
const MAX_STRETCH: f64 = 0.10;
const MIN_STRETCH: f64 = 0.002;
/// Closer than this to the mix, or to the end of the song, the start is not moved any more.
const MIN_ALIGN: f64 = 2.0;
/// Every song keeps at least this much before its own mix, or a wrong tail would eat it.
const MIN_PLAY: f64 = 3.0;
const PHRASE_BARS: f64 = 8.0;
const PHRASE_MAX_EARLY_BARS: f64 = 4.0;
/// The most a mix grows to reach a phrase or to cover a mastered fade-out: at most twice itself.
const MAX_STRETCH_SECS: f64 = 8.0;
/// How far from the ends of a song the beats measured there are trusted, when the two ends do not
/// say that it keeps one tempo all along.
const NEAR_START: f64 = 35.0;
const NEAR_END: f64 = 65.0;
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
    /// Dance music, made to be mixed.
    pub club: bool,
}

/// Both songs on one beat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BeatMatch {
    /// The speed of the new song while they are together.
    pub ratio: f64,
    out_anchor: f64,
    out_beat: f64,
    in_anchor: f64,
    in_beat: f64,
}

/// A mix at the end of a song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Plan {
    /// Where in the old song it starts.
    pub start: f64,
    /// Where in the new one: past its silence.
    pub incoming_start: f64,
    pub fade: f64,
    pub beats: Option<BeatMatch>,
    /// How DJ Pro hands one song over to the other. `None` for the mixes of the DJ transition.
    pub pro: Option<Handover>,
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
    let longest = fade + fade.min(MAX_STRETCH_SECS);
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
    // A mastered fade-out: mixed over the chorus going away, earlier and longer. Never a ballad's
    // farewell.
    let mut longer = false;
    if let Some(from_end) = out.facts.fade_out_ms.filter(|_| out.genre != Genre::Soft) {
        let earlier = duration - (from_end / 1000.0).min(longest);
        if earlier < start && earlier >= MIN_PLAY {
            (start, longer) = (earlier, true);
        }
    }
    let room = if longer { 0.0 } else { longest - fade - tail };
    let mut beats = None;
    if natural && start - now >= MIN_ALIGN {
        if let Some((at, phrase, found)) =
            align(now, start, duration, room, out, incoming, incoming_start)
        {
            start = at;
            longer |= phrase;
            beats = Some(found);
        }
    }
    let fade = if longer { (duration - start - END_HEADROOM).clamp(fade, longest) } else { fade };
    // Whole bars more: the beats still fall together.
    let ratio = beats.map_or(1.0, |b| b.ratio);
    let soft =
        if natural { soft_start(&incoming.facts, incoming_start, fade * ratio) } else { 0.0 };
    Plan { start, incoming_start: incoming_start + soft, fade, beats, pro: None }
}

/// The bars of a DJ Pro mix, before and after the moment the new song takes off: as long as the
/// music takes it. Two dance tracks are blended for longer than two songs that are sung.
fn bars(bpm: f64, club: bool) -> (f64, f64) {
    if club {
        (10.0, 6.0)
    } else if bpm > 110.0 {
        (8.0, 4.0)
    } else {
        (5.0, 3.0)
    }
}

/// Two songs without a beat in common are together for less long, in seconds.
const PRO_APART: (f64, f64) = (8.0, 4.0);
/// A new song goes on for at least this long after DJ Pro has let it in.
const PRO_PLAY: f64 = 45.0;

/// A DJ Pro mix: the old song leaves when a phrase of it ends, and the new one, let in on its way,
/// takes off right there with a strong part. `None` when too little is known of either, or there is
/// no longer time for it. `next_secs`: how long the new song is, when it is known.
pub(crate) fn pro(
    now: f64,
    duration: f64,
    next_secs: Option<f64>,
    out: &Side,
    incoming: &Side,
    natural: bool,
) -> Option<Plan> {
    let (a, b) = (out.facts.pro?, incoming.facts.pro?);
    let end = duration - out.facts.tail_ms.unwrap_or(0.0) / 1000.0;
    let end = end.min(duration - END_HEADROOM);
    let solid = duration - a.solid_ms / 1000.0;
    let takeoff = b.takeoff_ms / 1000.0;
    let grids = a.exit.zip(b.enter).filter(|_| natural);
    let matched = grids.and_then(|(x, y)| Some((x, y, stretch_ratio(x.bpm, y.bpm)?)));
    let (leave, before, after, bar, beats) = match matched {
        Some((x, y, ratio)) => {
            let bar = 240.0 / x.bpm;
            let (before, after) = bars(x.bpm, out.club && incoming.club);
            let (before, after) = (before * bar, after * bar);
            // The last phrase that ends with the music still whole and room for the rest of the mix.
            let phrase = duration - x.beat_ms / 1000.0;
            let late = phrase - (end - after).min(solid + 0.1);
            let leave = phrase - (late / (4.0 * bar) - 1e-3).ceil().max(0.0) * 4.0 * bar;
            let beats = BeatMatch {
                ratio,
                out_anchor: leave,
                out_beat: 60.0 / x.bpm,
                in_anchor: takeoff,
                in_beat: 60.0 / y.bpm,
            };
            (leave, before, after, bar, Some(beats))
        }
        None => {
            let (before, after) = PRO_APART;
            ((end - after).min(solid), before, after, 2.0, None)
        }
    };
    let (start, fade) = (leave - before, before + after);
    let incoming_start = takeoff - before * beats.map_or(1.0, |b| b.ratio);
    let lasts = next_secs.is_none_or(|secs| secs - takeoff >= PRO_PLAY + fade);
    // Never what the user has just jumped to, nor half of a song.
    let fits = start >= duration / 2.0 && now <= start + 0.05 && incoming_start > 0.0;
    (fits && lasts).then(|| Plan {
        start,
        incoming_start,
        fade,
        beats,
        pro: Some(Handover {
            at: before / fade,
            bar: bar / fade,
            blend: out.club && incoming.club,
            apart: false,
        }),
    })
}

/// The start moved so that the beats of both songs fall together, on a bar or a phrase when both
/// are known. Also whether it moved to a phrase, which makes the mix longer.
fn align(
    now: f64,
    start: f64,
    duration: f64,
    phrase_room: f64,
    out: &Side,
    incoming: &Side,
    in_start: f64,
) -> Option<(f64, bool, BeatMatch)> {
    let (a, b): (Grid, Grid) = (out.facts.ending?, incoming.facts.intro?);
    let ratio = stretch_ratio(a.bpm, b.bpm)?;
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
    // Counted from the last bar of the music, not of the silence after it.
    let bar = 4.0 * out_beat;
    let music_end = out.facts.tail_ms.filter(|_| bars && out.genre != Genre::Soft);
    let early = music_end.map_or(0.0, |tail| {
        let end = duration - tail / 1000.0;
        let last_bar = out_anchor - ((out_anchor - end) / bar).ceil() * bar;
        let bars_left = ((last_bar - (start + shift + until_beat)) / bar).round();
        if bars_left <= 0.0 {
            return 0.0;
        }
        let extra = (-bars_left).rem_euclid(PHRASE_BARS);
        let early = extra * bar;
        let fits = extra <= PHRASE_MAX_EARLY_BARS
            && early - shift.min(0.0) <= phrase_room
            && start + shift - early - now >= MIN_ALIGN;
        if fits {
            early
        } else {
            0.0
        }
    });
    let found = BeatMatch { ratio, out_anchor, out_beat, in_anchor, in_beat };
    Some((start + shift - early, early > 0.0, found))
}

/// The beats around some place of a song.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pulse {
    anchor: f64,
    beat: f64,
    /// The anchor is the first of a bar.
    bar: bool,
}

/// `at` is anywhere in the song. A song whose two ends agree has the same beat in between.
fn pulse(facts: &Facts, duration: f64, at: f64) -> Option<Pulse> {
    let start =
        facts.intro.map(|g| Pulse { anchor: g.beat_ms / 1000.0, beat: 60.0 / g.bpm, bar: g.bar });
    let end = facts.ending.filter(|_| duration < f64::MAX).map(|g| Pulse {
        anchor: duration - g.beat_ms / 1000.0,
        beat: 60.0 / g.bpm,
        bar: g.bar,
    });
    if let Some((a, b)) = start.zip(end) {
        // Each end counts them on its own: a song that wanders in between seldom says so twice.
        let count = |beat: f64| (b.anchor - a.anchor) / beat;
        let whole = count(a.beat).round();
        let agree = |beat: f64| (count(beat) - whole).abs() < 0.25;
        if whole >= 1.0 && agree(a.beat) && agree(b.beat) {
            let beat = (b.anchor - a.anchor) / whole;
            return Some(Pulse { beat, bar: a.bar && b.bar && whole % 4.0 == 0.0, ..a });
        }
    }
    start.filter(|_| at <= NEAR_START).or(end.filter(|_| at >= duration - NEAR_END))
}

/// A change by hand put on the beat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cue {
    pub beats: BeatMatch,
    /// Where the new song starts: up to a beat, or a bar, after `in_start`.
    pub incoming_start: f64,
    /// If that moment is missed, it can start a beat later, in seconds of the old song.
    pub every: f64,
}

/// The old song is at `at` when the mix starts, and the new one was to start at `in_start`. Nobody
/// waits for the beat: the new song gives up as much of its start as it takes.
pub(crate) fn cue(
    (out, duration, at): (&Facts, f64, f64),
    (incoming, in_duration, in_start): (&Facts, f64, f64),
) -> Option<Cue> {
    let a = pulse(out, duration, at)?;
    let b = pulse(incoming, in_duration, in_start)?;
    let ratio = stretch_ratio(60.0 / a.beat, 60.0 / b.beat)?;
    let same_octave = (b.beat / (a.beat * ratio) - 1.0).abs() < 0.01;
    let period = if same_octave && a.bar && b.bar { 4.0 * b.beat } else { b.beat };
    let on_beat = b.anchor + (at - a.anchor) * ratio;
    let beats = BeatMatch {
        ratio,
        out_anchor: a.anchor,
        out_beat: a.beat,
        in_anchor: b.anchor,
        in_beat: b.beat,
    };
    Some(Cue {
        beats,
        incoming_start: in_start + (on_beat - in_start).rem_euclid(period),
        every: b.beat / ratio,
    })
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

/// The speed that brings the new song to the old one's tempo, or to its half or double.
pub(crate) fn stretch_ratio(bpm_out: f64, bpm_in: f64) -> Option<f64> {
    [1.0, 2.0, 0.5]
        .map(|octave| bpm_out / (bpm_in * octave))
        .into_iter()
        .filter(|r| (r - 1.0).abs() <= MAX_STRETCH)
        .min_by(|a, b| (a - 1.0).abs().total_cmp(&(b - 1.0).abs()))
        .map(|r| if (r - 1.0).abs() < MIN_STRETCH { 1.0 } else { r })
}

/// Under this nobody hears two drums instead of one.
const PHASE_OK: f64 = 0.008;
const NUDGE_SHARE: f64 = 0.03;
const NUDGE_QUIET: f64 = 0.06;
const NUDGE_MAX: f64 = 2.0;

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
        wrap((in_pos - self.in_anchor) / self.ratio - (out_pos - self.out_anchor), fine)
    }

    /// `quiet`: the new song is hardly heard yet, and takes a stronger pull.
    pub fn correct(&self, error: f64, quiet: bool) -> Phase {
        let most = if quiet { NUDGE_QUIET } else { NUDGE_SHARE };
        if error.abs() < PHASE_OK {
            return Phase::Together;
        }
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
        Some(Grid { bpm, beat_ms, bar })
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
    fn a_fading_chorus_is_mixed_longer_but_not_a_ballads_goodbye() {
        let mut out = Side::default();
        out.facts.fade_out_ms = Some(10_000.0);
        let plan = natural(10.0, 200.0, 6.0, &out, &Side::default(), true);
        assert_eq!((plan.start, plan.fade), (190.0, 9.75));
        out.genre = Genre::Soft;
        assert_eq!(natural(10.0, 200.0, 6.0, &out, &Side::default(), true).start, 194.0);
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
        next.facts.intro = grid(100.0, 700.0, true);
        assert_eq!(natural(10.0, 200.0, 6.0, &out, &next, true).beats, None);
    }

    #[test]
    fn a_change_by_hand_lands_on_the_beat_anywhere_in_a_steady_song() {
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
        assert!(cue((&live, 200.0, 20.0), (&next, 180.0, 0.0)).is_some());
        assert!(cue((&live, 200.0, 150.0), (&next, 180.0, 0.0)).is_some());
        // Nor is one whose ends say almost the same, but not the same number of beats.
        let played = Facts { intro: grid(120.3, 300.0, true), ..steady };
        assert_eq!(cue((&played, 200.0, 100.0), (&next, 180.0, 0.0)), None);
        // A station has no end to count from.
        assert_eq!(cue((&live, f64::MAX, 150.0), (&next, 180.0, 0.0)), None);
    }

    #[test]
    fn a_phrase_is_reached_when_it_is_near() {
        // Bars of 2 s to the very end, counted in eights from there.
        let mut out = Side::default();
        out.facts.ending = grid(120.0, 2_000.0, true);
        out.facts.tail_ms = Some(0.0);
        let mut next = Side::default();
        next.facts.intro = grid(120.0, 0.0, true);
        // Five bars before the end: three more make a phrase, and the mix lasts until the end.
        let plan = natural(10.0, 200.0, 10.0, &out, &next, true);
        assert_eq!((plan.start, plan.fade), (184.0, 15.75));
        // One or two bars before it, the phrase is too far.
        assert!(natural(10.0, 200.0, 3.0, &out, &next, true).start >= 196.0);
        // A ballad keeps its goodbye, and so does a song that would not last until the end.
        out.genre = Genre::Soft;
        assert_eq!(natural(10.0, 200.0, 10.0, &out, &next, true).start, 190.0);
        out.genre = Genre::Unknown;
        out.facts.tail_ms = Some(5_000.0);
        let plan = natural(10.0, 200.0, 6.0, &out, &next, true);
        assert!(plan.start >= 187.0 && plan.fade == 6.0, "{plan:?}");
    }

    #[test]
    fn beats_a_little_apart_are_pulled_together() {
        let beats = BeatMatch {
            ratio: 1.0,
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
        let beat = |beat_ms| Some(Grid { bpm, beat_ms, bar: true });
        let pro =
            Pro { exit: beat(exit_ms), solid_ms: 4_000.0, enter: beat(takeoff_ms), takeoff_ms };
        let facts = Facts { tail_ms: Some(2_000.0), pro: Some(pro), ..Facts::default() };
        Side { facts, ..Side::default() }
    }

    #[test]
    fn dj_pro_leaves_at_the_end_of_a_phrase_and_takes_off_there() {
        // Bars of 2 s; a phrase ends 5 s before the end, with too little after it for the mix.
        let (out, next) = (pro_side(120.0, 5_000.0, 40_000.0), pro_side(125.0, 0.0, 50_000.0));
        let plan = pro(10.0, 200.0, Some(180.0), &out, &next, true).unwrap();
        assert_eq!((plan.start, plan.fade), (171.0, 24.0));
        let beats = plan.beats.unwrap();
        // Sixteen seconds later the old one ends its phrase and the new one is at its strong part.
        assert!((plan.incoming_start + 16.0 * beats.ratio - 50.0).abs() < 1e-9);
        assert!(beats.error(plan.start, plan.incoming_start).abs() < 1e-9);
        // Two dance tracks take longer.
        let club = |side: Side| Side { club: true, ..side };
        let long = pro(10.0, 200.0, None, &club(out), &club(next), true).unwrap();
        assert_eq!((long.start, long.fade), (159.0, 32.0));
        // Too late, a short song, or one nobody measured: the usual mix.
        assert_eq!(pro(172.0, 200.0, None, &out, &next, true), None);
        assert_eq!(pro(10.0, 200.0, Some(100.0), &out, &next, true), None);
        assert_eq!(pro(10.0, 200.0, None, &out, &Side::default(), true), None);
        // Beats that cannot meet: less time together, and nothing stretched.
        let slow = pro(10.0, 200.0, None, &out, &pro_side(90.0, 0.0, 50_000.0), true).unwrap();
        assert_eq!((slow.fade, slow.beats, slow.incoming_start), (12.0, None, 42.0));
    }

    #[test]
    fn only_a_louder_song_is_turned_down() {
        assert_eq!(trim_db(Some(-3.0), Some(1.0)), -4.0);
        assert_eq!(trim_db(Some(-9.0), Some(3.0)), -6.0);
        assert_eq!(trim_db(Some(1.0), Some(-3.0)), 0.0);
        assert_eq!(trim_db(None, Some(3.0)), 0.0);
    }
}
