//! What music is in the clouds: walk the folders the user chose, and read each song's tags without
//! downloading the song.
//!
//! Incremental, by size and date: a file that didn't change keeps what was read last time. A folder
//! that can't be listed keeps its songs, because "no answer" is not "gone"; only a folder that was
//! listed to the end says a file was deleted.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use lofty::config::ParseOptions;
use lofty::file::TaggedFile;
use lofty::probe::Probe;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{Semaphore, SemaphorePermit};

use super::rclone::{direct, Lease, RcError, Rclone, Serve, Use};
use super::{song_id, Accounts};
use crate::db::{CloudTrack, Db};

const AUDIO: [&str; 15] = [
    "mp3", "flac", "m4a", "m4b", "aac", "ogg", "oga", "opus", "wav", "mka", "aiff", "aif", "ape",
    "wv", "wma",
];
/// Only so that a walk ends some day: a cloud of two terabytes is under half of it.
const MAX_FOLDERS: usize = 200_000;
const MAX_FILES: usize = 1_000_000;
const MAX_DEPTH: usize = 12;
const PARALLEL: usize = 8;
/// Songs read before they are stored, and in a row without an answer before the cloud is taken to
/// be out of reach.
const BATCH: usize = 24;
/// Songs found before they are stored.
const STORE: usize = 500;
/// The most one file's tags may cost: a header and a large embedded cover.
const TAG_BUDGET: u64 = 8 * 1024 * 1024;
const COVER_LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub folders: usize,
    pub songs: usize,
    pub read: usize,
    /// 0 while the folders are still being listed.
    pub to_read: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub size: i64,
    pub modified: String,
}

pub async fn list(lease: &Lease, remote: &str, path: &str) -> Result<Vec<Entry>, RcError> {
    let body = json!({ "fs": format!("{remote}:"), "remote": path, "opt": { "noMimeType": true } });
    let v = lease.rc.call("operations/list", body).await?;
    let entries = v.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
    let text = |e: &Value, k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    Ok(entries
        .iter()
        .map(|e| Entry {
            name: text(e, "Name"),
            path: text(e, "Path"),
            dir: e.get("IsDir").and_then(Value::as_bool).unwrap_or(false),
            size: e.get("Size").and_then(Value::as_i64).unwrap_or(-1),
            modified: text(e, "ModTime"),
        })
        .filter(|e| !e.name.is_empty())
        .collect())
}

fn split_ext(name: &str) -> (String, String) {
    match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_lowercase(), ext.to_lowercase()),
        None => (name.to_lowercase(), String::new()),
    }
}

fn is_audio(name: &str) -> bool {
    // "._Song.mp3" is macOS's note about the song, not the song.
    !name.starts_with("._") && AUDIO.contains(&split_ext(name).1.as_str())
}

/// The folder's own picture.
fn cover_of(entries: &[Entry]) -> Option<&Entry> {
    entries
        .iter()
        .filter(|e| !e.dir && (1..=COVER_LIMIT as i64).contains(&e.size))
        .filter_map(|e| Some((crate::folder_art::rank(&e.name)?, e)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, e)| e)
}

pub fn within(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The chosen folders without the ones inside another of them, which would be walked twice.
pub fn outermost(folders: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in folders {
        if !folders.iter().any(|o| o != f && within(f, o)) && !out.contains(f) {
            out.push(f.clone());
        }
    }
    out
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// What a run is asked to do.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    /// Look through the folders for what is new and what is gone.
    pub walk: bool,
    /// How many songs to read the tags of.
    pub limit: usize,
}

impl Plan {
    pub const ALL: Plan = Plan { walk: true, limit: usize::MAX };
}

/// How many cloud files are read at once. While a cloud song is being fetched to be heard, reading
/// one takes several places.
static PLACES: Semaphore = Semaphore::const_new(PARALLEL);
static HEARD: Mutex<Option<Instant>> = Mutex::new(None);
const HEARING: Duration = Duration::from_secs(10);

/// A cloud song is being fetched to be heard: it goes before the tags of the others.
pub fn make_way() {
    *HEARD.lock().unwrap() = Some(Instant::now());
}

pub fn hearing() -> bool {
    HEARD.lock().unwrap().is_some_and(|at| at.elapsed() < HEARING)
}

async fn place() -> Option<SemaphorePermit<'static>> {
    PLACES.acquire_many(if hearing() { PARALLEL as u32 / 2 } else { 1 }).await.ok()
}

