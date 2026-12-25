//! The request turned into what YouTube is searched for, and what of it no category answers. Port of
//! `MusicRequestQuery.kt`.

use super::{moods, region};
use crate::music_style;
use crate::rx;
use crate::tables::query as t;
use crate::text::{self, distinct, has_word, replace_word, squeeze, take, unaccent, words, Edge};
use fancy_regex::{Captures, Regex};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    pub query: String,
    pub prefer_playlists: bool,
    pub decade: Option<String>,
    pub language: Option<&'static str>,
    pub trending: bool,
}

const MAX_QUERY: usize = 80;

/// "por favor ponme unas canciones de ...".
static LEAD_IN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^\s*(?:por\s+favor\s+)?(?:me\s+)?(?:puedes?\s+|podrias\s+)?",
        r"(?:ponme|pon|poner|reproduce|reproducir|quiero|querria|queria|me\s+gustaria|dame|",
        r"busca|buscame|necesito|pongamos|echame|play|put\s+on|i\s+want|genera|generame|crea|creame|hazme|",
        r"armame|arma|pasame|suena|escuchar|quisiera|recomiendame|sugiereme|show\s+me|give\s+me|play\s+me)\s+",
        r"(?:(?:escuchar|oir|ver|tener)\s+)?",
        r"(?:(?:algo|alguna|unas?|unos?|un\s+poco)\s+(?:de\s+)?|(?:una?\s+)?(?:lista|playlist|mix)\s+(?:de\s+)?|",
        r"(?:las\s+|los\s+)?(?:canciones|temas|exitos)\s+(?:de\s+)?|musica\s+(?:de\s+)?)*",
    ))
    .expect("valid pattern")
});

fn decade_digits() -> &'static Regex {
    rx!(r"(?i)\b(los|las|the|an[oó]s?)?\s*((?:19|20)?\d0)('?s)?\b")
}

fn fold(value: &str) -> String {
    unaccent(value.trim())
}

fn or<'a>(text: &'a str, fallback: &'a str) -> &'a str {
    if text.trim().is_empty() {
        fallback
    } else {
        text
    }
}

fn is_connector(w: &str) -> bool {
    t::CONNECTOR_WORDS.contains(&w)
}

/// Words that ask for nothing by themselves.
fn is_ignored(w: &str) -> bool {
    t::FILLER_WORDS.contains(&w)
        || t::SOFT_WORDS.contains(&w)
        || ["music", "for", "in", "on", "with", "by"].contains(&w)
}

pub fn without_lead_in(prompt: &str) -> String {
    let folded = fold(prompt);
    let rest = LEAD_IN.replace(&folded, "").trim().to_string();
    or(&rest, &folded).to_string()
}

pub fn build(prompt: &str) -> Parsed {
    if prompt.trim().is_empty() {
        return Parsed::default();
    }
    let text = without_lead_in(prompt);
    let mut spoken: Vec<&str> =
        words(&text).into_iter().filter(|w| !t::QUERY_FILLER.contains(w)).collect();
    let lead = spoken.iter().take_while(|w| ["pero", "ni"].contains(w)).count();
    spoken.drain(..lead);
    while spoken.last().is_some_and(|w| t::DANGLING.contains(w)) {
        spoken.pop();
    }
    let empty = spoken.iter().all(|w| is_connector(w) || t::DANGLING.contains(w) || is_ignored(w));
    let spoken = if empty { String::new() } else { spoken.join(" ") };

    let says = |list: &[&str]| list.iter().any(|h| text.contains(h));
    let decade = detect_decade(&text);
    let language =
        if says(t::ENGLISH_HINTS) { Some("en") } else { says(t::SPANISH_HINTS).then_some("es") };
    let other = t::OTHER_LANGUAGE_SUFFIX
        .iter()
        .filter(|_| language.is_none())
        .find(|(hints, _)| hints.iter().any(|h| has_word(&text, h, Edge::Plural)));
    let moment = says(t::MOMENT_HINTS) || moods::has_moment(&text);
    let trending = says(t::TREND_HINTS);
    let genre_hint = t::GENRE_HINTS.iter().any(|h| has_word(&text, h, Edge::Plural))
        || music_style::names_a_style(&text);

    let query = if let Some(decade) = &decade {
        let label = decade.strip_prefix("19").filter(|_| decade.len() == 4).unwrap_or(decade);
        let genre = residual_genre(&text, decade);
        let genre = if language == Some("en") { to_english_terms(&genre) } else { genre };
        let base = match language {
            Some("en") => format!("{label}s hits english"),
            Some(_) => format!("exitos de los {label} en espanol"),
            None => format!("exitos de los {label}"),
        };
        format!("{genre} {base}")
    } else {
        match (language, other) {
            (Some("en"), _) => {
                format!("{} english", to_english_terms(&strip_language_hint(&spoken)))
            }
            (Some(_), _) => format!("{} en espanol", strip_language_hint(&spoken)),
            (None, Some((hints, name))) => {
                let bare = hints.iter().fold(spoken, |s, h| replace_word(&s, h, Edge::Both, " "));
                format!("{} {name}", squeeze(&bare))
            }
            _ => spoken,
        }
    };
    Parsed {
        query: take(query.trim(), MAX_QUERY),
        prefer_playlists: decade.is_some() || moment || trending || genre_hint || other.is_some(),
        decade,
        language,
        trending,
    }
}

