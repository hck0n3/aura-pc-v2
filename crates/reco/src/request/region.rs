//! Countries and demonyms: "cumbia argentina" is also "villera" or "santafesina". Port of
//! `MusicRequestRegion.kt`.

use crate::tables::region::ALL;
use crate::text::{distinct, fold};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

pub struct Region {
    pub id: &'static str,
    pub search: &'static str,
    pub words: &'static [&'static str],
    pub implied: &'static [&'static str],
}

static BY_WORD: LazyLock<HashMap<String, &Region>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for r in ALL {
        for w in r.words {
            map.entry(fold(w)).or_insert(r);
        }
    }
    map
});

static PARTS_OF_PHRASES: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    ALL.iter()
        .flat_map(|r| r.words.iter().filter(|w| w.contains(' ')).flat_map(|w| w.split(' ')))
        .filter(|w| {
            w.chars().count() >= 4
                && !["estados", "unidos", "south", "reino", "united", "costa"].contains(w)
        })
        .collect()
});

pub fn is_region_word(word: &str) -> bool {
    let w = fold(word);
    BY_WORD.contains_key(&w) || PARTS_OF_PHRASES.contains(w.as_str())
}

/// Every word that answers this one.
pub fn group(word: &str) -> Vec<String> {
    let w = fold(word);
    match BY_WORD.get(&w) {
        Some(r) => distinct(r.words.iter().chain(r.implied).map(|w| fold(w))),
        None => vec![w],
    }
}

pub fn search_word(word: &str) -> String {
    let w = fold(word);
    BY_WORD.get(&w).map_or(w, |r| r.search.to_string())
}
