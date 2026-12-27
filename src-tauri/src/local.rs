//! Local music: scan folders on disk, read tags, and hand mpv a file path instead of a stream URL.
//!
//! Everything local rides the surfaces that already exist. A file is a `SongItem` whose `video_id`
//! is `LOCAL:<absolute path>`, an album is a `BrowseItem` with id `LOCALALBUM:<key>`, and both are
//! intercepted before anything YouTube-shaped runs: `AppState::resolve` for playback,
//! `commands::get_album` for the album page. So queueing, gapless, shuffle, media keys, Shortcuts,
//! and drag-and-drop work on local music without knowing it exists — and work offline, because
//! nothing on this path touches the network. What the web adds to it is in `local_web.rs`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use innertube::models::metadata::ArtistRun;
use innertube::{AlbumPage, SongItem};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{Accessor, ItemKey};

use crate::db::{Db, Facts, LocalTrack};

/// A local file's synthetic videoId: this prefix + the absolute path.
pub const SONG_PREFIX: &str = "LOCAL:";
/// A local album's synthetic browseId: this prefix + `LocalTrack::album_key`.
pub const ALBUM_PREFIX: &str = "LOCALALBUM:";
/// A local artist's synthetic browseId: this prefix + the artist name exactly as tagged. No key or
/// digest — the name is the id, so the page finds its tracks by matching it back.
pub const ARTIST_PREFIX: &str = "LOCALARTIST:";
/// Where the folder list lives (JSON array of absolute paths).
const FOLDERS_SETTING: &str = "local_folders";
/// Bumped whenever `read_track` starts producing different titles, artists or album keys. The scan
/// normally trusts stored rows whose file hasn't changed; after a bump it re-reads everything once,
/// so a library isn't left half-parsed by the old rules and half by the new ones.
///
/// Kept per row, so a re-read that is interrupted goes on from where it was.
pub const SCAN_VERSION: i64 = 8;

/// Extensions we pick up. Playback itself is mpv, which decodes far more than this — the list is
/// only about what a music folder plausibly holds, so a scan doesn't try to probe every stray file.
/// The system offers Aura for the same ones: installer-hooks.nsh, tauri.linux.conf.json and
/// tauri.macos.conf.json (`every_system_offers_the_formats_we_play` compares them).
const AUDIO_EXT: [&str; 17] = [
    "mp3", "flac", "m4a", "m4b", "aac", "ogg", "oga", "opus", "wav", "wma", "aiff", "aif", "ape",
    "wv", "mka", "dsf", "dff",
];

/// What an untagged file's artist reads as. Shared so the scrobbler can refuse to send it: a
/// Last.fm profile full of "Unknown artist" is worse than a gap.
pub const UNKNOWN_ARTIST: &str = "Unknown artist";

/// How deep a folder tree is walked. Music/Artist/Album/Disc 1 is four; ten is room to spare
/// without letting a symlink cycle spin forever.
const MAX_DEPTH: usize = 10;

pub fn is_local_song(video_id: &str) -> bool {
    video_id.starts_with(SONG_PREFIX)
}

/// Whether YouTube knows nothing of this id: a file on this computer, a radio station on air, or a
/// podcast episode.
pub fn off_youtube(video_id: &str) -> bool {
    is_local_song(video_id)
        || crate::discover::live_radio::is_station(video_id)
        || crate::podcast::is_url_id(video_id)
}

/// The file behind a local videoId, or `None` when this isn't one.
pub fn song_path(video_id: &str) -> Option<&str> {
    video_id.strip_prefix(SONG_PREFIX)
}

// --- folders ------------------------------------------------------------------------------------

pub fn folders(db: &Db) -> Vec<String> {
    db.get_setting(FOLDERS_SETTING)
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
}

fn set_folders(db: &Db, folders: &[String]) {
    db.set_setting(
        FOLDERS_SETTING,
        &serde_json::to_string(folders).unwrap_or_else(|_| "[]".into()),
    );
}

/// Add a folder (no-op if it's already watched, or nested inside one that is). Nesting is compared
/// by path component, not by string prefix — `\` separators and a trailing slash both make the
/// textual version wrong, and a missed nesting means every file in it is scanned twice.
pub fn add_folder(db: &Db, path: String) {
    let mut list = folders(db);
    let new = Path::new(&path).to_path_buf();
    if list.iter().any(|f| new.starts_with(f)) {
        return;
    }
    // A new parent supersedes the children already in the list.
    list.retain(|f| !Path::new(f).starts_with(&new));
    list.push(path);
    set_folders(db, &list);
}

pub fn remove_folder(db: &Db, path: &str) {
    let mut list = folders(db);
    list.retain(|f| f != path);
    set_folders(db, &list);
}

// --- what is left out --------------------------------------------------------------------------

const EXCLUDED_SETTING: &str = "local_excluded";
const SHORTEST_SETTING: &str = "local_shortest";
/// The longest a song can be asked to last to be in the library, in seconds.
pub const MOST_SHORT: i64 = 180;

/// Folders inside the watched ones whose files are not music of the user's.
pub fn excluded(db: &Db) -> Vec<String> {
    let saved = db.get_setting(EXCLUDED_SETTING);
    saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn exclude(db: &Db, path: &str, out: bool) {
    let mut list = excluded(db);
    list.retain(|f| f != path && !(out && Path::new(f).starts_with(path)));
    if out {
        list.push(path.to_owned());
    }
    db.set_setting(EXCLUDED_SETTING, &serde_json::to_string(&list).unwrap_or_default());
}

/// Songs under this many seconds are left out: ringtones, voice notes, game sounds. 0 is none.
pub fn shortest(db: &Db) -> i64 {
    let saved = db.get_setting(SHORTEST_SETTING).and_then(|s| s.parse().ok());
    saved.map_or(0, |s: i64| s.clamp(0, MOST_SHORT))
}

pub fn set_shortest(db: &Db, secs: i64) {
    db.set_setting(SHORTEST_SETTING, &secs.clamp(0, MOST_SHORT).to_string());
}

/// Whether a watched folder can be read right now. A drive that is unplugged takes its folder with
/// it, or on Linux leaves an empty one where it was mounted; its music is out of reach, not gone.
pub fn is_online(folder: &str) -> bool {
    std::fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_some())
}

/// Whether this file is out of reach with the whole folder it is in, rather than deleted.
pub fn is_out_of_reach(db: &Db, path: &str) -> bool {
    folders(db).iter().any(|f| Path::new(path).starts_with(f) && !is_online(f))
}

// --- scanning -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// Songs seen in the folders so far.
    pub found: usize,
    pub read: usize,
    /// 0 while the folders are still being listed.
    pub to_read: usize,
}

/// Songs written at once. What was read is on screen, and safe if Aura is closed, this often.
const BATCH: usize = 400;
const BATCH_TIME: Duration = Duration::from_secs(2);
/// An empty folder that held this many songs is a drive that isn't there.
const MANY: usize = 20;

struct Found {
    path: String,
    mtime: i64,
}

