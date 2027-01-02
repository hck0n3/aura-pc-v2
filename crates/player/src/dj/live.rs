//! How DJ Pro mixes two songs, as a DJ does live: both go into one effect little by little, the new
//! one takes the bass and the lead on the first beat of a phrase, and the old one is lost inside the
//! effect. The person who asked for it chose this mix by ear among many, on their own songs: its
//! numbers are not to be touched without asking them. The same ones as in `DjLive.kt` of Aura for
//! Android. Having heard it in the app, they asked for every effect to come and go little by little:
//! it comes in over the whole way to the change, and the new song comes out of it over bars.
//! Then they asked to notice the effects more: there is more of each, as a phone plays them, at the
//! same level.
//!
//! Then, that both be heard together for longer and equally loud, that the old one fade away only
//! after that, and that the effect let go of the new one last of all. They chose these 24 s by ear
//! over 30, and over the 17 they had been.
//!
//! And that each effect be where a live DJ has it: over the last phrase of the old song and on that one
//! alone, with the new one clean; an echo on its last two beats, as it goes. Both are in one effect only
//! in the two mixes whose endings they asked to keep, [`Fx::Own`] and [`Fx::Slow`].
//!
//! Everything is told by `v`: the bars since the songs change hands, negative before.

use super::smooth;
use super::style::Style;

/// What a DJ Pro mix puts both songs into. The person chose these by ear too; and then asked for those
/// of the plain DJ transition as well, each as it sounds there, so that it does not feel repetitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Fx {
    /// The effect of the mix, held softly.
    #[default]
    Own,
    /// The same one, let go of a little more slowly by the new song.
    Slow,
    /// The old song loses its body and turns light.
    Air,
    /// A slow turn that goes round the old song, for its last two bars.
    Swirl,
    /// The effect of the mix on the old song, which goes away in a soft echo of its last two beats.
    Echo,
    /// The effect of the mix on the old song alone, whole, as a plain DJ transition plays it.
    Classic,
}

impl Fx {
    pub const TURNS: i64 = 18;

    /// One after the other, with the effect of the mix that goes with each: no two mixes in a row are
    /// alike. Nine make a round, and the second one plays three of them with another effect.
    pub fn of_turn(turn: i64) -> (Self, Style) {
        use Style::{Curtain, LowPass, Space, Wave};
        let turn = turn.rem_euclid(Self::TURNS);
        let second = turn >= 9;
        let either = |first, then| if second { then } else { first };
        match turn % 9 {
            0 => (Self::Classic, LowPass),
            1 => (Self::Air, Curtain),
            2 => (Self::Classic, Space),
            3 => (Self::Own, either(Wave, LowPass)),
            4 => (Self::Swirl, Space),
            5 => (Self::Classic, Curtain),
            6 => (Self::Echo, either(LowPass, Space)),
            7 => (Self::Classic, Wave),
            _ => (Self::Slow, either(Space, Curtain)),
        }
    }

    /// What it is in a mix of two rhythms that do not go together, that always has the echo: there is
    /// no time in it for a whole effect.
    pub fn in_brief(self) -> Self {
        match self {
            Self::Air | Self::Swirl => self,
            _ => Self::Echo,
        }
    }

    /// It is played by the [`Style`] of the mix.
    pub fn by_style(self) -> bool {
        matches!(self, Self::Own | Self::Slow | Self::Echo)
    }
}

/// The bars both songs are together, before and after they change hands.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Live {
    pub before: f64,
    pub after: f64,
    /// Only one is heard with its drums: the new one waits without its own, and the old one leaves
    /// without them. In every mix of DJ Pro, whether their beats meet or not.
    pub apart: bool,
    pub fx: Fx,
    /// One of them is soft music, or nobody knows: less is taken by [`Fx::Air`] and [`Fx::Swirl`]. A
    /// song with nearly all of it down there, a bossa or a jazz trio, would be gone for three bars.
    pub gentle: bool,
    /// The old song has hardly any drums before they change hands: those of the new one do not wait.
    pub bare: bool,
    /// The old song goes away in the echo of [`Fx::Echo`], whatever they are in.
    pub echoes: bool,
}

