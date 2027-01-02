//! Downloads: a song kept inside Aura to play with no connection, or written to the user's own
//! folder as an MP3 or an MP4. One row per song and kind in the `downloads` table is at once the
//! queue, the history and what playback looks a song up in.
//!
//! Two lanes work through it so that a long export never holds up the songs being kept offline.
//! Each makes several at once: an MP3 is nearly all processor time, and a copy nearly all waiting.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::{StreamExt, TryStreamExt};
use innertube::SongItem;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;

use crate::audioproxy::no_stall;
use crate::db::{now_secs, Db, LocalTrack};
use crate::local::UNKNOWN_ARTIST;
use crate::orchestrator::PlaybackData;
use crate::state::AppState;

/// Bounded ranges are what googlevideo serves at full speed (audioproxy.rs has the numbers).
const CHUNK: u64 = 4 * 1024 * 1024;
const CHUNK_TRIES: usize = 4;
/// Requests to googlevideo at a time, for one file and for all of them. What is playing keeps its
/// share of the connection, and YouTube sees no more than a browser opens.
const FILE_REQUESTS: usize = 3;
static REQUESTS: Semaphore = Semaphore::const_new(4);
const OFFLINE_AT_ONCE: usize = 3;
/// After this many songs in a row the rest start this far apart: a playlist of hundreds asked for
/// all at once is what gets an address blocked.
const BURST: usize = 40;
const PACE: Duration = Duration::from_secs(2);
/// `stream_client` of a song served from its offline copy, and from an exported file.
pub const OFFLINE: &str = "offline";
const EXPORTED: &str = "exported";
/// PCM on its way to the MP3: a float WAV reaches 4 GB, the format's limit, at three hours.
const FLOAT_MAX_SECS: i64 = 2 * 3600;
const MAX_SECS: i64 = 6 * 3600;
const PLAYLIST_CHECK: Duration = Duration::from_secs(30 * 60);

const VIDEOS: &str = "Videos";

pub const FOLDER_SETTING: &str = "download_folder";
pub const SUBFOLDERS_SETTING: &str = "download_subfolders";
pub const ON_LIKE_SETTING: &str = "download_on_like";

pub const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS downloads (
        seq        INTEGER PRIMARY KEY AUTOINCREMENT,
        video_id   TEXT NOT NULL,
        kind       TEXT NOT NULL,
        status     TEXT NOT NULL,
        song_json  TEXT NOT NULL,
        with_video INTEGER NOT NULL DEFAULT 0,
        path       TEXT,
        video_path TEXT,
        loudness   REAL,
        bytes      INTEGER NOT NULL DEFAULT 0,
        error      TEXT,
        added_at   INTEGER NOT NULL,
        borrowed   INTEGER NOT NULL DEFAULT 0,
        folder     TEXT,
        UNIQUE (video_id, kind)
    );
    -- The folder of an album or playlist saved as MP3, so asking again finds the same one.
    CREATE TABLE IF NOT EXISTS download_folders (list_id TEXT PRIMARY KEY, path TEXT NOT NULL);
    -- A song in more lists than one has a file in each folder: `downloads.path` is one of them and
    -- these are the rest. No path yet: still to be copied.
    CREATE TABLE IF NOT EXISTS download_copies (
        video_id TEXT NOT NULL,
        folder   TEXT NOT NULL,
        path     TEXT,
        PRIMARY KEY (video_id, folder)
    );
    CREATE TABLE IF NOT EXISTS auto_download_playlists (id TEXT PRIMARY KEY);
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Offline,
    Mp3,
    Video,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Offline => "offline",
            Kind::Mp3 => "mp3",
            Kind::Video => "video",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "mp3" => Kind::Mp3,
            "video" => Kind::Video,
            _ => Kind::Offline,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lane {
    Offline,
    Export,
}

impl Lane {
    /// An MP3 keeps two threads busy. Half the computer stays free for the music and the user.
    fn at_once(self) -> usize {
        match self {
            Lane::Offline => OFFLINE_AT_ONCE,
            Lane::Export => {
                std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4)
            }
        }
    }
}

/// A download as the UI lists it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    #[serde(skip)]
    seq: i64,
    pub video_id: String,
    pub kind: Kind,
    /// `queued`, `running`, `done` or `failed`.
    pub status: String,
    pub song: SongItem,
    pub path: Option<String>,
    #[serde(skip)]
    video_path: Option<String>,
    #[serde(skip)]
    with_video: bool,
    pub bytes: i64,
    /// The owner's file, lent to a guest: theirs to play, not to delete. See [`Db::lend_downloads`].
    pub borrowed: bool,
    /// A code the UI words: see [`Fail`].
    pub error: Option<String>,
    pub added_at: i64,
    pub progress: u8,
    /// Where an MP3 asked for with its album or playlist goes, instead of artist and album folders.
    #[serde(skip)]
    folder: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub video_id: String,
    pub kind: Kind,
}

/// The album or playlist the songs were asked for with.
#[derive(Debug, Deserialize)]
pub struct List {
    pub id: String,
    pub title: String,
    pub thumbnail: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Added {
    pub added: usize,
    /// Already downloaded, or on its way.
    pub already: usize,
}

#[derive(Debug)]
enum Fail {
    Cancelled,
    /// YouTube has no playable stream for it.
    Unavailable,
    NoVideo,
    Network,
    Disk,
    TooLong,
    Other(String),
}

impl Fail {
    fn code(&self) -> &'static str {
        match self {
            Fail::Cancelled => "cancelled",
            Fail::Unavailable => "unavailable",
            Fail::NoVideo => "no_video",
            Fail::Network => "network",
            Fail::Disk => "disk",
            Fail::TooLong => "too_long",
            Fail::Other(_) => "failed",
        }
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        tracing::warn!(error = %e.kind(), "download: file error");
        Fail::Disk
    }
}

// --- the table ----------------------------------------------------------------------------------

const COLUMNS: &str = "seq, video_id, kind, status, song_json, path, video_path, with_video, bytes,
    error, added_at, borrowed, folder";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Option<Download>> {
    // A row whose song no longer parses (a `SongItem` shape change) is skipped, not fatal.
    let Ok(song) = serde_json::from_str(&r.get::<_, String>(4)?) else { return Ok(None) };
    Ok(Some(Download {
        seq: r.get(0)?,
        video_id: r.get(1)?,
        kind: Kind::parse(&r.get::<_, String>(2)?),
        status: r.get(3)?,
        song,
        path: r.get(5)?,
        video_path: r.get(6)?,
        with_video: r.get(7)?,
        bytes: r.get(8)?,
        error: r.get(9)?,
        added_at: r.get(10)?,
        borrowed: r.get(11)?,
        progress: 0,
        folder: r.get(12)?,
    }))
}

impl Db {
    pub fn downloads(&self) -> Vec<Download> {
        let conn = self.conn();
        let sql = format!("SELECT {COLUMNS} FROM downloads ORDER BY seq DESC");
        let Ok(mut stmt) = conn.prepare(&sql) else { return Vec::new() };
        stmt.query_map([], row).map(|rows| rows.flatten().flatten().collect()).unwrap_or_default()
    }

    pub fn download(&self, video_id: &str, kind: Kind) -> Option<Download> {
        let sql = format!("SELECT {COLUMNS} FROM downloads WHERE video_id = ?1 AND kind = ?2");
        self.conn().query_row(&sql, params![video_id, kind.key()], row).ok().flatten()
    }

    /// The file of a finished download, if it is still where it was written.
    pub(crate) fn downloaded_file(&self, video_id: &str, kind: Kind) -> Option<String> {
        let d = self.download(video_id, kind).filter(|d| d.status == "done")?;
        d.path.filter(|p| Path::new(p).is_file())
    }

    fn download_loudness(&self, video_id: &str) -> Option<f64> {
        let sql = "SELECT loudness FROM downloads WHERE video_id = ?1 AND kind = 'offline'";
        self.conn().query_row(sql, [video_id], |r| r.get(0)).ok().flatten()
    }

    fn queue_download(
        &self,
        song: &SongItem,
        kind: Kind,
        with_video: bool,
        folder: Option<&str>,
    ) -> bool {
        let Ok(json) = serde_json::to_string(song) else { return false };
        // REPLACE hands out a new `seq`, so a job still winding down can't finish this row.
        self.conn()
            .execute(
                "INSERT OR REPLACE INTO downloads
                    (video_id, kind, status, song_json, with_video, added_at, folder)
                 VALUES (?1, ?2, 'queued', ?3, ?4, ?5, ?6)",
                params![song.video_id, kind.key(), json, with_video, now_secs(), folder],
            )
            .is_ok()
    }

    fn claim_download(&self, lane: Lane) -> Option<Download> {
        let offline = lane == Lane::Offline;
        let sql = format!(
            "UPDATE downloads SET status = 'running', error = NULL WHERE seq =
                (SELECT seq FROM downloads
                 WHERE status = 'queued' AND (kind = 'offline') = ?1 ORDER BY seq LIMIT 1)
             RETURNING {COLUMNS}"
        );
        let conn = self.conn();
        let found = conn.query_row(&sql, [offline], row).optional().ok().flatten();
        match found {
            Some(Some(d)) => Some(d),
            _ => None,
        }
    }

    fn has_queued_downloads(&self, lane: Lane) -> bool {
        self.conn()
            .query_row(
                "SELECT 1 FROM downloads WHERE status = 'queued' AND (kind = 'offline') = ?1",
                [lane == Lane::Offline],
                |_| Ok(()),
            )
            .is_ok()
    }

    /// False when the row is gone: it was cancelled while the file was being written.
    fn finish_download(&self, seq: i64, made: &Made) -> bool {
        self.conn()
            .execute(
                "UPDATE downloads SET status = 'done', error = NULL, path = ?2, video_path = ?3,
                    loudness = ?4, bytes = ?5, borrowed = 0 WHERE seq = ?1",
                params![seq, made.path, made.video_path, made.loudness, made.bytes as i64],
            )
            .is_ok_and(|n| n > 0)
    }