/// Re-read the watched folders into the library. Files whose mtime hasn't moved keep their stored
/// tags, so a rescan of an unchanged collection is a stat() per file. Answers the paths that are
/// gone. `only` is the one place to look in; `stop` ends it early, and what was read by then stays.
///
/// Blocking (disk IO + tag parsing) — call it from `spawn_blocking`.
pub fn scan(
    db: &Db,
    covers_dir: &Path,
    only: Option<&Path>,
    stop: &(dyn Fn() -> bool + Sync),
    progress: &dyn Fn(Progress),
) -> Vec<String> {
    let known = db.local_mtimes(SCAN_VERSION);
    // A download in the folders of two playlists is one song.
    let copies = db.download_copies();
    let left_out: Vec<PathBuf> = excluded(db).into_iter().map(PathBuf::from).collect();
    let mut w = Walk { stop, left_out: left_out.clone(), ..Default::default() };
    let mut found: HashSet<String> = HashSet::new();
    let mut fresh: Vec<Found> = Vec::new();
    let watched = folders(db);
    // The songs of a folder that is not watched any more go before anything is looked for.
    let watches = |p: &str| {
        let p = Path::new(p);
        watched.iter().any(|f| p.starts_with(f)) && !left_out.iter().any(|f| p.starts_with(f))
    };
    let mut gone: Vec<String> = known.keys().filter(|p| !watches(p)).cloned().collect();
    db.delete_local_tracks(&gone);
    let places = match only {
        Some(at) if watches(&at.to_string_lossy()) => vec![at.to_string_lossy().into_owned()],
        _ => watched.clone(),
    };
    for folder in &places {
        let before = found.len();
        w.dir(Path::new(folder), 0, &mut |file, mtime| {
            let path = file.to_string_lossy().to_string();
            if copies.contains(&path) || !found.insert(path.clone()) {
                return;
            }
            if found.len() % 500 == 0 {
                progress(Progress { found: found.len(), ..Default::default() });
            }
            if known.get(&path) != Some(&(mtime, true)) {
                fresh.push(Found { path, mtime });
            }
        });
        if found.len() == before && !is_online(folder) {
            let had = known.keys().filter(|p| Path::new(p).starts_with(folder)).count();
            if had >= MANY || !Path::new(folder).is_dir() {
                w.unread.push(PathBuf::from(folder));
            }
        }
    }
    if stop() {
        return gone;
    }

    // Before the reading, which can take long: a file that moved is not there twice meanwhile.
    let within = |p: &str, dirs: &[PathBuf]| dirs.iter().any(|dir| Path::new(p).starts_with(dir));
    let looked: Vec<PathBuf> = places.iter().map(PathBuf::from).collect();
    let left = known.keys().filter(|p| {
        !found.contains(*p) && watches(p) && within(p, &looked) && !within(p, &w.unread)
    });
    let left: Vec<String> = left.cloned().collect();
    db.delete_local_tracks(&left);
    gone.extend(left);
    read_all(db, covers_dir, &fresh, found.len(), stop, progress);
    gone
}

/// Read the tags of `fresh`, several files at once, and store them a batch at a time: a per-file
/// INSERT is a per-file fsync, and one for everything would lose hours of a first scan.
fn read_all(
    db: &Db,
    covers_dir: &Path,
    fresh: &[Found],
    found: usize,
    stop: &(dyn Fn() -> bool + Sync),
    progress: &dyn Fn(Progress),
) {
    let mut p = Progress { found, read: 0, to_read: fresh.len() };
    progress(p);
    if fresh.is_empty() {
        return;
    }
    // Not one per core: this goes on while music plays, often from the same disk.
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 4);
    let next = AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::sync_channel::<LocalTrack>(BATCH);
    std::thread::scope(|s| {
        for _ in 0..threads {
            let (tx, next) = (tx.clone(), &next);
            s.spawn(move || {
                while !stop() {
                    let Some(f) = fresh.get(next.fetch_add(1, Ordering::Relaxed)) else { return };
                    let file = Path::new(&f.path);
                    let read = || read_track(file, &f.path, f.mtime, covers_dir);
                    // One broken file among a quarter of a million is not the end of the scan.
                    let track = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
                        .unwrap_or_else(|_| track_of(None, file, &f.path, f.mtime, covers_dir));
                    if tx.send(track).is_err() {
                        return;
                    }
                }
            });
        }
        drop(tx);
        let mut batch: Vec<LocalTrack> = Vec::with_capacity(BATCH);
        let mut since = Instant::now();
        let mut store = |batch: &mut Vec<LocalTrack>| {
            db.put_scanned(batch, SCAN_VERSION);
            db.forget_twins(&batch.iter().map(|t| t.path.clone()).collect::<Vec<_>>());
            p.read += batch.len();
            progress(p);
            batch.clear();
        };
        for track in rx {
            batch.push(track);
            if batch.len() >= BATCH || since.elapsed() > BATCH_TIME {
                store(&mut batch);
                since = Instant::now();
            }
        }
        store(&mut batch);
    });
}

struct Walk<'a> {
    stop: &'a (dyn Fn() -> bool + Sync),
    /// Canonical paths of the folders already read.
    seen: HashSet<PathBuf>,
    left_out: Vec<PathBuf>,
    /// The folders that wouldn't be read: what was in them is not gone.
    unread: Vec<PathBuf>,
}

impl Default for Walk<'_> {
    fn default() -> Self {
        Walk { stop: &|| false, seen: HashSet::new(), left_out: Vec::new(), unread: Vec::new() }
    }
}

impl Walk<'_> {
    /// Recurse into `dir`, calling `on_file` with every audio file and its mtime. Errors
    /// (permissions, a folder that was unplugged) are noted rather than failing the scan.
    ///
    /// Symlinks are followed — a music folder full of links to an external drive is a normal setup,
    /// and refusing to follow them means those users see an empty library. `seen` is what keeps a
    /// link that points back up the tree from recursing forever; the depth cap is the backstop for
    /// paths that can't be canonicalized.
    fn dir(&mut self, dir: &Path, depth: usize, on_file: &mut dyn FnMut(&Path, i64)) {
        if (self.stop)() || depth > MAX_DEPTH || self.left_out.iter().any(|f| f == dir) {
            return;
        }
        if !self.seen.insert(dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            self.unread.push(dir.to_path_buf());
            return;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                self.unread.push(dir.to_path_buf());
                continue;
            };
            let path = entry.path();
            // The entry's own metadata comes with the listing on Windows, where asking the file
            // means opening it: minutes, over a few hundred thousand of them. Only a link has to be
            // followed, so a linked album or file is treated as what it points at.
            let meta = match entry.metadata() {
                Ok(m) if m.is_symlink() => std::fs::metadata(&path),
                meta => meta,
            };
            let Ok(meta) = meta else {
                self.unread.push(path);
                continue;
            };
            if meta.is_dir() {
                self.dir(&path, depth + 1, on_file);
            } else if meta.is_file() && is_audio(&path) {
                on_file(&path, mtime_from(&meta));
            }
        }
    }
}

pub(crate) fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXT.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub(crate) fn mtime_of(path: &Path) -> i64 {
    std::fs::metadata(path).map_or(0, |m| mtime_from(&m))
}

