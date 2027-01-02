//! Which effect each mix leaves on, and how it plays it. Port of `DjStylePicker.kt`,
//! `DjOutStyle.kt`, `DjFlavor.kt` and `DjMixShape.kt` from Aura for Android; the numbers are theirs.

use std::collections::{HashMap, VecDeque};
use std::f64::consts::FRAC_PI_2;

use super::live::Fx;
use Style::*;

/// How the song that ends leaves. Every style also hands the bass over in the middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    /// It darkens, and the new one opens from its bass up.
    LowPass,
    /// It loses its bass and thins out; the new one comes in whole.
    HighPass,
    /// It leaves on repeats of itself.
    Echo,
    /// Only the bass and the volumes change hands.
    Clean,
    LowPassEcho,
    /// It dissolves into a large room.
    Reverb,
    /// It slows to a stop, like a turntable stopped by hand.
    TapeStop,
    /// Its beat repeats at a half, a quarter and an eighth.
    LoopRoll,
    /// It shrinks into a small old radio.
    Radio,
    /// A slow flanger sweeps through it, like a jet passing by.
    Jet,
    /// It swings from one side to the other.
    Pan,
    /// It is chopped at half beats and then at quarters.
    Gate,
    /// It thins out under a rising noise and the new one drops in.
    Riser,
    /// The record is thrown backwards and slows to a stop.
    Backspin,
    /// It darkens and floats away into a huge hall.
    Space,
    /// One beat of it goes round a tape echo, from ear to ear, until it is gone.
    TapeEcho,
    /// A long turntable stop that leaves its echo and a hall behind.
    BrakeEcho,
    /// Its turntable is stopped while the new one's is started.
    Decks,
    /// Its middle empties and it opens to both sides, like a curtain, with the new one between them.
    Curtain,
    /// A wave of the sea covers it, and leaves the new one when it goes back.
    Wave,
    /// It loses its body and turns light, until it is gone. From DJ Pro.
    Air,
    /// A slow turn goes round it. From DJ Pro.
    Swirl,
}

impl Style {
    const ALL: [Style; 22] = [
        LowPass,
        HighPass,
        Echo,
        Clean,
        LowPassEcho,
        Reverb,
        TapeStop,
        LoopRoll,
        Radio,
        Jet,
        Pan,
        Gate,
        Riser,
        Backspin,
        Space,
        TapeEcho,
        BrakeEcho,
        Decks,
        Curtain,
        Wave,
        Air,
        Swirl,
    ];