    /// The offline copy would not play. Kept in the list as failed, where a retry replaces it.
    pub fn distrust_offline_copy(&self, video_id: &str) {
        if let Some(d) = self.download(video_id, Kind::Offline) {
            self.fail_download(d.seq, "failed");
        }
    }

    fn fail_download(&self, seq: i64, code: &str) {
        let sql = "UPDATE downloads SET status = 'failed', error = ?2 WHERE seq = ?1";
        let _ = self.conn().execute(sql, params![seq, code]);
    }

    /// Put downloads back in the queue: one, or the ones a previous run was in the middle of.
    fn requeue_download(&self, seq: Option<i64>) {
        let sql = "UPDATE downloads SET status = 'queued', error = NULL
                   WHERE seq = ?1 OR (?1 IS NULL AND status = 'running')";
        let _ = self.conn().execute(sql, [seq]);
    }

    fn forget_download(&self, seq: i64) {
        let sql = "DELETE FROM downloads WHERE seq = ?1 RETURNING video_id";
        let gone = self.conn().query_row(sql, [seq], |r| r.get::<_, String>(0));
        if let Ok(id) = gone {
            self.forget_membership(&id);
        }
    }

    /// The folder of an album or playlist inside `root`: the one it already has there, else a new
    /// name. `artist` tells two albums called the same apart.
    fn list_folder(&self, root: &Path, list: &List, artist: Option<&str>) -> Option<PathBuf> {
        let id = list.id.strip_prefix("VL").unwrap_or(&list.id);
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT list_id, path FROM download_folders").ok()?;
        let known: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default();
        if let Some((_, p)) =
            known.iter().find(|(l, p)| l == id && Path::new(p).parent() == Some(root))
        {
            return Some(p.into());
        }
        let name = safe_name(&list.title).or_else(|| safe_name(id))?;
        // Windows and macOS tell no upper case from lower.
        let taken = |name: &str| {
            let path = root.join(name);
            let lower = path.to_string_lossy().to_lowercase();
            name.eq_ignore_ascii_case(VIDEOS)
                || known.iter().any(|(_, p)| p.to_lowercase() == lower)
                || is_shelf(&path)
        };
        let with_artist = artist.and_then(|a| safe_name(&format!("{name} ({a})")));
        let name = [Some(name.clone()), with_artist]
            .into_iter()
            .flatten()
            .chain((2..).map(|n| format!("{name} ({n})")))
            .find(|n| !taken(n))?;
        let path = root.join(name);
        conn.execute(
            "INSERT OR REPLACE INTO download_folders (list_id, path) VALUES (?1, ?2)",
            params![id, path.to_string_lossy()],
        )
        .ok()?;
        Some(path)
    }

    /// A song that already has its MP3, or is getting it, is wanted in `folder` as well. False when
    /// it is there already.
    fn want_copy(&self, d: &Download, folder: &str) -> bool {
        let here = match &d.path {
            Some(p) if d.status == "done" => Path::new(p).parent() == Some(Path::new(folder)),
            _ => d.folder.as_deref() == Some(folder),
        };
        if here {
            return false;
        }
        let conn = self.conn();
        let had = conn.query_row(
            "SELECT path FROM download_copies WHERE video_id = ?1 AND folder = ?2",
            [&d.video_id, folder],
            |r| r.get::<_, Option<String>>(0),
        );
        // Still to be made counts as there; one the user deleted is made again.
        if had.is_ok_and(|p| p.is_none_or(|p| Path::new(&p).is_file())) {
            return false;
        }
        conn.execute(
            "INSERT OR REPLACE INTO download_copies (video_id, folder) VALUES (?1, ?2)",
            [&d.video_id, folder],
        )
        .is_ok()
    }

