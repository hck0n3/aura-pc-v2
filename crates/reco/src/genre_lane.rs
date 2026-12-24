//! The wide lane of a song: its genre family and, above all, whether it is Christian music.
//! Port of `reco/GenreLane.kt`. `genres` is always artist (lowercase) to the genre iTunes files them under.

use crate::music_style;
use crate::rx;
use crate::tables::genre_lane as t;
use crate::text::{fold, has_any, has_word, hit, unaccent, Edge};
use fancy_regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

pub type Genres = HashMap<String, String>;

pub const CHRISTIAN: &str = "christian";
pub const STYLE_TROPICAL: &str = "tropical";
pub const STYLE_URBAN: &str = "urbano";
pub const STYLE_ROCK: &str = "rock";
pub const STYLE_POP: &str = "pop";
pub const STYLE_REGIONAL: &str = "regional";
pub const STYLE_WORSHIP: &str = "worship";

static CHRISTIAN_MARKER: LazyLock<Regex> = LazyLock::new(|| {
    let parts: Vec<String> = crate::text::distinct(t::CHRISTIAN_MARKERS.iter().map(|m| m.trim()))
        .into_iter()
        .filter(|m| !t::CHRISTIAN_AMBIGUOUS_MARKERS.contains(m))
        .map(|m| {
            let prefix = t::CHRISTIAN_PREFIX_MARKERS.contains(&m);
            let end = if prefix { "" } else { r"(?:s|es)?(?![\p{L}\p{N}])" };
            format!("{}{end}", fancy_regex::escape(m))
        })
        .collect();
    Regex::new(&format!(r"(?<![\p{{L}}\p{{N}}])(?:{})", parts.join("|"))).expect("valid pattern")
});

/// "Cristiano Ronaldo", "Cristiano Araújo": people, not faith.
pub fn without_cristiano_full_name(text: &str) -> String {
    rx!(r"(?<![\p{L}\p{N}])cristiano\s+(?:ronaldo|araujo|araújo)(?![\p{L}\p{N}])")
        .replace_all(&text.replace('\u{a0}', " "), " ")
        .into_owned()
}

/// Also "Cristiano" as somebody's first name ("feat. Cristiano X").
pub fn without_cristiano_name(text: &str) -> String {
    let name = rx!(
        r"(^|[&/+]|(?<![\p{L}\p{N}])(?:x|feat|ft|with|vs|e|y|con|and)\.?)(\s*)cristiano(?![\p{L}\p{N}])(?=\s*([\p{L}\p{N}]*))"
    );
    name.replace_all(&without_cristiano_full_name(text), |c: &fancy_regex::Captures| {
        let next = c.get(3).map_or("", |m| m.as_str());
        let faith = t::CRISTIANO_FAITH_NEXT.contains(&next)
            || (!next.is_empty() && next.chars().all(char::is_numeric))
            || music_style::names_a_style(next);
        if faith {
            c[0].to_string()
        } else {
            format!("{}{} ", &c[1], &c[2])
        }
    })
    .into_owned()
}

pub fn names_cristiano(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("cristiano") && without_cristiano_name(&t) != t
}

/// Whether these texts say the song is Christian.
pub fn says_christian(parts: &[Option<&str>]) -> bool {
    // Kotlin joins a missing part as the word "null", which matches nothing here either.
    let joined: Vec<&str> = parts.iter().map(|p| p.unwrap_or("")).collect();
    hit(&CHRISTIAN_MARKER, &without_cristiano_name(&joined.join(" ").to_lowercase()))
}

/// What the words alone say, with no genre on file: [`CHRISTIAN`] or nothing.
pub fn lane_of(parts: &[Option<&str>]) -> Option<&'static str> {
    says_christian(parts).then_some(CHRISTIAN)
}

/// [`CHRISTIAN`], the artist's own genre, or nothing known.
pub fn lane_of_track(
    genres: &Genres,
    artist: Option<&str>,
    title: Option<&str>,
    album: Option<&str>,
) -> Option<String> {
    let christian = || Some(CHRISTIAN.to_string());
    let cached = lookup_genre(genres, artist).and_then(|g| {
        if is_christian_genre(g) {
            christian()
        } else {
            normalize_genre(g)
        }
    });
    if let Some(lane) = cached.as_ref().filter(|l| *l != CHRISTIAN) {
        return if says_christian(&[title, album]) { christian() } else { Some(lane.clone()) };
    }
    if says_christian(&[title, faith_artist_text(artist).as_deref(), album]) {
        return christian();
    }
    cached
}

/// The artist's name without a first name that reads as faith ("Christian Nodal", "Jesús Adrián").
pub fn faith_artist_text(artist: Option<&str>) -> Option<String> {
    artist.map(|a| {
        let folded = unaccent(a);
        let without = crate::request::moods::without_artist_faith_names(&folded);
        if without == folded {
            a.to_string()
        } else {
            without
        }
    })
}