    pub fn name(self) -> &'static str {
        match self {
            LowPass => "lowpass",
            HighPass => "highpass",
            Echo => "echo",
            Clean => "clean",
            LowPassEcho => "lowpass-echo",
            Reverb => "reverb",
            TapeStop => "tapestop",
            LoopRoll => "looproll",
            Radio => "radio",
            Jet => "jet",
            Pan => "pan",
            Gate => "gate",
            Riser => "riser",
            Backspin => "backspin",
            Space => "space",
            TapeEcho => "tape-echo",
            BrakeEcho => "brake-echo",
            Decks => "decks",
            Curtain => "curtain",
            Wave => "wave",
            Air => "air",
            Swirl => "swirl",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    pub(super) fn echoes(self) -> bool {
        matches!(self, Echo | LowPassEcho)
    }

    /// Whether it needs a room or an echo made for it.
    pub(super) fn rings(self) -> bool {
        self.echoes()
            || matches!(self, Reverb | Space | TapeEcho | BrakeEcho | Decks | Curtain | Wave)
    }

    /// Whether the new song opens its high-pass. If not, it only holds its bass back.
    pub(super) fn opens_incoming(self) -> bool {
        !matches!(
            self,
            HighPass
                | Clean
                | Radio
                | Space
                | TapeEcho
                | BrakeEcho
                | Decks
                | Curtain
                | Wave
                | Air
                | Swirl
        )
    }

    fn varies(self) -> bool {
        self.echoes() || matches!(self, Reverb | TapeStop | TapeEcho)
    }

    fn tier(self) -> Tier {
        match self {
            LowPass | Clean | HighPass | Radio | Jet | Pan | Air | Swirl => Tier::Base,
            Echo | Reverb | LowPassEcho | Gate | Space | TapeEcho | Curtain | Wave => Tier::Accent,
            LoopRoll | TapeStop | Riser | Backspin | BrakeEcho | Decks => Tier::Show,
        }
    }

    /// Mixes that have to pass before it is heard again.
    fn gap(self) -> i64 {
        match self {
            TapeStop | Backspin | BrakeEcho | Decks => 3,
            LoopRoll | Riser => 5,
            _ => 1,
        }
    }

    /// The volumes that go with it in a mix of `fade` seconds. `None` is those of a crossfade.
    /// `fx_end`: where a tape stop or a loop roll ends, in seconds from the start.
    pub fn shape(self, fade: f64, fx_end: f64) -> Option<Shape> {
        let shape = |out_hold, out_gone, under, in_from, in_full| {
            Some(Shape {
                out_hold,
                out_gone,
                under,
                under_at: in_from,
                in_from,
                in_full,
                cut_at: 2.0,
                voice_at: None,
                voice_cut: VOICE_DB,
                level: (0.0, 0.0),
                tail_fall: TAIL_FALL,
            })
        };
        // For one that ends in silence: it goes away as it stops, and the new song lands on it.
        // Both songs together first, as loud as each other for half of the mix, and then the effect.
        let together = |out_hold, out_gone, in_full, cut_at| {
            Some(Shape {
                out_hold,
                out_gone,
                under: 0.6,
                under_at: 0.3,
                in_from: 0.3,
                in_full,
                cut_at,
                voice_at: None,
                voice_cut: VOICE_DB,
                level: (0.0, 0.0),
                tail_fall: TAIL_FALL,
            })
        };
        let after = |end: f64, going: f64| {
            let e = end.clamp(0.3, 0.95);
            shape(e - going, e, 0.4, e - 0.24, e + 0.05)
        };
        match self {
            Clean => None,
            LowPass => together(0.62, 1.0, 0.66, 0.62),
            HighPass => shape(0.6, 0.95, 0.45, 0.4, 0.8),
            Radio => shape(0.55, 0.95, 0.45, 0.4, 0.8),
            Jet | Pan => shape(0.6, 1.0, 0.45, 0.4, 0.85),
            Echo => together(0.75, 1.0, 0.62, ECHO_CUT),
            // The low-pass takes its peaks before the song goes.
            LowPassEcho => together(0.75, 1.0, 0.62, 0.66),
            Reverb => shape(0.7, 1.0, 0.4, 0.5, 0.78).map(|s| Shape { cut_at: REVERB_CUT, ..s }),
            Gate => shape(0.65, 0.85, 0.4, 0.5, 0.8),
            Riser => shape(0.58, 0.66, 0.35, 0.56, 0.64),
            Backspin => after(BACKSPIN_AT + backspin_secs(fade) / fade, 0.06),
            TapeStop => {
                let e = (fx_end / fade).clamp(0.5, 0.95);
                if e > 0.9 {
                    // A long one: its slow end is loud next to a quiet song, and what it is turned
                    // down by is room for the new one.
                    together(e - 0.2, e, 0.62, 0.56).map(|s| Shape {
                        level: (-3.5, 0.56),
                        tail_fall: 0.33,
                        ..s
                    })
                } else {
                    together(e - 0.2, e, 0.62, 2.0)
                }
            }
            LoopRoll => after(fx_end / fade, 0.06),
            Space => together(0.7, 1.0, 0.64, 0.72),
            // What it takes from the old song is given back.
            Air => together(0.68, 1.0, 0.62, 0.68).map(|s| Shape { level: (2.2, 0.36), ..s }),
            Swirl => together(0.68, 1.0, 0.62, 0.68).map(|s| Shape { level: (2.0, 0.4), ..s }),
            TapeEcho => together(0.76, 1.0, 0.6, 0.62),
            BrakeEcho => together(0.8, 1.0, 0.62, 0.78).map(|s| Shape { level: (-1.8, 0.5), ..s }),
            // Nothing of the new song until its turntable starts.
            Decks => shape(0.8, 1.0, 0.0, SPIN_UP.0, 0.64).map(|s| Shape {
                cut_at: 0.78,
                level: (-1.0, 0.15),
                ..s
            }),
            // The effect is over the new song, which waits until it has had its say.
            Curtain => shape(0.56, 1.0, 0.75, 0.48, 0.76).map(|s| Shape {
                under_at: 0.3,
                cut_at: 0.4,
                level: (-1.0, 0.32),
                tail_fall: 0.35,
                ..s
            }),
            Wave => shape(0.8, 1.0, 0.6, 0.5, 0.74).map(|s| Shape {
                under_at: 0.3,
                cut_at: 0.52,
                tail_fall: 0.65,
                ..s
            }),
        }
    }
}

/// How much of [`Style::Air`] or [`Style::Swirl`] is there at `p` of the mix: it comes in little by
/// little, and the song is lost inside it.
pub(super) fn into(p: f64) -> f64 {
    0.6 * super::smooth((p - 0.1) / 0.45) + 0.4 * super::smooth((p - 0.25) / 0.45)
}

/// The share of the fade at which a backspin begins.
pub(super) const BACKSPIN_AT: f64 = 0.6;
/// A mix shorter than this, in seconds, has no room for the effects with several moments.
const SHOW_MIN: f64 = 4.0;
/// Where the song goes away from behind its echo or its reverb.
pub(super) const ECHO_CUT: f64 = 0.72;
pub(super) const REVERB_CUT: f64 = 0.6;
/// And how long it takes to.
pub(super) const CUT_LENGTH: f64 = 0.2;
/// From where to where the long brakes last, and the new turntable takes to start, as shares too.
pub(super) const LONG_BRAKE: (f64, f64) = (0.62, 0.84);
pub(super) const DECK_BRAKE: (f64, f64) = (0.6, 0.84);
pub(super) const SPIN_UP: (f64, f64) = (0.2, 0.44);
/// From where to where the middle of a song goes away and its sides open, and from where, over
/// where and to where a wave comes and goes back.
pub(super) const OPENS: (f64, f64) = (0.26, 0.52);
pub(super) const SEA: (f64, f64, f64) = (0.24, 0.66, 0.98);
/// Where a tape echo takes its beat.
pub(super) const TAPE_AT: f64 = 0.5;

pub(super) fn backspin_secs(fade: f64) -> f64 {
    (0.35 * fade).min(1.0)
}

/// Where a song that ends in a fade-out of its own has left, at the latest.
pub(super) const FADED: f64 = 0.5;

/// Where the drums of the old song leave, as a share of the mix. `brake_end`: of a tape stop.
pub(super) fn drums_gone(style: Style, brake_end: f64) -> f64 {
    match style {
        // A long brake is slow enough by then.
        TapeStop => (brake_end - 0.1).min(0.78),
        Space | TapeEcho => 0.66,
        LowPassEcho | BrakeEcho => 0.72,
        _ => 0.68,
    }
}

/// And its voice: the low-pass and the room take it before the drums.
pub(super) fn voice_gone(style: Style, brake_end: f64) -> f64 {
    match style {
        LowPass | LowPassEcho | Space | TapeEcho | Wave | Air | Swirl => 0.61,
        Curtain => 0.64,
        _ => drums_gone(style, brake_end),
    }
}

/// How far the voice of the new song steps back, and by how much when it has no drums either: both
/// together would leave a hole.
const VOICE_DB: f64 = -18.0;
const VOICE_APART_DB: f64 = -9.0;
/// How much louder the new song is under its limiter while the old one still takes room, in dB.
pub(super) const LIFT_DB: f64 = 3.0;
/// From where on it goes back to its own level, at the latest.
const LIFT_BACK: f64 = 0.74;
/// The echo or the hall that is left of a song, against it.
const TAIL_FALL: f64 = 0.65;

/// How loud each song is while an effect plays, in shares of the mix. With the volumes of a plain
/// crossfade the effect came in when the old song was already well under the new one, and they all
/// sounded alike. A DJ lets it be heard and brings the new song in on it: the old one holds until
/// `out_hold` and is gone at `out_gone`; the new one waits underneath, at `under` of its rise,
/// until `in_from`, and is whole at `in_full`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shape {
    out_hold: f64,
    out_gone: f64,
    under: f64,
    /// Where it gets there.
    under_at: f64,
    in_from: f64,
    in_full: f64,
    /// Where the old song goes away from behind its effect; past the end, never.
    cut_at: f64,
    /// Where the voice changes hands: until then the new song holds its own back.
    voice_at: Option<f64>,
    /// And by how much, in dB.
    pub voice_cut: f64,
    /// What [`Self::level`] takes from the old song, in dB, and from where on.
    level: (f64, f64),
    /// How much of the old song is gone behind its effect, for [`Self::heard`].
    tail_fall: f64,
}

