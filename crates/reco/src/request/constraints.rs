//! "solo de X", "canciones de X": the one artist a request is about. Port of `api/AiPlaylistConstraints.kt`.

use super::query;
use crate::rx;
use crate::tables::constraints as t;
use crate::text::{captures, has_word, tokens, unaccent, Edge};
use fancy_regex::Regex;
use std::sync::LazyLock;

static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"^\s*solo\s+de\s+(.+?)\s*$",
        r"^\s*solo\s+(.+?)\s*$",
        r"^\s*only\s+(.+?)\s*$",
        r"^\s*puro\s+(.+?)\s*$",
        r"^\s*pura\s+(.+?)\s*$",
        r"^\s*[uú]nicamente\s+(.+?)\s*$",
        r"^\s*canciones\s+de\s+(.+?)\s*$",
        r"^\s*temas\s+de\s+(.+?)\s*$",
        r"^\s*m[uú]sica\s+de\s+(.+?)\s*$",
        r"^\s*playlist\s+de\s+(.+?)\s*$",
        r"^\s*(.+?)\s+solamente\s*$",
        r"^\s*(.+?)\s+nada\s+m[aá]s\s*$",
        r"^\s*(.+?)\s+[uú]nicamente\s*$",
        r"\bsolo\s+([^,.]+?)(?:\s+canciones|\s+temas)?\s*$",
        r"\bcanciones\s+(?:solo\s+)?de\s+([^,.]+?)\s*$",
    ]
    .iter()
    .map(|p| Regex::new(&format!("(?i){p}")).expect("valid pattern"))
    .collect()
});

pub fn extract_solo_artist(prompt: &str) -> Option<String> {
    let raw = prompt.trim();
    PATTERNS.iter().find_map(|p| {
        let c = captures(p, raw)?;
        let before = raw[..c.get(0)?.start()].to_lowercase();
        if t::NEGATION_TRIGGERS.iter().any(|w| has_word(&before, w, Edge::Both)) {
            return None;
        }
        clean_candidate(&c[1])
    })
}

/// The candidate, unless it is a genre, a moment, a theme or some years.
fn clean_candidate(value: &str) -> Option<String> {
    let s = value.trim().trim_matches(['"', '\'', '«', '»']);
    let s = rx!(r"(?i)\s+(canciones|temas|m[uú]sica|playlist)\s*$").replace(s, "");
    let s = s.trim().to_string();
    if !(2..=80).contains(&s.chars().count()) {
        return None;
    }
    let folded = unaccent(&s);
    let genre_like = t::GENRE_LIKE
        .iter()
        .any(|g| folded.strip_prefix(g).is_some_and(|r| r.is_empty() || r.starts_with(' ')));
    let phrased = t::PHRASING.iter().filter_map(|p| folded.strip_prefix(p)).any(|rest| {
        t::GENRE_LIKE.iter().any(|g| rest.starts_with(g))
            || ["musica ", "canciones ", "temas "].iter().any(|f| rest.starts_with(f))
    });
    if genre_like || phrased || folded == "musica" || folded.starts_with("musica ") {
        return None;
    }
    if query::is_theme_only(&s) {
        return None;
    }
    let residual = query::residual_beyond_category(&s);
    let theme = tokens(&residual);
    if !theme.is_empty()
        && theme.iter().all(|w| t::THEME_NOUNS.contains(w) || query::is_theme_only(w))
    {
        return None;
    }
    let era = [
        r"\b(los|las|the|de|del|en|y|and|a[nñ]os?|anos?)\b",
        r"\b(ingles|english|espanol|spanish|castellano|anglo|latino|latina)\b",
        r"\b(sesentas?|setentas?|ochentas?|noventas?|sixties|seventies|eighties|nineties)\b",
        r"\b\d{2,4}'?s?\b",
    ];
    static ERA: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();
    let era =
        ERA.get_or_init(|| era.iter().map(|p| Regex::new(p).expect("valid pattern")).collect());
    let left = era.iter().fold(folded, |text, re| re.replace_all(&text, " ").into_owned());
    (!left.trim().is_empty()).then_some(s)
}
