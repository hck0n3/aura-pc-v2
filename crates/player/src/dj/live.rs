//! How DJ Pro mixes two songs, as a DJ does live: both go into one effect little by little, the new
//! one takes the bass and the lead on the first beat of a phrase, and the old one is lost inside the
//! effect. The person who asked for it chose this mix by ear among many, on their own songs: its
//! numbers are not to be touched without asking them. The same ones as in `DjLive.kt` of Aura for
//! Android. Having heard it in the app, they asked for every effect to come and go little by little:
//! it comes in over the whole way to the change, and the new song comes out of it over bars.
//! Then they asked to notice the effects more: there is more of each, as a phone plays them, at the
//! same level.
//!
//! Everything is told by `v`: the bars since the songs change hands, negative before.

use super::smooth;
use super::style::Style;

/// What a DJ Pro mix puts both songs into. The person chose these by ear too, and no others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Fx {
    /// The effect of the mix, held softly.
    #[default]
    Own,
    /// The same one, let go of a little more slowly by the new song.
    Slow,
    /// Both lose their body and turn light, and it comes back with the new one.
    Air,
    /// A slow turn that goes round both.
    Swirl,
}

impl Fx {
    pub const TURNS: i64 = 4;

    /// One after the other, so that no two mixes in a row are alike.
    pub fn of_turn(turn: i64) -> Self {
        [Self::Own, Self::Air, Self::Slow, Self::Swirl][turn.rem_euclid(Self::TURNS) as usize]
    }

    /// It is played by the [`Style`] of the mix.
    pub fn by_style(self) -> bool {
        matches!(self, Self::Own | Self::Slow)
    }
}

/// The bars both songs are together, before and after they change hands.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Live {
    pub before: f64,
    pub after: f64,
    /// Their beats cannot meet: the new one waits without its drums, and the old one leaves without
    /// them.
    pub apart: bool,
    pub fx: Fx,
    /// One of them is soft music, or nobody knows: less is taken by [`Fx::Air`] and [`Fx::Swirl`]. A
    /// song with nearly all of it down there, a bossa or a jazz trio, would be gone for three bars.
    pub gentle: bool,
}

/// About how long a mix lasts, in seconds.
const LONG: f64 = 17.0;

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

/// The level of the old song from the change on, in dB, for every tenth of what is left of it.
const LOST: [f64; 11] = [1.3, -0.6, -1.7, -2.9, -4.3, -5.9, -7.2, -8.5, -9.9, -10.5, -10.5];
/// The level of the new one until the change, in dB, for every tenth of the way there.
const RISE: [f64; 11] = [-17.0, -15.2, -9.8, -6.2, -4.4, -3.4, -2.4, -1.7, -1.4, -1.4, -0.4];

/// How much later, in bars, the bass of the old song leaves when the beats do not meet.
const STAYS: f64 = 0.9;

/// What each song is lifted by around the change, in dB by bars from it, for the bass that is
/// missing there: without it the mix would sink just before its best moment.
const LIFT_OLD: [(f64, f64); 8] = [
    (-2.2, 0.0),
    (-1.75, 0.8),
    (-1.25, 2.2),
    (-0.75, 3.5),
    (-0.25, 2.9),
    (0.25, 2.1),
    (1.0, 1.8),
    (2.0, 1.5),
];
const LIFT_NEW: [(f64, f64); 6] =
    [(-3.0, 1.8), (-2.0, 2.4), (-1.25, 3.2), (-0.75, 2.6), (-0.25, 1.3), (0.0, 0.6)];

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

fn along(knots: &[f64; 11], share: f64) -> f64 {
    let x = share.clamp(0.0, 1.0) * 10.0;
    let i = (x as usize).min(9);
    knots[i] + (knots[i + 1] - knots[i]) * (x - i as f64)
}

fn lift(knots: &[(f64, f64)], v: f64) -> f64 {
    let after = knots.partition_point(|k| k.0 <= v);
    if after == 0 || after == knots.len() {
        return knots[after.min(knots.len() - 1)].1;
    }
    let ((a, from), (b, to)) = (knots[after - 1], knots[after]);
    from + (to - from) * (v - a) / (b - a)
}

impl Live {
    /// The bar that the old song's bass leaves by: with no beat in common it stays until the new one
    /// brings its own, or both would go without for two seconds.
    pub fn bass_bar(&self, v: f64) -> f64 {
        if self.apart {
            v - STAYS
        } else {
            v
        }
    }

    /// For two songs whose bars last `bar` seconds when they are together.
    pub fn of(bar: f64) -> Self {
        let before = if bar <= 2.29 {
            5.0
        } else if bar <= 3.08 {
            4.0
        } else {
            3.0
        };
        let after = ((LONG / bar - before) * 2.0).round() / 2.0;
        Self { before, after, ..Self::default() }
    }

    pub fn bars(&self) -> f64 {
        self.before + self.after
    }

    /// How far into the effect a song is, 0 to 1. Both go in together; the old one stays.
    pub fn effect(&self, v: f64, leaves: bool) -> f64 {
        let way = (v + self.before) / self.before;
        let into = 0.6 * between(0.0, 0.8, way) + 0.4 * between(0.2, 0.97, way);
        if leaves {
            return into;
        }
        let free = (0.8 * self.after).clamp(0.4, 2.0);
        let (most, until, more) =
            if self.fx == Fx::Own { (0.75, 1.5, 0.4) } else { (0.6, 2.1, 1.1) };
        let end = (free + more).min(self.after);
        let last = between((end / 2.0).min(0.6), end, v);
        into * (1.0 - most * between(-0.15, self.after.min(until), v) - (1.0 - most) * last)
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
            Fx::Own | Fx::Slow => 0.0,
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
            -3.5 * between(0.05, 0.45, (v + self.before) / self.before)
        } else {
            -2.0 * (1.0 - between(-0.03, 0.03, v))
        }
    }

    /// The level of a song in dB, before what the two together need.
    pub fn level_db(&self, style: Style, v: f64, leaves: bool) -> f64 {
        let way = (v + self.before) / self.before;
        if !leaves {
            let level = if v < 0.0 { along(&RISE, way) + lift(&LIFT_NEW, v) } else { 0.0 };
            return level + self.taken_db(v, false);
        }
        // What the effect takes from it is given back.
        let more = self.taken_db(v, true);
        let taken = match style {
            _ if !self.fx.by_style() => 0.0,
            Style::LowPass => 2.6,
            Style::Wave => 2.2,
            Style::Space => 2.0,
            _ => 5.8,
        };
        if v < 0.0 {
            return taken * self.effect(v, true) - 2.0 * between(0.3, 1.0, way)
                + lift(&LIFT_OLD, self.bass_bar(v))
                + more;
        }
        let share = v / self.after;
        along(&LOST, share)
            + (taken - 2.0 - LOST[0]) * (1.0 - between(0.0, 0.2, share))
            + lift(&LIFT_OLD, self.bass_bar(v))
            + more
    }

    /// The last of the old song, and the very first moment of the new one, as a gain.
    pub fn edge(&self, v: f64, leaves: bool) -> f64 {
        if leaves {
            ((self.after - v) / (0.12 * self.after)).clamp(0.0, 1.0)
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