impl Shape {
    /// From where to where the bass changes hands.
    pub fn bass(&self) -> (f64, f64) {
        (self.drop() - 0.08, self.drop() + 0.08)
    }

    pub fn old_gain(&self, p: f64) -> f64 {
        let gone = super::smooth((p - self.out_hold) / (self.out_gone - self.out_hold));
        (FRAC_PI_2 * gone).cos().max(0.0)
    }

    pub fn new_gain(&self, p: f64) -> f64 {
        let rise = if p < self.in_from {
            self.under * super::smooth(p / self.under_at)
        } else {
            let last = super::smooth((p - self.in_from) / (self.in_full - self.in_from));
            self.under + (1.0 - self.under) * last
        };
        (FRAC_PI_2 * rise).sin()
    }

    /// The old song's volume on top of [`Self::old_gain`] and of the room for both, so that every
    /// effect is heard as loud as the others. Measured on whole mixes.
    pub fn level(&self, p: f64) -> f64 {
        let (db, at) = self.level;
        10f64.powf(db * super::smooth((p - at) / 0.2) / 20.0)
    }

    /// How much of the old song may still sound behind its effect, at `p`.
    pub fn heard(&self, p: f64) -> f64 {
        1.0 - self.tail_fall * super::smooth((p - self.cut_at) / 0.2)
    }

    /// The most both songs add up to, for the volumes `old` at `gone` and `new` at `come`. The one
    /// without its bass takes less room: counted whole, a mix would sink by 5 dB while both sound.
    pub fn sum(&self, old: f64, gone: f64, new: f64, come: f64) -> f64 {
        const BASS: f64 = 0.3;
        const VOICE: f64 = 0.5;
        let moved = |p: f64| {
            let (from, to) = self.bass();
            super::smooth((p - from) / (to - from))
        };
        let old = old * self.heard(gone) * (1.0 - BASS * moved(gone));
        let held = self.voice().map_or(0.0, |(a, b)| 1.0 - super::smooth((come - a) / (b - a)));
        let share = 1.0 - BASS * (1.0 - moved(come)) - VOICE * held * self.voice_cut / VOICE_DB;
        // Its limiter keeps what is lifted within full scale.
        old + new * (share * self.lifted(come)).min(1.0)
    }

    /// For two songs whose beats cannot meet: the new one has no drums (see [`super::graph`]) until
    /// those of the old one are leaving, at `gone`, so that they are never heard against each other.
    pub fn apart(self, gone: f64) -> Self {
        Self { in_from: gone - 0.1, in_full: gone + 0.12, voice_cut: VOICE_APART_DB, ..self }
    }

    /// One voice and one tune at a time: those of the new song wait for the old one to leave, at
    /// `gone`. Until then only its beat is heard under the other.
    pub fn one_voice(self, gone: f64) -> Self {
        Self { voice_at: Some(gone), ..self }
    }

    /// From where to where the voice of the new song comes in.
    pub fn voice(&self) -> Option<(f64, f64)> {
        self.voice_at.map(|at| (at - 0.1, at + 0.1))
    }

    /// From where to where the new song is made up for the room it leaves the old one, once it has
    /// its voice, and back: both turned down by it, the mix sank by 4 dB just as the songs changed,
    /// which was heard as a space between them.
    pub fn lift(&self) -> Option<[(f64, f64); 2]> {
        let (from, to) = self.voice()?;
        let back = LIFT_BACK.min(self.out_gone - 0.12).max(from + 0.08);
        Some([(from, to.min(back)), (back, back + 0.2)])
    }

