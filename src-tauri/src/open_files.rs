//! Music files opened with Aura from outside it: a double click in the file manager, "Open with",
//! or `aura-app song.mp3`. They play from wherever they are, without joining the Local tab.
//!
//! Windows starts one process per selected file, and each hands its own over on its own
//! (`tauri_plugin_single_instance`), so files arriving close together are one selection.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::db::LocalTrack;
use crate::local;
use crate::state::AppState;

/// How long a selection may pause before it is taken as complete.
const GATHER: Duration = Duration::from_millis(400);
/// A file this soon after a selection started playing still belongs to it: it joins the queue
/// instead of replacing it.
const STRAGGLER: Duration = Duration::from_millis(1500);

/// Aura was started to play files, so the last session's song must not start first.
static AT_LAUNCH: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Gathering {
    files: Vec<PathBuf>,
    /// A task is already waiting for the rest.
    waiting: bool,
    last: Option<Instant>,
    played: Option<Instant>,
}

static GATHERING: Mutex<Gathering> =
    Mutex::new(Gathering { files: Vec::new(), waiting: false, last: None, played: None });

/// The music file an argument names: a path, or the `file://` address macOS and some Linux
/// desktops send. `None` for anything else, a link included.
fn file_of(arg: &str) -> Option<PathBuf> {
    let path = match tauri::Url::parse(arg) {
        Ok(url) if url.scheme() == "file" => url.to_file_path().ok()?,
        _ => PathBuf::from(arg),
    };
    if !local::is_audio(&path) || !path.is_file() {
        return None;
    }
    // Tidied too ("./a.mp3"), so a file has one id however it was opened.
    Some(std::path::absolute(&path).unwrap_or(path))
}

/// Arguments with the relative files among them made absolute, against the folder they were typed
/// in: a second launch hands its arguments to a process running somewhere else.
pub fn absolute(args: Vec<String>, cwd: &Path) -> Vec<String> {
    args.into_iter()
        .map(|arg| match file_of(&cwd.join(&arg).to_string_lossy()) {
            Some(path) => path.to_string_lossy().into_owned(),
            None => arg,
        })
        .collect()
}

/// Note what Aura was launched with, before the UI has taken it.
pub fn note_launch(args: &[String]) {
    if args.iter().any(|a| file_of(a).is_some()) {
        AT_LAUNCH.store(true, Ordering::Relaxed);
    }
}

pub fn launched_with_files() -> bool {
    AT_LAUNCH.load(Ordering::Relaxed)
}

/// Play the music files among `args`. False when there are none.
pub fn open(state: Arc<AppState>, args: &[String]) -> bool {
    let files: Vec<PathBuf> = args.iter().filter_map(|a| file_of(a)).collect();
    if files.is_empty() {
        return false;
    }
    let mut g = GATHERING.lock().unwrap();
    g.files.extend(files);
    g.last = Some(Instant::now());
    if !std::mem::replace(&mut g.waiting, true) {
        tauri::async_runtime::spawn(gather(state));
    }
    true
}

async fn gather(state: Arc<AppState>) {
    let (files, joins) = loop {
        tokio::time::sleep(GATHER).await;
        let mut g = GATHERING.lock().unwrap();
        if g.last.is_some_and(|t| t.elapsed() < GATHER) {
            continue;
        }
        g.waiting = false;
        let joins = g.played.is_some_and(|t| t.elapsed() < STRAGGLER + GATHER);
        g.played = Some(Instant::now());
        break (std::mem::take(&mut g.files), joins);
    };
    let covers = local::covers_dir(&state.app);
    let read = tauri::async_runtime::spawn_blocking(move || {
        let mut tracks: Vec<LocalTrack> = files
            .iter()
            .map(|f| local::read_track(f, &f.to_string_lossy(), local::mtime_of(f), &covers))
            .collect();
        in_order(&mut tracks);
        tracks.iter().map(local::to_song).collect::<Vec<_>>()
    });
    let Ok(songs) = read.await else { return };
    local::allow_covers(&state.app, &songs);
    tracing::info!(count = songs.len(), joins, "files opened from outside");
    if joins {
        state.add_to_queue(songs, None, None).await;
    } else {
        state.play_tracks(songs, Some(0), None, None, false, None).await;
    }
}

/// Album order, because the separate processes arrive in none.
fn in_order(tracks: &mut [LocalTrack]) {
    tracks.sort_by_cached_key(|t| {
        let dir = Path::new(&t.path).parent().map(Path::to_path_buf);
        (dir, t.album_key.clone(), t.disc_no, t.track_no, t.path.to_lowercase())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aura-open-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_music_files_that_exist_are_opened() {
        let dir = folder("exist");
        let song = dir.join("Canción #1 50%.MP3");
        let text = dir.join("notes.txt");
        std::fs::write(&song, b"x").unwrap();
        std::fs::write(&text, b"x").unwrap();

        assert_eq!(file_of(&song.to_string_lossy()), Some(song.clone()));
        let url = tauri::Url::from_file_path(&song).unwrap();
        assert_eq!(file_of(url.as_str()), Some(song.clone()));

        assert_eq!(file_of(&text.to_string_lossy()), None);
        assert_eq!(file_of(&dir.join("gone.mp3").to_string_lossy()), None);
        assert_eq!(file_of("https://music.youtube.com/watch?v=abc.mp3"), None);
        assert_eq!(file_of("--autostart"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_relative_file_is_found_from_where_it_was_typed() {
        let dir = folder("cwd");
        let song = dir.join("a.flac");
        std::fs::write(&song, b"x").unwrap();
        let link = "https://youtu.be/abc".to_string();
        assert_eq!(
            absolute(vec!["./a.flac".into(), link.clone(), "b.flac".into()], &dir),
            [song.to_string_lossy().into_owned(), link, "b.flac".into()]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_selection_plays_in_album_order() {
        let t = |path: &str, disc_no, track_no| LocalTrack {
            path: path.into(),
            title: path.into(),
            artist: "a".into(),
            album: "b".into(),
            album_key: "a--b".into(),
            album_artist: None,
            track_no,
            disc_no,
            duration_secs: 1,
            cover: None,
            mtime: 1,
            facts: Default::default(),
        };
        let mut tracks =
            [t("/m/z.mp3", 2, 1), t("/m/B.mp3", 1, 2), t("/m/x.mp3", 1, 1), t("/m/a.mp3", 1, 2)];
        in_order(&mut tracks);
        assert_eq!(tracks.map(|t| t.path), ["/m/x.mp3", "/m/a.mp3", "/m/B.mp3", "/m/z.mp3"]);
    }
}
