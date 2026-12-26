//! Whether a song is a live recording. Port of `reco/LiveVersion.kt`.

use crate::rx;
use crate::text::{hit, unaccent};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Studio,
    Live,
}

pub const RECENT: usize = 3;
pub const LIVE_MIN: usize = 2;

pub(crate) fn fold_marks(s: &str) -> String {
    if s.is_ascii() {
        return unaccent(s);
    }
    let nfd: String = s.to_lowercase().nfd().collect();
    rx!(r"\p{M}+").replace_all(&nfd, "").into_owned()
}

pub fn is_live_text(text: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    let f = fold_marks(text);
    let anywhere = rx!(
        r"(?<![\p{L}\p{N}])(en vivo|ao vivo|en directo|en concierto|unplugged|live session|live sessions)(?![\p{L}\p{N}])"
    );
    if hit(anywhere, &f) {
        return true;
    }
    let word = rx!(r"(?<![\p{L}\p{N}])(live|vivo|directo)(?![\p{L}\p{N}])");
    let in_brackets = rx!(r"[(\[]([^)\]]*)[)\]]")
        .captures_iter(&f)
        .flatten()
        .any(|c| hit(word, c.get(1).map_or("", |m| m.as_str())));
    if in_brackets {
        return true;
    }
    let tail = rx!(
        r"^(live|vivo|directo)((\s+(at|in|from|on|en|desde|version|session|sessions|acoustic|\d.*))(\s.*)?)?$"
    );
    split(rx!(r"\s[-–—|]\s"), &f).iter().skip(1).any(|p| hit(tail, p.trim()))
}

pub(crate) fn split<'t>(re: &fancy_regex::Regex, text: &'t str) -> Vec<&'t str> {
    re.split(text).filter_map(Result::ok).collect()
}

pub fn is_live(title: &str, album: Option<&str>) -> bool {
    let album = album.unwrap_or("");
    let album_live = rx!(
        r"^live$|^live\s+(at|in|from|on|en|desde|\d)|(?<![\p{L}\p{N}])live (at|in|from|on|en|desde)(?![\p{L}\p{N}])|\(live\)"
    );
    is_live_text(title)
        || is_live_text(album)
        || (!album.trim().is_empty() && hit(album_live, fold_marks(album).trim()))
}

/// What the last songs were, most recent last.
pub fn mode_of(recent_live: &[bool]) -> Option<Mode> {
    let last = &recent_live[recent_live.len().saturating_sub(RECENT)..];
    if last.is_empty() {
        return None;
    }
    let live = last.iter().filter(|l| **l).count();
    Some(if live * 2 > last.len() { Mode::Live } else { Mode::Studio })
}

pub fn keep<T>(mode: Option<Mode>, items: Vec<T>, is_live_of: impl Fn(&T) -> bool) -> Vec<T> {
    match mode {
        None => items,
        Some(Mode::Studio) => items.into_iter().filter(|i| !is_live_of(i)).collect(),
        Some(Mode::Live) if items.iter().filter(|i| is_live_of(i)).count() >= LIVE_MIN => {
            items.into_iter().filter(is_live_of).collect()
        }
        Some(Mode::Live) => items,
    }
}