    /// The lift at `p`, as a gain.
    fn lifted(&self, p: f64) -> f64 {
        self.lift().map_or(1.0, |[(from, to), (back, end)]| {
            let share = |a: f64, b: f64| super::smooth((p - a) / (b - a));
            1.0 + (10f64.powf(LIFT_DB / 20.0) - 1.0) * share(from, to) * (1.0 - share(back, end))
        })
    }

    /// The same for the old song, until the new one has its voice: with the room for both and the
    /// effect the mix sank by 2 to 3 dB there. Not counted in [`Self::sum`], which took back half of
    /// it: on real songs at full scale both together went past it in 9 samples of 20 mixes.
    pub fn out_lift(&self) -> [(f64, f64); 2] {
        let back = self.voice_at.unwrap_or(1.0).min(0.6);
        [(0.1, 0.45), (back, back + 0.15)]
    }

    /// Where the new song comes in, and the bass with it.
    pub fn drop(&self) -> f64 {
        (self.in_from + self.in_full) / 2.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Tier {
    Base,
    Accent,
    Show,
}

/// The kind of music, for the effects that suit it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Genre {
    /// Urban, dance, electronic, tropical.
    Energetic,
    Rock,
    /// Ballads, acoustic, classical, jazz, worship.
    Soft,
    #[default]
    Unknown,
}

/// What music a song is, with the names of `aura_reco::music_style`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Kind {
    pub style: Option<&'static str>,
    pub family: Option<&'static str>,
}

impl Kind {
    /// Whether the two are together only for a moment, as live DJs do it: salsa and merengue are
    /// played by hand and their tempo drifts, and a change of genre is a change of rhythm. The person
    /// who asked for DJ Pro chose it so by ear.
    pub(crate) fn brief(self, next: Self) -> bool {
        let played = |k: Self| matches!(k.style, Some("salsa" | "merengue"));
        let differ = |a: Option<&str>, b: Option<&str>| a.zip(b).is_some_and(|(a, b)| a != b);
        // Each tropical music is a dance of its own.
        let dance = self.family == Some("tropical") && differ(self.style, next.style);
        played(self) || played(next) || differ(self.family, next.family) || dance
    }
}

impl Genre {
    /// From a style and its family, both as `aura_reco::music_style` names them.
    pub fn of(style: Option<&str>, family: Option<&str>) -> Self {
        const SOFT: [&str; 24] = [
            "balada",
            "bolero",
            "bachata",
            "trova",
            "fado",
            "bossa",
            "mpb",
            "lofi",
            "ambient",
            "lounge",
            "gospel",
            "classical",
            "opera",
            "soundtrack",
            "musical",
            "jazz",
            "blues",
            "swing",
            "motown",
            "rnb",
            "doowop",
            "folk",
            "folklore",
            "country",
        ];
        const ENERGETIC: [&str; 11] = [
            "kpop",
            "hyperpop",
            "eurodance",
            "tropipop",
            "disco",
            "funk",
            "funkbr",
            "samba",
            "forro",
            "dancehall",
            "phonk",
        ];
        match style {
            Some(s) if SOFT.contains(&s) => return Self::Soft,
            Some(s) if ENERGETIC.contains(&s) => return Self::Energetic,
            _ => {}
        }
        match family {
            Some("urbano" | "electronica" | "tropical" | "afro") => Self::Energetic,
            Some("rock") => Self::Rock,
            Some(
                "jazz-blues" | "worship" | "clasica" | "chill" | "iberica" | "rnb" | "country",
            ) => Self::Soft,
            _ => Self::Unknown,
        }
    }

    /// This, or what a measured tempo says of a song nobody knows the genre of.
    pub(super) fn or_tempo(self, ending: Option<f64>, intro: Option<f64>) -> Self {
        if self != Self::Unknown {
            return self;
        }
        let fast = |bpm: f64| (105.0..=180.0).contains(&bpm);
        let energetic = match (ending, intro) {
            (Some(a), Some(b)) => (a - b).abs() <= 0.04 * a.max(b) && fast(a) && fast(b),
            (Some(bpm), None) | (None, Some(bpm)) => fast(bpm),
            (None, None) => false,
        };
        if energetic {
            Self::Energetic
        } else {
            Self::Unknown
        }
    }
}

/// The effects a mix plays, for any music: the ones the owner chose after hearing them all. The
/// others stay here, never picked.
const CHOSEN: [Style; 6] = [LowPass, Space, Curtain, Wave, Air, Swirl];

/// How the beats of the two songs meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Pair {
    /// The new one was put on the other's beat.
    Matched,
    /// Both have a steady beat and they run against each other.
    Clash,
    #[default]
    Unknown,
}

impl Pair {
    fn weight(self, style: Style) -> f64 {
        match (self, style) {
            (Self::Matched, Clean) => 1.6,
            (Self::Matched, Gate | Riser) => 1.3,
            (Self::Matched, LowPass | HighPass) => 1.3,
            (Self::Matched, LoopRoll) => 1.5,
            (Self::Matched, Echo | Reverb) => 0.7,
            (Self::Matched, LowPassEcho) => 0.8,
            (Self::Clash, Clean) => 0.3,
            (Self::Clash, HighPass | Gate) => 0.6,
            (Self::Clash, LoopRoll) => 0.5,
            (Self::Clash, Echo | LowPassEcho | Reverb) => 1.8,
            (Self::Clash, TapeStop | Backspin | Space | TapeEcho | BrakeEcho | Decks) => 1.5,
            (Self::Clash, Riser) => 1.3,
            _ => 1.0,
        }
    }
}

/// How one mix plays its effect, so the same one never sounds the same twice in a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Flavor {
    /// The echo's delay, in beats.
    echo_beats: f64,
    /// Each repeat against the one before.
    pub echo_feedback: f64,
    /// The size of the room.
    pub reverb_feedback: f64,
    brake: f64,
}