fn mtime_from(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// Read one file's tags. Missing tags fall back to the filename and the parent folder, and a file
/// lofty can't parse at all is still listed from its filename — mpv plays far more formats than
/// any tag reader understands, and a track that silently never appears is worse than one with a
/// thin label.
pub(crate) fn read_track(file: &Path, path: &str, mtime: i64, covers_dir: &Path) -> LocalTrack {
    if is_dsf(file) {
        if let Some(track) = read_dsf(file, path, mtime, covers_dir) {
            return track;
        }
    }
    let tagged = lofty::probe::Probe::open(file).ok().and_then(|p| p.read().ok());
    let mut track = track_of(tagged.as_ref(), file, path, mtime, covers_dir);
    track.facts.size = std::fs::metadata(file).map_or(0, |m| m.len() as i64);
    track
}

fn is_dsf(file: &Path) -> bool {
    file.extension().is_some_and(|e| e.eq_ignore_ascii_case("dsf"))
}

/// A DSF file, which lofty doesn't know: a fixed header, and an ID3v2 tag where the header says.
fn read_dsf(file: &Path, path: &str, mtime: i64, covers_dir: &Path) -> Option<LocalTrack> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(file).ok()?;
    let mut head = [0u8; 80];
    f.read_exact(&mut head).ok()?;
    if &head[..4] != b"DSD " || &head[28..32] != b"fmt " {
        return None;
    }
    let u32_at = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap()) as u64;
    let u64_at = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap());
    let (tag_at, hz, samples) = (u64_at(20), u32_at(56), u64_at(64));
    let size = f.metadata().ok()?.len();
    let mut tag = Vec::new();
    if tag_at > 0 && tag_at < size {
        f.seek(SeekFrom::Start(tag_at)).ok()?;
        f.take(DSF_TAG_LIMIT).read_to_end(&mut tag).ok()?;
    }
    // Two silent MPEG frames behind it, and it is a file lofty reads the tag of.
    for _ in 0..2 {
        tag.extend([0xFF, 0xFB, 0x90, 0x00]);
        tag.extend([0u8; 413]);
    }
    let options = lofty::config::ParseOptions::new().read_properties(false);
    let tagged = lofty::probe::Probe::new(std::io::Cursor::new(tag))
        .options(options)
        .set_file_type(lofty::file::FileType::Mpeg)
        .read()
        .ok();
    let mut track = track_of(tagged.as_ref(), file, path, mtime, covers_dir);
    track.duration_secs = samples.checked_div(hz).unwrap_or(0) as i64;
    track.facts.format = "DSD".into();
    track.facts.hz = hz as i64;
    track.facts.bits = 1;
    track.facts.kbps = 0;
    track.facts.size = size as i64;
    Some(track)
}

const DSF_TAG_LIMIT: u64 = 32 * 1024 * 1024;

/// What the file is, and what its tags say of it besides its name.
fn facts_of(tagged: Option<&lofty::file::TaggedFile>, file: &Path) -> Facts {
    use lofty::file::FileType;
    let ext = file.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
    let p = tagged.map(|t| t.properties());
    let bits = p.and_then(|p| p.bit_depth()).unwrap_or(0) as i64;
    // An .m4a holds one or the other, and only the lossless one has a depth.
    let format = match (tagged.map(|t| t.file_type()), ext.as_str()) {
        (Some(FileType::Mp4), _) | (_, "M4A" | "M4B") if bits > 0 => "ALAC",
        (_, "M4A" | "M4B") => "AAC",
        (_, "OGA") => "OGG",
        (_, "AIF") => "AIFF",
        (_, "DFF" | "DSF") => "DSD",
        (_, ext) => ext,
    };
    let tag = tagged.and_then(|t| t.primary_tag().or_else(|| t.first_tag()));
    let year = tag.and_then(|t| {
        [ItemKey::RecordingDate, ItemKey::Year, ItemKey::OriginalReleaseDate]
            .iter()
            .find_map(|k| t.get_string(k).and_then(year_in))
    });
    Facts {
        genre: tag.and_then(|t| t.genre()).map(|g| genre_name(&g)).unwrap_or_default(),
        year: year.unwrap_or(0),
        format: format.to_owned(),
        kbps: p.and_then(|p| p.audio_bitrate()).unwrap_or(0) as i64,
        hz: p.and_then(|p| p.sample_rate()).unwrap_or(0) as i64,
        bits,
        size: 0,
        gain: tagged.map(|_| tag.and_then(gain_in).unwrap_or(0.0)),
    }
}

/// The ReplayGain a tag holds: the song's, or the album's for one tagged only as an album.
fn gain_in(tag: &lofty::tag::Tag) -> Option<f64> {
    [ItemKey::ReplayGainTrackGain, ItemKey::ReplayGainAlbumGain].iter().find_map(|k| {
        let said = tag.get_string(k)?.trim().to_ascii_lowercase();
        let gain: f64 = said.trim_end_matches("db").trim().parse().ok()?;
        (gain.is_finite() && gain != 0.0 && gain.abs() < 60.0).then_some(gain)
    })
}

/// A ReplayGain as YouTube's `loudnessDb`, which is what the volume is levelled by: one is the
/// distance to -18 LUFS, the other how far from -14 the song is.
pub fn loudness_of(gain: f64) -> Option<f64> {
    (gain != 0.0).then_some(-4.0 - gain)
}

/// The ReplayGain of a file about to play, read from the file itself.
pub(crate) fn loudness_in(path: &Path) -> Option<f64> {
    let options = lofty::config::ParseOptions::new().read_properties(false).read_cover_art(false);
    let read = || lofty::probe::Probe::open(path).ok()?.options(options).read().ok();
    let tagged = std::panic::catch_unwind(read).ok()??;
    loudness_of(gain_in(tagged.primary_tag().or_else(|| tagged.first_tag())?)?)
}

/// The year in "2013", "2013-05-17" or "17/05/2013".
fn year_in(date: &str) -> Option<i64> {
    date.split(|c: char| !c.is_ascii_digit())
        .filter(|part| part.len() == 4)
        .filter_map(|part| part.parse().ok())
        .find(|y| (1000..3000).contains(y))
}

/// A genre as people write it. Old taggers left the number ID3 gives it: "17" or "(17)Rock".
fn genre_name(raw: &str) -> String {
    let raw = raw.trim();
    let (number, rest) = match raw.strip_prefix('(').and_then(|r| r.split_once(')')) {
        Some((n, rest)) => (n, rest.trim()),
        None => (raw, ""),
    };
    if !rest.is_empty() && number.parse::<usize>().is_ok() {
        return rest.to_owned();
    }
    let named = number.parse::<usize>().ok().and_then(|n| lofty::id3::v1::GENRES.get(n));
    named.map_or_else(|| raw.to_owned(), |g| (*g).to_owned())
}

/// The library's row for a file from whatever could be read of it. `path` is what identifies it,
/// which for a file in a cloud (cloud/index.rs) is not where `file` says it is.
pub(crate) fn track_of(
    tagged: Option<&lofty::file::TaggedFile>,
    file: &Path,
    path: &str,
    mtime: i64,
    covers_dir: &Path,
) -> LocalTrack {
    let (mut track, tagged_album) = named(tagged, file, path, mtime);
    let tag = tagged.and_then(|t| t.primary_tag().or_else(|| t.first_tag()));
    // Artwork comes from the file itself, or from a real album it belongs to. A file with no album
    // tag has neither: it sits in a folder next to unrelated downloads, so neither the folder's
    // picture nor a neighbour's embedded art is its cover. Its own picture (cached per file, not
    // per pseudo-album) or nothing, and the UI draws a music note for nothing.
    track.cover = if tagged_album {
        cover_for(&track.album_key, tag, file.parent(), covers_dir)
    } else {
        embedded_cover(&file_cover_key(path), tag, covers_dir)
    };
    track
}

