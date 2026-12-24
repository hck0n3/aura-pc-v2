//! Songs the listener left before they counted as a play. Port of `reco/QuickSkipLog.kt`.

use crate::types::{non_blank, one_line};

pub const CAP: usize = 500;
/// Contexts that came from «Pedir música».
pub const MUSIC_REQUEST_CONTEXT_PREFIX: &str = "MR:";

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub song_id: String,
    pub artist_id: Option<String>,
    pub artist_name: Option<String>,
    pub at_ms: i64,
    pub listened_ms: i64,
    pub duration_ms: i64,
}

/// What is known at the moment one song gives way to another.
#[derive(Debug, Clone, Copy)]
pub struct SeekFacts {
    pub to_another_song: bool,
    pub to_next_in_order: bool,
    pub listened_ms: i64,
    pub duration_ms: i64,
    pub history_threshold_ms: i64,
    pub app_moved_on: bool,
    pub history_paused: bool,
    pub music_request_queue: bool,
}

pub fn is_user_quick_skip(f: &SeekFacts) -> bool {
    f.to_another_song
        && f.to_next_in_order
        && f.listened_ms > 0
        && f.listened_ms < f.history_threshold_ms
        && (f.duration_ms <= 0 || f.listened_ms < f.duration_ms)
        && !f.app_moved_on
        && !f.history_paused
        && !f.music_request_queue
}

pub fn is_music_request_context(context: Option<&str>) -> bool {
    context.is_some_and(|c| c.starts_with(MUSIC_REQUEST_CONTEXT_PREFIX))
}

pub fn encode(e: &Entry) -> String {
    [
        one_line(&e.song_id),
        one_line(e.artist_id.as_deref().unwrap_or_default()),
        one_line(e.artist_name.as_deref().unwrap_or_default()),
        e.at_ms.to_string(),
        e.listened_ms.to_string(),
        e.duration_ms.to_string(),
    ]
    .join("\t")
}

pub fn decode(line: &str) -> Option<Entry> {
    let p: Vec<&str> = line.split('\t').collect();
    if p.len() != 6 || p[0].trim().is_empty() {
        return None;
    }
    Some(Entry {
        song_id: p[0].into(),
        artist_id: non_blank(Some(p[1])).map(str::to_owned),
        artist_name: non_blank(Some(p[2])).map(str::to_owned),
        at_ms: p[3].parse().ok()?,
        listened_ms: p[4].parse().ok()?,
        duration_ms: p[5].parse().ok()?,
    })
}

pub fn read(text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = text.lines().filter_map(decode).collect();
    all.drain(..all.len().saturating_sub(CAP));
    all
}

pub fn appended(text: &str, entry: Entry) -> String {
    let mut all = read(text);
    all.push(entry);
    all.drain(..all.len().saturating_sub(CAP));
    all.iter().map(encode).collect::<Vec<_>>().join("\n")
}