/// The picture in each folder, by cloud and folder. `None`: it has none.
type Pictures = Mutex<HashMap<(String, String), Option<Entry>>>;

struct Walked {
    files: Vec<Entry>,
    /// By folder, of all that were listed.
    covers: HashMap<String, Option<Entry>>,
    failed: Option<RcError>,
}

async fn walk(
    lease: &Lease,
    remote: &str,
    folder: &str,
    mut seen: impl FnMut(usize, &[Entry]),
) -> Walked {
    let mut w = Walked { files: Vec::new(), covers: HashMap::new(), failed: None };
    let mut queue = VecDeque::from([(folder.to_owned(), 0)]);
    let mut folders = 0;
    while !queue.is_empty() && folders < MAX_FOLDERS && w.files.len() < MAX_FILES {
        let wave: Vec<_> = queue.drain(..queue.len().min(PARALLEL)).collect();
        let mut asks = Vec::new();
        for (dir, _) in &wave {
            asks.push(list(lease, remote, dir));
        }
        let answers = futures_util::future::join_all(asks).await;
        for (answer, (dir, depth)) in answers.into_iter().zip(&wave) {
            folders += 1;
            let entries = match answer {
                Ok(entries) => entries,
                Err(e) => {
                    w.failed = Some(e);
                    continue;
                }
            };
            w.covers.insert(dir.clone(), cover_of(&entries).cloned());
            for e in entries {
                if e.dir {
                    if *depth < MAX_DEPTH {
                        queue.push_back((e.path, depth + 1));
                    }
                } else if is_audio(&e.name) && e.size != 0 {
                    w.files.push(e);
                }
            }
        }
        seen(folders, &w.files);
    }
    if !queue.is_empty() {
        // Cut short by a limit: what was not reached is not gone.
        w.failed = Some(RcError::default());
    }
    w
}

/// Bring the library up to date: read the songs left from the last run, walk the folders if asked
/// to, and read what was found. Answers whether every folder was walked, and the first failure's
/// code, after doing all it could.
pub async fn run(
    db: &Db,
    rclone: &Rclone,
    accounts: &Accounts,
    covers_dir: &Path,
    plan: Plan,
    progress: impl Fn(Progress),
) -> (bool, Result<(), &'static str>) {
    let lease = match rclone.lease().await {
        Ok(lease) => lease,
        Err(e) => return (false, Err(super::login::classify(&e))),
    };
    let mut p = Progress::default();
    let pictures = Pictures::default();
    // The songs somebody already sees by their file names come before looking for more.
    let mut read = Ok(());
    if !plan.walk || db.count_cloud_tracks().1 > 0 {
        read = read_all(db, rclone, &lease, &pictures, covers_dir, plan.limit, &mut p, &progress)
            .await;
    }
    if !plan.walk {
        return (false, read);
    }
    let walked = walk_all(db, &lease, accounts, &pictures, covers_dir, &mut p, &progress).await;
    if read.is_ok() {
        read = read_all(db, rclone, &lease, &pictures, covers_dir, plan.limit, &mut p, &progress)
            .await;
    }
    (walked.is_ok(), walked.and(read))
}