/// About how long a mix lasts, in seconds, and one between two rhythms that do not go together.
const LONG: f64 = 24.0;
const BRIEF: f64 = 13.0;

/// Where a song without a voice of its own yet leaves room for the other, and how wide that is, in
/// octaves.
pub(crate) const VOICE_HZ: f64 = 1_300.0;
pub(crate) const VOICE_OCTAVES: f64 = 1.8;
/// Under this, the bass.
pub(crate) const BASS_HZ: f64 = 190.0;
/// How low the bass of the old song is let through, and up to where it is taken away.
pub(crate) const THIN_HZ: (f64, f64) = (30.0, 230.0);
/// Neither song goes further into the hall than this.
pub(crate) const HALL: (f64, f64) = (0.85, 0.9);

/// How much of the way to the change the new song takes to be as loud as the old one.
const RISEN: f64 = 0.36;
/// Of the way to the change, until where the old song goes down to the level of a softer new one.
const DROPPED: f64 = 0.75;
/// How much of what comes after the change the old song takes to fade away.
const GONE: f64 = 0.62;
/// Shorter than this, in seconds, a whole effect would be over at once.
const WHOLE: f64 = 8.0;
/// What a song is lifted by for the bass it does not have, in dB.
const LIFT: f64 = 2.0;
/// How far into the effect both are as they change hands, which is when it is most of all: a DJ has
/// it grow over the last bars of the phrase, and not before.
const TOGETHER: f64 = 0.75;

/// How much later, in bars, the bass of the old song leaves when the beats do not meet.
const STAYS: f64 = 0.9;

/// For how many bars before the change a [`Fx::Swirl`] goes round.
const ROUND: f64 = 2.0;

/// What an effect does to the highs of a song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Dark {
    /// From where up it takes them down, and by how much in dB.
    pub hz: f64,
    pub db: f64,
    /// How much it lifts what is just below.
    pub peak_db: f64,
}

fn between(from: f64, to: f64, x: f64) -> f64 {
    smooth((x - from) / (to - from))
}

/// How much of what an effect does is there at `q`: a little at a time, never most of it at once.
fn full(q: f64) -> f64 {
    (std::f64::consts::FRAC_PI_2 * q.clamp(0.0, 1.0)).sin()
}

impl Live {
    /// The bar that the old song's bass leaves by: with no beat in common it stays until the new one
    /// brings its own, or both would go without for two seconds.
    pub fn bass_bar(&self, v: f64) -> f64 {
        v - if self.apart { STAYS } else { 0.5 }
    }

    /// For two songs whose bars last `bar` seconds when they are together.
    pub fn of(bar: f64) -> Self {
        Self::lasting(LONG, if bar <= 2.4 { 6.0 } else { 4.0 }, bar)
    }

    /// The same, for two that a DJ keeps together only for a moment: see [`super::rhythm::brief`].
    pub fn brief(bar: f64) -> Self {
        Self::lasting(BRIEF, if bar <= 2.6 { 3.0 } else { 2.0 }, bar)
    }

    fn lasting(secs: f64, before: f64, bar: f64) -> Self {
        let after = ((secs / bar - before) * 2.0).round() / 2.0;
        Self { before, after, ..Self::default() }
    }

    pub fn bars(&self) -> f64 {
        self.before + self.after
    }

    /// Whether the old song goes away in an echo of itself.
    pub fn rings(&self) -> bool {
        self.echoes || self.fx == Fx::Echo
    }

    /// [`Fx::Classic`]: from which bar and for how many the old song is in its effect. The songs change
    /// hands half way, as in a plain DJ transition, and it ends with the old song.
    pub fn classic(&self) -> (f64, f64) {
        let half = 1.1 * GONE * self.after;
        (-half, 2.0 * half)
    }

    /// For a mix of `fade` seconds: softly when there is no time for a whole effect.
    pub fn with_room(self, fade: f64) -> Self {
        let short = self.classic().1 * fade / self.bars() < WHOLE;
        if self.fx == Fx::Classic && short {
            Self { fx: Fx::Own, ..self }
        } else {
            self
        }
    }

    /// The new song is in the effect as well, and comes out of it after the old one is gone.
    fn shared(&self) -> bool {
        matches!(self.fx, Fx::Own | Fx::Slow)
    }

