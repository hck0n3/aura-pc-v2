//! Small signs that a song is liked without pressing the heart: saving it to a playlist, downloading
//! it, sharing it, opening its lyrics, replaying it, turning it up. Port of `reco/SoftLikeLog.kt`.

use crate::types::{non_blank, one_line, Clock};

pub const CAP: usize = 500;
pub const REPLAY_MIN_HEARD_MS: i64 = 30_000;
pub const REPLAY_RESTART_AT_MOST_MS: i64 = 1_000;
pub const VOLUME_MIN_HEARD_MS: i64 = REPLAY_MIN_HEARD_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Playlist,
    Download,
    Share,
    Lyrics,
    Replay,
    Volume,
}

impl Source {
    const ALL: [Source; 6] = [
        Source::Playlist,
        Source::Download,
        Source::Share,
        Source::Lyrics,
        Source::Replay,
        Source::Volume,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Source::Playlist => "playlist",
            Source::Download => "download",
            Source::Share => "share",
            Source::Lyrics => "lyrics",
            Source::Replay => "replay",
            Source::Volume => "volume",
        }
    }

    pub fn of(key: &str) -> Option<Source> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }

    /// Strong enough to teach the queue model on its own.
    pub fn strong(self) -> bool {
        matches!(self, Source::Playlist | Source::Download | Source::Replay)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub song_id: String,
    pub artist_id: Option<String>,
    pub artist_name: Option<String>,
    pub at_ms: i64,
    pub source: Source,
}

/// Starting the same song over, by hand or on repeat-one.
pub fn is_user_replay(repeat_loop: bool, same_song: bool, from_ms: i64, to_ms: i64) -> bool {
    repeat_loop
        || (same_song
            && from_ms >= REPLAY_MIN_HEARD_MS
            && (0..=REPLAY_RESTART_AT_MOST_MS).contains(&to_ms))
}

pub fn encode(e: &Entry) -> String {
    [
        one_line(&e.song_id),
        one_line(e.artist_id.as_deref().unwrap_or_default()),
        one_line(e.artist_name.as_deref().unwrap_or_default()),
        e.at_ms.to_string(),
        e.source.key().into(),
    ]
    .join("\t")
}

pub fn decode(line: &str) -> Option<Entry> {
    let p: Vec<&str> = line.split('\t').collect();
    if p.len() != 5 || p[0].trim().is_empty() {
        return None;
    }
    Some(Entry {
        song_id: p[0].into(),
        artist_id: non_blank(Some(p[1])).map(str::to_owned),
        artist_name: non_blank(Some(p[2])).map(str::to_owned),
        at_ms: p[3].parse().ok()?,
        source: Source::of(p[4])?,
    })
}

pub fn read(text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = text.lines().filter_map(decode).collect();
    all.drain(..all.len().saturating_sub(CAP));
    all
}

/// `None` when the song already counted that day.
pub fn appended(text: &str, entry: Entry, clock: Clock) -> Option<String> {
    let mut all = read(text);
    let day = clock.day_of(entry.at_ms);
    if all.iter().any(|e| e.song_id == entry.song_id && clock.day_of(e.at_ms) == day) {
        return None;
    }
    all.push(entry);
    all.drain(..all.len().saturating_sub(CAP));
    Some(all.iter().map(encode).collect::<Vec<_>>().join("\n"))
}
