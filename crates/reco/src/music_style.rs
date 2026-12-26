//! The CONCRETE style of a song (cumbia, salsa, corridos, trap, house...), not its broad family.
//! Port of `reco/MusicStyle.kt`.
//!
//! Two sources, most trusted first: [`from_text`] (the title or album says it) and [`from_genre`] (the genre
//! iTunes files the artist under, only when it is concrete: "Latin" or "Pop" say nothing about the style).

use crate::tables::music_style as t;
use crate::text::{fold, has, has_any, padded, words};
use indexmap::IndexSet;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Style ids in the order they were found: the first one is the one searched first.
pub type Styles = IndexSet<String>;

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub id: &'static str,
    pub family: &'static str,
    /// Words and phrases, already folded.
    pub words: &'static [&'static str],
    /// What YouTube is asked for to find more songs of this style.
    pub search: &'static str,
    /// The name already says "in Spanish": no language suffix in searches.
    pub latin_native: bool,
    /// Gender for "cristiana/cristiano" in searches.
    pub feminine: bool,
    /// "tumbados" inside "corridos": the parent neither answers the request nor is proof against it.
    pub parent: Option<&'static str>,
    /// Styles a listener may also hear under this one.
    pub related: &'static [&'static str],
    /// Words only a person's REQUEST may use; too loose to judge a track by.
    pub request_words: &'static [&'static str],
    /// Sub-style names: the request counts as the parent style, but the name still has to be answered.
    pub variants: &'static [&'static str],
}

pub const FAMILY_TROPICAL: &str = "tropical";
pub const FAMILY_URBAN: &str = "urbano";
pub const FAMILY_REGIONAL: &str = "regional";
pub const FAMILY_ROCK: &str = "rock";
pub const FAMILY_POP: &str = "pop";
pub const FAMILY_ELECTRONIC: &str = "electronica";
pub const FAMILY_COUNTRY: &str = "country";
pub const FAMILY_WORSHIP: &str = "worship";
pub const FAMILY_IBERIAN: &str = "iberica";
pub const FAMILY_BRAZIL: &str = "brasil";
pub const FAMILY_WORLD: &str = "mundo";

pub const WORSHIP: &str = "worship";
pub const LEARNED_PREFIX: &str = "new:";

pub use t::ALL;

/// Generic styles that give way to a concrete one named in the same text.
pub fn is_yielding(id: &str) -> bool {
    t::YIELDING.contains(&id)
}

static BY_ID: LazyLock<HashMap<&str, &Style>> =
    LazyLock::new(|| ALL.iter().map(|s| (s.id, s)).collect());

type Phrases = Vec<(&'static str, &'static str)>;

fn longest_first(mut list: Phrases) -> Phrases {
    list.sort_by_key(|(p, _)| std::cmp::Reverse(p.chars().count()));
    list
}

fn first_of_each(list: impl Iterator<Item = (&'static str, &'static str)>) -> Phrases {
    let mut seen = HashSet::new();
    list.filter(|(p, _)| seen.insert(*p)).collect()
}

static PHRASES: LazyLock<Phrases> = LazyLock::new(|| {
    longest_first(ALL.iter().flat_map(|s| s.words.iter().map(|w| (*w, s.id))).collect())
});

static REQUEST_PHRASES: LazyLock<Phrases> =
    LazyLock::new(|| {
        longest_first(first_of_each(ALL.iter().flat_map(|s| {
            s.words.iter().chain(s.request_words).chain(s.variants).map(|w| (*w, s.id))
        })))
    });

fn whole_words_in(small: &str, big: &str) -> bool {
    has(&format!(" {big} "), small)
}

fn own_names(s: &'static Style) -> Vec<&'static str> {
    crate::text::distinct(s.words.iter().chain(s.request_words).copied())
}

static BASE_PHRASES: LazyLock<Phrases> = LazyLock::new(|| {
    longest_first(first_of_each(ALL.iter().flat_map(|s| {
        let all = own_names(s);
        let kept: Vec<_> = all
            .iter()
            .filter(|p| {
                !t::SUBSTYLE_NAMES.contains(p)
                    && !all.iter().any(|q| q != *p && whole_words_in(q, p))
            })
            .map(|p| (*p, s.id))
            .collect();
        kept
    })))
});

pub fn style(id: &str) -> Option<&'static Style> {
    BY_ID.get(id).copied()
}