async fn walk_all(
    db: &Db,
    lease: &Lease,
    accounts: &Accounts,
    pictures: &Pictures,
    covers_dir: &Path,
    p: &mut Progress,
    progress: &impl Fn(Progress),
) -> Result<(), &'static str> {
    let mut failed = None;
    (p.read, p.to_read) = (0, 0);
    for (remote, account) in accounts {
        let chosen = outermost(&account.folders);
        let known: HashMap<String, (String, String)> =
            db.cloud_files(remote).into_iter().map(|f| (f.id, (f.path, f.fingerprint))).collect();
        let mut gone: HashSet<&str> = known
            .iter()
            .filter(|(_, (path, _))| !chosen.iter().any(|c| within(path, c)))
            .map(|(id, _)| id.as_str())
            .collect();
        for folder in &chosen {
            let before = (p.folders, p.songs);
            let mut seen = HashSet::new();
            let mut stored = 0;
            // What is new goes in as it is found: a big cloud takes long to walk, and it can be
            // browsed and played meanwhile.
            let mut store = |files: &[Entry]| {
                let mut fresh = Vec::new();
                for f in &files[stored..] {
                    let id = song_id(remote, &f.path);
                    let fingerprint = format!("{}:{}", f.size, f.modified);
                    if known.get(&id).map(|(_, had)| had) != Some(&fingerprint) {
                        let pseudo = PathBuf::from(format!("{remote}/{}", f.path));
                        fresh.push(CloudTrack {
                            remote: remote.clone(),
                            file: f.path.clone(),
                            size: f.size,
                            fingerprint,
                            tagged: false,
                            track: crate::local::track_of(None, &pseudo, &id, 0, covers_dir),
                        });
                    }
                    seen.insert(id);
                }
                stored = files.len();
                if !fresh.is_empty() {
                    db.put_cloud_tracks(&fresh);
                }
            };
            let mut waiting = 0;
            let w = walk(lease, remote, folder, |folders, files| {
                p.folders = before.0 + folders;
                p.songs = before.1 + files.len();
                progress(p.clone());
                if files.len() - waiting >= STORE {
                    waiting = files.len();
                    store(files);
                }
            })
            .await;
            store(&w.files);
            let found = w.covers.into_iter().map(|(dir, e)| ((remote.clone(), dir), e));
            pictures.lock().unwrap().extend(found);
            match w.failed {
                Some(e) => failed = failed.or(Some(super::login::classify(&e))),
                None => gone.extend(
                    known
                        .iter()
                        .filter(|(id, (path, _))| within(path, folder) && !seen.contains(*id))
                        .map(|(id, _)| id.as_str()),
                ),
            }
        }
        db.delete_cloud_tracks(&gone.into_iter().map(str::to_owned).collect::<Vec<_>>());
    }

    failed.map_or(Ok(()), Err)
}

/// One song of each folder first, so that every album has its picture soon; then the rest as they
/// are laid out.
fn folders_first(pending: Vec<CloudTrack>) -> Vec<CloudTrack> {
    let mut met = HashSet::new();
    let (mut first, rest): (Vec<_>, Vec<_>) = pending
        .into_iter()
        .partition(|t| !t.tagged && met.insert((t.remote.clone(), parent(&t.file).to_owned())));
    first.extend(rest);
    first
}

/// Read the tags of what is known by its file name alone, at most `limit` songs. What doesn't
/// answer waits for the next run.
#[allow(clippy::too_many_arguments)]
async fn read_all(
    db: &Db,
    rclone: &Rclone,
    lease: &Lease,
    pictures: &Pictures,
    covers_dir: &Path,
    limit: usize,
    p: &mut Progress,
    progress: &impl Fn(Progress),
) -> Result<(), &'static str> {
    let mut pending = folders_first(db.untagged_cloud_tracks(crate::local::SCAN_VERSION));
    pending.truncate(limit);
    (p.read, p.to_read) = (0, pending.len());
    progress(p.clone());
    let mut serves: HashMap<String, Serve> = HashMap::new();
    for t in &pending {
        if !serves.contains_key(&t.remote) {
            let serve = rclone.serve(lease, &t.remote, Use::Tags).await.map_err(|e| {
                tracing::warn!("cloud: the file server did not start");
                super::login::classify(&e)
            })?;
            serves.insert(t.remote.clone(), serve);
        }
    }
    let jobs = pending.into_iter().map(|t| {
        let (serve, old) = (serves[&t.remote].clone(), t.track.album_key.clone());
        async move { (old, read_one(t, serve, lease, pictures, covers_dir.to_owned()).await) }
    });
    let mut reading = futures_util::stream::iter(jobs).buffer_unordered(PARALLEL);
    let mut done: Vec<(String, CloudTrack)> = Vec::new();
    let (mut unanswered, mut in_a_row) = (0, 0);
    let keep = |done: &mut Vec<(String, CloudTrack)>| {
        let done = std::mem::take(done);
        let tracks: Vec<CloudTrack> = done.iter().map(|(_, t)| t.clone()).collect();
        if !tracks.is_empty() {
            db.put_cloud_tracks(&tracks);
        }
        for (old, t) in done.iter().filter(|(_, t)| names_folder(t)) {
            db.cloud_album_known(old, &t.track);
        }
    };
    let mut kept = Instant::now();
    while let Some((old, read)) = reading.next().await {
        match read {
            Some(t) => {
                in_a_row = 0;
                done.push((old, t));
            }
            None => {
                unanswered += 1;
                in_a_row += 1;
            }
        }
        p.read += 1;
        progress(p.clone());
        if done.len() >= BATCH || kept.elapsed() > Duration::from_secs(3) {
            keep(&mut done);
            kept = Instant::now();
        }
        // That many are the connection, not broken files.
        if in_a_row >= BATCH {
            break;
        }
    }
    keep(&mut done);
    if unanswered > 0 {
        tracing::info!(unanswered, of = p.read, "cloud: songs that could not be read");
    }
    if in_a_row > 0 && in_a_row >= BATCH.min(p.to_read) {
        return Err("offline");
    }
    Ok(())
}