pub fn is_keyword_christian(
    title: Option<&str>,
    artist: Option<&str>,
    album: Option<&str>,
) -> bool {
    says_christian(&[title, faith_artist_text(artist).as_deref(), album])
}

/// The genre of an artist, or of the first one of a joint credit ("A & B", "A feat. B").
pub fn lookup_genre<'g>(genres: &'g Genres, artist: Option<&str>) -> Option<&'g str> {
    let full = artist?.trim().to_lowercase();
    let known = |k: &str| genres.get(k).map(String::as_str).filter(|g| !g.trim().is_empty());
    if full.is_empty() {
        return None;
    }
    known(&full).or_else(|| known(primary_artist(&full)))
}

fn primary_artist(lowered: &str) -> &str {
    let cut = t::ARTIST_SPLITTERS
        .iter()
        .filter_map(|sep| lowered.find(sep).filter(|i| *i > 0))
        .min()
        .unwrap_or(lowered.len());
    lowered[..cut].trim()
}

fn normalize_genre(genre: &str) -> Option<String> {
    let g = genre.trim().to_lowercase();
    if g.is_empty() {
        return None;
    }
    let christian = g.contains("christian") || g.contains("gospel");
    Some(if christian { CHRISTIAN.to_string() } else { g })
}

pub fn is_christian_genre(genre: &str) -> bool {
    normalize_genre(genre).as_deref() == Some(CHRISTIAN)
        || has_any(&format!(" {} ", fold(genre)), t::CHRISTIAN_GENRE_WORDS)
}

/// The family an iTunes genre belongs to; an unknown genre is its own family.
pub fn style_family(genre: &str) -> Option<String> {
    let g = unaccent(genre);
    if g.trim().is_empty() {
        return None;
    }
    let any = |list: &[&str]| list.iter().any(|w| g.contains(w));
    let family = if any(&["salsa", "tropical", "merengue", "bachata", "cumbia", "vallenato"]) {
        STYLE_TROPICAL
    } else if any(&["urban", "reggaeton", "hip-hop", "hip hop", "rap", "trap"]) {
        STYLE_URBAN
    } else if any(&["rock", "metal", "alternativ", "punk"]) {
        STYLE_ROCK
    } else if any(&["regional", "mexican", "ranchera", "norten"])
        || has_word(&g, "banda", Edge::Both)
    {
        STYLE_REGIONAL
    } else if any(&["christian", "gospel", "cristian"]) {
        STYLE_WORSHIP
    } else if g.contains("pop") {
        STYLE_POP
    } else {
        return Some(g);
    };
    Some(family.to_string())
}

pub fn style_of_track(
    genres: &Genres,
    artist: Option<&str>,
    title: Option<&str>,
    album: Option<&str>,
) -> Option<String> {
    let text = unaccent(&[title, album].into_iter().flatten().collect::<Vec<_>>().join(" "));
    t::STYLE_WORDS
        .iter()
        .find(|(_, words)| words.iter().any(|w| has_word(&text, w, Edge::Both)))
        .map(|(style, _)| style.to_string())
        .or_else(|| style_family(lookup_genre(genres, artist)?))
}

/// The lane a queue holds on to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Anchor {
    pub lane: Option<String>,
    pub strict: bool,
    pub christian_style: Option<String>,
}

/// A lane read only from the artist's name, with no genre on file, proves nothing by itself.
fn by_name_only(
    lane: &Option<String>,
    genres: &Genres,
    artist: Option<&str>,
    texts: &[Option<&str>],
) -> bool {
    lane.as_deref() == Some(CHRISTIAN)
        && lookup_genre(genres, artist).is_none()
        && !says_christian(texts)
}

pub fn anchor_of(
    genres: &Genres,
    artist: Option<&str>,
    title: Option<&str>,
    album: Option<&str>,
) -> Anchor {
    let faith_artist = faith_artist_text(artist);
    let found = lane_of_track(genres, artist, title, album);
    let texts = [title, faith_artist.as_deref(), album];
    let lane = if by_name_only(&found, genres, artist, &texts) { None } else { found };
    let christian = lane.as_deref() == Some(CHRISTIAN);
    let strict = christian && is_keyword_christian(title, faith_artist.as_deref(), album);
    let christian_style = christian
        .then(|| style_of_track(genres, artist, title, album))
        .flatten()
        .filter(|s| s != STYLE_WORSHIP);
    Anchor { lane, strict, christian_style }
}

pub fn keeps(
    anchor: &Anchor,
    genres: &Genres,
    artist: Option<&str>,
    title: Option<&str>,
    album: Option<&str>,
) -> bool {
    let found = lane_of_track(genres, artist, title, album);
    let name_only = anchor.lane.as_deref() != Some(CHRISTIAN)
        && by_name_only(&found, genres, artist, &[title, album]);
    let lane = if name_only { None } else { found };
    if lane != anchor.lane && (anchor.strict || lane.is_some()) {
        return false;
    }
    match (&anchor.christian_style, style_of_track(genres, artist, title, album)) {
        (Some(want), Some(style)) => style == *want,
        _ => true,
    }
}
