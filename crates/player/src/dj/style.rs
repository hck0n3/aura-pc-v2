//! Which effect each mix leaves on, and how it plays it. Port of `DjStylePicker.kt`,
//! `DjOutStyle.kt` and `DjFlavor.kt` from Aura for Android; the numbers are theirs.

use std::collections::{HashMap, VecDeque};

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
}

impl Style {
    const ALL: [Style; 8] =
        [LowPass, HighPass, Echo, Clean, LowPassEcho, Reverb, TapeStop, LoopRoll];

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
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    pub(super) fn echoes(self) -> bool {
        matches!(self, Echo | LowPassEcho)
    }

    /// Whether the new song opens its high-pass. If not, it only holds its bass back.
    pub(super) fn opens_incoming(self) -> bool {
        !matches!(self, HighPass | Clean)
    }

    fn varies(self) -> bool {
        self.echoes() || matches!(self, Reverb | TapeStop)
    }

    fn tier(self) -> Tier {
        match self {
            LowPass | Clean | HighPass => Tier::Base,
            Echo | Reverb | LowPassEcho => Tier::Accent,
            LoopRoll | TapeStop => Tier::Show,
        }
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
    /// Urban, dance, electronic, tropical: everything, and the only home of the showy ones.
    Energetic,
    /// Never the clean mix or the showy ones.
    Rock,
    /// Ballads, acoustic, classical, jazz, worship: gentle ones only.
    Soft,
    #[default]
    Unknown,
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

    fn styles(self) -> &'static [Style] {
        match self {
            Self::Energetic => &Style::ALL,
            Self::Rock => &[LowPass, HighPass, Echo, LowPassEcho, Reverb],
            Self::Soft => &[Clean, LowPass, Reverb, Echo],
            Self::Unknown => &[LowPass, HighPass, Clean, Echo, Reverb, LowPassEcho],
        }
    }

    /// What suits both songs. A side nobody knows does not narrow the other's.
    fn shared(self, other: Self) -> Vec<Style> {
        match (self, other) {
            (one, Self::Unknown) | (Self::Unknown, one) => one.styles().to_vec(),
            _ => self.styles().iter().filter(|s| other.styles().contains(s)).copied().collect(),
        }
    }
}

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
            (Self::Matched, LowPass | HighPass) => 1.3,
            (Self::Matched, LoopRoll) => 1.5,
            (Self::Matched, Echo | Reverb) => 0.7,
            (Self::Matched, LowPassEcho) => 0.8,
            (Self::Clash, Clean) => 0.3,
            (Self::Clash, HighPass) => 0.6,
            (Self::Clash, LoopRoll) => 0.5,
            (Self::Clash, Echo | LowPassEcho | Reverb) => 1.8,
            (Self::Clash, TapeStop) => 1.5,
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

const BRAKE_SECS: f64 = 1.2;
/// The share of the fade at which the brake begins.
pub(super) const BRAKE_AT: f64 = 0.6;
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

    /// Seconds the brake lasts in a fade of `fade` seconds: never past its end. A long one with no
    /// room to be longer than the usual plays short instead.
    pub fn brake_secs(&self, fade: f64) -> f64 {
        let room = (1.0 - BRAKE_AT) * fade;
        let secs = BRAKE_SECS * self.brake;
        if secs <= BRAKE_SECS || secs <= room {
            secs
        } else if room <= BRAKE_SECS {
            BRAKE_SECS * TIGHT.brake
        } else {
            room
        }
    }
}

/// What the choice of a style looks at.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Ask {
    pub from: Genre,
    pub to: Genre,
    pub pair: Pair,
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
}