pub fn family_of(id: &str) -> Option<&'static str> {
    style(id).map(|s| s.family)
}

pub fn children_of(id: &str) -> Vec<&'static str> {
    ALL.iter().filter(|s| s.parent == Some(id)).map(|s| s.id).collect()
}

/// The name a person reads.
pub fn display_name(id: &str) -> String {
    if let Some((_, name)) = t::NAMES.iter().find(|(k, _)| *k == id) {
        return name.to_string();
    }
    let bare = id.strip_prefix(LEARNED_PREFIX).unwrap_or(id);
    let mut chars = bare.chars();
    chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

/// Every style and the learned ones given, by the name a person reads, from A to Z in Spanish.
pub fn picker_order<'a>(learned: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let learned = learned.into_iter().filter(|id| is_learned(id));
    let mut seen = HashSet::new();
    let mut ids: Vec<String> = ALL
        .iter()
        .map(|s| s.id)
        .chain(learned)
        .filter(|id| seen.insert(*id))
        .map(str::to_owned)
        .collect();
    // Spanish sorts ñ right after n, and spaces and hyphens do not count.
    ids.sort_by_cached_key(|id| {
        let name = display_name(id).to_lowercase().replace('ñ', "n\u{10ffff}");
        crate::text::unaccent(&name).replace([' ', '-'], "")
    });
    ids
}

/// The families of these styles, their parents and their related styles. Pop and folk/bolero/flamenco are
/// neighbours: iTunes files singers of one under the other.
pub fn neighbour_families(styles: &Styles) -> IndexSet<&'static str> {
    let mut out = IndexSet::new();
    for s in styles.iter().filter_map(|id| style(id)) {
        out.insert(s.family);
        out.extend(s.parent.and_then(family_of));
        out.extend(s.related.iter().filter_map(|r| family_of(r)));
    }
    if out.contains(FAMILY_POP) {
        out.insert(FAMILY_IBERIAN);
    }
    if out.contains(FAMILY_IBERIAN) {
        out.insert(FAMILY_POP);
    }
    out
}

/// Every phrase of `list` in `text`, longest first; a found phrase is not read again by a shorter one.
fn scan(list: &Phrases, text: &str) -> Phrases {
    let mut rest = padded(text);
    let mut found = Vec::new();
    for (phrase, id) in list {
        let needle = format!(" {phrase} ");
        if rest.contains(&needle) {
            found.push((*phrase, *id));
            rest = rest.replace(&needle, " | ");
        }
    }
    found
}

/// The style a title or album names. Two different styles in one text decide nothing.
pub fn from_text(text: &str) -> Option<&'static str> {
    let found: IndexSet<&str> = scan(&PHRASES, text).into_iter().map(|(_, id)| id).collect();
    let concrete: Vec<_> = found.iter().filter(|id| !is_yielding(id)).collect();
    match (concrete.len(), found.len()) {
        (1, _) => Some(concrete[0]),
        (0, 1) => found.first().copied(),
        _ => None,
    }
}

/// The style an artist's own name says ("Banda ...", "Los ... del Vallenato"), only for unmistakable ones.
pub fn from_artist_name(name: Option<&str>) -> Option<String> {
    let mut named = styles_in(name?).into_iter().filter(|id| t::NAME_STYLES.contains(&id.as_str()));
    let one = named.next()?;
    named.next().is_none().then_some(one)
}

/// Whether a list's title names one of `styles` and no style far from them.
pub fn names_only(title: &str, styles: &Styles) -> bool {
    let mut near: HashSet<&str> = styles.iter().map(String::as_str).collect();
    for s in styles.iter().filter_map(|id| style(id)) {
        near.extend(s.related);
        near.extend(s.parent);
    }
    styles_in(title).iter().any(|id| styles.contains(id))
        && scan(&PHRASES, title).iter().all(|(_, id)| near.contains(id) || is_yielding(id))
}

/// Every style a REQUEST names.
pub fn styles_in(text: &str) -> Styles {
    phrases_in(text).into_iter().map(|(_, id)| id.to_string()).collect()
}

/// The words a request used for each style, with the style.
pub fn phrases_in(text: &str) -> Phrases {
    let found = scan(&REQUEST_PHRASES, text);
    let concrete: Phrases = found.iter().filter(|(_, id)| !is_yielding(id)).copied().collect();
    if concrete.is_empty() {
        found
    } else {
        concrete
    }
}