const TIGHT: Flavor =
    Flavor { echo_beats: 0.5, echo_feedback: 0.35, reverb_feedback: 0.82, brake: 0.75 };
const STANDARD: Flavor =
    Flavor { echo_beats: 0.75, echo_feedback: 0.45, reverb_feedback: 0.86, brake: 1.0 };
const WIDE: Flavor =
    Flavor { echo_beats: 1.0, echo_feedback: 0.55, reverb_feedback: 0.89, brake: 1.35 };
const FLAVORS: [Flavor; 3] = [TIGHT, STANDARD, WIDE];

const BRAKE_SECS: f64 = 2.4;
/// And its least share of a long mix, or the song would be gone long before the end.
const BRAKE_SHARE: f64 = 0.2;
/// The share of the fade at which the brake begins. "Too long", the owner said of the one that
/// took from the middle of the mix to its end.
pub(super) const BRAKE_AT: f64 = 0.62;
/// Two delays or two brakes closer than this sound alike.
const SOUND_ALIKE: f64 = 1.15;

impl Flavor {
    /// Seconds between the repeats, on the song's own tempo when it is known.
    pub fn echo_secs(&self, bpm: Option<f64>) -> f64 {
        let secs = match bpm.filter(|b| (60.0..=200.0).contains(b)) {
            Some(bpm) => 60.0 * self.echo_beats / bpm,
            None => 0.375 * self.echo_beats / STANDARD.echo_beats,
        };
        secs.clamp(0.15, 0.75)
    }

    /// Seconds the brake lasts in a fade of `fade` seconds: never past its end. With less room than
    /// the usual one takes, all are shorter, and the long one, that could not be longer, plays short.
    pub fn brake_secs(&self, fade: f64) -> f64 {
        let room = (1.0 - BRAKE_AT) * fade;
        if room > BRAKE_SECS {
            return room.min(BRAKE_SECS.max(BRAKE_SHARE * fade) * self.brake);
        }
        room * if self.brake > 1.0 { TIGHT.brake } else { self.brake }
    }
}

/// What the choice of a style looks at.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Ask {
    pub pair: Pair,
    /// For DJ Pro.
    pub pro: bool,
    pub hard_ending: bool,
    pub manual: bool,
    /// Milliseconds, on any clock that only goes forward.
    pub now_ms: u64,
    pub roll_fits: bool,
    /// Nothing else changes the speed of the song.
    pub brake_fits: bool,
    /// The echo and the room are made for two channels.
    pub stereo: bool,
    pub bpm: Option<f64>,
    pub fade: f64,
    /// The old song lasts nearly as long as the mix.
    pub whole: bool,
}

const SHOW_GAP: i64 = 2;
/// After this many effects in a row, the plain one.
const EFFECTS_IN_A_ROW: usize = 5;
const HISTORY: usize = 6;
/// The last ones never come up, up to this many, when enough others suit.
const NO_REPEAT: usize = 3;
const RAPID_MS: u64 = 10_000;
const LONG_AGO: i64 = 1_000;

/// Picks so that hours of one genre never feel repetitive: never the last style, the recent ones
/// seldom, the showy ones far apart.
pub(super) struct Picker {
    random: Box<dyn FnMut() -> f64 + Send>,
    history: VecDeque<Style>,
    last_at: HashMap<Style, i64>,
    last_show: i64,
    count: i64,
    turn: i64,
    last_manual: Option<u64>,
    last_flavor: HashMap<Style, usize>,
    /// What the last flavour of a style really was, in seconds of delay or brake.
    last_sound: HashMap<Style, f64>,
}

impl Picker {
    /// `random` gives numbers from 0 to 1, without the 1.
    pub fn new(random: impl FnMut() -> f64 + Send + 'static) -> Self {
        Self {
            random: Box::new(random),
            history: VecDeque::new(),
            last_at: HashMap::new(),
            last_show: -LONG_AGO,
            count: 0,
            turn: -1,
            last_manual: None,
            last_flavor: HashMap::new(),
            last_sound: HashMap::new(),
        }
    }

    /// Whose turn it is among the effects of DJ Pro. It goes on after a restart.
    pub fn turn(&self) -> i64 {
        self.turn
    }

    pub fn next(&mut self, ask: Ask) -> (Style, Flavor) {
        let style = self.style(ask);
        (style, self.flavor(style, ask))
    }