/// Read one song now. Answers whether there is anything new to show.
pub async fn read_song(db: &Db, rclone: &Rclone, id: &str, covers_dir: &Path) -> bool {
    let Some(t) = db.cloud_track(id).filter(|t| !t.tagged || t.track.facts.gain.is_none()) else {
        return false;
    };
    let Ok(lease) = rclone.lease().await else { return false };
    let Ok(serve) = rclone.serve(&lease, &t.remote, Use::Tags).await else { return false };
    let (tagged, old) = (t.tagged, t.track.album_key.clone());
    let pictures = Pictures::default();
    let Some(read) = read_one(t, serve, &lease, &pictures, covers_dir.to_owned()).await else {
        return false;
    };
    db.put_cloud_tracks(std::slice::from_ref(&read));
    if names_folder(&read) {
        db.cloud_album_known(&old, &read.track);
    }
    !tagged
}

/// Whether the folder this song is in is its album's: "1997 - OK Computer" for "OK Computer". Its
/// neighbours are then of that album too, before anyone has read them.
fn names_folder(t: &CloudTrack) -> bool {
    let dir = parent(&t.file);
    let folder = crate::own::fold(dir.rsplit('/').next().unwrap_or_default());
    let album = crate::own::fold(&t.track.album);
    t.track.cover.is_some() && album.len() > 2 && folder.contains(&album)
}

/// One song with its tags, or `None` when it couldn't be read this time.
async fn read_one(
    t: CloudTrack,
    serve: Serve,
    lease: &Lease,
    pictures: &Pictures,
    covers_dir: PathBuf,
) -> Option<CloudTrack> {
    let _place = place().await;
    let (url, auth, size) = (serve.url(&t.file), serve.authorization(), t.size);
    let runtime = tokio::runtime::Handle::current();
    let mut done = t;
    let covers = covers_dir.clone();
    let mut done = tauri::async_runtime::spawn_blocking(move || {
        let tags = read_tags(|| RangeReader::new(runtime.clone(), &url, &auth, size))?;
        let pseudo = PathBuf::from(format!("{}/{}", done.remote, done.file));
        done.track = crate::local::track_of(tags.as_ref(), &pseudo, &done.track.path, 0, &covers);
        done.tagged = true;
        Some(done)
    })
    .await
    .ok()??;
    if done.track.cover.is_none() {
        if let Some(cover) = picture_beside(&done, lease, pictures).await {
            let key = &done.track.album_key;
            done.track.cover = folder_cover(&serve, &cover, key, &covers_dir).await;
        }
    }
    Some(done)
}