    /// How far into the effect a song is, 0 to 1. The old one goes in and stays; the new one is only in
    /// it when it is [`Live::shared`].
    pub fn effect(&self, v: f64, leaves: bool) -> f64 {
        if self.fx == Fx::Classic || !(leaves || self.shared()) {
            return 0.0;
        }
        let way = (v + self.before) / self.before;
        let from = if self.fx == Fx::Swirl { (1.0 - ROUND / self.before).max(0.3) } else { 0.3 };
        let into = TOGETHER * between(from, 0.98, way);
        let share = v / self.after;
        if leaves {
            return into + (1.0 - TOGETHER) * between(-0.05, 0.9 * GONE, share);
        }
        // The old song is all but gone by the time it starts to let go.
        let (from, to) = if self.fx == Fx::Slow { (GONE, 1.0) } else { (0.7 * GONE, 0.98) };
        into * (1.0 - between(from, to, share))
    }

    /// [`Fx::Echo`]: how much of the old song goes into the echo, from its last two beats before the
    /// songs change hands, and how much of that is heard.
    pub fn echo(&self, v: f64) -> (f64, f64) {
        let share = v / self.after;
        // Not all of it while that one is still loud.
        let sent = 0.6 * between(-0.5, 0.0, v) + 0.4 * between(0.0, 0.5, share);
        (sent, 1.0 - between(0.4, 0.8, share))
    }

    /// The effects that darken a song: the filter, and the wave that also sways.
    pub fn dark(style: Style, q: f64, v: f64) -> Option<Dark> {
        let (hz, share, peak) = match style {
            Style::LowPass => (15_000.0 * (1.1 / 15.0f64).powf(q), 0.8, 1.778),
            Style::Wave => {
                let sway = 0.8 * (2.0 * q).min(1.0) * (std::f64::consts::PI * v).sin();
                (14_000.0 * (11.0 / 140.0f64).powf(q) * 2f64.powf(sway), 0.6, 1.585)
            }
            // A phone has no sides to speak of, and hardly a hall: what is behind a curtain, or far
            // away, is also heard darker.
            Style::Curtain => (15_000.0 * (1.0 / 15.0f64).powf(q), 0.7, 1.585),
            Style::Space => (15_000.0 * (1.6 / 15.0f64).powf(q), 0.5, 1.585),
            _ => return None,
        };
        let wet = share * full(q);
        let db = |gain: f64| 20.0 * gain.log10();
        // A shelf is half way down where the filter is all but closed.
        Some(Dark { hz: hz * 1.34, db: db(1.0 - wet), peak_db: db(1.0 - wet + wet * peak) })
    }

    /// [`Fx::Air`] at `q`: the shelf that thins a song out from the bass up, set twice, and what
    /// it lifts just over it. In Hz and dB.
    pub fn air(&self, q: f64) -> [(f64, f64); 2] {
        let (top, share) = if self.gentle { (800.0, 0.72) } else { (1_100.0, 0.88) };
        let hz = 180.0 * (top / 180.0f64).powf(q);
        let wet = share * full(q);
        [(0.593 * hz, 9.3 * (1.0 - wet).log10()), (1.351 * hz, 3.378 * wet)]
    }

    /// [`Fx::Swirl`] at `q`: the hole that goes round, what rises over it and the shelf above both.
    pub fn swirl(&self, q: f64, v: f64) -> [(f64, f64); 3] {
        let hz = 900.0 * 2f64.powf(1.7 * (std::f64::consts::PI * v).sin());
        let wet = if self.gentle { 0.82 } else { 0.95 } * q;
        let cut = |share: f64| 20.0 * (1.0 - share * wet).log10();
        [(0.575 * hz, cut(0.956)), (1.579 * hz, 3.029 * wet), (8.617 * hz, cut(0.851))]
    }