    /// Copies still to be made whose MP3 is ready: song, folder, and the file to copy.
    fn pending_copies(&self) -> Vec<(String, String, String)> {
        let conn = self.conn();
        let Ok(mut stmt) = conn.prepare(
            "SELECT c.video_id, c.folder, d.path FROM download_copies c
             JOIN downloads d ON d.video_id = c.video_id AND d.kind = 'mp3'
             WHERE c.path IS NULL AND d.status = 'done' AND d.path IS NOT NULL",
        ) else {
            return Vec::new();
        };
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// `None`: it could not be made, and is not tried again until it is asked for. False when the
    /// song was removed meanwhile.
    fn copy_made(&self, video_id: &str, folder: &str, path: Option<&Path>) -> bool {
        let conn = self.conn();
        match path {
            Some(p) => conn.execute(
                "UPDATE download_copies SET path = ?3 WHERE video_id = ?1 AND folder = ?2",
                params![video_id, folder, p.to_string_lossy()],
            ),
            None => conn.execute(
                "DELETE FROM download_copies WHERE video_id = ?1 AND folder = ?2",
                [video_id, folder],
            ),
        }
        .is_ok_and(|n| n > 0)
    }

    /// Drop a song's copies from the table; their files are the caller's to delete.
    fn take_copies(&self, video_id: &str) -> Vec<String> {
        let conn = self.conn();
        let sql = "DELETE FROM download_copies WHERE video_id = ?1 RETURNING path";
        let Ok(mut stmt) = conn.prepare(sql) else { return Vec::new() };
        stmt.query_map([video_id], |r| r.get::<_, Option<String>>(0))
            .map(|rows| rows.flatten().flatten().collect())
            .unwrap_or_default()
    }

    /// Files in the library a second time, only because two lists hold the song.
    pub fn download_copies(&self) -> HashSet<String> {
        let conn = self.conn();
        let sql = "SELECT path FROM download_copies WHERE path IS NOT NULL";
        let Ok(mut stmt) = conn.prepare(sql) else { return HashSet::new() };
        stmt.query_map([], |r| r.get(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// The user deleted one list's folder: the song's file in another takes over.
    fn promote_copy(&self, d: &Download) -> bool {
        if d.kind != Kind::Mp3 {
            return false;
        }
        let conn = self.conn();
        let sql = "SELECT path FROM download_copies WHERE video_id = ?1 AND path IS NOT NULL";
        let paths: Vec<String> = conn
            .prepare(sql)
            .and_then(|mut s| {
                s.query_map([&d.video_id], |r| r.get(0)).map(|r| r.flatten().collect())
            })
            .unwrap_or_default();
        let Some(path) = paths.into_iter().find(|p| Path::new(p).is_file()) else { return false };
        let _ = conn.execute("DELETE FROM download_copies WHERE path = ?1", [&path]);
        conn.execute(
            "UPDATE downloads SET path = ?2, borrowed = 0 WHERE seq = ?1",
            params![d.seq, path],
        )
        .is_ok()
    }

    /// Let a guest's database play what is downloaded here, instead of what it was lent before. It
    /// gets the rows and not the files, which stay where they are and are only ever read.
    pub fn lend_downloads(&self, guest: &Db) -> rusqlite::Result<()> {
        let mut to = guest.conn();
        let to = to.transaction()?;
        to.execute("DELETE FROM downloads WHERE borrowed = 1", [])?;
        for d in self.downloads().into_iter().rev().filter(|d| d.status == "done") {
            // What the song is, and nothing of the owner's: their rating, the playlist it came from,
            // the tokens that change their library.
            let song = SongItem {
                video_id: d.song.video_id,
                title: d.song.title,
                artists: d.song.artists,
                artist_id: d.song.artist_id,
                artist_runs: d.song.artist_runs,
                album: d.song.album,
                album_id: d.song.album_id,
                year: d.song.year,
                duration: d.song.duration,
                thumbnail: d.song.thumbnail,
                is_video: d.song.is_video,
                is_episode: d.song.is_episode,
                counterpart: d.song.counterpart,
                counterpart_thumbnail: d.song.counterpart_thumbnail,
                counterpart_segments: d.song.counterpart_segments,
                is_upload: d.song.is_upload,
                explicit: d.song.explicit,
                ..Default::default()
            };
            let Ok(json) = serde_json::to_string(&song) else { continue };
            let loudness = self.download_loudness(&d.video_id).filter(|_| d.kind == Kind::Offline);
            // The guest's own copy stays only if it plays, and is not a file the owner has since
            // made in the same place: that one is not theirs to delete.
            let own = to
                .query_row(
                    "SELECT status, path FROM downloads WHERE video_id = ?1 AND kind = ?2",
                    params![d.video_id, d.kind.key()],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .optional()?;
            if own.is_some_and(|(status, path)| {
                status == "done" && path != d.path && path.is_some_and(|p| Path::new(&p).is_file())
            }) {
                continue;
            }
            to.execute(
                "DELETE FROM downloads WHERE video_id = ?1 AND kind = ?2",
                params![d.video_id, d.kind.key()],
            )?;
            to.execute(
                "INSERT INTO downloads (video_id, kind, status, song_json, with_video, path,
                    video_path, loudness, bytes, added_at, borrowed)
                 VALUES (?1, ?2, 'done', ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1)",
                params![
                    d.video_id,
                    d.kind.key(),
                    json,
                    d.with_video,
                    d.path,
                    d.video_path,
                    loudness,
                    d.bytes,
                    d.added_at
                ],
            )?;
        }
        to.commit()
    }

    pub fn auto_download_playlists(&self) -> Vec<String> {
        let conn = self.conn();
        let Ok(mut stmt) = conn.prepare("SELECT id FROM auto_download_playlists") else {
            return Vec::new();
        };
        stmt.query_map([], |r| r.get(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    fn set_auto_download_playlist(&self, id: &str, on: bool) {
        let sql = if on {
            "INSERT OR IGNORE INTO auto_download_playlists(id) VALUES (?1)"
        } else {
            "DELETE FROM auto_download_playlists WHERE id = ?1"
        };
        let _ = self.conn().execute(sql, [id]);
    }
}

// --- playback -----------------------------------------------------------------------------------

fn from_file(video_id: &str, path: &str, client: &str) -> Option<PlaybackData> {
    let data = crate::local::playback_data(video_id, path).ok()?;
    Some(PlaybackData { stream_client: client.to_owned(), ..data })
}

/// The copy kept for playing without a connection. Asked before anything touches the network.
pub fn offline_copy(db: &Db, video_id: &str) -> Option<PlaybackData> {
    let path = db.downloaded_file(video_id, Kind::Offline)?;
    let data = from_file(video_id, &path, OFFLINE)?;
    let loudness_db = db.download_loudness(video_id).or(data.loudness_db);
    Some(PlaybackData { loudness_db, ..data })
}

/// The picture kept with [`offline_copy`].
pub fn offline_video(db: &Db, video_id: &str) -> Option<String> {
    let d = db.download(video_id, Kind::Offline).filter(|d| d.status == "done")?;
    d.video_path.filter(|p| Path::new(p).is_file())
}

/// An exported file, for when YouTube can't be reached: better than silence.
pub fn exported_copy(db: &Db, video_id: &str) -> Option<PlaybackData> {
    let path = db
        .downloaded_file(video_id, Kind::Mp3)
        .or_else(|| db.downloaded_file(video_id, Kind::Video))?;
    from_file(video_id, &path, EXPORTED)
}

// --- the queue ----------------------------------------------------------------------------------

struct Job {
    cancel: AtomicBool,
    progress: AtomicU8,
}

pub struct Downloads {
    /// `<app data>/offline`.
    offline_dir: PathBuf,
    tmp_dir: PathBuf,
    jobs: Mutex<HashMap<i64, Arc<Job>>>,
    wake: [Notify; 2],
    /// Likes waiting out their grace period.
    liked: Mutex<HashSet<String>>,
}

static DOWNLOADS: OnceLock<Downloads> = OnceLock::new();

fn downloads() -> Option<&'static Downloads> {
    DOWNLOADS.get()
}

/// Start the lanes. Call once, after the state exists.
pub fn start(state: Arc<AppState>, data_dir: &Path) {
    let tmp_dir = data_dir.join("downloads-tmp");
    // Whatever a crash left half done; the rows are queued again below.
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let made = DOWNLOADS.set(Downloads {
        offline_dir: data_dir.join("offline"),
        tmp_dir,
        jobs: Mutex::default(),
        wake: [Notify::new(), Notify::new()],
        liked: Mutex::default(),
    });
    if made.is_err() {
        return;
    }
    state.db.requeue_download(None);
    for lane in [Lane::Offline, Lane::Export] {
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            // The first song the user plays matters more than anything queued here.
            tokio::time::sleep(Duration::from_secs(5)).await;
            work(state, lane).await;
        });
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(20)).await;
        let mut tick = tokio::time::interval(PLAYLIST_CHECK);
        loop {
            tick.tick().await;
            for id in state.db.auto_download_playlists() {
                sync_playlist(&state, &id).await;
            }
        }
    });
}

fn changed(state: &AppState) {
    let _ = state.app.emit("downloads-changed", ());
}

async fn work(state: Arc<AppState>, lane: Lane) {
    let Some(me) = downloads() else { return };
    let wake = &me.wake[lane as usize];
    let mut running = JoinSet::new();
    let mut started = VecDeque::new();
    let mut exported = false;
    loop {
        exported |= lane == Lane::Export && make_copies(&state).await;
        let room = running.len() < lane.at_once();
        if !room || !state.db.has_queued_downloads(lane) {
            if running.is_empty() && std::mem::take(&mut exported) {
                add_to_library(&state);
            }
            tokio::select! {
                () = wake.notified() => {}
                Some(made) = running.join_next() => exported |= made.unwrap_or(false),
            }
            continue;
        }
        // A laptop that lost its Wi-Fi keeps its queue instead of failing every song in it.
        if !crate::http::wait_for_network().await {
            continue;
        }
        tokio::time::sleep(pace(&mut started, Instant::now())).await;
        let Some(d) = state.db.claim_download(lane) else { continue };
        changed(&state);
        running.spawn(make(state.clone(), me, d));
    }
}

/// How long to wait before starting another one.
fn pace(started: &mut VecDeque<Instant>, now: Instant) -> Duration {
    while started.front().is_some_and(|t| now.duration_since(*t) >= PACE * BURST as u32) {
        started.pop_front();
    }
    started.push_back(now);
    if started.len() > BURST {
        PACE
    } else {
        Duration::ZERO
    }
}

/// Make one download. True when it left an MP3 the library should hear about.
async fn make(state: Arc<AppState>, me: &'static Downloads, d: Download) -> bool {
    let job = Arc::new(Job { cancel: AtomicBool::new(false), progress: AtomicU8::new(0) });
    me.jobs.lock().unwrap().insert(d.seq, job.clone());
    let task = Task { state: &state, me, d: &d, job: &job };
    let at = Instant::now();
    let result = task.run().await;
    task.clean_up();
    me.jobs.lock().unwrap().remove(&d.seq);
    let mut exported = false;
    match result {
        Ok(made) => {
            if state.db.finish_download(d.seq, &made) {
                exported = d.kind == Kind::Mp3;
                let ms = at.elapsed().as_millis();
                tracing::info!(video_id = %d.video_id, kind = d.kind.key(), ms, "download: done");
            } else {
                made.delete();
            }
        }
        Err(Fail::Cancelled) => {}
        Err(e) => {
            let detail = if let Fail::Other(m) = &e { m.as_str() } else { "" };
            tracing::warn!(video_id = %d.video_id, kind = d.kind.key(), code = e.code(), detail, "download: failed");
            state.db.fail_download(d.seq, e.code());
        }
    }
    changed(&state);
    exported
}

/// Put the songs that were already here in the folders of the lists they were asked for with.
async fn make_copies(state: &Arc<AppState>) -> bool {
    let mut any = false;
    for (id, folder, from) in state.db.pending_copies() {
        let to = PathBuf::from(&folder);
        let made =
            tauri::async_runtime::spawn_blocking(move || copy_into(Path::new(&from), &to)).await;
        let path = match made {
            Ok(Ok(p)) => Some(p),
            Ok(Err(e)) => {
                tracing::warn!(video_id = %id, error = %e.kind(), "download: not copied to its list");
                None
            }
            Err(_) => None,
        };
        if state.db.copy_made(&id, &folder, path.as_deref()) {
            any |= path.is_some();
        } else if let Some(p) = path {
            let _ = std::fs::remove_file(p);
        }
    }
    any
}

/// Copy an MP3 into `dir`. One already there, down to the last byte, is that song.
fn copy_into(from: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let target = dir.join(from.file_name().unwrap_or_default());
    let same_size = std::fs::metadata(&target)
        .is_ok_and(|m| m.is_file() && std::fs::metadata(from).is_ok_and(|f| f.len() == m.len()));
    if same_size && std::fs::read(&target)? == std::fs::read(from)? {
        return Ok(target);
    }
    let part = part_of(&target);
    let copied = std::fs::copy(from, &part);
    let _turn = NAMING.lock().unwrap();
    let dest = free_name(&target);
    if let Err(e) = copied.and_then(|_| std::fs::rename(&part, &dest)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(dest)
}

/// Watch the export folder as a music folder, so what lands there is in the library at once.
pub(crate) fn add_to_library(state: &Arc<AppState>) {
    let folder = folder(state).to_string_lossy().into_owned();
    crate::local::add_folder(&state.db, folder.clone());
    crate::local::allow_music_paths(&state.app, &state.db);
    crate::local_scan::folder_changed(state, folder);
}

/// Where exports go: the user's pick, else `Music/Aura`.
fn folder(state: &AppState) -> PathBuf {
    if let Some(f) = state.db.get_setting(FOLDER_SETTING).filter(|f| !f.trim().is_empty()) {
        return PathBuf::from(f);
    }
    let paths = state.app.path();
    paths.audio_dir().or_else(|_| paths.home_dir()).unwrap_or_else(|_| ".".into()).join("Aura")
}

fn add(
    state: &AppState,
    songs: Vec<SongItem>,
    kind: Kind,
    with_video: bool,
    list: Option<List>,
) -> Added {
    if let Err(e) = state.db.note_download_list(&songs, list.as_ref()) {
        tracing::warn!(error = %e, "download: its list was not kept");
    }
    queue(state, songs, kind, with_video, list)
}

fn queue(
    state: &AppState,
    songs: Vec<SongItem>,
    kind: Kind,
    with_video: bool,
    list: Option<List>,
) -> Added {
    let mut out = Added { added: 0, already: 0 };
    let folder = list.filter(|_| kind == Kind::Mp3 && !songs.is_empty()).and_then(|l| {
        let artist = crate::local::primary_artist(&songs[0].artists);
        let one = songs.iter().all(|s| crate::local::primary_artist(&s.artists) == artist);
        state.db.list_folder(&folder(state), &l, one.then_some(artist))
    });
    let folder = folder.as_ref().map(|f| f.to_string_lossy());
    for song in songs {
        if song.video_id.is_empty() || crate::local::off_youtube(&song.video_id) {
            continue;
        }
        let settled = state.db.download(&song.video_id, kind).filter(|d| match d.status.as_str() {
            "done" => {
                d.path.as_ref().is_some_and(|p| Path::new(p).is_file()) || state.db.promote_copy(d)
            }
            status => status != "failed",
        });
        if settled.is_some() {
            // Read again: its file may just have become another one.
            let d = state.db.download(&song.video_id, kind);
            match (d, &folder) {
                (Some(d), Some(f)) if state.db.want_copy(&d, f) => out.added += 1,
                _ => out.already += 1,
            }
        } else if state.db.queue_download(&song, kind, with_video, folder.as_deref()) {
            out.added += 1;
        }
    }
    if out.added > 0 {
        if let Some(me) = downloads() {
            me.wake[if kind == Kind::Offline { 0 } else { 1 }].notify_one();
        }
        changed(state);
    }
    out
}

/// A playlist's songs, downloaded because it downloads itself.
fn add_auto(state: &AppState, songs: Vec<SongItem>, id: &str) -> Added {
    // Edits name a playlist by its bare id; its card carries `VL` + id.
    let whole = id.starts_with("VL") || id.contains(':');
    let id = if whole { id.to_owned() } else { format!("VL{id}") };
    if let Err(e) = state.db.note_auto_list(&songs, &id) {
        tracing::warn!(error = %e, "download: its list was not kept");
    }
    queue(state, songs, Kind::Offline, false, None)
}

/// Queue whatever of a playlist isn't downloaded yet. Safe to call at any time, as often as wanted.
/// Turning the switch off, or taking a song out of the list, never deletes a file.
async fn sync_playlist(state: &Arc<AppState>, id: &str) {
    match crate::commands::playlist_songs(state, id).await {
        Ok(songs) => {
            let r = add_auto(state, songs, id);
            if r.added > 0 {
                tracing::info!(playlist = id, added = r.added, "auto-download: queued");
            }
        }
        Err(e) => tracing::warn!(playlist = id, error = %e, "auto-download: list not read"),
    }
}

/// Songs were added to a playlist: download them now if it is one that downloads itself.
pub fn playlist_changed(state: &Arc<AppState>, id: &str) {
    if state.db.auto_download_playlists().iter().any(|p| same_playlist(p, id)) {
        let (state, id) = (state.clone(), id.to_owned());
        tauri::async_runtime::spawn(async move { sync_playlist(&state, &id).await });
    }
}

/// A playlist page is `VL<id>`, the edit calls use the bare id.
fn same_playlist(a: &str, b: &str) -> bool {
    a.strip_prefix("VL").unwrap_or(a) == b.strip_prefix("VL").unwrap_or(b)
}

// --- one download -------------------------------------------------------------------------------

#[derive(Default)]
struct Made {
    path: String,
    video_path: Option<String>,
    loudness: Option<f64>,
    bytes: u64,
}

impl Made {
    fn delete(&self) {
        let _ = std::fs::remove_file(&self.path);
        if let Some(v) = &self.video_path {
            let _ = std::fs::remove_file(v);
        }
    }
}

struct Task<'a> {
    state: &'a Arc<AppState>,
    me: &'static Downloads,
    d: &'a Download,
    job: &'a Arc<Job>,
}

impl Task<'_> {
    async fn run(&self) -> Result<Made, Fail> {
        std::fs::create_dir_all(&self.me.tmp_dir)?;
        match self.d.kind {
            Kind::Offline => self.offline().await,
            Kind::Mp3 => self.mp3().await,
            Kind::Video => self.video().await,
        }
    }

    fn tmp(&self, name: &str) -> PathBuf {
        self.me.tmp_dir.join(format!("{}-{name}", self.d.seq))
    }

    fn clean_up(&self) {
        for name in ["audio", "video", "pcm.wav", "mp3"] {
            let _ = std::fs::remove_file(self.tmp(name));
        }
    }

    /// `part` (0 to 1) of the stretch from `from` to `to` percent.
    fn progress(&self, from: f64, to: f64, part: f64) {
        report(self.state, self.d, self.job, from + (to - from) * part.clamp(0.0, 1.0));
    }

    /// The sound, saved to `dest`. A refused URL is resolved again once: it was cached and died,
    /// or its client is one googlevideo turned down.
    async fn audio(&self, dest: &Path, best: bool, to: f64) -> Result<PlaybackData, Fail> {
        let song = &self.d.song;
        let mut last = Fail::Network;
        for _ in 0..2 {
            let data = match self.state.resolve_for_download(song, best).await {
                Ok(d) if d.live || player::is_hls(&d.stream_url) => return Err(Fail::Unavailable),
                Ok(d) => d,
                Err(e) => {
                    tracing::warn!(video_id = %song.video_id, error = %e, "download: no stream");
                    return Err(Fail::Unavailable);
                }
            };
            if data.stream_client == OFFLINE {
                return Ok(data);
            }
            let hear = |p| self.progress(0.0, to, p);
            match fetch(&data.stream_url, &data.headers, dest, &self.job.cancel, hear).await {
                Ok(_) => return Ok(data),
                Err(e @ (Fail::Cancelled | Fail::Disk)) => return Err(e),
                Err(e) => {
                    self.state.stream_refused(&song.video_id, &data.stream_client).await;
                    last = e;
                }
            }
        }
        Err(last)
    }

    async fn offline(&self) -> Result<Made, Fail> {
        let song = &self.d.song;
        let part = self.tmp("audio");
        let with_video = self.d.with_video && song.is_video && crate::state::native_video();
        let data = self.audio(&part, false, if with_video { 40.0 } else { 99.0 }).await?;
        std::fs::create_dir_all(&self.me.offline_dir)?;
        // The video id is YouTube's, but it names a file here: nothing but its own alphabet.
        let id: String = song.video_id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let dest = self.me.offline_dir.join(format!("{id}-{}.audio", self.d.seq));
        move_file(&part, &dest)?;
        let mut made = Made {
            path: dest.to_string_lossy().into_owned(),
            loudness: data.loudness_db,
            bytes: std::fs::metadata(&dest)?.len(),
            video_path: None,
        };
        if with_video {
            match self.companion(&id).await {
                Ok(v) => {
                    made.bytes += std::fs::metadata(&v).map_or(0, |m| m.len());
                    made.video_path = Some(v.to_string_lossy().into_owned());
                }
                Err(Fail::Cancelled) => {
                    made.delete();
                    return Err(Fail::Cancelled);
                }
                // The song is what was asked for; it plays with its cover.
                Err(e) => tracing::warn!(code = e.code(), "download: kept without its video"),
            }
        }
        Ok(made)
    }

    async fn companion(&self, id: &str) -> Result<PathBuf, Fail> {
        let disabled = self.state.disabled_clients();
        let url = self.state.orchestrator.resolve_video(&self.d.song.video_id, 720, &disabled);
        let url = url.await.ok_or(Fail::NoVideo)?;
        let part = self.tmp("video");
        let hear = |p| self.progress(40.0, 99.0, p);
        fetch(&url, &HashMap::new(), &part, &self.job.cancel, hear).await?;
        let dest = self.me.offline_dir.join(format!("{id}-{}.video", self.d.seq));
        move_file(&part, &dest)?;
        Ok(dest)
    }

    async fn mp3(&self) -> Result<Made, Fail> {
        let song = &self.d.song;
        let secs = crate::state::parse_duration_ms(song.duration.as_deref()) / 1000;
        if secs > MAX_SECS {
            return Err(Fail::TooLong);
        }
        let part = self.tmp("audio");
        let sound = async {
            let data = self.audio(&part, true, 30.0).await?;
            let source =
                if data.stream_client == OFFLINE { data.stream_url.into() } else { part.clone() };
            let (wav, body) = (self.tmp("pcm.wav"), self.tmp("mp3"));
            let (state, d, job) = (self.state.clone(), self.d.clone(), self.job.clone());
            tauri::async_runtime::spawn_blocking(move || {
                let hear = |p: f64| report(&state, &d, &job, 30.0 + 69.0 * p.clamp(0.0, 1.0));
                to_mp3(&source, &wav, &body, secs, &job.cancel, &hear)
            })
            .await
            .map_err(|e| Fail::Other(e.to_string()))?
        };
        // The tags are looked up meanwhile. They never fail, so an error is the sound's.
        let tags = async { Ok(crate::song_tags::of(self.state, song).await) };
        let ((), tags) = tokio::try_join!(sound, tags)?;
        let (target, body) = (self.destination(&tags, "mp3"), self.tmp("mp3"));
        let job = self.job.clone();
        tauri::async_runtime::spawn_blocking(move || {
            write_new(
                &target,
                |out| {
                    std::io::Write::write_all(out, &export::id3::build(&tags))?;
                    std::io::copy(&mut std::fs::File::open(&body)?, out)?;
                    Ok(())
                },
                &job.cancel,
            )
        })
        .await
        .map_err(|e| Fail::Other(e.to_string()))?
    }

    async fn video(&self) -> Result<Made, Fail> {
        let mut song = self.d.song.clone();
        // A song YouTube pairs with its music video exports that video.
        if !song.is_video {
            crate::state::prefer_version(&mut song, true);
        }
        let disabled = self.state.disabled_clients();
        let streams = self.state.orchestrator.resolve_video_file(&song.video_id, 1080, &disabled);
        let (video, audio) = (self.tmp("video"), self.tmp("audio"));
        let files = async {
            let streams = streams.await.ok_or(Fail::NoVideo)?;
            let none = HashMap::new();
            let hear = |p| self.progress(5.0, 90.0, p);
            // The sound is a twentieth of the picture: only the picture is worth following.
            tokio::try_join!(
                fetch(&streams.video, &none, &video, &self.job.cancel, hear),
                fetch(&streams.audio, &none, &audio, &self.job.cancel, |_| {}),
            )
        };
        let tags = async { Ok(crate::song_tags::of(self.state, &self.d.song).await) };
        let (_, tags) = tokio::try_join!(files, tags)?;

        let target = self.destination(&tags, "mp4");
        let (state, d, job) = (self.state.clone(), self.d.clone(), self.job.clone());
        tauri::async_runtime::spawn_blocking(move || {
            let mut video = std::fs::File::open(&video)?;
            let mut audio = std::fs::File::open(&audio)?;
            write_new(
                &target,
                |out| {
                    export::mp4::mux(&mut video, &mut audio, out, &tags, |p| {
                        report(&state, &d, &job, 90.0 + 9.0 * p);
                        !job.cancel.load(Ordering::Relaxed)
                    })
                },
                &job.cancel,
            )
        })
        .await
        .map_err(|e| Fail::Other(e.to_string()))?
    }

    fn destination(&self, tags: &export::id3::Tags, ext: &str) -> PathBuf {
        if let Some(list) = self.d.folder.as_ref().filter(|_| ext == "mp3") {
            return destination(Path::new(list), tags, ext, false);
        }
        let subfolders = self.state.db.get_setting(SUBFOLDERS_SETTING).as_deref() != Some("false");
        destination(&folder(self.state), tags, ext, subfolders)
    }
}

/// Emits only when the whole percentage moves.
fn report(state: &AppState, d: &Download, job: &Job, percent: f64) {
    let percent = percent as u8;
    if job.progress.swap(percent, Ordering::Relaxed) != percent {
        let _ = state.app.emit(
            "download-progress",
            serde_json::json!({ "videoId": d.video_id, "kind": d.kind, "progress": percent }),
        );
    }
}

/// Save `url` to `dest`: bounded ranges, several at once when it takes more than one.
async fn fetch(
    url: &str,
    headers: &HashMap<String, String>,
    dest: &Path,
    cancel: &AtomicBool,
    progress: impl Fn(f64),
) -> Result<u64, Fail> {
    drop(tokio::fs::File::create(dest).await?);
    let (got, total) = (AtomicU64::new(0), AtomicU64::new(0));
    let heard = |n: u64, of: Option<u64>| {
        let got = got.fetch_add(n, Ordering::Relaxed) + n;
        let of = of.unwrap_or_else(|| total.load(Ordering::Relaxed));
        if of > 0 {
            progress(got as f64 / of as f64);
        }
    };
    let get = Get { url, headers, dest, cancel, heard: &heard };
    let size = get.piece(0, CHUNK).await?;
    total.store(size, Ordering::Relaxed);
    futures_util::stream::iter((CHUNK..size).step_by(CHUNK as usize))
        .map(|at| get.piece(at, (at + CHUNK).min(size)))
        .buffer_unordered(FILE_REQUESTS)
        .try_for_each(|_| async { Ok(()) })
        .await?;
    Ok(size)
}

struct Get<'a, F> {
    url: &'a str,
    headers: &'a HashMap<String, String>,
    dest: &'a Path,
    cancel: &'a AtomicBool,
    /// Bytes that arrived, and of how many when only this piece knows.
    heard: &'a F,
}

