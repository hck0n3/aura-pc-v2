//! Whether a song fits what was asked for or what is playing. Port of `reco/StyleContinuity.kt`.

use crate::artist_style_memory as memory;
use crate::music_style::{self, GenreInfo, Styles};
use crate::request::era::Range;
use crate::request::intent;
use crate::text::fold;
use crate::title_language as lang;
use std::collections::{HashMap, HashSet};

pub const MIN_MATCHES: usize = 3;
pub const FILL_RUN: usize = 24;
pub const ENOUGH_TO_DROP_UNKNOWN: usize = 2;
pub const COLLECTION_MIN_KNOWN: usize = 3;
pub const COLLECTION_STYLE_FLOOR: f64 = 0.15;
const DENIED_SHARE: f64 = 0.1;
const DENIED_TITLES: usize = 2;

/// What every song has to respect.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Target {
    /// Empty: any style.
    pub styles: Styles,
    pub language: Option<String>,
    pub christian: bool,
    pub era: Option<Range>,
    pub excluded: Styles,
    pub secular: bool,
}

impl Target {
    pub fn families(&self) -> HashSet<&'static str> {
        self.styles.iter().filter_map(|s| music_style::family_of(s)).collect()
    }

    pub fn active(&self) -> bool {
        !self.styles.is_empty() || self.language.is_some() || self.era.is_some()
    }
}

/// What the listener steers the queue to, away from what it started from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Steer {
    /// A mood of the Home page, by its title.
    Mood(String),
    /// An artist's radio, by name.
    Artist(String),
    /// A list's radio, by title.
    Mix(String),
}

/// Words that find more songs of a steered queue. `proves_faith`: what answers is Christian.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteerSearch {
    pub words: Option<String>,
    pub proves_faith: bool,
}

/// Only a Christian queue is searched for when it is steered.
pub fn steer_search(steer: &Steer, language: Option<&str>) -> SteerSearch {
    let faithful = |words: &str| {
        let style = music_style::from_text(words);
        style.and_then(|s| search_query(s, language, true, &[])).or_else(|| {
            let faith = match language {
                Some("es") => "cristiano",
                Some("pt") => "gospel",
                _ => "christian",
            };
            match words.trim() {
                "" => christian_query(language).map(str::to_owned),
                words => Some(format!("{words} {faith}")),
            }
        })
    };
    match steer {
        Steer::Mood(title) => SteerSearch { words: faithful(title), proves_faith: true },
        Steer::Artist(name) => SteerSearch { words: faithful(name), proves_faith: false },
        Steer::Mix(title) => SteerSearch {
            words: music_style::from_text(title).and_then(|s| search_query(s, language, true, &[])),
            proves_faith: true,
        },
    }
}

/// What is known about one song.
#[derive(Debug, Clone, Default)]
pub struct Candidate {
    pub text_style: Option<String>,
    pub learned_style: Option<String>,
    pub genre: GenreInfo,
    pub language: Option<String>,
    pub own_artist: bool,
    /// It came from a list or a search for this very style.
    pub from_search: bool,
    pub rejected: bool,
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Match,
    Unknown,
    Off,
}

/// Which piece of knowledge decided, for the log.
pub fn basis(target: &Target, c: &Candidate) -> &'static str {
    if !target.active() {
        "inactive"
    } else if c.rejected {
        "rejected"
    } else if c.text_style.is_some() && !target.styles.is_empty() {
        "text"
    } else if c.own_artist {
        "own"
    } else if c.from_search {
        "search"
    } else if c.learned_style.is_some() {
        "learned"
    } else if c.genre.style.is_some() {
        "tag"
    } else {
        "family"
    }
}

/// The style is the parent of a requested one or related to it: neither an answer nor proof against.
fn is_parent_of(id: &str, styles: &Styles) -> bool {
    styles
        .iter()
        .filter_map(|s| music_style::style(s))
        .any(|s| s.parent == Some(id) || s.related.contains(&id))
}

