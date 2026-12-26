//! The lyrics that come with the user's own files: a `.lrc` of the same name next to the song, or
//! the ones inside it. They need no connection, and they are the ones the user chose.

use std::path::Path;

use lofty::file::TaggedFileExt;
use lofty::tag::ItemKey;

use crate::cloud;
use crate::lyrics::{from_text, Lyrics};
use crate::state::AppState;

const LIMIT: u64 = 512 * 1024;
/// What the panel says they are from, and their provider.
const BESIDE: &str = "LRC";
pub const PROVIDER: &str = "own";

/// A text file as people save them: UTF-8, UTF-16 with its mark, or the old Western one.
pub fn decoded(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|b| read([b[0], b[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => bytes.iter().map(|b| *b as char).collect(),
        },
    }
}

fn beside(song: &Path) -> Option<String> {
    let read = |p: &Path| {
        let small = std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= LIMIT);
        small.then(|| std::fs::read(p).ok()).flatten().map(|b| decoded(&b))
    };
    // "Song.lrc", ".LRC" where capitals count, or "Song.flac.lrc".
    let whole = format!("{}.lrc", song.to_string_lossy());
    read(&song.with_extension("lrc"))
        .or_else(|| read(&song.with_extension("LRC")))
        .or_else(|| read(Path::new(&whole)))
}

fn inside(song: &Path) -> Option<String> {
    let options = lofty::config::ParseOptions::new().read_properties(false).read_cover_art(false);
    let read = || lofty::probe::Probe::open(song).ok()?.options(options).read().ok();
    let tagged = std::panic::catch_unwind(read).ok()??;
    let text = tagged.tags().iter().find_map(|t| t.get_string(&ItemKey::Lyrics))?;
    Some(text.to_owned())
}

fn of_file(song: &Path) -> Option<Lyrics> {
    let own = |text: String| {
        let lyrics = from_text(&text, BESIDE)?;
        Some(Lyrics { provider: PROVIDER.into(), ..lyrics })
    };
    beside(song).and_then(own).or_else(|| inside(song).and_then(own))
}

/// The user's own lyrics of a song of theirs, or of the one whose file they have.
pub async fn find(state: &AppState, video_id: &str) -> Option<Lyrics> {
    let path = match crate::local::song_path(video_id) {
        Some(path) => path.to_owned(),
        None => state.db.files_of(video_id).into_iter().next()?,
    };
    let here = match path.starts_with(cloud::SCHEME) {
        true => cloud::offline::file_of(&state.db, &path),
        false => Some(path.clone()),
    };
    if let Some(file) = here {
        let read = tauri::async_runtime::spawn_blocking(move || of_file(Path::new(&file)));
        if let Some(found) = read.await.ok().flatten() {
            return Some(found);
        }
    }
    if !path.starts_with(cloud::SCHEME) {
        return None;
    }
    let text = cloud::lyrics_beside(&state.db, &path).await?;
    let lyrics = from_text(&text, BESIDE)?;
    Some(Lyrics { provider: PROVIDER.into(), ..lyrics })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_file_beside_the_song_is_its_lyrics() {
        let dir = std::env::temp_dir().join(format!("aura-lrc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("01. Uno.mp3");
        assert!(beside(&song).is_none());
        std::fs::write(dir.join("01. Uno.lrc"), b"[00:01.00]Canci\xf3n\n[00:03.50]Dos").unwrap();
        let found = of_file(&song).unwrap();
        assert!(found.synced && found.provider == PROVIDER);
        assert_eq!((found.lines[0].text.as_str(), found.lines[1].time_ms), ("Canción", Some(3500)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn text_files_are_read_however_they_were_saved() {
        assert_eq!(decoded("ñ".as_bytes()), "ñ");
        assert_eq!(decoded(&[0xEF, 0xBB, 0xBF, b'a']), "a");
        assert_eq!(decoded(&[0xFF, 0xFE, 0xF1, 0]), "ñ");
        assert_eq!(decoded(&[0xF1]), "ñ");
    }
}
