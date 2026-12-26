//! What music is in the clouds: walk the folders the user chose, and read each song's tags without
//! downloading the song.
//!
//! Incremental, by size and date: a file that didn't change keeps what was read last time. A folder
//! that can't be listed keeps its songs, because "no answer" is not "gone"; only a folder that was
//! listed to the end says a file was deleted.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use lofty::config::ParseOptions;
use lofty::file::TaggedFile;
use lofty::probe::Probe;
use serde::Serialize;
use serde_json::{json, Value};

use super::rclone::{direct, Lease, RcError, Rclone, Serve};
use super::{song_id, Accounts};
use crate::db::{CloudTrack, Db};

const AUDIO: [&str; 15] = [
    "mp3", "flac", "m4a", "m4b", "aac", "ogg", "oga", "opus", "wav", "mka", "aiff", "aif", "ape",
    "wv", "wma",
];
const COVERS: [&str; 6] = ["cover", "folder", "front", "album", "albumart", "albumartlarge"];
/// Only so that a walk ends some day: a cloud of two terabytes is under half of it.
const MAX_FOLDERS: usize = 200_000;
const MAX_FILES: usize = 1_000_000;
const MAX_DEPTH: usize = 12;
const PARALLEL: usize = 4;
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

/// The folder's own picture, by the names people and players give it.
fn cover_of(entries: &[Entry]) -> Option<&Entry> {
    entries
        .iter()
        .filter(|e| !e.dir && (1..=COVER_LIMIT as i64).contains(&e.size))
        .filter_map(|e| {
            let (stem, ext) = split_ext(&e.name);
            let rank = COVERS.iter().position(|c| *c == stem)?;
            matches!(ext.as_str(), "jpg" | "jpeg" | "png").then_some((rank, e))
        })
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

struct Walked {
    files: Vec<Entry>,
    /// By folder.
    covers: HashMap<String, Entry>,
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
            if let Some(c) = cover_of(&entries) {
                w.covers.insert(dir.clone(), c.clone());
            }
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

/// Bring the library up to date. At most `limit` songs have their tags read; the rest wait for the
/// next run under their file names. Answers the first failure's code, after doing all it could.
pub async fn run(
    db: &Db,
    rclone: &Rclone,
    accounts: &Accounts,
    covers_dir: &Path,
    limit: usize,
    progress: impl Fn(Progress),
) -> Result<(), &'static str> {
    let lease = rclone.lease().await.map_err(|e| super::login::classify(&e))?;
    let mut failed = None;
    let mut p = Progress::default();
    let mut covers: HashMap<(String, String), Entry> = HashMap::new();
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
            let w = walk(&lease, remote, folder, |folders, files| {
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
            covers.extend(w.covers.into_iter().map(|(dir, e)| ((remote.clone(), dir), e)));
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

    let mut pending = db.untagged_cloud_tracks(crate::local::SCAN_VERSION);
    pending.truncate(limit);
    p.to_read = pending.len();
    progress(p.clone());
    let covers = &covers;
    for batch in pending.chunks(BATCH) {
        let mut serves: HashMap<&str, Serve> = HashMap::new();
        for t in batch {
            if !serves.contains_key(t.remote.as_str()) {
                match rclone.serve(&lease, &t.remote).await {
                    Ok(s) => serves.insert(&t.remote, s),
                    Err(e) => return Err(super::login::classify(&e)),
                };
            }
        }
        let mut jobs = Vec::new();
        for t in batch {
            let serve = serves[t.remote.as_str()].clone();
            let cover = covers.get(&(t.remote.clone(), parent(&t.file).to_owned())).cloned();
            jobs.push(read_one(t.clone(), serve, cover, covers_dir.to_owned()));
        }
        let read: Vec<Option<CloudTrack>> =
            futures_util::stream::iter(jobs).buffer_unordered(PARALLEL).collect().await;
        let done: Vec<_> = read.into_iter().flatten().collect();
        // A whole batch without an answer is the connection, not twenty-four broken files.
        if done.is_empty() {
            return Err(failed.unwrap_or("offline"));
        }
        db.put_cloud_tracks(&done);
        p.read += batch.len();
        progress(p.clone());
    }
    failed.map_or(Ok(()), Err)
}

/// One song with its tags, or `None` when it couldn't be read this time.
async fn read_one(
    t: CloudTrack,
    serve: Serve,
    cover: Option<Entry>,
    covers_dir: PathBuf,
) -> Option<CloudTrack> {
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
    if let (None, Some(cover)) = (&done.track.cover, cover) {
        done.track.cover = folder_cover(&serve, &cover, &done.track.album_key, &covers_dir).await;
    }
    Some(done)
}

async fn folder_cover(serve: &Serve, cover: &Entry, key: &str, dir: &Path) -> Option<String> {
    let ext = if split_ext(&cover.name).1 == "png" { "png" } else { "jpg" };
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

    fn fetch(&mut self, block: u64) -> io::Result<()> {
        self.run = if block == self.next && block != 0 { (self.run * 2).min(8) } else { 1 };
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
}