const TAPE_STOP_GAP: i64 = 8;
const LOOP_ROLL_GAP: i64 = 5;
const SHOW_GAP: i64 = 3;
const HISTORY: usize = 6;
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
            last_manual: None,
            last_flavor: HashMap::new(),
            last_sound: HashMap::new(),
        }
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
        let candidates: Vec<Style> = ask
            .from
            .shared(ask.to)
            .into_iter()
            .filter(|s| match s {
                Echo | LowPassEcho | Reverb => ask.stereo,
                TapeStop => ask.brake_fits && ago(*s) >= TAPE_STOP_GAP,
                LoopRoll => ask.roll_fits && ago(*s) >= LOOP_ROLL_GAP,
                _ => true,
            })
            .filter(|s| s.tier() != Tier::Show || now - self.last_show >= SHOW_GAP)
            .collect();
        let effects_in_a_row = self.history.len() >= 3
            && self.history.iter().rev().take(3).all(|s| s.tier() != Tier::Base);
        let base = || candidates.iter().filter(|s| s.tier() == Tier::Base).copied().collect();
        let mut pool: Vec<Style> =
            if rapid || effects_in_a_row { base() } else { candidates.clone() };
        if pool.is_empty() {
            pool = vec![LowPass];
        }
        if pool.len() > 1 {
            pool.retain(|s| Some(s) != self.history.back());
        }
        let weight = |s: Style| {
            let of_tier = pool.iter().filter(|o| o.tier() == s.tier()).count() as f64;
            let tier = if s.tier() == Tier::Show { 0.6 } else { 1.5 };
            let recent = match self.history.iter().rev().position(|h| *h == s) {
                Some(0..=2) => 0.2,
                Some(_) => 0.5,
                None => 1.0,
            };
            let clean = if ask.from == Genre::Energetic && s == Clean { 0.5 } else { 1.0 };
            let echo = if ask.hard_ending && s.echoes() { 3.0 } else { 1.0 };
            tier / of_tier * recent * clean * echo * ask.pair.weight(s)
        };
        let weights: Vec<f64> = pool.iter().map(|s| weight(*s)).collect();
        let mut x = (self.random)() * weights.iter().sum::<f64>();
        let chosen = weights.iter().position(|w| {
            x -= w;
            x < 0.0
        });
        let pick = pool[chosen.unwrap_or(pool.len() - 1)];
        self.history.push_back(pick);
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
        self.last_at.insert(pick, now);
        if pick.tier() == Tier::Show {
            self.last_show = now;
        }
        pick
    }

    fn flavor(&mut self, style: Style, ask: Ask) -> Flavor {
        if !style.varies() {
            return STANDARD;
        }
        let sound = |i: usize| match style {
            Echo | LowPassEcho => Some(FLAVORS[i].echo_secs(ask.bpm)),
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
        let [history, ago, show, flavors, sounds] = parts[..] else { return };
        if self.count != 0 {
            return;
        }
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

    fn ask(from: Genre, to: Genre) -> Ask {
        Ask {
            from,
            to,
            roll_fits: true,
            brake_fits: true,
            stereo: true,
            fade: 6.0,
            bpm: Some(100.0),
            ..Ask::default()
        }
    }

    #[test]
    fn hours_of_one_genre_never_repeat_and_reach_every_style() {
        let mut p = picker(7);
        let picks: Vec<_> =
            (0..400).map(|_| p.next(ask(Genre::Energetic, Genre::Energetic))).collect();
        assert!(picks.windows(2).all(|w| w[0].0 != w[1].0));
        for style in Style::ALL {
            let at: Vec<usize> = (0..400).filter(|i| picks[*i].0 == style).collect();
            assert!(at.len() >= 8, "{style:?} {}", at.len());
            let gap = at.windows(2).map(|w| w[1] - w[0]).min().unwrap() as i64;
            let wanted = match style {
                TapeStop => TAPE_STOP_GAP,
                LoopRoll => LOOP_ROLL_GAP,
                _ => 2,
            };
            assert!(gap >= wanted, "{style:?} {gap}");
            if style.varies() {
                assert!(at.windows(2).all(|w| picks[w[0]].1 != picks[w[1]].1), "{style:?}");
            }
        }
        assert!(picks.windows(4).all(|w| w.iter().any(|p| p.0.tier() == Tier::Base)));
    }

    #[test]
    fn a_ballad_only_gets_gentle_ones() {
        let mut p = picker(3);
        for _ in 0..100 {
            let (style, _) = p.next(ask(Genre::Energetic, Genre::Soft));
            assert!(matches!(style, Clean | LowPass | Reverb | Echo), "{style:?}");
        }
        assert_eq!(Genre::of(Some("bachata"), Some("tropical")), Genre::Soft);
        assert_eq!(Genre::of(Some("salsa"), Some("tropical")), Genre::Energetic);
        assert_eq!(Genre::of(None, None).or_tempo(Some(128.0), None), Genre::Energetic);
        assert_eq!(Genre::of(None, None).or_tempo(Some(128.0), Some(90.0)), Genre::Unknown);
        assert_eq!(Genre::Rock.or_tempo(Some(128.0), None), Genre::Rock);
    }

    #[test]
    fn skipping_fast_stays_plain() {
        let mut p = picker(11);
        for n in 0..60 {
            let quick = Ask { manual: true, now_ms: 1_000 * n, ..ask(Genre::Rock, Genre::Rock) };
            let (style, _) = p.next(quick);
            assert!(n == 0 || style.tier() == Tier::Base, "{style:?}");
        }
    }

    #[test]
    fn a_restart_does_not_forget() {
        let mut p = picker(5);
        for _ in 0..12 {
            p.next(ask(Genre::Energetic, Genre::Unknown));
        }
        let last = *p.history.back().unwrap();
        for seed in 1..40 {
            let mut again = picker(seed);
            again.restore(&p.encode());
            assert_eq!(again.history, p.history);
            assert_ne!(again.next(ask(Genre::Energetic, Genre::Unknown)).0, last);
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
        assert!((WIDE.brake_secs(6.0) - 1.62).abs() < 1e-9);
        assert!((WIDE.brake_secs(3.5) - 1.4).abs() < 1e-9);
        assert!((WIDE.brake_secs(2.0) - 0.9).abs() < 1e-9);
    }
}