/// What the cover of a song without an album is kept under.
pub(crate) fn file_cover_key(path: &str) -> String {
    format!("file-{}", short_digest(path))
}

/// [`track_of`] before its cover, and whether its tags name an album.
pub(crate) fn named(
    tagged: Option<&lofty::file::TaggedFile>,
    file: &Path,
    path: &str,
    mtime: i64,
) -> (LocalTrack, bool) {
    let duration_secs = tagged.map(|t| t.properties().duration().as_secs() as i64).unwrap_or(0);
    let tag = tagged.and_then(|t| t.primary_tag().or_else(|| t.first_tag()));
    let str_tag = |get: fn(&lofty::tag::Tag) -> Option<std::borrow::Cow<'_, str>>| {
        tag.and_then(get).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };

    let title = str_tag(|t| t.title());
    let artist = str_tag(|t| t.artist());
    let album = str_tag(|t| t.album());
    // The album artist is what groups a compilation into one album instead of one per track.
    let album_artist = tag
        .and_then(|t| t.get_string(&ItemKey::AlbumArtist).map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty());

    let dir = file.parent();
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    // Untagged files are the common case for anything not ripped by a tagger, and "Artist - Title"
    // is what those filenames almost always say. Only consulted when the tags are silent.
    let (from_name_artist, from_name_title) = split_filename(&stem);
    let title = title.unwrap_or(from_name_title);
    let artist = artist.or(from_name_artist).unwrap_or_else(|| UNKNOWN_ARTIST.into());

    // With no album tag the folder is the album: loose files in one directory belong together
    // whoever performs them, so the key is the folder, not the folder *plus* the artist (which
    // would split "Downloads" into one album per artist).
    let tagged_album = album.is_some();
    let (album, album_key) = match album {
        Some(a) => {
            let key = tagged_album_key(&a, album_artist.as_deref(), dir);
            (a, key)
        }
        None => {
            let name = dir
                .and_then(|d| d.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Local music".into());
            let key = folder_key(dir, &name);
            (name, key)
        }
    };
    let track = LocalTrack {
        path: path.to_owned(),
        title,
        artist,
        album,
        album_key,
        album_artist,
        track_no: number(tag, &ItemKey::TrackNumber),
        disc_no: number(tag, &ItemKey::DiscNumber),
        duration_secs,
        cover: None,
        mtime,
        facts: facts_of(tagged, file),
    };
    (track, tagged_album)
}

/// A track or disc number, 0 when there is none. Read by hand because lofty's `track()` and
/// `disk()` parse the whole string, and a FLAC tag often holds "1/2", which they read as nothing.
fn number(tag: Option<&lofty::tag::Tag>, key: &ItemKey) -> i64 {
    tag.and_then(|t| t.get_string(key))
        .and_then(|s| s.split('/').next()?.trim().parse().ok())
        .unwrap_or(0)
}

/// "PARTYNEXTDOOR, Drake - CN TOWER" → (artist, title). Splits on the first " - " only, so
/// "Artist - Song - Live" keeps the suffix on the title where it belongs. No separator means the
/// whole name is the title and nothing is claimed about the artist.
/// ponytail: one separator, no track-number stripping. Real tags beat any of this, so the parsing
/// only has to be better than "Unknown artist".
fn split_filename(stem: &str) -> (Option<String>, String) {
    match stem.split_once(" - ") {
        Some((artist, title)) if !artist.trim().is_empty() && !title.trim().is_empty() => {
            (Some(artist.trim().to_string()), title.trim().to_string())
        }
        _ => (None, stem.to_string()),
    }
}

/// Forget a single file the moment it turns out to be gone (a play attempt found nothing there).
/// Returns the ids the UI might still be showing: the song, plus its album when that was the last
/// track left in it. Nothing is forgotten with its drive unplugged.
pub fn forget_missing(db: &Db, path: &str) -> Vec<String> {
    if is_out_of_reach(db, path) {
        return Vec::new();
    }
    let gone = db.own_track(path);
    db.delete_local_tracks(&[path.to_owned()]);
    db.delete_cloud_tracks(&[path.to_owned()]);
    let mut ids = vec![format!("{SONG_PREFIX}{path}")];
    let Some(gone) = gone else { return ids };
    if !db.own_has_any("album_key", &gone.album_key) {
        ids.push(format!("{ALBUM_PREFIX}{}", gone.album_key));
    }
    if !db.own_has_any("lead", &crate::own::lead_key(&gone.artist)) {
        ids.push(format!("{ARTIST_PREFIX}{}", primary_artist(&gone.artist)));
    }
    ids
}

/// Which of these song, album and artist ids have nothing behind them any more.
pub fn missing(db: &Db, ids: Vec<String>) -> Vec<String> {
    let there = |id: &str| {
        if let Some(path) = id.strip_prefix(SONG_PREFIX) {
            db.own_has(path) || is_out_of_reach(db, path) || Path::new(path).is_file()
        } else if let Some(key) = id.strip_prefix(ALBUM_PREFIX) {
            db.own_has_any("album_key", key)
        } else if let Some(name) = id.strip_prefix(ARTIST_PREFIX) {
            db.own_has_any("lead", &crate::own::lead_key(name))
        } else {
            true
        }
    };
    ids.into_iter().filter(|id| !there(id)).collect()
}

/// Which key groups a tagged album. An AlbumArtist tag names the owner, guests and all (issue
/// #96). Without one the folder does: keying on the per-track artist splits a compilation into one
/// album per performer, which is issue #268.
///
/// ponytail: an untagged multi-disc rip in Disc 1/Disc 2 subfolders lists as two albums. Tag
/// AlbumArtist, or walk up a folder when the name reads like a disc, if anyone reports it.
fn tagged_album_key(album: &str, album_artist: Option<&str>, dir: Option<&Path>) -> String {
    match album_artist {
        Some(aa) => album_key(aa, album),
        None => folder_key(dir, album),
    }
}

/// A stable, readable album id: `artist--album`, sanitized to a safe filename (it doubles as the
/// extracted cover's name). Deliberately not a hash — this id is persisted in Shortcuts, so it has
/// to survive across releases.
fn album_key(artist: &str, album: &str) -> String {
    let raw = format!("{artist}--{album}");
    let key = sanitize(&raw);
    // Long names get cut to fit a filename, and two box-set volumes can be identical for the first
    // 80 characters. A digest of the full name keeps them apart.
    if raw.chars().count() > KEY_CHARS {
        format!("{key}-{}", short_digest(&raw))
    } else {
        key
    }
}

/// Key length cap: long enough to stay readable, short enough for every filesystem.
const KEY_CHARS: usize = 80;

/// The key for files with no album tag: the folder is the album. Includes a digest of the full
/// path, because two different "Downloads" folders are two different albums.
fn folder_key(dir: Option<&Path>, name: &str) -> String {
    let path = dir.map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
    format!("dir-{}-{}", short_digest(&path), sanitize(name))
}