    fn style(&mut self, ask: Ask) -> Style {
        let rapid = ask.manual && self.last_manual.is_some_and(|t| ask.now_ms - t < RAPID_MS);
        if ask.manual {
            self.last_manual = Some(ask.now_ms);
        }
        let now = self.count;
        self.count += 1;
        let ago = |s: Style| now - self.last_at.get(&s).copied().unwrap_or(-LONG_AGO);
        let fits = |s: &Style| match s {
            Echo | LowPassEcho | Reverb | Pan | Curtain => ask.stereo,
            Space | TapeEcho | BrakeEcho | Decks | Wave => {
                // The new turntable starts while the old one still plays: only on one beat.
                let apart = *s == Decks && ask.pair == Pair::Clash;
                ask.stereo && ask.whole && ask.fade >= SHOW_MIN && !apart
            }
            TapeStop => ask.brake_fits,
            LoopRoll => ask.roll_fits,
            Riser | Backspin => ask.fade >= SHOW_MIN,
            _ => true,
        };
        if ask.pro {
            // One after the other: there are enough of them for none to feel repeated.
            self.turn = (self.turn + 1) % Fx::TURNS;
            let pick = Some(Fx::of_turn(self.turn).1).filter(fits).unwrap_or(LowPass);
            self.remember(pick, now);
            return pick;
        }
        let candidates: Vec<Style> = CHOSEN
            .iter()
            .copied()
            .filter(fits)
            .filter(|s| ago(*s) >= s.gap())
            .filter(|s| s.tier() != Tier::Show || (!rapid && now - self.last_show >= SHOW_GAP))
            .collect();
        let effects_in_a_row = self.history.len() >= EFFECTS_IN_A_ROW
            && self.history.iter().rev().take(EFFECTS_IN_A_ROW).all(|s| s.tier() != Tier::Base);
        let base = || candidates.iter().filter(|s| s.tier() == Tier::Base).copied().collect();
        let mut pool: Vec<Style> = if effects_in_a_row { base() } else { candidates.clone() };
        if pool.is_empty() {
            pool = vec![LowPass];
        }
        // Never the last one; a plain one alone in its pool gives way to another.
        let rest = (CHOSEN.len() / 2).clamp(1, NO_REPEAT);
        let last = |s: &Style, n: usize| self.history.iter().rev().take(n).any(|h| h == s);
        let others = [(&pool, rest), (&candidates, rest), (&pool, 1), (&candidates, 1)]
            .into_iter()
            .map(|(from, n)| from.iter().copied().filter(|s| !last(s, n)).collect::<Vec<_>>())
            .find(|others| !others.is_empty());
        pool = others.unwrap_or(pool);
        let weight = |s: Style| {
            let recent = match self.history.iter().rev().position(|h| *h == s) {
                Some(0..=2) => 0.2,
                Some(_) => 0.5,
                None => 1.0,
            };
            let echo = if ask.hard_ending && s.echoes() { 3.0 } else { 1.0 };
            recent * echo * ask.pair.weight(s)
        };
        let weights: Vec<f64> = pool.iter().map(|s| weight(*s)).collect();
        let mut x = (self.random)() * weights.iter().sum::<f64>();
        let chosen = weights.iter().position(|w| {
            x -= w;
            x < 0.0
        });
        let pick = pool[chosen.unwrap_or(pool.len() - 1)];
        self.remember(pick, now);
        pick
    }

    fn remember(&mut self, pick: Style, now: i64) {
        self.history.push_back(pick);
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
        self.last_at.insert(pick, now);
        if pick.tier() == Tier::Show {
            self.last_show = now;
        }
    }

    fn flavor(&mut self, style: Style, ask: Ask) -> Flavor {
        if !style.varies() {
            return STANDARD;
        }
        let sound = |i: usize| match style {
            Echo | LowPassEcho | TapeEcho => Some(FLAVORS[i].echo_secs(ask.bpm)),
            TapeStop => Some(FLAVORS[i].brake_secs(ask.fade)),
            _ => None,
        };
        let others: Vec<usize> =
            (0..FLAVORS.len()).filter(|i| self.last_flavor.get(&style) != Some(i)).collect();
        let last = self.last_sound.get(&style).copied();
        let told_apart: Vec<usize> = others
            .iter()
            .copied()
            .filter(|i| match (sound(*i), last) {
                (Some(a), Some(b)) => a.max(b) / a.min(b) >= SOUND_ALIKE,
                _ => true,
            })
            .collect();
        let choices = if told_apart.is_empty() { others } else { told_apart };
        let pick = choices[((self.random)() * choices.len() as f64) as usize % choices.len()];
        self.last_flavor.insert(style, pick);
        if let Some(secs) = sound(pick) {
            self.last_sound.insert(style, secs);
        }
        FLAVORS[pick]
    }

    /// What to remember across a restart, in one line, so a new session does not start with the
    /// effects the last one ended on.
    pub fn encode(&self) -> String {
        let list = |items: Vec<String>| items.join(",");
        let ago = |at: i64| self.count - at;
        [
            list(self.history.iter().map(|s| s.name().to_owned()).collect()),
            list(self.last_at.iter().map(|(s, at)| format!("{}:{}", s.name(), ago(*at))).collect()),
            ago(self.last_show).to_string(),
            list(self.last_flavor.iter().map(|(s, f)| format!("{}:{f}", s.name())).collect()),
            list(self.last_sound.iter().map(|(s, v)| format!("{}:{v:.3}", s.name())).collect()),
            self.turn.to_string(),
        ]
        .join(";")
    }

    /// Take back what [`Self::encode`] gave. Parts that make no sense are left out.
    pub fn restore(&mut self, text: &str) {
        fn pairs<T: std::str::FromStr>(part: &str) -> impl Iterator<Item = (Style, T)> + '_ {
            part.split(',').filter_map(|p| {
                let (style, value) = p.split_once(':')?;
                Some((Style::named(style)?, value.parse().ok()?))
            })
        }
        let parts: Vec<&str> = text.split(';').collect();
        // Before DJ Pro had effects of its own there was no turn to keep.
        let [history, ago, show, flavors, sounds, ref turn @ ..] = parts[..] else { return };
        if self.count != 0 {
            return;
        }
        let turn = turn.first().and_then(|t| t.parse().ok());
        self.turn = turn.filter(|t| (0..Fx::TURNS).contains(t)).unwrap_or(-1);
        let known = 1..LONG_AGO;
        self.history = history.split(',').filter_map(Style::named).take(HISTORY).collect();
        self.last_at =
            pairs::<i64>(ago).filter(|(_, n)| known.contains(n)).map(|(s, n)| (s, -n)).collect();
        if let Some(n) = show.parse().ok().filter(|n| known.contains(n)) {
            self.last_show = -n;
        }
        self.last_flavor = pairs(flavors).filter(|(_, f)| *f < FLAVORS.len()).collect();
        self.last_sound = pairs(sounds).filter(|(_, v)| *v > 0.0 && f64::is_finite(*v)).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(mut seed: u64) -> Picker {
        Picker::new(move || super::super::xorshift(&mut seed))
    }