/// The request without its style names. What is left ("villera", a singer, a place) still has to be answered.
pub fn without_styles(text: &str) -> String {
    let folded = fold(text);
    let core: Vec<_> = words(&folded).into_iter().filter(|w| !t::FRAMING.contains(w)).collect();
    if core.len() == 1 && t::AMBIGUOUS_SINGLE.contains(&core[0]) {
        return folded;
    }
    let mut rest = format!(" {folded} ");
    for (phrase, _) in BASE_PHRASES.iter() {
        let needle = format!(" {phrase} ");
        while rest.contains(&needle) {
            rest = rest.replace(&needle, " ");
        }
    }
    crate::text::squeeze(&rest)
}

/// "urbano", "tropical", "mexicana": every style of the family, when no concrete style is named.
pub fn umbrella_styles_in(text: &str) -> Styles {
    if text.trim().is_empty() || !styles_in(text).is_empty() {
        return Styles::new();
    }
    let p = padded(text);
    let families: HashSet<&str> =
        t::UMBRELLAS.iter().filter(|(w, _)| has(&p, w)).map(|(_, f)| *f).collect();
    ALL.iter()
        .filter(|s| families.contains(s.family) && !s.words.is_empty())
        .map(|s| s.id.to_string())
        .collect()
}

pub fn names_a_style(text: &str) -> bool {
    !styles_in(text).is_empty()
}

pub fn names_of(id: &str) -> Vec<&'static str> {
    style(id).map_or_else(Vec::new, |s| {
        crate::text::distinct(s.words.iter().chain(s.request_words).chain(s.variants).copied())
    })
}

static SUB_STYLE_WORDS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let mut out = HashSet::new();
    let mut add = |phrase: &str| {
        out.extend(
            words(phrase)
                .into_iter()
                .filter(|w| w.chars().count() >= 4 && !t::NOT_SUBSTYLE_TAILS.contains(w))
                .map(String::from),
        )
    };
    for s in ALL {
        let own = own_names(s);
        let more =
            t::MORE_VARIANTS.iter().find(|(id, _)| *id == s.id).map_or(&[][..], |(_, list)| list);
        s.variants.iter().filter(|v| !(v.contains(' ') && more.contains(v))).for_each(|v| add(v));
        own.iter().filter(|w| t::SUBSTYLE_NAMES.contains(w)).for_each(|w| add(w));
        for p in &own {
            // Kotlin's maxByOrNull keeps the FIRST of the longest.
            let mut base: Option<&str> = None;
            for q in own.iter().filter(|q| *q != p && whole_words_in(q, p)) {
                if base.is_none_or(|b| q.chars().count() > b.chars().count()) {
                    base = Some(q);
                }
            }
            if let Some(b) = base {
                add(format!(" {p} ").replace(&format!(" {b} "), " ").trim());
            }
        }
    }
    out
});

/// "villera", "sonidera", "tumbados": a word that narrows a style.
pub fn is_sub_style_word(word: &str) -> bool {
    SUB_STYLE_WORDS.contains(&fold(word))
}

/// What a genre label says: a concrete style, only its family, or nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GenreInfo {
    pub style: Option<&'static str>,
    pub family: Option<&'static str>,
}

/// In order: the first row with one of its words in the genre wins.
const GENRES: &[(&[&str], &str)] = &[
    (&["cumbia"], "cumbia"),
    (&["merengue"], "merengue"),
    (&["bachata"], "bachata"),
    (&["vallenato"], "vallenato"),
    (&["salsa"], "salsa"),
    (&["tropical"], "=tropical"),
    (&["reggaeton", "regueton"], "reggaeton"),
    (&["baile funk", "funk carioca", "funk brasileiro"], "funkbr"),
    (&["trap"], "trap"),
    (&["dembow"], "dembow"),
    (&["hip hop", "rap"], "rap"),
    (&["urbano", "urban"], "=urbano"),
    (&["norteno"], "norteno"),
    (&["banda"], "banda"),
    (&["ranchera", "mariachi"], "ranchera"),
    (&["corrido", "corridos"], "corridos"),
    (&["duranguense"], "duranguense"),
    (&["regional", "mexicana", "mexicano", "mexican", "grupero"], "=regional"),
    (&["fado"], "fado"),
    (&["bollywood", "indian pop"], "india"),
    (&["indian"], "=mundo"),
    (&["arabic"], "arabe"),
    (&["mandopop", "cantopop", "c pop", "cpop"], "cpop"),
    (&["disco"], "disco"),
    (&["new age"], "ambient"),
    (&["easy listening"], "lounge"),
    (&["children s", "childrens", "infantil"], "infantil"),
    (&["metal"], "metal"),
    (&["punk"], "punk"),
    (&["grunge"], "grunge"),
    (&["rock"], "rock"),
    (&["alternative", "alternativo", "alternativa", "indie"], "=rock"),
    (&["k pop", "kpop"], "kpop"),
    (&["j pop", "jpop", "anime"], "jpop"),
    (&["house"], "house"),
    (&["techno"], "techno"),
    (&["trance"], "trance"),
    (&["dubstep"], "dubstep"),
];

