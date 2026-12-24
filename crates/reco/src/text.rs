//! Text helpers shared by every module: folding and whole-word matching.

use fancy_regex::Regex;
use unicode_normalization::UnicodeNormalization;

/// A `fancy_regex::Regex` compiled once.
#[macro_export]
macro_rules! rx {
    ($re:expr) => {{
        static RE: std::sync::LazyLock<fancy_regex::Regex> =
            std::sync::LazyLock::new(|| fancy_regex::Regex::new($re).expect("valid pattern"));
        &*RE
    }};
}

/// `is_match` for patterns whose backtracking cannot run away; a limit error counts as no match.
pub fn hit(re: &Regex, text: &str) -> bool {
    re.is_match(text).unwrap_or(false)
}

pub fn captures<'t>(re: &Regex, text: &'t str) -> Option<fancy_regex::Captures<'t>> {
    re.captures(text).ok().flatten()
}

/// Lowercase, without accents (`\p{Mn}` after NFD).
pub fn unaccent(value: &str) -> String {
    if value.is_ascii() {
        return value.to_ascii_lowercase();
    }
    let nfd: String = value.to_lowercase().nfd().collect();
    rx!(r"\p{Mn}+").replace_all(&nfd, "").into_owned()
}

/// [`unaccent`] and everything that is not a letter or a digit turned into single spaces.
pub fn fold(value: &str) -> String {
    let plain = unaccent(value);
    rx!(r"[^\p{L}\p{N}]+").replace_all(&plain, " ").trim().to_string()
}

/// ` fold(value) `, ready for [`has`].
pub fn padded(value: &str) -> String {
    format!(" {} ", fold(value))
}

/// Whether `padded` holds `phrase` as whole words (both already folded).
pub fn has(padded: &str, phrase: &str) -> bool {
    padded.contains(&format!(" {phrase} "))
}

pub fn has_any(padded: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| has(padded, p))
}

/// The non-empty words of a text split on spaces.
pub fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

/// The words of a text split on everything that is not a letter or a digit.
pub fn tokens(text: &str) -> Vec<&str> {
    text.split(|c: char| !is_word(c)).filter(|w| !w.is_empty()).collect()
}

/// `\p{L}` or `\p{N}`.
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric()
}

/// Which edges of a match must not touch a letter or digit, and whether a plural ending is part of it.
#[derive(Clone, Copy, PartialEq)]
pub enum Edge {
    /// Only the start: "cristian" matches "cristianas".
    Left,
    Both,
    /// Both, and "s"/"es" may follow the word.
    Plural,
}

/// The first place `word` appears in `text` from `from` on, as a byte range.
pub fn find_word(text: &str, word: &str, edge: Edge, from: usize) -> Option<(usize, usize)> {
    if word.is_empty() {
        return None;
    }
    let free = |i: usize| !text[i..].chars().next().is_some_and(is_word);
    let mut at = from;
    while let Some(i) = text[at..].find(word).map(|i| i + at) {
        let end = i + word.len();
        if !text[..i].chars().next_back().is_some_and(is_word) {
            if edge == Edge::Left || free(end) {
                return Some((i, end));
            }
            if edge == Edge::Plural {
                for tail in ["s", "es"] {
                    if text[end..].starts_with(tail) && free(end + tail.len()) {
                        return Some((i, end + tail.len()));
                    }
                }
            }
        }
        at = i + text[i..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

pub fn has_word(text: &str, word: &str, edge: Edge) -> bool {
    find_word(text, word, edge, 0).is_some()
}

/// Every whole-word `word` replaced by `with`.
pub fn replace_word(text: &str, word: &str, edge: Edge, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some((start, end)) = find_word(text, word, edge, at) {
        out.push_str(&text[at..start]);
        out.push_str(with);
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

pub fn squeeze(text: &str) -> String {
    words(text).join(" ")
}

pub fn take(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

pub fn owned(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// `list` without repeats, first one kept.
pub fn distinct<T: std::hash::Hash + Eq + Clone>(list: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = std::collections::HashSet::new();
    list.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

/// A stable sort by a score, highest first (Kotlin's `sortedByDescending`).
pub fn sort_desc<T>(items: &mut [T], score: impl Fn(&T) -> f64) {
    items.sort_by(|a, b| score(b).total_cmp(&score(a)));
}