    fn ask() -> Ask {
        Ask {
            roll_fits: true,
            brake_fits: true,
            stereo: true,
            fade: 8.0,
            whole: true,
            bpm: Some(100.0),
            ..Ask::default()
        }
    }

    #[test]
    fn hours_of_music_never_repeat_and_reach_every_chosen_effect() {
        let mut p = picker(7);
        let picks: Vec<_> = (0..400).map(|_| p.next(ask())).collect();
        assert!(picks.windows(2).all(|w| w[0].0 != w[1].0));
        assert!(picks.iter().all(|p| CHOSEN.contains(&p.0)));
        for style in CHOSEN {
            let at: Vec<usize> = (0..400).filter(|i| picks[*i].0 == style).collect();
            assert!((45..=100).contains(&at.len()), "{style:?} {}", at.len());
            let gap = at.windows(2).map(|w| w[1] - w[0]).min().unwrap() as i64;
            assert!(gap >= 2, "{style:?} {gap}");
            if style.varies() {
                assert!(at.windows(2).all(|w| picks[w[0]].1 != picks[w[1]].1), "{style:?}");
            }
        }
        assert!(picks.windows(6).all(|w| w.iter().any(|p| p.0.tier() == Tier::Base)));
    }

    /// DJ Pro puts both songs into an air or a swirl by itself.
    #[test]
    fn dj_pro_is_never_given_an_effect_it_plays_in_its_own_way() {
        let mut p = picker(7);
        let picks: Vec<_> = (0..200).map(|_| p.next(Ask { pro: true, ..ask() }).0).collect();
        assert!([LowPass, Space, Curtain, Wave].iter().all(|s| picks.contains(s)));
        assert!(!picks.contains(&Air) && !picks.contains(&Swirl));
        assert!(picks.windows(2).all(|w| w[0] != w[1]));
    }

    #[test]
    fn a_genre_comes_from_its_name_or_its_tempo() {
        assert_eq!(Genre::of(Some("bachata"), Some("tropical")), Genre::Soft);
        assert_eq!(Genre::of(Some("salsa"), Some("tropical")), Genre::Energetic);
        assert_eq!(Genre::of(None, None).or_tempo(Some(128.0), None), Genre::Energetic);
        assert_eq!(Genre::of(None, None).or_tempo(Some(128.0), Some(90.0)), Genre::Unknown);
        assert_eq!(Genre::Rock.or_tempo(Some(128.0), None), Genre::Rock);
    }

    /// What was wrong: the effects played under the new song.
    #[test]
    fn the_effect_is_heard_over_the_new_song_and_nothing_goes_silent() {
        let db = |x: f64| 20.0 * x.max(1e-9).log10();
        for fade in [4.0, 5.0, 8.0, 12.0] {
            // From where to where each effect is at its fullest.
            let brake = BRAKE_AT + STANDARD.brake_secs(fade) / fade;
            let spin = BACKSPIN_AT + 0.7 * backspin_secs(fade) / fade;
            for (style, from, to) in [
                (HighPass, 0.4, 0.55),
                (Radio, 0.25, 0.5),
                (Jet, 0.25, 0.55),
                (Pan, 0.2, 0.55),
                (Echo, 0.5, 0.7),
                (LowPass, 0.4, 0.75),
                (Reverb, 0.4, 0.55),
                (Gate, 0.25, 0.6),
                (Riser, 0.3, 0.58),
                (TapeStop, BRAKE_AT, brake - 0.16),
                (Backspin, BACKSPIN_AT, spin),
                (Space, 0.4, 0.8),
                (Air, 0.4, 0.7),
                (Swirl, 0.4, 0.7),
                (TapeEcho, TAPE_AT, 0.8),
                (BrakeEcho, LONG_BRAKE.0, 0.84),
                (Curtain, OPENS.0, 0.7),
                (Wave, 0.4, 0.75),
                (Decks, DECK_BRAKE.0, 0.8),
            ] {
                let shape = style.shape(fade, brake * fade).unwrap();
                for p in (0..=100).map(|n| f64::from(n) / 100.0) {
                    let (old, new) = (shape.old_gain(p), shape.new_gain(p));
                    if (from..=to).contains(&p) {
                        assert!(db(old) - db(new) > -3.0, "{style:?} {fade} {p}: {old} {new}");
                    }
                    assert!(db(old.max(new)) > -4.0, "{style:?} {fade} {p}: {old} {new}");
                    // Once it is in, the new one is not held down for a song that is hardly there.
                    let room = db(shape.sum(old, p, new, p).max(1.0));
                    assert!(p < shape.in_full || room < 4.7, "{style:?} {fade} {p}: {room}");
                }
                assert!(shape.new_gain(0.0) == 0.0 && shape.old_gain(0.0) == 1.0);
                assert!(shape.old_gain(1.0) < 1e-9 && (shape.new_gain(1.0) - 1.0).abs() < 1e-9);
            }
        }
    }