const MORE_GENRES: &[(&[&str], &str)] = &[
    (&["electronic", "electronica", "dance", "edm"], "=electronica"),
    (&["r b", "rnb", "soul"], "rnb"),
    (&["funk"], "funk"),
    (&["jazz"], "jazz"),
    (&["blues"], "blues"),
    (&["country", "bluegrass", "americana"], "country"),
    (&["reggae"], "reggae"),
    (&["dancehall"], "dancehall"),
    (&["ska"], "ska"),
    (&["classical", "clasica", "opera"], "classical"),
    (&["flamenco"], "flamenco"),
    (&["tango"], "tango"),
    (&["bolero"], "bolero"),
    (&["folk", "folklore"], "=iberica"),
    (&["bossa"], "bossa"),
    (&["samba", "pagode"], "samba"),
    (&["sertanejo"], "sertanejo"),
    (&["forro"], "forro"),
    (&["mpb"], "=brasil"),
    (&["afrobeats", "afrobeat", "afropop", "afro pop", "amapiano"], "afrobeats"),
    (&["lofi", "lo fi"], "lofi"),
    (&["new wave"], ""),
];

pub fn from_genre(genre: Option<&str>) -> GenreInfo {
    let nothing = GenreInfo::default();
    let Some(genre) = genre.filter(|g| !g.trim().is_empty()) else { return nothing };
    let g = padded(genre);
    let known = |id: &str| GenreInfo { style: style(id).map(|s| s.id), family: family_of(id) };
    let only = |family: &'static str| GenreInfo { style: None, family: Some(family) };
    let row = |rows: &[(&[&str], &'static str)]| {
        let id = rows.iter().find(|(names, _)| has_any(&g, names))?.1;
        Some(match id.strip_prefix('=') {
            Some(family) => only(family),
            None if id.is_empty() => GenreInfo::default(),
            None => known(id),
        })
    };
    if has_any(&g, &["christian", "gospel", "cristiana", "cristiano", "inspirational"]) {
        return nothing;
    }
    if has(&g, "salsa") && has(&g, "tropical") {
        return only(FAMILY_TROPICAL);
    }
    if let Some(info) = row(GENRES) {
        return info;
    }
    if has(&g, "drum") && has(&g, "bass") {
        return known("dnb");
    }
    if let Some(info) = row(MORE_GENRES) {
        return info;
    }
    match from_text(genre) {
        None => nothing,
        Some(id)
            if t::GENRE_NAMES_TOO_BROAD.contains(&id) || t::GENRE_NAMES_BETWEEN.contains(&id) =>
        {
            nothing
        }
        Some(id) if t::GENRE_NAMES_FAMILY_ONLY.contains(&id) => {
            GenreInfo { style: None, family: family_of(id) }
        }
        Some(id) => known(id),
    }
}

/// A genre iTunes names that Aura has no style for becomes one of its own ("new:...").
pub fn learned_from_genre(genre: Option<&str>) -> Option<String> {
    let genre = genre.filter(|g| !g.trim().is_empty())?;
    if from_genre(Some(genre)) != GenreInfo::default()
        || crate::genre_lane::is_christian_genre(genre)
        || from_text(genre).is_some()
    {
        return None;
    }
    let folded = fold(genre);
    if folded.is_empty() || has_any(&format!(" {folded} "), t::UMBRELLA_GENRE_WORDS) {
        return None;
    }
    Some(format!("{LEARNED_PREFIX}{folded}"))
}

pub fn is_learned(id: &str) -> bool {
    id.starts_with(LEARNED_PREFIX)
}

pub fn is_kids_content(text: &str) -> bool {
    has_any(&padded(text), t::KIDS_PHRASES)
}