pub fn verdict(target: &Target, c: &Candidate) -> Verdict {
    let styles = &target.styles;
    let judge = |id: &str| {
        if styles.contains(id) {
            Verdict::Match
        } else if is_parent_of(id, styles) {
            Verdict::Unknown
        } else {
            Verdict::Off
        }
    };
    if !target.active() {
        return Verdict::Match;
    }
    if c.rejected {
        return Verdict::Off;
    }
    if let (Some(era), Some(year)) = (target.era, c.year) {
        if !era.contains(year) {
            return Verdict::Off;
        }
    }
    if styles.is_empty() && target.language.is_none() {
        return Verdict::Match;
    }
    if let (false, Some(said)) = (styles.is_empty(), &c.text_style) {
        return judge(said);
    }
    if let (Some(want), Some(is)) = (&target.language, &c.language) {
        if want != is {
            return Verdict::Off;
        }
    }
    if styles.is_empty() {
        return if c.language.is_some() { Verdict::Match } else { Verdict::Unknown };
    }
    if c.own_artist {
        return Verdict::Match;
    }
    let known = c.learned_style.as_deref().or(c.genre.style).filter(|id| {
        !music_style::is_learned(id) || styles.iter().any(|s| music_style::is_learned(s))
    });
    if c.from_search {
        return match (known, c.genre.family) {
            (Some(id), _) if judge(id) == Verdict::Off => Verdict::Off,
            (None, Some(family)) => {
                // iTunes files many cumbia groups under regional Mexican.
                let bridged = styles.contains("cumbia") && family == music_style::FAMILY_REGIONAL;
                if bridged || music_style::neighbour_families(styles).contains(family) {
                    Verdict::Match
                } else {
                    Verdict::Off
                }
            }
            _ => Verdict::Match,
        };
    }
    if let Some(id) = known {
        return judge(id);
    }
    match c.genre.family {
        Some(family) if !target.families().contains(family) => Verdict::Off,
        _ => Verdict::Unknown,
    }
}

/// The matches, and behind them the unknown ones while there are too few.
pub fn select<T: Clone>(
    items: &[T],
    verdicts: &[Verdict],
    min_matches: usize,
    enough_to_drop_unknown: usize,
) -> Vec<T> {
    let of = |v: Verdict| {
        items.iter().zip(verdicts).filter(move |(_, x)| **x == v).map(|(i, _)| i.clone())
    };
    let mut out: Vec<T> = of(Verdict::Match).collect();
    if out.len() < min_matches.min(enough_to_drop_unknown) {
        out.extend(of(Verdict::Unknown));
    }
    out
}

pub fn contiguous_run<T: Clone>(items: &[T], count: usize, start_seed: i64) -> Vec<T> {
    if count == 0 || items.len() <= count {
        return if count == 0 { Vec::new() } else { items.to_vec() };
    }
    let start = start_seed.rem_euclid(items.len() as i64) as usize;
    (0..count).map(|i| items[(start + i) % items.len()].clone()).collect()
}

pub fn track_style(
    own_text: Option<&str>,
    learned_style: Option<&str>,
    genre: Option<&str>,
) -> Option<String> {
    own_text
        .and_then(music_style::from_text)
        .or(learned_style)
        .or_else(|| music_style::from_genre(genre).style)
        .map(String::from)
}

/// The styles of an album or a list: its name's, or the ones enough of its songs have.
pub fn collection_styles(track_styles: &[Option<String>], name_style: Option<&str>) -> Styles {
    if let Some(name) = name_style {
        return Styles::from([name.to_string()]);
    }
    let known: Vec<&String> = track_styles.iter().flatten().collect();
    if known.len() < COLLECTION_MIN_KNOWN {
        return Styles::new();
    }
    let share =
        |id: &str| known.iter().filter(|k| k.as_str() == id).count() as f64 / known.len() as f64;
    known.iter().filter(|id| share(id) >= COLLECTION_STYLE_FLOOR).map(|id| id.to_string()).collect()
}

/// What the person chose by hand for the queue.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", content = "style", rename_all = "snake_case")]
pub enum Override {
    Exact(String),
    Similar,
    AnyStyle,
}