    /// The old song is made up until the new one has its voice.
    #[test]
    fn the_old_song_is_lifted_until_the_new_one_has_its_voice() {
        for style in CHOSEN {
            let own = style.shape(16.0, 0.0).unwrap();
            let shape = own.one_voice(voice_gone(style, 0.0));
            assert_eq!(shape.out_lift(), [(0.1, 0.45), (0.6, 0.75)]);
            // One that ends in a fade-out of its own makes room sooner.
            assert_eq!(own.one_voice(FADED).out_lift()[1], (FADED, FADED + 0.15));
        }
    }

    /// "They end by themselves and never mix": each effect used to leave the two songs together for a
    /// second or two of a mix of twelve.
    #[test]
    fn both_songs_are_heard_together_for_half_of_the_mix() {
        for style in CHOSEN {
            let brake = (BRAKE_AT * 16.0) + STANDARD.brake_secs(16.0);
            let shape = style.shape(16.0, brake).unwrap();
            let together = (0..160)
                .map(|n| f64::from(n) / 160.0)
                .filter(|p| {
                    let (old, new) = (shape.old_gain(*p) * shape.heard(*p), shape.new_gain(*p));
                    old.min(new) > 0.5 * old.max(new) && new > 0.5
                })
                .count();
            assert!(together >= 75, "{style:?}: {} s", together as f64 / 10.0);
        }
    }

    /// "I want all the transitions at the same volume": these came out up to 6 dB over the others.
    #[test]
    fn the_loud_effects_are_held_at_the_level_of_the_others() {
        let db = |shape: &Shape, p| 20.0 * shape.level(p).log10();
        for style in CHOSEN {
            let shape = style.shape(16.0, 16.0 * 0.86).unwrap();
            let want = match style {
                BrakeEcho => -1.8,
                Decks | Curtain => -1.0,
                // These take more from the song than the others: it is given back.
                Air => 2.2,
                Swirl => 2.0,
                _ => 0.0,
            };
            assert!((db(&shape, 0.8) - want).abs() < 1e-9 && shape.level(0.0) == 1.0, "{style:?}");
        }
        let long = TapeStop.shape(16.0, 16.0 * 0.986).unwrap();
        assert!((db(&long, 0.8) + 3.5).abs() < 1e-9 && long.level(0.5) == 1.0);
        // The room given away is really free: nothing goes past full scale.
        assert!((0..=100)
            .map(|n| f64::from(n) / 100.0)
            .all(|p| long.level(p) <= long.heard(p) + 1e-3));
        assert_eq!(drums_gone(TapeStop, 0.986), 0.78);
    }

    #[test]
    fn beats_that_cannot_meet_take_turns_without_a_silence() {
        let mut p = picker(3);
        let clash = Ask { pair: Pair::Clash, ..ask() };
        let picks: Vec<Style> = (0..200).map(|_| p.next(clash).0).collect();
        assert!(!picks.contains(&Decks));
        for style in CHOSEN.into_iter().filter(|s| *s != Decks) {
            for fade in [10.0, 12.0, 16.0] {
                let brake = BRAKE_AT + STANDARD.brake_secs(fade) / fade;
                let gone = drums_gone(style, brake);
                let shape = style.shape(fade, brake * fade).unwrap().apart(gone);
                for p in (0..=100).map(|n| f64::from(n) / 100.0) {
                    let (old, new) = (shape.old_gain(p), shape.new_gain(p));
                    assert!(old.max(new) > 0.6, "{style:?} {fade} {p}: {old} {new}");
                }
                // Both are there from early on, and the new one whole with a good part to go.
                assert!(shape.new_gain(0.35) > 0.5 && shape.new_gain(0.85) > 0.95, "{style:?}");
            }
        }
    }

    /// "I only hear two transitions": skipping fast used to play the plain one every other time.
    #[test]
    fn skipping_fast_goes_through_all_of_them_too() {
        let mut p = picker(11);
        let mut picks = Vec::new();
        for n in 0..60 {
            let quick = Ask { manual: true, now_ms: 1_000 * n, ..ask() };
            picks.push(p.next(quick).0);
        }
        assert!(picks.windows(3).all(|w| w[0] != w[1] && w[1] != w[2] && w[0] != w[2]));
        assert!(picks.windows(24).all(|w| CHOSEN.iter().all(|s| w.contains(s))), "{picks:?}");
    }

    #[test]
    fn a_restart_does_not_forget() {
        let mut p = picker(5);
        for _ in 0..12 {
            p.next(ask());
        }
        let last = *p.history.back().unwrap();
        for seed in 1..40 {
            let mut again = picker(seed);
            again.restore(&p.encode());
            assert_eq!(again.history, p.history);
            assert_ne!(again.next(ask()).0, last);
        }
        let mut fresh = picker(1);
        fresh.restore("nonsense");
        fresh.restore("a,b;x:1;?;echo:9;reverb:-1");
        assert!(fresh.history.is_empty() && fresh.last_flavor.is_empty());
    }

    #[test]
    fn delays_follow_the_tempo_and_brakes_fit_the_fade() {
        assert_eq!(STANDARD.echo_secs(None), 0.375);
        assert_eq!(STANDARD.echo_secs(Some(120.0)), 0.375);
        assert_eq!(WIDE.echo_secs(Some(70.0)), 0.75);
        assert!((TIGHT.brake_secs(7.0) - 1.8).abs() < 1e-9 && WIDE.brake_secs(2.0) < 1.0);
        assert!((WIDE.brake_secs(8.0) - 3.04).abs() < 1e-9);
        assert!((WIDE.brake_secs(16.0) - 4.32).abs() < 1e-9);
        assert!((WIDE.brake_secs(4.0) - 1.14).abs() < 1e-9);
        assert!((STANDARD.brake_secs(2.0) - 0.76).abs() < 1e-9);
    }
}
