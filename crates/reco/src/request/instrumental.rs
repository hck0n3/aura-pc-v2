//! No karaokes or instrumentals unless they are asked for. Port of `MusicRequestInstrumental.kt`.

use super::song::Song;
use crate::rx;
use crate::tables::instrumental as t;
use crate::text::{has_any, hit, padded, unaccent};

pub fn wants_instrumental(prompt: &str) -> bool {
    has_any(&padded(prompt), t::WANTS)
}

pub fn is_instrumental(title: &str, album: Option<&str>, artists: &[&str]) -> bool {
    let album = album.map(|a| format!(" | {a}")).unwrap_or_default();
    let raw = unaccent(&format!("{title}{album}"));
    if hit(rx!(r"[(\[]\s*pistas?\s*[)\]]|\s-\s*pistas?\b"), &raw) {
        return true;
    }
    has_any(&padded(&raw), t::MARKERS) || has_any(&padded(&artists.join(" ")), t::MARKERS)
}

pub fn filter(prompt: &str, songs: Vec<Song>) -> Vec<Song> {
    if wants_instrumental(prompt) {
        return songs;
    }
    let sung = |s: &Song| !is_instrumental(&s.title, s.album.as_deref(), &s.names());
    songs.into_iter().filter(sung).collect()
}
