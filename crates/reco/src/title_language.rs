//! The language a title is written in, by its common words. Port of `TitleLanguage` in
//! `reco/CollectionContinuation.kt`.

use crate::rx;
use crate::tables::title_language as t;
use crate::text::unaccent;

pub const ES: &str = "es";
pub const EN: &str = "en";
pub const PT: &str = "pt";

/// `None` when the title does not say: a word shared by two languages counts for neither.
pub fn detect(text: &str) -> Option<&'static str> {
    let plain = unaccent(text);
    let plain = rx!(r"\((?:feat|ft|with|con)[^)]*\)").replace_all(&plain, " ");
    let plain = rx!(r"\[(?:feat|ft|with|con)[^\]]*\]").replace_all(&plain, " ");
    let mut ranked = [(ES, 0), (EN, 0), (PT, 0)];
    for w in plain.split(|c: char| !(c.is_ascii_lowercase() || c == '\'')) {
        if w.is_empty() || t::NOISE.contains(&w) {
            continue;
        }
        let hits = [t::ES_WORDS.contains(&w), t::EN_WORDS.contains(&w), t::PT_WORDS.contains(&w)];
        if hits.iter().filter(|h| **h).count() == 1 {
            ranked[hits.iter().position(|h| *h).unwrap_or(0)].1 += 1;
        }
    }
    ranked.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let ((best, top), (_, second)) = (ranked[0], ranked[1]);
    ((top >= 2 && top >= second * 2) || (top == 1 && second == 0)).then_some(best)
}
