//! Misspelt music words ("kumbia", "bacata", "romanticaz"). Port of `MusicRequestSpelling.kt`. Only words
//! of Aura's own vocabulary are ever corrected to: a name it does not know stays as typed.

use super::moods;
use crate::music_style;
use crate::rx;
use crate::tables::spelling as t;
use crate::text::unaccent;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::LazyLock;

const MIN_TARGET: usize = 5;
const MIN_TYPED: usize = 5;

static VOCABULARY: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let styles = music_style::ALL.iter().flat_map(|s| s.words.iter().chain(s.request_words));
    styles
        .chain(t::REQUEST_WORDS)
        .map(|w| unaccent(w))
        .chain(moods::VOCABULARY_WORDS.iter().cloned())
        .filter(|w| w.chars().count() >= MIN_TARGET && w.chars().all(char::is_alphabetic))
        .collect()
});

static BY_KEY: LazyLock<BTreeMap<String, BTreeSet<&str>>> = LazyLock::new(|| {
    let mut map: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for w in VOCABULARY.iter() {
        map.entry(key(w)).or_default().insert(w);
    }
    map
});

pub fn correct(prompt: &str) -> String {
    let quote = |c: Option<char>| c.is_some_and(|c| "\"'«»“”‘’".contains(c));
    let upper = |s: &str| s.chars().any(char::is_uppercase);
    let words: Vec<_> = rx!(r"\p{L}+").find_iter(prompt).flatten().collect();
    let second_is_name = words.get(1).is_some_and(|m| upper(m.as_str()));
    let mut out = String::with_capacity(prompt.len());
    let mut at = 0;
    for (i, m) in words.iter().enumerate() {
        out.push_str(&prompt[at..m.start()]);
        at = m.end();
        let word = m.as_str();
        // A capital inside the request, or two in a row at its start, is a name.
        let name = upper(word) && (i > 0 || second_is_name);
        let quoted = quote(prompt[..m.start()].chars().next_back())
            || quote(prompt[m.end()..].chars().next());
        let fixed = if name || quoted { None } else { fix(&unaccent(word)) };
        out.push_str(fixed.unwrap_or(word));
    }
    out.push_str(&prompt[at..]);
    out
}

fn fix(folded: &str) -> Option<&'static str> {
    if folded.chars().count() < MIN_TYPED
        || VOCABULARY.contains(folded)
        || t::KEEP.contains(&folded)
    {
        return None;
    }
    let found = BY_KEY.get(&key(folded))?;
    let mut meanings = found.iter().map(|w| {
        let styles: BTreeSet<String> = music_style::styles_in(w).into_iter().collect();
        if styles.is_empty() {
            BTreeSet::from([w.to_string()])
        } else {
            styles
        }
    });
    let first = meanings.next()?;
    // Two different meanings: do not guess.
    meanings.all(|m| m == first).then(|| found.first().copied()).flatten()
}

/// How the word sounds in Spanish.
pub(super) fn key(folded: &str) -> String {
    let s = folded.replace("ch", "\u{1}").replace("ph", "f").replace('h', "");
    let s = s.replace("ll", "y").replace(['v', 'w'], "b");
    let s = rx!(r"gu(?=[ei])").replace_all(&s, "g").into_owned();
    let s = rx!(r"qu(?=[ei])").replace_all(&s, "k").into_owned();
    let s = rx!(r"c(?=[ei])").replace_all(&s, "s").into_owned();
    let s = s.replace(['c', 'q'], "k").replace('z', "s").replace('x', "ks");
    let s = rx!(r"y$").replace(&s, "i").into_owned();
    let mut out = String::new();
    for c in s.chars() {
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}