    /// What [`Fx::Air`] and [`Fx::Swirl`] take from a song, in dB, as measured on 17 of them: air
    /// takes most of it from the bass, for as long as the song has it.
    fn taken_db(&self, v: f64, leaves: bool) -> f64 {
        let q = self.effect(v, leaves);
        match self.fx {
            Fx::Own | Fx::Slow | Fx::Echo | Fx::Classic => 0.0,
            Fx::Air => {
                let bass = if leaves {
                    1.0 - between(-1.9, -0.7, self.bass_bar(v))
                } else {
                    between(-0.5, 0.7, v)
                };
                let (whole, thin) = if self.gentle { (5.6, 3.5) } else { (6.0, 3.4) };
                whole * full(q) * bass + thin * q * q * (1.0 - bass)
            }
            Fx::Swirl => (if self.gentle { 2.0 } else { 1.4 }) * q * q,
        }
    }

    /// How much of its bass the new song has: it rises into the first beat of the phrase; with no
    /// beat to land on, over a bar.
    pub fn bass_in(&self, v: f64) -> f64 {
        if self.apart {
            between(-1.2, 0.0, v)
        } else {
            between(-0.25, 0.03, v)
        }
    }

    /// The curtain: how much of the middle of a song is left, and how much wider it is.
    pub fn sides(q: f64) -> (f64, f64) {
        (1.0 - 0.5 * q, 1.0 + 1.3 * q)
    }

    /// How much of a song is heard next to its hall.
    pub fn dry(q: f64, leaves: bool) -> f64 {
        1.0 - if leaves { 0.5 } else { 0.55 } * q
    }

    /// What the voices of a song step back by, in dB.
    pub fn voice_db(&self, v: f64, leaves: bool) -> f64 {
        if leaves {
            -2.0 * between(0.05, 0.45, (v + self.before) / self.before)
        } else {
            -2.0 * (1.0 - between(-0.03, 0.03, v))
        }
    }

    /// The level of a song in dB, before what the two together need.
    pub fn level_db(&self, style: Style, v: f64, leaves: bool) -> f64 {
        // What the effect takes from it is given back.
        let taken = match style {
            _ if !self.fx.by_style() => 0.0,
            Style::LowPass => 2.6,
            Style::Wave => 2.2,
            Style::Space => 2.0,
            _ => 5.8,
        };
        let back = taken * self.effect(v, leaves) + self.taken_db(v, leaves);
        if leaves {
            let bass = 1.0 - between(-1.7, -0.5, self.bass_bar(v));
            // A whole effect takes the song away by itself, and has to be heard as it does.
            let gone = if self.fx == Fx::Classic { 9.0 } else { 26.0 };
            return back + LIFT * (1.0 - bass) - gone * between(0.0, GONE, v / self.after);
        }
        let way = (v + self.before) / self.before;
        back + LIFT * (1.0 - self.bass_in(v)) - 20.0 * (1.0 - between(-0.05, RISEN, way))
    }

    /// How much of the way down to a softer new song the old one has gone at the share `p` of the mix: all
    /// of it well before the songs change hands, and little by little.
    pub fn dropped(&self, p: f64) -> f64 {
        between(0.0, DROPPED, p * self.bars() / self.before)
    }

    /// The last of the old song, and the very first moment of the new one, as a gain.
    pub fn edge(&self, v: f64, leaves: bool) -> f64 {
        if leaves {
            ((GONE * self.after - v) / (0.15 * self.after)).clamp(0.0, 1.0)
        } else {
            ((v + self.before) / 0.15).clamp(0.0, 1.0)
        }
    }

    /// The most both songs add up to at the share `p` of the mix, for the most each can put out.
    /// Their peaks hardly ever meet: told as a plain sum, as measured on eight pairs of songs, the
    /// whole mix would sink by up to 5 dB for nothing.
    pub fn sum(&self, style: Style, p: f64, (old, new): (f64, f64)) -> f64 {
        /// Of its peaks, what a song has left without its bass.
        const THIN: f64 = 0.7;
        let v = p * self.bars() - self.before;
        let gain =
            |leaves| 10f64.powf(self.level_db(style, v, leaves) / 20.0) * self.edge(v, leaves);
        let old = old * gain(true) * (1.0 - (1.0 - THIN) * between(-1.7, -0.5, self.bass_bar(v)));
        let new = new * gain(false) * (THIN + (1.0 - THIN) * self.bass_in(v));
        (old.min(1.0).powi(3) + new.min(1.0).powi(3)).cbrt()
    }
}