impl<F: Fn(u64, Option<u64>)> Get<'_, F> {
    /// The bytes from `from` to `to`, each where it goes in the file. Gives the size of the whole.
    async fn piece(&self, from: u64, to: u64) -> Result<u64, Fail> {
        let mut file = tokio::fs::OpenOptions::new().write(true).open(self.dest).await?;
        file.seek(std::io::SeekFrom::Start(from)).await?;
        let (mut at, mut end, mut total, mut failures) = (from, to, None::<u64>, 0usize);
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Fail::Cancelled);
            }
            if at >= end {
                break;
            }
            if failures >= CHUNK_TRIES {
                return Err(Fail::Network);
            }
            if failures > 0 {
                tokio::time::sleep(Duration::from_millis(500 << failures)).await;
            }
            let _turn = REQUESTS.acquire().await;
            let mut req = crate::http::client()
                .get(self.url)
                .header("Range", format!("bytes={at}-{}", end - 1))
                .header("Accept-Encoding", "identity");
            for (k, v) in self.headers {
                req = req.header(k, v);
            }
            let Ok(Ok(resp)) = no_stall(req.send()).await else {
                failures += 1;
                continue;
            };
            let status = resp.status().as_u16();
            match status {
                206 => {
                    let range = resp.headers().get("Content-Range").and_then(|v| v.to_str().ok());
                    let len = range.and_then(|r| r.rsplit_once('/')).and_then(|r| r.1.parse().ok());
                    let len = len.ok_or_else(|| Fail::Other("range without a length".into()))?;
                    total = Some(len);
                    end = end.min(len);
                }
                // A host that ignores ranges (a podcast's own server) sends the whole file.
                200 if from == 0 => {
                    at = 0;
                    file.set_len(0).await?;
                    file.rewind().await?;
                    total = resp.content_length();
                    end = total.unwrap_or(u64::MAX);
                }
                429 | 500.. => {
                    failures += 1;
                    continue;
                }
                s => return Err(Fail::Other(format!("HTTP {s}"))),
            }
            let before = at;
            let mut body = resp.bytes_stream();
            let whole = loop {
                if self.cancel.load(Ordering::Relaxed) {
                    return Err(Fail::Cancelled);
                }
                match no_stall(body.next()).await {
                    Ok(Some(Ok(b))) => {
                        file.write_all(&b).await?;
                        at += b.len() as u64;
                        (self.heard)(b.len() as u64, total);
                    }
                    Ok(None) => break true,
                    _ => break false,
                }
            };
            if status == 200 && whole && total.is_none() {
                (total, end) = (Some(at), at);
            }
            failures = if at > before { usize::from(!whole) } else { failures + 1 };
        }
        file.flush().await?;
        total.filter(|_| at > 0).ok_or(Fail::Network)
    }
}