pub fn apply_override(target: Target, chosen: Option<&Override>) -> Target {
    match chosen {
        None => target,
        Some(Override::Exact(style)) => Target { styles: Styles::from([style.clone()]), ..target },
        Some(Override::AnyStyle) => Target { styles: Styles::new(), ..target },
        Some(Override::Similar) => {
            let families = target.families();
            if families.is_empty() {
                return target;
            }
            let near = music_style::ALL.iter().filter(|s| families.contains(s.family));
            Target { styles: near.map(|s| s.id.to_string()).collect(), ..target }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fence {
    #[default]
    Style,
    Family,
    None,
}

pub fn fence_of(
    gate_off: bool,
    styles_enforced: bool,
    styles_known: bool,
    family_fenced: bool,
) -> Fence {
    if gate_off {
        Fence::None
    } else if styles_enforced || !styles_known {
        Fence::Style
    } else if family_fenced {
        Fence::Family
    } else {
        Fence::None
    }
}

/// Whether a list with this title answers this search.
pub fn list_answers(title: &str, query: &str, with_others: bool) -> bool {
    let styles = music_style::styles_in(query);
    let named = if with_others {
        music_style::styles_in(title).iter().any(|s| styles.contains(s))
    } else {
        music_style::names_only(title, &styles)
    };
    (styles.is_empty() || named) && (!intent::names_faith(query) || intent::names_faith(title))
}

/// A list whose songs are mostly known to be of other styles.
pub fn list_is_mixed(known: &[Option<String>], styles: &Styles) -> bool {
    let others =
        known.iter().flatten().filter(|s| !styles.contains(*s) && !is_parent_of(s, styles)).count();
    others >= MIN_MATCHES && others > known.iter().flatten().filter(|s| styles.contains(*s)).count()
}

/// Per artist, the titles that said each style. `songs`: artist and the texts of one of their songs.
pub type Said = HashMap<String, HashMap<String, HashSet<String>>>;

pub fn said_styles(songs: &[(Option<String>, Vec<Option<String>>)], asked: &Styles) -> Said {
    let mut out = Said::new();
    for (artist, texts) in songs {
        let Some(key) = memory::key(artist.as_deref()) else { continue };
        for text in texts.iter().flatten() {
            let own = music_style::from_text(text)
                .filter(|s| memory::evidence_of(Some(text), None, s).is_some())
                .map(String::from);
            let named = music_style::styles_in(text).into_iter().filter(|s| asked.contains(s));
            for style in own.into_iter().chain(named) {
                out.entry(key.clone()).or_default().entry(style).or_default().insert(fold(text));
            }
        }
    }
    out
}

/// In a list of the asked style, a generic word ("pop", "worship") next to the style's own does not contradict it.
pub fn listed_text_style<'a>(
    text_style: Option<&'a str>,
    text: &str,
    styles: &Styles,
) -> Option<&'a str> {
    text_style.filter(|s| {
        !(music_style::is_yielding(s)
            && !styles.contains(*s)
            && music_style::styles_in(text).iter().any(|x| styles.contains(x)))
    })
}

/// A singer nothing is known about, whose other titles in the lists read say another style: the list's word
/// is not enough for them.
pub fn list_denied(
    styles: &Styles,
    singer: Option<&str>,
    text: &str,
    known: bool,
    said: Option<&HashMap<String, HashSet<String>>>,
) -> bool {
    if styles.is_empty() || known {
        return false;
    }
    let names = |words: &str| music_style::styles_in(words).iter().any(|s| styles.contains(s));
    let Some(said) = said.filter(|_| !names(text) && !singer.is_some_and(names)) else {
        return false;
    };
    let asked: usize = styles.iter().filter_map(|s| said.get(s)).map(HashSet::len).sum();
    let families: Vec<_> = styles.iter().filter_map(|s| music_style::family_of(s)).collect();
    let mut apart = 0;
    let mut other_enough = false;
    for (id, titles) in said {
        let family = music_style::family_of(id);
        if styles.contains(id)
            || music_style::is_yielding(id)
            || family == Some(music_style::FAMILY_WORSHIP)
            || is_parent_of(id, styles)
        {
            continue;
        }
        other_enough |= titles.len() >= DENIED_TITLES;
        if !family.is_some_and(|f| families.contains(&f)) {
            apart += titles.len();
        }
    }
    if asked == 0 {
        return apart >= DENIED_TITLES || other_enough;
    }
    apart > 0 && apart as f64 >= (asked + apart) as f64 * DENIED_SHARE
}

pub fn christian_query(language: Option<&str>) -> Option<&'static str> {
    match language? {
        lang::ES => Some("música cristiana"),
        lang::EN => Some("christian music"),
        lang::PT => Some("música gospel"),
        _ => None,
    }
}

/// What YouTube is asked for to find more of a style.
pub fn search_query(
    style: &str,
    language: Option<&str>,
    christian: bool,
    qualifiers: &[String],
) -> Option<String> {
    let s = music_style::style(style)?;
    if s.id == music_style::WORSHIP {
        return Some(
            match language {
                Some(lang::EN) => "worship songs",
                Some(lang::PT) => "louvor e adoração",
                _ => s.search,
            }
            .to_string(),
        );
    }
    let mut parts = vec![s.search];
    parts.extend(qualifiers.iter().map(String::as_str).filter(|q| !q.trim().is_empty()));
    if christian {
        parts.push(match language {
            Some(lang::EN) => "christian",
            Some(lang::PT) => "gospel",
            _ if s.feminine => "cristiana",
            _ => "cristiano",
        });
    }
    if language == Some(lang::ES) && !s.latin_native {
        parts.push("en español");
    }
    Some(parts.join(" "))
}