/// Lowercase, keep letters and digits (any script — collapsing non-ASCII would make every Japanese
/// album the same id), everything else becomes `-`. All the characters that survive are legal in a
/// filename on every platform we ship to.
fn sanitize(raw: &str) -> String {
    raw.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' { c } else { '-' })
        // `char`s, not bytes: truncating a String mid-codepoint panics.
        .take(KEY_CHARS)
        .collect()
}

/// Short, stable hash of a string (FNV-1a, hex). Only used to keep same-named folders apart, so
/// it needs to be deterministic across releases — which `DefaultHasher` explicitly is not.
pub(crate) fn short_digest(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    // Low 48 bits: exactly 12 hex digits, so a key's length is predictable.
    format!("{:012x}", h & 0xffff_ffff_ffff)
}

/// The album's cover: the first embedded picture (written once into `covers_dir`), else an image
/// sitting next to the tracks. Extraction is skipped when the file is already there, so a rescan
/// doesn't rewrite artwork.
fn cover_for(
    album_key: &str,
    tag: Option<&lofty::tag::Tag>,
    dir: Option<&Path>,
    covers_dir: &Path,
) -> Option<String> {
    embedded_cover(album_key, tag, covers_dir).or_else(|| {
        let dir = dir?;
        crate::folder_art::in_folder(dir)
    })
}

/// The picture inside the file, written once into `covers_dir` under `key` and reused after that.
/// `key` is the album for real albums (one extraction per album) and the file for everything else.
fn embedded_cover(key: &str, tag: Option<&lofty::tag::Tag>, covers_dir: &Path) -> Option<String> {
    // The extension matters: the webview gets these over Tauri's asset protocol, which types the
    // response from the file name.
    for ext in ["jpg", "png"] {
        let cached = covers_dir.join(format!("{key}.{ext}"));
        if cached.exists() {
            return Some(cached.to_string_lossy().to_string());
        }
    }
    let pic = tag.and_then(|t| t.pictures().first())?;
    let ext = match pic.mime_type() {
        Some(lofty::picture::MimeType::Png) => "png",
        _ => "jpg",
    };
    let small = crate::small_covers::shrunk(pic.data());
    let (ext, data) = small.as_deref().map_or((ext, pic.data()), |s| ("jpg", s));
    let out = covers_dir.join(format!("{key}.{ext}"));
    crate::small_covers::write(&out, data).map(|_| out.to_string_lossy().to_string())
}

/// Keep another picture under `key`. By another name than the one before, which the page may still
/// be drawing.
pub(crate) fn replace_cover(
    key: &str,
    pic: &lofty::picture::Picture,
    covers_dir: &Path,
) -> Option<String> {
    let ext = if pic.mime_type() == Some(&lofty::picture::MimeType::Png) { "png" } else { "jpg" };
    let stamp = short_digest(&format!("{:?}", std::time::SystemTime::now()));
    let out = covers_dir.join(format!("{key}-{stamp}.{ext}"));
    crate::small_covers::write(&out, pic.data())?;
    // What a song read later finds is in its file now.
    for ext in ["jpg", "png"] {
        let _ = std::fs::remove_file(covers_dir.join(format!("{key}.{ext}")));
    }
    Some(out.to_string_lossy().into_owned())
}

// --- shaping into the app's models ----------------------------------------------------------

pub fn to_song(t: &LocalTrack) -> SongItem {
    SongItem {
        video_id: format!("{SONG_PREFIX}{}", t.path),
        title: t.title.clone(),
        artists: t.artist.clone(),
        album: Some(t.album.clone()),
        // No `album_id`: that field is what puts "Go to album" in a track's ⋯ menu, and a file on
        // this disk has no album page worth offering there. The Local tab's album grid is how you
        // get to one. The album *name* stays — scrobbling and lyrics matching both use it.
        album_id: None,
        // 0 means "the tag reader couldn't say"; mpv fills the real length in once it plays.
        duration: (t.duration_secs > 0).then(|| fmt_duration(t.duration_secs)),
        thumbnail: t.cover.clone(),
        ..Default::default()
    }
}

fn songs_of(tracks: &[LocalTrack]) -> Vec<SongItem> {
    tracks.iter().map(to_song).collect()
}

/// Who a song is filed under: the first of its artists (artist_split.rs).
pub(crate) fn primary_artist(artist: &str) -> &str {
    crate::artist_split::artists(artist).first().copied().unwrap_or(artist)
}

/// Who an album is by. The AlbumArtist tag wins when the files carry one and agree on it: an album
/// with guests on half its tracks is still that artist's, and calling it a compilation was issue
/// #96. Failing that, the one artist on it, or "Various artists" — a folder of loose downloads is
/// grouped as one album (see `read_track`), and claiming it belongs to whichever track happened to
/// be first would be wrong on most of its rows.
fn album_artist(tracks: &[&LocalTrack]) -> String {
    let mut tagged = tracks.iter().filter_map(|t| t.album_artist.as_deref());
    if let Some(first) = tagged.next() {
        if tagged.all(|a| a == first) {
            return first.to_string();
        }
    }
    let first = tracks.first().map(|t| t.artist.as_str()).unwrap_or(UNKNOWN_ARTIST);
    if tracks.iter().all(|t| t.artist == first) {
        first.to_string()
    } else if tracks.iter().all(|t| crate::own::lead_key(&t.artist) == crate::own::lead_key(first))
    {
        primary_artist(first).to_string()
    } else {
        "Various artists".to_string()
    }
}

/// The album page for a local album, in the same shape the YouTube one uses so the route is shared.
pub fn album_page(db: &Db, album_key: &str) -> AlbumPage {
    let mut tracks = db.local_tracks(Some(album_key));
    tracks.extend(db.cloud_tracks(Some(album_key)));
    let title = tracks.first().map(|t| t.album.clone());
    let artist = (!tracks.is_empty()).then(|| album_artist(&tracks.iter().collect::<Vec<_>>()));
    let artist_runs = artist.as_deref().map(artist_links).unwrap_or_default();
    AlbumPage { artist_runs, ..page_of(title, artist, &tracks) }
}

/// An artist line with each name in it leading to that artist's own page.
pub(crate) fn artist_links(line: &str) -> Vec<ArtistRun> {
    let mut runs = Vec::new();
    let mut left = line;
    for name in crate::artist_split::artists(line) {
        if name == UNKNOWN_ARTIST || name == "Various artists" {
            continue;
        }
        let Some((before, after)) = left.split_once(name) else { continue };
        if !before.is_empty() {
            runs.push(ArtistRun { text: before.to_owned(), id: None });
        }
        runs.push(ArtistRun { text: name.to_owned(), id: Some(format!("{ARTIST_PREFIX}{name}")) });
        left = after;
    }
    if !runs.is_empty() && !left.is_empty() {
        runs.push(ArtistRun { text: left.to_owned(), id: None });
    }
    runs
}