/// Turn a song into the frames of an MP3, as it was mastered. The encoder reads the sound while it is
/// still being decoded, so it takes as long as the slower of the two.
fn to_mp3(
    source: &Path,
    wav: &Path,
    body: &Path,
    secs: i64,
    cancel: &AtomicBool,
    hear: &(dyn Fn(f64) + Sync),
) -> Result<(), Fail> {
    let float = secs > 0 && secs <= FLOAT_MAX_SECS;
    // What an earlier try left would be read as this one's.
    let _ = std::fs::remove_file(wav);
    let (decoded, stop) = (AtomicBool::new(false), AtomicBool::new(false));
    let (sound, mp3) = std::thread::scope(|s| {
        let encoder = s.spawn(|| {
            give_way();
            let made = encode(wav, body, &decoded, |frames| {
                if secs > 0 {
                    hear(frames as f64 / (secs * 44_100) as f64);
                }
                !cancel.load(Ordering::Relaxed)
            });
            // Nobody is left to read what is still being decoded.
            stop.store(made.is_err(), Ordering::Relaxed);
            made
        });
        let opts = player::DecodeOptions {
            filters: "",
            float,
            max_secs: Some(MAX_SECS as f64),
            progress: &mut |_| {},
        };
        let sound =
            player::decode_file(&source.to_string_lossy(), wav, &HashMap::new(), &stop, opts);
        decoded.store(true, Ordering::Release);
        (sound, encoder.join())
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(Fail::Cancelled);
    }
    let mp3 = mp3.unwrap_or_else(|_| Err(anyhow::anyhow!("the encoder panicked")));
    match (sound, mp3) {
        (Ok(()), Ok(())) => Ok(()),
        (_, Err(e)) => Err(file_or_other(e)),
        (Err(e), Ok(())) => Err(Fail::Other(e.to_string())),
    }
}

fn encode(
    wav: &Path,
    body: &Path,
    decoded: &AtomicBool,
    progress: impl FnMut(u64) -> bool,
) -> anyhow::Result<()> {
    let file = loop {
        let over = decoded.load(Ordering::Acquire);
        match std::fs::File::open(wav) {
            Ok(f) => break f,
            Err(e) if over => return Err(e.into()),
            Err(_) => std::thread::sleep(FOLLOW),
        }
    };
    let wav = std::io::BufReader::with_capacity(1 << 18, Follow { file, decoded });
    let mut out = std::io::BufWriter::new(std::fs::File::create(body)?);
    export::mp3::encode_from(export::wav::WavReader::growing(wav)?, &mut out, progress)?;
    Ok(std::io::Write::flush(&mut out)?)
}

const FOLLOW: Duration = Duration::from_millis(5);

/// A file another thread is writing: at its end this waits for more, until `decoded`.
struct Follow<'a> {
    file: std::fs::File,
    decoded: &'a AtomicBool,
}

impl std::io::Read for Follow<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            // Asked before reading: what is written after this and before the read still counts.
            let over = self.decoded.load(Ordering::Acquire);
            let n = self.file.read(buf)?;
            if n > 0 || over || buf.is_empty() {
                return Ok(n);
            }
            std::thread::sleep(FOLLOW);
        }
    }
}

impl std::io::Seek for Follow<'_> {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

/// Let everything else on the computer, the music first, go before this thread.
fn give_way() {
    #[cfg(windows)]
    // SAFETY: the pseudo handle of the current thread, which needs no closing.
    unsafe {
        use windows::Win32::System::Threading as t;
        let _ = t::SetThreadPriority(t::GetCurrentThread(), t::THREAD_PRIORITY_BELOW_NORMAL);
    }
    #[cfg(target_os = "linux")]
    // SAFETY: a plain call; on Linux 0 is the calling thread alone.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 5);
    }
}

fn file_or_other(e: anyhow::Error) -> Fail {
    match e.downcast::<std::io::Error>() {
        Ok(io) => io.into(),
        Err(e) => Fail::Other(format!("{e:#}")),
    }
}

/// Write a file under a temporary name beside `target`, then give it its own. A name already taken
/// by something else gets a number, so nobody's file is ever overwritten.
fn write_new(
    target: &Path,
    fill: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> anyhow::Result<()>,
    cancel: &AtomicBool,
) -> Result<Made, Fail> {
    use std::io::Write;
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = part_of(target);
    let mut out = std::io::BufWriter::new(std::fs::File::create(&part)?);
    let filled = fill(&mut out).and_then(|()| Ok(out.flush()?));
    drop(out);
    if let Err(e) = filled {
        let _ = std::fs::remove_file(&part);
        if cancel.load(Ordering::Relaxed) {
            return Err(Fail::Cancelled);
        }
        return Err(file_or_other(e));
    }
    let bytes = std::fs::metadata(&part)?.len();
    let _turn = NAMING.lock().unwrap();
    let dest = free_name(target);
    std::fs::rename(&part, &dest)?;
    Ok(Made { path: dest.to_string_lossy().into_owned(), bytes, ..Default::default() })
}