fn without_connectors(text: &str) -> String {
    words(text).into_iter().filter(|w| !is_connector(w)).collect::<Vec<_>>().join(" ")
}

fn residual_genre(text: &str, decade: &str) -> String {
    let named = t::DECADE_WORDS.iter().filter(|(_, d)| *d == decade);
    let s = named.fold(text.to_string(), |s, (w, _)| replace_word(&s, w, Edge::Both, " "));
    let s = decade_digits().replace_all(&s, |c: &Captures| {
        if &c[2] == decade {
            " ".to_string()
        } else {
            c[0].to_string()
        }
    });
    without_connectors(&strip_language_hint(&s))
}

static HINTS: LazyLock<Vec<&str>> = LazyLock::new(|| {
    let mut all: Vec<&str> =
        [t::GENRE_HINTS, t::MOMENT_HINTS, t::TREND_HINTS].into_iter().flatten().copied().collect();
    all.sort_by_key(|h| std::cmp::Reverse(h.chars().count()));
    all
});

static OTHER_LANGUAGES: LazyLock<Vec<&str>> = LazyLock::new(|| {
    let mut all = t::OTHER_LANGUAGE_HINTS.to_vec();
    all.sort_by_key(|h| std::cmp::Reverse(h.chars().count()));
    all
});

/// The part of the request no genre, moment, language or decade explains: a name, usually.
pub fn residual_beyond_category(prompt: &str) -> String {
    if prompt.trim().is_empty() {
        return String::new();
    }
    let several = |h: &str| h.contains([' ', '-', '&']);
    let mut s = without_lead_in(prompt);
    for h in HINTS.iter().filter(|h| several(h)) {
        s = replace_word(&s, h, Edge::Plural, " ");
    }
    for p in t::ERA_PHRASES {
        s = replace_word(&s, p, Edge::Both, " ");
    }
    for p in moods::MOMENT_PHRASES.iter() {
        s = replace_word(&s, p, Edge::Both, " ");
    }
    // "cumbia mexicana": the place narrows the style, so it stays.
    let concrete_style = music_style::names_a_style(&s);
    s = music_style::without_styles(&s);
    for h in HINTS.iter().filter(|h| !several(h)) {
        if !(concrete_style && t::DEMONYM_HINTS.contains(h)) {
            s = replace_word(&s, h, Edge::Plural, " ");
        }
    }
    s = strip_language_hint(&s);
    for h in OTHER_LANGUAGES.iter().chain(t::DECADE_WORDS.iter().map(|(w, _)| w)) {
        s = replace_word(&s, h, Edge::Both, " ");
    }
    without_connectors(&decade_digits().replace_all(&s, " "))
}

pub fn has_substance(residual: &str) -> bool {
    !residual_words(residual).is_empty()
}

pub fn is_theme_only(text: &str) -> bool {
    text::tokens(&residual_beyond_category(text)).iter().all(|w| {
        is_ignored(w)
            || moods::is_moment_word(w)
            || region::is_region_word(w)
            || music_style::is_sub_style_word(w)
    })
}

pub fn residual_words(residual: &str) -> Vec<String> {
    let kept = text::tokens(residual).into_iter().filter(|w| {
        w.chars().count() >= 3 && !is_connector(w) && !is_ignored(w) && !moods::is_moment_word(w)
    });
    distinct(kept.map(String::from))
}

/// "grandes exitos queen": the name starts at "queen".
pub fn name_residual(residual: &str) -> String {
    let all = words(residual);
    match all.iter().position(|w| !is_ignored(w) && !t::NAME_LEAD_WORDS.contains(w)) {
        None | Some(0) => residual.to_string(),
        Some(start) => all[start..].join(" "),
    }
}

fn to_english_terms(text: &str) -> String {
    let all: Vec<&str> =
        words(text).into_iter().filter(|w| !t::SPANISH_CONNECTORS.contains(w)).collect();
    let bare: Vec<&str> = all.iter().filter(|w| !t::SPANISH_FRAMING.contains(w)).copied().collect();
    let chosen = if bare.is_empty() { all } else { bare };
    let english = |w: &'_ str| -> String {
        t::TO_ENGLISH.iter().find(|(es, _)| *es == w).map_or(w, |(_, en)| en).to_string()
    };
    distinct(chosen.into_iter().map(english)).join(" ")
}

fn strip_language_hint(text: &str) -> String {
    let hints = t::ENGLISH_HINTS.iter().chain(t::SPANISH_HINTS);
    squeeze(&hints.fold(text.to_string(), |s, h| replace_word(&s, h, Edge::Both, " ")))
}

fn detect_decade(folded: &str) -> Option<String> {
    if let Some((_, value)) = t::DECADE_WORDS.iter().find(|(w, _)| folded.contains(w)) {
        return Some(value.to_string());
    }
    decade_digits().captures_iter(folded).flatten().find_map(|c| {
        let value = &c[2];
        let named = c.get(1).is_some() || c.get(3).is_some() || value.len() == 4;
        let ok = match value.len() {
            2 => value != "00" && value != "10",
            _ => value.starts_with("19") || value == "2000" || value == "2010",
        };
        (named && ok).then(|| value.to_string())
    })
}
