//! One key per SONG, whatever upload it comes from. Port of `playback/NoRepeatKey.kt`.

use crate::live_version::fold_marks as fold;
use crate::rx;
use crate::tables::no_repeat_key as t;
use crate::text::{captures, hit, squeeze};
use std::collections::BTreeSet;

pub const HISTORY_WINDOW_DAYS: i64 = 90;

pub fn history_since(now_ms: i64) -> i64 {
    now_ms - HISTORY_WINDOW_DAYS * 86_400_000
}

pub fn of(title: &str, primary_artist: Option<&str>) -> String {
    format!("{}|{}", normalize_title(title), normalize_artist(primary_artist.unwrap_or("")))
}

/// The key of the queue: live, acoustic and remix versions are the same song.
pub fn queue_of(title: &str, primary_artist: Option<&str>) -> String {
    queue_key(title, primary_artist, false)
}

/// The same, but a live version or a remix is its own.
pub fn version_of(title: &str, primary_artist: Option<&str>) -> String {
    queue_key(title, primary_artist, true)
}

pub fn version_or_none(title: &str, primary_artist: Option<&str>) -> Option<String> {
    let version = version_of(title, primary_artist);
    (version != queue_of(title, primary_artist)).then_some(version)
}

fn queue_key(title: &str, primary_artist: Option<&str>, keep_live_and_remix: bool) -> String {
    let artist = queue_artist(primary_artist.unwrap_or(""));
    let mut t = fold(title);
    if let Some(c) = captures(rx!(r"^(.+?)\s[-–—]\s(.+)$"), &t) {
        if !artist.is_empty() && queue_artist(&c[1]) == artist {
            let rest = c[2].to_string();
            t = rest;
        }
    }
    let mut tags = BTreeSet::new();
    let normalized = normalize(&t, true, keep_live_and_remix.then_some(&mut tags));
    let tagged = tags.iter().fold(normalized, |acc, tag| format!("{acc} {tag}"));
    format!("{tagged}|{artist}")
}

fn queue_artist(raw: &str) -> String {
    let first = raw.split(['&', ',']).find(|p| !p.trim().is_empty()).unwrap_or("");
    normalize_artist(first).replace(' ', "")
}

pub fn normalize_title(raw: &str) -> String {
    normalize(raw, false, None)
}

fn same_song_version(text: &str) -> bool {
    hit(rx!(r"\b(live|en vivo|ao vivo|acoustic|acustic|acustico|acustica|unplugged|remix)\b"), text)
}

fn tag_version(text: &str, tags: &mut BTreeSet<&'static str>) {
    if hit(rx!(r"\b(live|en vivo|ao vivo)\b"), text) {
        tags.insert("live");
    }
    if hit(rx!(r"\bremix\b"), text) {
        tags.insert("remix");
    }
}

fn normalize(
    raw: &str,
    fold_versions: bool,
    mut tags: Option<&mut BTreeSet<&'static str>>,
) -> String {
    let folded = fold(raw);
    let mut t = String::new();
    let mut at = 0;
    for m in rx!(r"[(\[{][^)\]}]*[)\]}]").find_iter(&folded).flatten() {
        t.push_str(&folded[at..m.start()]);
        at = m.end();
        let inner = m.as_str().trim_matches(['(', ')', '[', ']', '{', '}', ' ']);
        if fold_versions && same_song_version(inner) {
            if let Some(tags) = tags.as_deref_mut() {
                tag_version(inner, tags);
            }
            t.push(' ');
        } else if t::DISTINGUISHING.iter().any(|d| inner.contains(d)) {
            t.push_str(&format!(" {inner} "));
        } else {
            t.push(' ');
        }
    }
    t.push_str(&folded[at..]);
    let non_word = rx!(r"[^\p{L}\p{N}\s]");
    if let Some(c) = captures(rx!(r"\s[-–—|]\s(.+)$"), &t.clone()) {
        let tail = c.get(1).map_or("", |m| m.as_str());
        let spaced = non_word.replace_all(tail, " ");
        let mut words = spaced.split_whitespace().peekable();
        let only_packaging = words.peek().is_some()
            && words.all(|w| t::PACKAGING_WORDS.contains(&w) || hit(rx!(r"^\d{2,4}$"), w));
        let folded_version = fold_versions && same_song_version(tail);
        if folded_version {
            if let Some(tags) = tags {
                tag_version(tail, tags);
            }
        }
        if only_packaging || folded_version {
            t.truncate(c.get(0).map_or(t.len(), |m| m.start()));
        }
    }
    let t = rx!(r"\b(feat|ft|featuring)\b.*$").replace(&t, " ").into_owned();
    squeeze(&non_word.replace_all(&t, " "))
}

pub fn normalize_artist(raw: &str) -> String {
    let a = fold(raw).trim().to_string();
    let a = rx!(r"\s*-\s*topic$").replace(&a, "").into_owned();
    let a = squeeze(&rx!(r"[^\p{L}\p{N}\s]").replace_all(&a, " "));
    match a.strip_suffix("vevo") {
        Some(bare) if a.chars().count() > 5 => bare.trim().to_string(),
        _ => a,
    }
}