/// Held from choosing a free name to taking it: two songs can want the same one at once.
static NAMING: Mutex<()> = Mutex::new(());

fn part_of(target: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    target.with_extension(format!("{}.aura-part", NEXT.fetch_add(1, Ordering::Relaxed)))
}

fn free_name(target: &Path) -> PathBuf {
    if !target.exists() {
        return target.to_owned();
    }
    let stem = target.file_stem().unwrap_or_default().to_string_lossy();
    let ext = target.extension().unwrap_or_default().to_string_lossy();
    (2..)
        .map(|n| target.with_file_name(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| target.to_owned())
}

/// Across drives too: the user's data folder can be a junction to another disk.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

/// A folder that holds folders is an artist's, or the user's own: no album goes in it.
fn is_shelf(path: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(path) else { return false };
    entries.flatten().any(|e| e.path().is_dir())
}

/// `Artist/Album/Artist - Title.mp3`, and `Videos/Artist - Title.mp4`.
fn destination(root: &Path, tags: &export::id3::Tags, ext: &str, subfolders: bool) -> PathBuf {
    let artist = tags.artist.as_deref().unwrap_or_default();
    let name = match safe_name(artist) {
        Some(a) => format!("{a} - {}", tags.title),
        None => tags.title.clone(),
    };
    let mut dir = root.to_owned();
    if ext == "mp4" {
        dir.push(VIDEOS);
    } else if subfolders {
        let owner = tags.album_artist.as_deref().unwrap_or(crate::local::primary_artist(artist));
        dir.extend(safe_name(owner));
        dir.extend(tags.album.as_deref().and_then(safe_name));
    }
    // Not `set_extension`: it would eat the end of "Vol. 2".
    dir.join(format!("{}.{ext}", safe_name(&name).unwrap_or_else(|| "Aura".into())))
}

/// Where a song of the user's own cloud goes: in `list`, the folder of its album, or with the songs
/// downloaded on their own. Also the folder they are all in.
pub(crate) fn own_place(
    state: &AppState,
    t: &LocalTrack,
    ext: &str,
    list: Option<&str>,
) -> (PathBuf, PathBuf) {
    let (root, tags) = (folder(state), own_tags(t));
    if let Some(list) = list.map(Path::new) {
        // The one chosen when it was asked for may not be the one of now.
        let root =
            if list.starts_with(&root) { root } else { list.parent().unwrap_or(list).into() };
        return (root, destination(list, &tags, ext, false));
    }
    let subfolders = state.db.get_setting(SUBFOLDERS_SETTING).as_deref() != Some("false");
    let target = destination(&root, &tags, ext, subfolders);
    (root, target)
}

/// What names a file, from what is known of it.
fn own_tags(t: &LocalTrack) -> export::id3::Tags {
    let known = |s: &str| (!s.trim().is_empty() && s != UNKNOWN_ARTIST).then(|| s.to_owned());
    export::id3::Tags {
        title: t.title.clone(),
        artist: known(&t.artist),
        album_artist: t.album_artist.as_deref().and_then(known),
        album: known(&t.album),
        ..Default::default()
    }
}

/// The folder of an album of the user's own cloud, by the rules of any other album's.
pub(crate) fn own_album_folder(
    state: &AppState,
    id: &str,
    songs: &[LocalTrack],
) -> Option<PathBuf> {
    let first = songs.first()?;
    let by = |t: &LocalTrack| {
        let tags = own_tags(t);
        let artist = tags.artist.as_deref().map(|a| crate::local::primary_artist(a).to_owned());
        tags.album_artist.or(artist)
    };
    let artist = by(first).filter(|a| songs.iter().all(|t| by(t).as_ref() == Some(a)));
    let list = List { id: id.to_owned(), title: own_tags(first).album?, thumbnail: None };
    state.db.list_folder(&folder(state), &list, artist.as_deref())
}

/// Move a finished file to `target`, or to the name after it when something else has that one. False
/// with it when the very same file was there already.
pub(crate) fn take_place(from: &Path, target: &Path) -> std::io::Result<(PathBuf, bool)> {
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if same_file(from, target)? {
        std::fs::remove_file(from)?;
        return Ok((target.to_owned(), false));
    }
    // Another drive takes its time: under a name nobody reads until it is whole.
    let part = part_of(target);
    if let Err(e) = move_file(from, &part) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    let _turn = NAMING.lock().unwrap();
    let dest = free_name(target);
    if let Err(e) = std::fs::rename(&part, &dest) {
        let _ = move_file(&part, from);
        return Err(e);
    }
    Ok((dest, true))
}

fn same_file(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let Ok(there) = std::fs::metadata(b) else { return Ok(false) };
    if !there.is_file() || there.len() != std::fs::metadata(a)?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

/// A name every file system takes. `None` when nothing is left of it.
fn safe_name(s: &str) -> Option<String> {
    let swapped: String = s
        .chars()
        .map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    let words = swapped.split_whitespace().collect::<Vec<_>>().join(" ");
    // Windows drops trailing dots and spaces by itself, and then can't find the file.
    let mut name: String = words.chars().take(110).collect();
    name.truncate(name.trim_end_matches(['.', ' ']).len());
    let name = name.trim_start().to_owned();
    if name.is_empty() {
        return None;
    }
    let stem = name.split('.').next().unwrap_or_default().trim().to_ascii_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL");
    Some(if reserved || numbered("COM") || numbered("LPT") { format!("_{name}") } else { name })
}

// --- commands -----------------------------------------------------------------------------------

type St<'a> = tauri::State<'a, Arc<AppState>>;

#[tauri::command]
pub async fn downloads_list(state: St<'_>) -> Result<Vec<Download>, String> {
    let mut list = state.db.downloads();
    if let Some(me) = downloads() {
        let jobs = me.jobs.lock().unwrap();
        for d in &mut list {
            d.progress = jobs.get(&d.seq).map_or(0, |j| j.progress.load(Ordering::Relaxed));
        }
    }
    // A file the user deleted or moved is no longer a download.
    list.retain_mut(|d| {
        let gone = d.status == "done" && d.path.as_ref().is_none_or(|p| !Path::new(p).is_file());
        if gone && state.db.promote_copy(d) {
            d.path = state.db.download(&d.video_id, d.kind).and_then(|d| d.path);
            return true;
        }
        if gone && d.path.as_ref().is_some_and(|p| drive_is_there(Path::new(p))) {
            state.db.forget_download(d.seq);
        }
        !gone
    });
    Ok(list)
}

/// An unplugged USB drive takes its files with it, but only until it is back.
fn drive_is_there(path: &Path) -> bool {
    path.parent().is_some_and(Path::is_dir)
}

#[tauri::command]
pub async fn downloads_add(
    state: St<'_>,
    songs: Vec<SongItem>,
    kind: Kind,
    with_video: Option<bool>,
    list: Option<List>,
) -> Result<Added, String> {
    Ok(add(&state, songs, kind, with_video.unwrap_or(false), list))
}

/// The files a removal deletes, or `None` for a download that is not this profile's to remove. One
/// lent to a guest that would not play can leave their list, and its file still stays.
fn deletable(d: &Download) -> Option<Vec<&String>> {
    match d.borrowed {
        true if d.status == "done" => None,
        true => Some(Vec::new()),
        false => Some([&d.path, &d.video_path].into_iter().flatten().collect()),
    }
}

/// Cancel what is on its way and delete what is done, the exported file included.
#[tauri::command]
pub async fn downloads_remove(state: St<'_>, targets: Vec<Target>) -> Result<(), String> {
    for t in &targets {
        let Some(d) = state.db.download(&t.video_id, t.kind) else { continue };
        let Some(files) = deletable(&d) else { continue };
        if let Some(job) = downloads().and_then(|m| m.jobs.lock().unwrap().get(&d.seq).cloned()) {
            job.cancel.store(true, Ordering::Relaxed);
        }
        let copies = if t.kind == Kind::Mp3 { state.db.take_copies(&d.video_id) } else { vec![] };
        for path in files.into_iter().chain(&copies) {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    changed(&state);
                    return Err(e.to_string());
                }
                _ => {}
            }
        }
        state.db.forget_download(d.seq);
    }
    changed(&state);
    if targets.iter().any(|t| t.kind == Kind::Mp3) {
        add_to_library(&state);
    }
    Ok(())
}

#[tauri::command]
pub async fn downloads_retry(state: St<'_>, targets: Vec<Target>) -> Result<(), String> {
    for t in &targets {
        if let Some(d) = state.db.download(&t.video_id, t.kind).filter(|d| d.status == "failed") {
            state.db.requeue_download(Some(d.seq));
        }
    }
    if let Some(me) = downloads() {
        me.wake.iter().for_each(Notify::notify_one);
    }
    changed(&state);
    Ok(())
}

/// The folder exports go to.
#[tauri::command]
pub async fn download_folder(state: St<'_>) -> Result<String, String> {
    Ok(folder(&state).to_string_lossy().into_owned())
}

/// Open the export folder.
#[tauri::command]
pub async fn open_download_folder(state: St<'_>) -> Result<(), String> {
    let folder = folder(&state);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    crate::lastfm::open_path(&folder)
}