/// The picture in the song's folder, which is listed for it when this run didn't walk it.
async fn picture_beside(t: &CloudTrack, lease: &Lease, pictures: &Pictures) -> Option<Entry> {
    let at = (t.remote.clone(), parent(&t.file).to_owned());
    if let Some(known) = pictures.lock().unwrap().get(&at) {
        return known.clone();
    }
    let found = cover_of(&list(lease, &at.0, &at.1).await.ok()?).cloned();
    pictures.lock().unwrap().insert(at, found.clone());
    found
}

async fn folder_cover(serve: &Serve, cover: &Entry, key: &str, dir: &Path) -> Option<String> {
    let ext = match split_ext(&cover.name).1.as_str() {
        "png" => "png",
        "webp" => "webp",
        _ => "jpg",
    };
    let out = dir.join(format!("{key}.{ext}"));
    if !out.is_file() {
        let res = direct()
            .get(serve.url(&cover.path))
            .header("authorization", serve.authorization())
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        let bytes = res.bytes().await.ok()?;
        if bytes.is_empty() || bytes.len() as u64 > COVER_LIMIT {
            return None;
        }
        std::fs::create_dir_all(dir).ok()?;
        std::fs::write(&out, bytes).ok()?;
    }
    Some(out.to_string_lossy().into_owned())
}

/// `None`: not read, ask again next time. `Some(None)`: read, and it has no tags Aura can use.
fn read_tags(open: impl Fn() -> RangeReader) -> Option<Option<TaggedFile>> {
    // The length first; a format that hides it at the far end of the song is asked for its tags
    // alone rather than downloaded for it (mpv finds the length out when it plays).
    for properties in [true, false] {
        let mut reader = open();
        let options = ParseOptions::new().read_properties(properties);
        let tags = Probe::new(io::BufReader::with_capacity(16 * 1024, &mut reader))
            .options(options)
            .guess_file_type()
            .ok()
            .and_then(|p| p.read().ok());
        if reader.failed {
            return None;
        }
        if tags.is_some() || !reader.over {
            return Some(tags);
        }
    }
    Some(None)
}

/// A cloud file as something to read and seek in, fetching only the pieces that are looked at.
struct RangeReader {
    runtime: tokio::runtime::Handle,
    url: String,
    auth: String,
    size: u64,
    at: u64,
    blocks: HashMap<u64, Vec<u8>>,
    /// Blocks asked for in a row, doubling while the reader goes straight on.
    run: u64,
    next: u64,
    fetched: u64,
    over: bool,
    failed: bool,
}

const BLOCK: u64 = 64 * 1024;
/// Blocks in the first ask.
const HEAD: u64 = 4;

impl RangeReader {
    fn new(runtime: tokio::runtime::Handle, url: &str, auth: &str, size: i64) -> Self {
        RangeReader {
            runtime,
            url: url.to_owned(),
            auth: auth.to_owned(),
            size: size.max(0) as u64,
            at: 0,
            blocks: HashMap::new(),
            run: 1,
            next: 0,
            fetched: 0,
            over: false,
            failed: false,
        }
    }

    /// An MP3 that begins with its tags is also looked at from its end, for the ones of the
    /// nineties: half the waiting for nothing new.
    fn old_tags_only(&self, block: u64) -> bool {
        let head = self.blocks.get(&0);
        block == (self.size - 1) / BLOCK
            && block != self.next
            && head.is_some_and(|b| b.starts_with(b"ID3"))
    }

    fn fetch(&mut self, block: u64) -> io::Result<()> {
        // Every ask is a wait: the first brings the whole header, and often the picture in it.
        self.run = match block {
            0 => HEAD,
            _ if block == self.next => (self.run * 2).min(16),
            _ => 1,
        };
        let start = block * BLOCK;
        let end = (start + self.run * BLOCK).min(self.size);
        if self.fetched + (end - start) > TAG_BUDGET {
            self.over = true;
            return Err(io::Error::other("over budget"));
        }
        let request = direct()
            .get(&self.url)
            .header("authorization", &self.auth)
            .header("range", format!("bytes={start}-{}", end - 1))
            .timeout(Duration::from_secs(60));
        let bytes = self.runtime.block_on(async {
            let res = request.send().await.ok()?;
            if res.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                return None;
            }
            res.bytes().await.ok()
        });
        let Some(bytes) = bytes.filter(|b| b.len() as u64 == end - start) else {
            self.failed = true;
            return Err(io::Error::other("range not served"));
        };
        self.fetched += bytes.len() as u64;
        for (i, piece) in bytes.chunks(BLOCK as usize).enumerate() {
            self.blocks.insert(block + i as u64, piece.to_vec());
        }
        self.next = end.div_ceil(BLOCK);
        Ok(())
    }
}