/// One local artist's page: everything of theirs on this disk, grouped by album (the query's own
/// order). It renders through the *album* route, because a file on disk has no YouTube channel
/// behind it — nothing the real artist page offers (subscribe, radio, related) applies.
pub fn artist_page(db: &Db, name: &str) -> AlbumPage {
    let tracks = db.own_tracks_by(&crate::own::lead_key(name));
    page_of(Some(name.to_owned()), None, &tracks)
}

/// The shared body of both: a title, a track list, and nothing YouTube-shaped.
pub(crate) fn page_of(
    title: Option<String>,
    artist: Option<String>,
    tracks: &[LocalTrack],
) -> AlbumPage {
    let total: i64 = tracks.iter().map(|t| t.duration_secs).sum();
    AlbumPage {
        title,
        artist,
        artist_id: None,
        artist_runs: Vec::new(),
        artist_thumbnail: None,
        subtitle: Some(if tracks.iter().all(|t| t.path.starts_with(crate::cloud::SCHEME)) {
            "In your cloud".into()
        } else {
            "On this device".into()
        }),
        second_subtitle: Some(songs_line(tracks.len(), total)),
        description: None,
        thumbnail: tracks.iter().find_map(|t| t.cover.clone()),
        items: songs_of(&tracks),
        continuation: None,
        explicit: false,
        // No YouTube playlist behind it: no radio to seed, nothing to save to the library, and
        // nothing to recommend alongside it.
        playlist_id: None,
        in_library: false,
        sections: Vec::new(),
        moved_to: None,
        web_id: None,
        own: tracks.iter().map(|t| format!("{SONG_PREFIX}{}", t.path)).collect(),
    }
}

/// "5 songs • 17:05", worded by the UI.
pub(crate) fn songs_line(count: usize, secs: i64) -> String {
    format!("{count} song{} • {}", if count == 1 { "" } else { "s" }, fmt_duration(secs))
}

