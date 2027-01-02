//! "lo que más escucho", "algo que no haya escuchado". Port of `MusicRequestPersonal.kt`.

use super::{intent, moods, query};
use crate::tables::personal as t;
use crate::text::{has, padded, words};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    MostPlayed,
    Discover,
}

/// `None` when the request names anything else too: then it is a normal request.
pub fn parse(prompt: &str, current_year: i32) -> Option<Kind> {
    let intent = intent::parse(prompt, current_year);
    if intent.checkable() || intent.like_artist.is_some() {
        return None;
    }
    let text = padded(&intent.clean_prompt);
    let (phrase, kind) = t::PHRASES.iter().find(|(p, _)| has(&text, p))?;
    let rest = text.replace(&format!(" {phrase} "), " ");
    let rest: Vec<&str> =
        words(&rest).into_iter().filter(|w| !t::LISTENING_WORDS.contains(w)).collect();
    let rest = rest.join(" ");
    if moods::has_moment(&rest) || query::has_substance(&query::residual_beyond_category(&rest)) {
        return None;
    }
    Some(if *kind == "DISCOVER" { Kind::Discover } else { Kind::MostPlayed })
}