impl Read for RangeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let block = self.at / BLOCK;
        if !self.blocks.contains_key(&block) {
            if self.old_tags_only(block) {
                let n = buf.len().min((self.size - self.at) as usize);
                buf[..n].fill(0);
                self.at += n as u64;
                return Ok(n);
            }
            self.fetch(block)?;
        }
        let piece = &self.blocks[&block][(self.at % BLOCK) as usize..];
        let n = piece.len().min(buf.len());
        buf[..n].copy_from_slice(&piece[..n]);
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for RangeReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.size.checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, size: i64) -> Entry {
        Entry { name: name.into(), path: name.into(), dir: false, size, modified: String::new() }
    }

    #[test]
    fn nested_folders_are_walked_once() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(outermost(&f(&["Music", "Music/Rock", "Musicals"])), ["Music", "Musicals"]);
        assert_eq!(outermost(&f(&["", "Music"])), [""]);
        assert!(within("Music/a.mp3", "Music") && !within("Musicals/a.mp3", "Music"));
    }

    #[test]
    fn songs_and_covers_by_name() {
        assert!(is_audio("A.MP3") && is_audio("b.flac"));
        assert!(!is_audio("notes.txt") && !is_audio("._A.mp3") && !is_audio("mp3"));
        let all = [entry("back.jpg", 9), entry("Front.png", 9), entry("cover.jpg", 9)];
        assert_eq!(cover_of(&all).unwrap().name, "cover.jpg");
        assert!(cover_of(&[entry("cover.jpg", 9_000_000)]).is_none());
    }

    fn song(file: &str, album: &str, cover: Option<&str>, tagged: bool) -> CloudTrack {
        let mut track = crate::local::track_of(None, Path::new(file), file, 0, Path::new(""));
        track.album = album.into();
        track.cover = cover.map(str::to_owned);
        CloudTrack {
            remote: "r".into(),
            file: file.into(),
            size: 1,
            fingerprint: String::new(),
            tagged,
            track,
        }
    }

    #[test]
    fn every_folder_has_one_song_read_before_any_has_two() {
        let song = |f: &str, tagged| song(f, "", None, tagged);
        let all =
            vec![song("a/1", false), song("a/2", false), song("b/1", false), song("c/1", true)];
        let order: Vec<_> = folders_first(all).into_iter().map(|t| t.file).collect();
        assert_eq!(order, ["a/1", "b/1", "a/2", "c/1"]);
    }

    #[test]
    fn only_a_folder_named_after_the_album_lends_its_picture() {
        let lends = |file, album, cover| names_folder(&song(file, album, cover, true));
        assert!(lends("Música/1997 - OK Computer/1.mp3", "Ok computer", Some("c")));
        assert!(!lends("Música/1997 - OK Computer/1.mp3", "Ok computer", None));
        assert!(!lends("Música/1.mp3", "OK Computer", Some("c")));
    }

    #[test]
    fn a_song_waiting_for_its_tags_takes_the_album_of_its_folder() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let (one, two) = (song("A/1.mp3", "A", None, false), song("A/2.mp3", "A", None, false));
        db.put_cloud_tracks(&[one.clone(), two.clone()]);
        let mut read = one;
        read.tagged = true;
        read.track.album = "Abbey Road".into();
        read.track.album_key = "real".into();
        read.track.cover = Some("c.jpg".into());
        db.put_cloud_tracks(&[read.clone()]);
        db.cloud_album_known(&two.track.album_key, &read.track);
        let songs = db.cloud_tracks(Some("real"));
        assert_eq!(songs.len(), 2);
        assert!(songs.iter().all(|t| t.cover.as_deref() == Some("c.jpg")));
        assert_eq!(db.count_cloud_tracks(), (2, 1), "still to be read itself");
    }
}