/// Seconds → "3:47" / "1:08:20".
fn fmt_duration(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Everything the player needs for a local file. The "stream url" is just the path — mpv opens it
/// directly, so playback works with no network at all. Errs when the file is gone (the user
/// deleted it since the scan): the queue skips it like any other unplayable track.
/// A file that doesn't say how loud it is may have been measured (`own_level.rs`): its caller asks.
pub fn playback_data(video_id: &str, path: &str) -> Result<crate::orchestrator::PlaybackData, ()> {
    if !Path::new(path).is_file() {
        return Err(());
    }
    let data = playback_of(video_id, path.to_owned(), "local");
    let loudness_db = loudness_in(Path::new(path));
    Ok(crate::orchestrator::PlaybackData { loudness_db, ..data })
}

/// The same for the user's own file wherever it is read from: `url` is a path here, an address of
/// the audio proxy for a cloud song.
pub(crate) fn playback_of(
    video_id: &str,
    url: String,
    source: &str,
) -> crate::orchestrator::PlaybackData {
    crate::orchestrator::PlaybackData {
        video_id: video_id.to_owned(),
        stream_url: url,
        itag: 0,
        headers: HashMap::new(),
        // Never expires, and never enters the URL cache (see `AppState::resolve`).
        expires_in_seconds: i64::MAX / 2,
        // Its caller knows whether the file says.
        loudness_db: None,
        playback_ping: None,
        title: None,
        artists: None,
        duration: None,
        // A file on disk has no `musicVideoType`, and video mode skips local ids anyway.
        is_video: None,
        is_episode: None,
        live: false,
        thumbnail: None,
        stream_client: source.to_owned(),
    }
}

/// Let the webview fetch exactly the artwork we hand it, and nothing else.
///
/// The asset protocol's static scope is empty on purpose: it can't name folders the user picks at
/// runtime, and the usual `"**"` shortcut would put every file on the machine behind a URL the page
/// could fetch. Both the stored path and its canonical form are allowed, because the scope check
/// canonicalizes what it is asked about — without that, a music folder that is a symlink to an
/// external drive gets its covers refused.
pub fn allow_covers(app: &tauri::AppHandle, songs: &[SongItem]) {
    use tauri::Manager;
    let scope = app.asset_protocol_scope();
    let mut seen: HashSet<&str> = HashSet::new();
    for cover in songs.iter().filter_map(|s| s.thumbnail.as_deref()) {
        if !seen.insert(cover) {
            continue;
        }
        let _ = scope.allow_file(cover);
        if let Ok(real) = Path::new(cover).canonicalize() {
            let _ = scope.allow_file(real);
        }
    }
}

/// Allow the watched folders and the covers directory at startup, before the window loads. Without
/// it, a restored queue whose current track is a local file asks for its artwork before the first
/// scan has finished and gets a 403 it never retries.
pub fn allow_music_paths(app: &tauri::AppHandle, db: &Db) {
    use tauri::Manager;
    let scope = app.asset_protocol_scope();
    for dir in folders(db).into_iter().chain([covers_dir(app).to_string_lossy().to_string()]) {
        let _ = scope.allow_directory(&dir, true);
        if let Ok(real) = Path::new(&dir).canonicalize() {
            let _ = scope.allow_directory(real, true);
        }
    }
}

/// The covers directory, alongside the SQLite file (not inside the audio cache — "Clear caches"
/// must not wipe artwork that only a full re-tag would regenerate).
pub fn covers_dir(app: &tauri::AppHandle) -> PathBuf {
    crate::guest::app_dir(app).unwrap_or_else(std::env::temp_dir).join("covers")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test helper: the fields a grouping test cares about, the rest defaulted.
    fn track(path: &str, artist: &str, album: &str, key: &str) -> LocalTrack {
        LocalTrack {
            path: path.into(),
            title: path.into(),
            artist: artist.into(),
            album: album.into(),
            album_key: key.into(),
            album_artist: None,
            track_no: 1,
            disc_no: 0,
            duration_secs: 10,
            cover: None,
            mtime: 1,
            facts: Default::default(),
        }
    }

    #[test]
    fn each_name_on_a_line_leads_to_its_artist() {
        let runs = artist_links("Funky, Redimi2 feat. Alex Zurdo");
        let line: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(line, "Funky, Redimi2 feat. Alex Zurdo");
        let ids: Vec<_> = runs.iter().filter_map(|r| r.id.as_deref()).collect();
        assert_eq!(ids, ["LOCALARTIST:Funky", "LOCALARTIST:Redimi2", "LOCALARTIST:Alex Zurdo"]);
        assert!(artist_links(UNKNOWN_ARTIST).is_empty());
    }

    #[test]
    fn album_key_is_stable_and_filename_safe() {
        let k = album_key("Daft Punk", "Discovery / Deluxe");
        assert_eq!(k, "daft-punk--discovery---deluxe");
        assert_eq!(album_key("Daft Punk", "Discovery / Deluxe"), k, "same album, same key");
        assert!(!k.contains('/'), "the key doubles as the cover's filename");

        // Non-Latin titles have to stay distinct: mapping them all to `-` merged every Japanese
        // album into one, and truncating mid-codepoint used to be a panic waiting to happen.
        let a = album_key("米津玄師", "アルバムA");
        let b = album_key("米津玄師", "アルバムB");
        assert_ne!(a, b, "two Japanese albums are two albums");
        let long = album_key("x", &"あ".repeat(200));
        assert!(long.chars().count() <= KEY_CHARS + 16, "keys stay filename-sized");
        // Two albums that only differ past the cut are still two albums.
        assert_ne!(
            album_key("x", &format!("{} one", "long ".repeat(30))),
            album_key("x", &format!("{} two", "long ".repeat(30)))
        );

        // Two folders called "Downloads" are two different albums.
        assert_ne!(
            folder_key(Some(Path::new("/a/Downloads")), "Downloads"),
            folder_key(Some(Path::new("/b/Downloads")), "Downloads")
        );
    }

    #[test]
    fn a_local_song_offers_no_album_to_go_to() {
        let s = to_song(&track("/m/x/a.mp3", "Drake", "Views", "drake--views"));
        assert_eq!(s.album.as_deref(), Some("Views"), "the name still travels (scrobbles, lyrics)");
        assert_eq!(s.album_id, None, "its page is asked for, not carried (local_web::own_links)");
    }

    #[test]
    fn one_folder_of_one_album_is_one_album_whoever_performs_it() {
        let dir = Path::new("/m/Guardians Vol. 2");
        // No AlbumArtist tag: the folder groups them, so a compilation stays one album (#268).
        assert_eq!(
            tagged_album_key("Awesome Mix", None, Some(dir)),
            tagged_album_key("Awesome Mix", None, Some(dir))
        );
        // Two different albums that share a title are still two albums.
        assert_ne!(
            tagged_album_key("Greatest Hits", None, Some(Path::new("/m/Queen"))),
            tagged_album_key("Greatest Hits", None, Some(Path::new("/m/Abba")))
        );
        // A tagged AlbumArtist keeps the old id: it is persisted in Shortcuts.
        assert_eq!(
            tagged_album_key("Discovery", Some("Daft Punk"), Some(dir)),
            "daft-punk--discovery"
        );
    }

    #[test]
    fn untagged_filenames_give_up_an_artist_and_title() {
        assert_eq!(
            split_filename("PARTYNEXTDOOR, Drake - CN TOWER"),
            (Some("PARTYNEXTDOOR, Drake".into()), "CN TOWER".into())
        );
        // Only the first separator splits — the rest belongs to the title.
        assert_eq!(
            split_filename("Artist - Song - Live"),
            (Some("Artist".into()), "Song - Live".into())
        );
        // Nothing claimed when there's no separator, or when either side would be empty.
        assert_eq!(split_filename("CN TOWER"), (None, "CN TOWER".into()));
        assert_eq!(split_filename(" - CN TOWER"), (None, " - CN TOWER".into()));
        // A hyphen that isn't a separator stays put.
        assert_eq!(split_filename("Jay-Z"), (None, "Jay-Z".into()));
    }

    #[test]
    fn a_file_with_no_album_never_borrows_artwork() {
        let dir = std::env::temp_dir().join("aura-cover-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cover.jpg"), b"not really a jpeg").unwrap();
        let covers = dir.join("covers");

        // A real album takes the picture sitting next to its tracks.
        assert!(cover_for("band--album", None, Some(dir.as_path()), &covers).is_some());
        // A file with no album tag and no picture of its own gets nothing — not the folder's
        // cover.jpg, and not whatever a neighbouring download extracted earlier.
        assert_eq!(embedded_cover("file-deadbeef", None, &covers), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn durations_format_like_the_rest_of_the_app() {
        assert_eq!(fmt_duration(227), "3:47");
        assert_eq!(fmt_duration(4100), "1:08:20");
        assert_eq!(fmt_duration(5), "0:05");
    }

    #[test]
    fn folders_ignore_nesting_in_both_directions() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        add_folder(&db, "/music".into());
        add_folder(&db, "/music/rock".into()); // already covered by the parent
        assert_eq!(folders(&db), vec!["/music".to_string()]);
        add_folder(&db, "/other/jazz".into());
        add_folder(&db, "/other".into()); // supersedes the child
        assert_eq!(folders(&db), vec!["/music".to_string(), "/other".to_string()]);
        remove_folder(&db, "/music");
        assert_eq!(folders(&db), vec!["/other".to_string()]);
    }

    /// A folder of its own under the system's, gone when the test ends.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("aura-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        fn song(&self, at: &str) -> String {
            // Part by part, so that on Windows it is spelled as a scan finds it.
            let path = at.split('/').fold(self.0.clone(), |path, part| path.join(part));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"no tags in here").unwrap();
            path.to_string_lossy().into_owned()
        }

        fn scan(&self, db: &Db, only: Option<&Path>) -> Vec<String> {
            let mut gone = scan(db, &self.0.join("covers"), only, &|| false, &|_| {});
            gone.sort();
            gone
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn titles(db: &Db) -> Vec<String> {
        let mut titles: Vec<_> = db.local_tracks(None).into_iter().map(|t| t.title).collect();
        titles.sort();
        titles
    }

    #[test]
    fn a_scan_finds_what_is_new_and_says_what_is_gone() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let dir = Dir::new("scan");
        let one = dir.song("music/Ana - Uno.mp3");
        dir.song("music/more/Ana - Dos.flac");
        dir.song("music/more/notes.txt");
        let music = dir.0.join("music");
        add_folder(&db, music.to_string_lossy().into_owned());
        assert!(dir.scan(&db, None).is_empty());
        assert_eq!(titles(&db), ["Dos", "Uno"]);

        std::fs::remove_file(&one).unwrap();
        dir.song("music/more/Ana - Tres.ogg");
        // Looking in one place says nothing of the others.
        assert!(dir.scan(&db, Some(&music.join("more"))).is_empty());
        assert_eq!(titles(&db), ["Dos", "Tres", "Uno"]);
        assert_eq!(dir.scan(&db, None), [one.clone()]);
        assert!(dir.scan(&db, None).is_empty(), "a second scan reports nothing");
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let gone = format!("{SONG_PREFIX}{one}");
        let kept = format!("{ARTIST_PREFIX}Ana");
        assert_eq!(missing(&db, ids(&[&gone, &kept, "dQw4w9WgXcQ"])), [gone]);

        remove_folder(&db, &music.to_string_lossy());
        assert_eq!(dir.scan(&db, None).len(), 2, "a folder that isn't watched takes its songs");
        assert!(titles(&db).is_empty());
    }

    #[test]
    fn an_unplugged_drive_keeps_its_songs() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let dir = Dir::new("unplugged");
        let drive = dir.0.join("drive");
        let songs: Vec<_> = (0..MANY).map(|i| dir.song(&format!("drive/{i}.mp3"))).collect();
        add_folder(&db, drive.to_string_lossy().into_owned());
        dir.scan(&db, None);
        // On Windows its letter is gone; on Linux the folder it was mounted on can stay, empty.
        let away = dir.0.join("away");
        for empty in [false, true] {
            std::fs::rename(&drive, &away).unwrap();
            if empty {
                std::fs::create_dir(&drive).unwrap();
            }
            assert!(dir.scan(&db, None).is_empty());
            assert_eq!(titles(&db).len(), MANY);
            assert!(is_out_of_reach(&db, &songs[0]));
            assert!(forget_missing(&db, &songs[0]).is_empty(), "playing one doesn't forget it");
            assert!(missing(&db, vec![format!("{SONG_PREFIX}{}", songs[0])]).is_empty());
            if empty {
                std::fs::remove_dir(&drive).unwrap();
            }
            std::fs::rename(&away, &drive).unwrap();
        }
        assert!(dir.scan(&db, None).is_empty());
        assert!(!is_out_of_reach(&db, &songs[0]));
    }

    #[test]
    fn a_scan_that_is_stopped_goes_on_the_next_time() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let dir = Dir::new("stopped");
        (0..1_000).for_each(|i| drop(dir.song(&format!("music/{i}.mp3"))));
        add_folder(&db, dir.0.join("music").to_string_lossy().into_owned());
        let enough = std::sync::atomic::AtomicBool::new(false);
        let covers = dir.0.join("covers");
        let stop = || enough.load(Ordering::SeqCst);
        scan(&db, &covers, None, &stop, &|p| enough.store(p.read > 0, Ordering::SeqCst));
        let had = db.local_tracks(None).len();
        assert!((1..1_000).contains(&had), "{had}");
        let read = std::cell::Cell::new(0);
        scan(&db, &covers, None, &|| false, &|p| read.set(p.read));
        assert_eq!((db.local_tracks(None).len(), read.get()), (1_000, 1_000 - had));
    }

    #[test]
    fn forgetting_one_file_only_reports_the_album_when_it_empties() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        db.put_local_tracks(&[
            track("/m/a.mp3", "Band", "Album", "band--album"),
            track("/m/b.mp3", "Band", "Album", "band--album"),
        ]);

        assert_eq!(
            forget_missing(&db, "/m/a.mp3"),
            vec!["LOCAL:/m/a.mp3".to_string()],
            "the album still has a track, so only the song id is reported"
        );
        assert_eq!(
            forget_missing(&db, "/m/b.mp3"),
            vec![
                "LOCAL:/m/b.mp3".to_string(),
                "LOCALALBUM:band--album".to_string(),
                "LOCALARTIST:Band".to_string()
            ],
            "the last track takes the album and the artist with it"
        );
        assert!(db.local_tracks(None).is_empty(), "and both rows are gone");
        assert!(forget_missing(&db, "/m/a.mp3").len() == 1, "forgetting twice is harmless");
    }

    #[test]
    fn a_two_disc_album_plays_disc_by_disc() {
        // Issue #315: both discs number from 1, so sorting on the track alone interleaved them.
        let t = |path: &str, title: &str, disc: i64, n: i64| LocalTrack {
            title: title.into(),
            disc_no: disc,
            track_no: n,
            ..track(path, "Various", "Expeditions", "sasha--expeditions")
        };
        let titles = |tracks: &[LocalTrack]| {
            let db = Db::open(Path::new(":memory:")).unwrap();
            db.put_local_tracks(tracks);
            let page = album_page(&db, "sasha--expeditions");
            page.items.into_iter().map(|s| s.title).collect::<Vec<_>>()
        };

        // Tagged discs, all in one folder.
        assert_eq!(
            titles(&[
                t("/m/2-01.flac", "Waters of Jericho", 2, 1),
                t("/m/1-02.flac", "Stage One", 1, 2),
                t("/m/1-01.flac", "Tyrantanic", 1, 1),
                t("/m/2-02.flac", "Sexual Movement", 2, 2),
            ]),
            ["Tyrantanic", "Stage One", "Waters of Jericho", "Sexual Movement"]
        );
        // No disc tag, but a folder per disc.
        assert_eq!(
            titles(&[
                t("/m/CD2/01.flac", "Waters of Jericho", 0, 1),
                t("/m/CD1/02.flac", "Stage One", 0, 2),
                t("/m/CD1/01.flac", "Tyrantanic", 0, 1),
                t("/m/CD2/02.flac", "Sexual Movement", 0, 2),
            ]),
            ["Tyrantanic", "Stage One", "Waters of Jericho", "Sexual Movement"]
        );
    }

    #[test]
    fn two_albums_sharing_a_title_stay_apart() {
        // Title then disc used to deal two two-disc "Greatest Hits" out a disc at a time.
        let t = |path: &str, aa: Option<&str>, key: &str, disc: i64| LocalTrack {
            album_artist: aa.map(Into::into),
            disc_no: disc,
            ..track(path, "x", "Greatest Hits", key)
        };
        let paths = |tracks: &[LocalTrack]| {
            let db = Db::open(Path::new(":memory:")).unwrap();
            db.put_local_tracks(tracks);
            db.local_tracks(None).into_iter().map(|t| t.path).collect::<Vec<_>>()
        };
        let want = ["/a/1.flac", "/a/2.flac", "/q/1.flac", "/q/2.flac"];

        let (abba, queen) = (Some("ABBA"), Some("Queen"));
        assert_eq!(
            paths(&[
                t("/q/2.flac", queen, "queen--greatest-hits", 2),
                t("/a/1.flac", abba, "abba--greatest-hits", 1),
                t("/q/1.flac", queen, "queen--greatest-hits", 1),
                t("/a/2.flac", abba, "abba--greatest-hits", 2),
            ]),
            want
        );
        // No album artist: the key is a folder digest, whose order means nothing, so the folder
        // decides. These digests sort the other way round on purpose.
        assert_eq!(
            paths(&[
                t("/q/2.flac", None, "dir-00-greatest-hits", 2),
                t("/a/1.flac", None, "dir-ff-greatest-hits", 1),
                t("/q/1.flac", None, "dir-00-greatest-hits", 1),
                t("/a/2.flac", None, "dir-ff-greatest-hits", 2),
            ]),
            want
        );
    }

    #[test]
    fn numbers_read_through_a_total() {
        let mut tag = lofty::tag::Tag::new(lofty::tag::TagType::VorbisComments);
        tag.insert_text(ItemKey::DiscNumber, "2/2".into());
        tag.insert_text(ItemKey::TrackNumber, " 07 ".into());
        assert_eq!(number(Some(&tag), &ItemKey::DiscNumber), 2);
        assert_eq!(number(Some(&tag), &ItemKey::TrackNumber), 7);
        tag.insert_text(ItemKey::DiscNumber, "A".into());
        assert_eq!(number(Some(&tag), &ItemKey::DiscNumber), 0, "junk reads as no disc");
        assert_eq!(number(None, &ItemKey::DiscNumber), 0);
    }

    #[test]
    fn every_system_offers_the_formats_we_play() {
        let nsh = include_str!("../installer-hooks.nsh");
        let listed: Vec<&str> = nsh
            .lines()
            .filter_map(|l| l.trim().strip_prefix("!insertmacro ${action} \""))
            .map(|l| l.trim_end_matches('"'))
            .collect();
        assert_eq!(listed, AUDIO_EXT, "installer-hooks.nsh");
        for (name, conf) in [
            ("linux", include_str!("../tauri.linux.conf.json")),
            ("macos", include_str!("../tauri.macos.conf.json")),
        ] {
            let conf: serde_json::Value = serde_json::from_str(conf).unwrap();
            let ext = &conf["bundle"]["fileAssociations"][0]["ext"];
            assert_eq!(*ext, serde_json::json!(AUDIO_EXT), "{name}");
        }
    }

    #[test]
    fn a_missing_file_is_not_playable() {
        assert!(playback_data("LOCAL:/nope/gone.mp3", "/nope/gone.mp3").is_err());
    }
}