/// Open an exported file with the system's own player, or the folder it is in.
#[tauri::command]
pub async fn open_download(
    state: St<'_>,
    video_id: String,
    kind: Kind,
    in_folder: bool,
) -> Result<(), String> {
    let path = state.db.downloaded_file(&video_id, kind).ok_or("The file is gone")?;
    let path = Path::new(&path);
    if in_folder {
        crate::lastfm::open_path(path.parent().unwrap_or(path))
    } else {
        crate::lastfm::open_path(path)
    }
}

/// A song was liked, or its like taken back. A like downloads the song a few seconds later, which
/// is time enough to undo a slip.
#[tauri::command]
pub async fn download_liked(state: St<'_>, song: SongItem, liked: bool) -> Result<(), String> {
    let Some(me) = downloads() else { return Ok(()) };
    let id = song.video_id.clone();
    if !liked {
        me.liked.lock().unwrap().remove(&id);
        return Ok(());
    }
    if state.db.get_setting(ON_LIKE_SETTING).as_deref() == Some("false")
        || !me.liked.lock().unwrap().insert(id.clone())
    {
        return Ok(());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        if me.liked.lock().unwrap().remove(&id) {
            add(&state, vec![song], Kind::Offline, false, None);
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn auto_download_playlists(state: St<'_>) -> Result<Vec<String>, String> {
    Ok(state.db.auto_download_playlists())
}

/// Keep a playlist downloaded, songs added later included.
#[tauri::command]
pub async fn set_auto_download_playlist(state: St<'_>, id: String, on: bool) -> Result<(), String> {
    state.db.set_auto_download_playlist(&id, on);
    if on {
        let state = state.inner().clone();
        tauri::async_runtime::spawn(async move { sync_playlist(&state, &id).await });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cloud song goes where an MP3 of it would, as the file it is.
    #[test]
    fn a_cloud_song_gets_the_place_and_name_of_any_download() {
        let t = LocalTrack {
            title: "Uno: dos".into(),
            artist: "Ana & Luis".into(),
            album: "Primero".into(),
            album_artist: Some("Ana".into()),
            ..blank()
        };
        let at = |t: &LocalTrack, ext, sub| destination(Path::new("/m"), &own_tags(t), ext, sub);
        let whole = Path::new("/m/Ana/Primero/Ana & Luis - Uno_ dos.flac");
        assert_eq!(at(&t, "flac", true), whole);
        assert_eq!(at(&t, "flac", false), Path::new("/m/Ana & Luis - Uno_ dos.flac"));
        let bare = LocalTrack { title: "pista 1".into(), artist: UNKNOWN_ARTIST.into(), ..blank() };
        assert_eq!(at(&bare, "mp3", true), Path::new("/m/pista 1.mp3"));
    }

    fn blank() -> LocalTrack {
        LocalTrack {
            path: "cloud:1".into(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            album_key: String::new(),
            album_artist: None,
            track_no: 0,
            disc_no: 0,
            duration_secs: 0,
            cover: None,
            mtime: 0,
            facts: crate::db::Facts::default(),
        }
    }

    #[test]
    fn a_file_takes_its_place_and_nobody_elses() {
        let dir = std::env::temp_dir().join(format!("aura-place-{}", std::process::id()));
        let (from, target) = (dir.join("from"), dir.join("Ana/Uno/Ana - Uno.flac"));
        let bring = |what: &[u8]| {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&from, what).unwrap();
            let at = take_place(&from, &target).unwrap();
            assert!(!from.exists());
            at
        };
        assert_eq!(bring(b"one"), (target.clone(), true));
        assert_eq!(bring(b"one"), (target.clone(), false), "the very same file is not there twice");
        let (second, mine) = bring(b"two");
        assert!(mine && second.ends_with("Ana - Uno (2).flac"));
        assert_eq!(std::fs::read(&target).unwrap(), b"one");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn db() -> Db {
        Db::open(Path::new(":memory:")).unwrap()
    }

    fn song(id: &str) -> SongItem {
        SongItem { video_id: id.into(), title: "T".into(), ..Default::default() }
    }

    fn made(path: &Path) -> Made {
        Made {
            path: path.to_string_lossy().into_owned(),
            loudness: Some(-3.5),
            ..Default::default()
        }
    }

    #[test]
    fn each_lane_takes_its_own_downloads_in_the_order_they_were_asked_for() {
        let db = db();
        db.queue_download(&song("a"), Kind::Mp3, false, None);
        db.queue_download(&song("b"), Kind::Offline, true, None);
        db.queue_download(&song("c"), Kind::Video, false, None);
        let next = |lane| db.claim_download(lane).map(|d| (d.video_id, d.kind));
        assert_eq!(next(Lane::Export), Some(("a".into(), Kind::Mp3)));
        assert_eq!(next(Lane::Export), Some(("c".into(), Kind::Video)));
        assert_eq!(next(Lane::Export), None);
        assert!(db.claim_download(Lane::Offline).unwrap().with_video);
        assert!(!db.has_queued_downloads(Lane::Offline));
        // The app closed with all three running: they start over.
        db.requeue_download(None);
        assert!(db.has_queued_downloads(Lane::Offline) && db.has_queued_downloads(Lane::Export));
    }

    /// Cancelled while the file was being written, and asked for again straight away: the first
    /// job must not mark the second one done.
    #[test]
    fn a_cancelled_job_cannot_finish_the_one_that_replaced_it() {
        let db = db();
        db.queue_download(&song("a"), Kind::Offline, false, None);
        let first = db.claim_download(Lane::Offline).unwrap();
        db.forget_download(first.seq);
        db.queue_download(&song("a"), Kind::Offline, false, None);
        assert!(!db.finish_download(first.seq, &made(Path::new("/x"))));
        assert_eq!(db.download("a", Kind::Offline).unwrap().status, "queued");
    }

    #[test]
    fn playback_uses_a_copy_only_while_the_file_is_there() {
        let db = db();
        let file = std::env::temp_dir().join(format!("aura-dl-{}.audio", std::process::id()));
        std::fs::write(&file, b"x").unwrap();
        db.queue_download(&song("a"), Kind::Offline, false, None);
        assert!(offline_copy(&db, "a").is_none(), "still queued");
        let d = db.claim_download(Lane::Offline).unwrap();
        assert!(db.finish_download(d.seq, &made(&file)));
        let copy = offline_copy(&db, "a").unwrap();
        assert_eq!((copy.stream_client.as_str(), copy.loudness_db), (OFFLINE, Some(-3.5)));
        db.distrust_offline_copy("a");
        assert!(offline_copy(&db, "a").is_none(), "a file that would not play");
        db.requeue_download(Some(d.seq));
        assert!(db.finish_download(d.seq, &made(&file)));
        std::fs::remove_file(&file).unwrap();
        assert!(offline_copy(&db, "a").is_none(), "deleted by the user");
    }

    #[test]
    fn a_guest_plays_the_owners_files_and_can_never_delete_them() {
        let (owner, guest) = (db(), db());
        let file = std::env::temp_dir().join(format!("aura-lent-{}.audio", std::process::id()));
        std::fs::write(&file, b"x").unwrap();
        let liked = SongItem {
            rating: Some(innertube::Rating::Like),
            added_by: Some("Owner".into()),
            ..song("a")
        };
        for (s, kind) in [(&liked, Kind::Offline), (&song("a"), Kind::Mp3)] {
            owner.queue_download(s, kind, false, None);
            let lane = if kind == Kind::Offline { Lane::Offline } else { Lane::Export };
            let seq = owner.claim_download(lane).unwrap().seq;
            assert!(owner.finish_download(seq, &made(&file)));
        }
        owner.queue_download(&song("b"), Kind::Offline, false, None);
        owner.lend_downloads(&guest).unwrap();

        assert_eq!(guest.downloads().len(), 2, "not the one still on its way");
        assert_eq!(offline_copy(&guest, "a").unwrap().loudness_db, Some(-3.5));
        assert!(exported_copy(&guest, "a").is_some());
        let lent = guest.download("a", Kind::Offline).unwrap();
        assert_eq!((lent.song.rating, lent.song.added_by.as_deref()), (None, None));
        assert!(deletable(&lent).is_none());

        // One that would not play, waiting to be downloaded again: still the owner's file.
        guest.distrust_offline_copy("a");
        guest.requeue_download(Some(lent.seq));
        let again = guest.claim_download(Lane::Offline).unwrap();
        assert_eq!(deletable(&again), Some(vec![]));
        // Until it is, and then the new file is the guest's.
        assert!(guest.finish_download(again.seq, &made(Path::new("/guest/a.audio"))));
        let theirs = guest.download("a", Kind::Offline).unwrap();
        assert_eq!(deletable(&theirs), Some(vec![&"/guest/a.audio".to_owned()]));

        assert!(offline_copy(&owner, "a").is_some());
        assert!(!owner.download("a", Kind::Offline).unwrap().borrowed);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_guest_who_comes_back_is_lent_what_the_owner_has_now() {
        let (owner, guest) = (db(), db());
        let at = |n: &str| {
            let file = std::env::temp_dir().join(format!("aura-again-{n}-{}", std::process::id()));
            std::fs::write(&file, b"x").unwrap();
            file
        };
        let (lent, own) = (at("lent"), at("own"));
        let download = |db: &Db, id: &str, file: &Path| {
            db.queue_download(&song(id), Kind::Offline, false, None);
            let seq = db.claim_download(Lane::Offline).unwrap().seq;
            assert!(db.finish_download(seq, &made(file)));
        };
        download(&owner, "gone", &lent);
        owner.lend_downloads(&guest).unwrap();
        download(&guest, "own", &own);
        download(&guest, "same", &lent);
        guest.queue_download(&song("waiting"), Kind::Offline, false, None);

        owner.conn().execute("DELETE FROM downloads", []).unwrap();
        for id in ["own", "same", "waiting"] {
            download(&owner, id, &lent);
        }
        owner.lend_downloads(&guest).unwrap();
        let borrowed = |id: &str| guest.download(id, Kind::Offline).map(|d| d.borrowed);
        assert_eq!(borrowed("gone"), None);
        assert_eq!(borrowed("own"), Some(false));
        assert_eq!(borrowed("same"), Some(true));
        assert_eq!(borrowed("waiting"), Some(true));
        std::fs::remove_file(&lent).unwrap();
        std::fs::remove_file(&own).unwrap();
    }

    #[test]
    fn a_playlist_downloads_itself_under_either_form_of_its_id() {
        let db = db();
        db.set_auto_download_playlist("VLPL1", true);
        db.set_auto_download_playlist("VLPL1", true);
        assert_eq!(db.auto_download_playlists(), ["VLPL1"]);
        assert!(same_playlist("VLPL1", "PL1") && !same_playlist("VLPL1", "PL2"));
        db.set_auto_download_playlist("VLPL1", false);
        assert!(db.auto_download_playlists().is_empty());
    }

    #[test]
    fn names_are_ones_windows_accepts() {
        assert_eq!(safe_name("AC/DC: Back?  in\tBlack").as_deref(), Some("AC_DC_ Back_ in_Black"));
        assert_eq!(safe_name("Vol. 2...").as_deref(), Some("Vol. 2"));
        assert_eq!(safe_name(" .. "), None);
        assert_eq!(safe_name("con").as_deref(), Some("_con"));
        assert_eq!(safe_name("COM1.live").as_deref(), Some("_COM1.live"));
        assert_eq!(safe_name("Común").as_deref(), Some("Común"));
        assert_eq!(safe_name(&"ñ".repeat(300)).unwrap().chars().count(), 110);
    }

    #[test]
    fn files_are_sorted_by_artist_and_album() {
        let tags = export::id3::Tags {
            title: "Vol. 2".into(),
            artist: Some("A feat. B".into()),
            album: Some("C/D".into()),
            ..Default::default()
        };
        let root = Path::new("r");
        let at = |ext, sub| destination(root, &tags, ext, sub);
        assert_eq!(at("mp3", true), root.join("A").join("C_D").join("A feat. B - Vol. 2.mp3"));
        assert_eq!(at("mp3", false), root.join("A feat. B - Vol. 2.mp3"));
        assert_eq!(at("mp4", true), root.join("Videos").join("A feat. B - Vol. 2.mp4"));
    }

    #[test]
    fn a_list_keeps_its_folder_and_never_shares_it() {
        let db = db();
        let root = std::env::temp_dir().join(format!("aura-lists-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Queen").join("Jazz")).unwrap();
        std::fs::create_dir_all(root.join("Hot Space")).unwrap();
        let name = |id: &str, title: &str, artist| {
            let list = List { id: id.into(), title: title.into(), thumbnail: None };
            let path = db.list_folder(&root, &list, artist).unwrap();
            assert_eq!(path.parent(), Some(root.as_path()));
            path.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(name("a1", "Greatest Hits", Some("Queen")), "Greatest Hits");
        assert_eq!(name("a2", "GREATEST hits", Some("ABBA")), "GREATEST hits (ABBA)");
        assert_eq!(name("a3", "Greatest Hits", Some("ABBA")), "Greatest Hits (2)");
        assert_eq!(name("a1", "Greatest Hits", Some("Queen")), "Greatest Hits", "asked again");
        assert_eq!(name("VLp1", "Fiesta: 80/90?", None), "Fiesta_ 80_90_");
        assert_eq!(name("p1", "Renamed", None), "Fiesta_ 80_90_");
        assert_eq!(name("a4", "Queen", Some("Queen")), "Queen (Queen)", "the artist's folder");
        assert_eq!(name("a5", "Hot Space", None), "Hot Space", "from before a reinstall");
        assert_eq!(name("p2", "videos", None), "videos (2)");
        assert_eq!(name("p3", "...", None), "p3");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_song_in_two_lists_has_a_file_in_both_folders() {
        let db = db();
        let root = std::env::temp_dir().join(format!("aura-copies-{}", std::process::id()));
        let (one, two) = (root.join("One"), root.join("Two"));
        std::fs::create_dir_all(&one).unwrap();
        let (file, to) = (one.join("A - T.mp3"), two.to_string_lossy().into_owned());
        std::fs::write(&file, b"song").unwrap();
        let now = || db.download("a", Kind::Mp3).unwrap();

        db.queue_download(&song("a"), Kind::Mp3, false, one.to_str());
        assert!(!db.want_copy(&now(), one.to_str().unwrap()));
        assert!(db.want_copy(&now(), &to));
        assert!(!db.want_copy(&now(), &to), "asked for twice");
        assert!(db.pending_copies().is_empty(), "nothing to copy yet");
        let d = db.claim_download(Lane::Export).unwrap();
        db.finish_download(d.seq, &made(&file));
        assert!(!db.want_copy(&now(), one.to_str().unwrap()));
        let (id, folder, from) = db.pending_copies().remove(0);
        let copy = copy_into(Path::new(&from), Path::new(&folder)).unwrap();
        assert_eq!(copy_into(Path::new(&from), Path::new(&folder)).unwrap(), copy);
        assert!(db.copy_made(&id, &folder, Some(&copy)));
        assert!(!db.want_copy(&now(), &to) && db.pending_copies().is_empty());

        // Another song under the same name is not taken for this one.
        std::fs::write(&copy, b"else").unwrap();
        assert_eq!(copy_into(&file, &two).unwrap(), two.join("A - T (2).mp3"));

        std::fs::remove_dir_all(&one).unwrap();
        assert!(db.promote_copy(&now()));
        assert_eq!(now().path.as_deref(), copy.to_str());
        assert!(db.download_copies().is_empty() && !db.promote_copy(&now()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("aura-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let go = AtomicBool::new(false);
        let put = || {
            let made = write_new(
                &dir.join("Vol. 2.mp3"),
                |o| Ok(std::io::Write::write_all(o, b"x")?),
                &go,
            );
            PathBuf::from(made.unwrap().path).file_name().unwrap().to_owned()
        };
        assert_eq!((put(), put()), ("Vol. 2.mp3".into(), "Vol. 2 (2).mp3".into()));
        // A failed write leaves nothing behind.
        assert!(write_new(&dir.join("z.mp3"), |_| anyhow::bail!("no"), &go).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_long_list_starts_fast_and_then_takes_its_time() {
        let (mut started, now) = (VecDeque::new(), Instant::now());
        assert!((0..BURST).all(|_| pace(&mut started, now).is_zero()));
        assert_eq!(pace(&mut started, now), PACE);
        assert!(pace(&mut started, now + PACE * BURST as u32).is_zero());
    }

    /// The whole way from YouTube to an MP3 and an MP4 on disk, against the real thing:
    /// `AURA_LIVE_VIDEO=<id> cargo test -p aura-app --lib live_export -- --ignored --nocapture`.
    /// The files stay in the temp folder to be looked at.
    #[tokio::test]
    #[ignore = "downloads from YouTube"]
    async fn live_export() {
        let id = std::env::var("AURA_LIVE_VIDEO").unwrap_or_else(|_| "dQw4w9WgXcQ".into());
        let it = innertube::InnerTube::new(Default::default(), None).unwrap();
        it.set_visitor_data(it.fetch_visitor_data().await.ok());
        let clients = innertube::Clients::bundled();
        let client = clients.get("VISIONOS").unwrap();
        let resp = it.player(client, &id, None, None, None).await.unwrap();
        println!("status {}", resp.playability_status.status);
        let sd = resp.streaming_data.unwrap();
        let (v, a) = innertube::find_mp4_formats(&sd, 1080).unwrap();
        let best = innertube::find_format(&sd, innertube::AudioQuality::High).unwrap();
        println!("video {} audio {} best {}", v.itag, a.itag, best.itag);

        let dir = std::env::temp_dir().join("aura-live");
        std::fs::create_dir_all(&dir).unwrap();
        let headers = HashMap::from([("User-Agent".to_owned(), client.user_agent.clone())]);
        let go = AtomicBool::new(false);
        for (f, name) in [(v, "v"), (a, "a"), (best, "best")] {
            let at = std::time::Instant::now();
            let url = f.direct_url().unwrap();
            let n = fetch(url, &headers, &dir.join(name), &go, |_| {}).await.unwrap();
            println!("{name}: {n} bytes in {:?}", at.elapsed());
        }
        let web = clients.get("WEB").unwrap();
        println!("notes: {:?}", it.release_notes(web, &id).await);
        let mut video = std::fs::File::open(dir.join("v")).unwrap();
        let mut audio = std::fs::File::open(dir.join("a")).unwrap();
        let mut out = std::fs::File::create(dir.join("out.mp4")).unwrap();
        let meta = export::id3::Tags { title: "Título".into(), ..Default::default() };
        export::mp4::mux(&mut video, &mut audio, &mut out, &meta, |_| true).unwrap();

        let (wav, body) = (dir.join("pcm.wav"), dir.join("body"));
        let at = std::time::Instant::now();
        to_mp3(&dir.join("best"), &wav, &body, 214, &go, &|_| {}).unwrap();
        println!("converted in {:?}", at.elapsed());
        let tags = export::id3::Tags {
            title: "Título".into(),
            artist: Some("Artista".into()),
            lyrics: Some("uno\ndos".into()),
            synced_lyrics: vec![(0, "uno".into()), (1500, "dos".into())],
            track: Some((3, Some(12))),
            year: Some(1987),
            ..Default::default()
        };
        let at = std::time::Instant::now();
        let made = write_new(
            &dir.join("out.mp3"),
            |o| {
                std::io::Write::write_all(o, &export::id3::build(&tags))?;
                std::io::copy(&mut std::fs::File::open(&body)?, o)?;
                Ok(())
            },
            &go,
        );
        println!("{} in {:?}", made.unwrap().path, at.elapsed());
    }
}
