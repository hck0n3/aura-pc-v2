//! Backup of the user's own data: one file with their playlists, listening history, likes, picked
//! lyrics and settings, written on request or on a schedule, and read back on any computer.
//!
//! What goes in is an allow-list, never "everything but": a key or table added later stays out
//! until someone adds it here. Sessions, cookies, the licence, tokens and cloud credentials are
//! never in it, so a copy on a USB stick or a shared folder gives nobody access to anything.
//! [`FORBIDDEN`] is the second lock on that door, for a name added to the list by mistake.
//!
//! A copy holds everything, or the [`Part`]s the user picked. A whole one replaces what is here when
//! it is restored; one with parts is only ever added to it.
//!
//! The file is a zip of `manifest.json` (what is inside, and a checksum) and `data.json`. Rows are
//! dumped by column name, so a copy from an older version restores into a newer table.
//!
//! Aura for Android's copies are read too, and a whole copy made here also carries the library the
//! way Android keeps it ([`android`]), so either app restores what the other saved. One with parts
//! carries them under names of its own, which an Android that would take them for a whole library
//! doesn't know.
//!
//! The appearance lives in the window's localStorage, which only the page can read: it hands the
//! entries over with every request, and gets them back from a restore. That is also why the
//! schedule is driven from the page ([`auto`] decides whether a copy is due).
//!
//! The scheduled copy can't be turned off, and another is written before every update
//! ([`before_update`]). Without a folder picked for them they go to Aura's own ([`own_folders`]).

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

use crate::db::Db;

mod android;

pub use android::is_own_playlist;

const FORMAT: &str = "aura-pc-backup";
/// A copy with only some parts says 2: a build that knows only whole copies would take what is
/// missing from it for deleted.
const VERSION: u32 = 2;
const WHOLE_VERSION: u32 = 1;
const EXTENSION: &str = "backup";
const AUTO_PREFIX: &str = "Aura_auto_";
/// As on Android. Counted apart, so that a few updates in a row don't push the scheduled ones out.
const UPDATE_PREFIX: &str = "Aura_antes_de_actualizar_";
const KEEP: usize = 5;
const MAX_BYTES: u64 = 1024 * 1024 * 1024;
const DAY: i64 = 86_400;
/// Two copies this close together would only push an older one out.
const MIN_GAP: i64 = 600;

const AUTO_WEEKLY: &str = "backup_weekly";
const AUTO_FOLDER: &str = "backup_folder";
const AUTO_LAST: &str = "backup_last_at";
const AUTO_OUTCOME: &str = "backup_outcome";
const AUTO_LAST_FOLDER: &str = "backup_last_folder";
/// The names of the copies made here, one per line. The folder can be OneDrive's and shared with
/// another computer, or picked by two accounts, and nobody's copies push out somebody else's.
const AUTO_MINE: &str = "backup_mine";
/// Enough for both kinds in a few folders.
const MINE_KEPT: usize = 60;

/// The user's own rows. A table this build doesn't have is skipped, both ways.
const TABLES: [(&str, &str); 13] = [
    ("local_playlists", "1"),
    ("local_playlist_tracks", "1"),
    ("listens", "1"),
    ("listen_songs", "1"),
    ("liked_songs", "1"),
    ("lyrics_cache", "json_valid(lyrics) AND json_extract(lyrics, '$.pinned') IS 1"),
    ("import_matches", "manual = 1"),
    // What the queue learned about the listener. The rest of the table can be looked up again, or
    // belongs to an account (what is waiting to be sent to it, whose likes were taken away).
    (
        "reco_store",
        "name IN ('dislikes', 'hidden_names', 'artist_taste_edits', 'followed_artists', \
         'soft_like_log', 'quick_skip_log', 'song_chain_memory', 'continuation_skip_memory', \
         'route_taste', 'queue_model', 'queue_tuning', 'queue_hit_stats', 'user_artist_faith', \
         'search_memory', 'home_impressions', 'taste_mix_served', 'weekly_history', \
         'suggestion_memory')",
    ),
    ("shuffle_laps", "1"),
    ("shuffle_heard", "1"),
    ("live_stations", "1"),
    ("recognitions", "1"),
    ("auto_download_playlists", "1"),
];

/// A guest starts with these too: one that tells what the user listens to also goes in `PERSONAL`
/// (guest.rs). The same for [`WEB_KEYS`].
const SETTINGS: &[&str] = &[
    "ambient_light",
    "android_sound",
    "animated_covers",
    "auto_offline_mode",
    "auto_pause_other_audio",
    "autoplay",
    "blocked_artists",
    "close_action",
    "crossfade",
    "crossfade_secs",
    "disabled_stream_clients",
    "dj_pro",
    "dj_transition",
    "download_on_like",
    "download_subfolders",
    "dsp",
    "dsp_profiles",
    "enable_history",
    "global_hotkeys",
    "hide_videos",
    "karaoke_cache_limit_mb",
    "karaoke_device",
    "karaoke_model",
    "lastfm_config",
    "lastfm_primary_artist",
    "lastfm_primary_strict",
    "live_video",
    "local_artist_names",
    "local_artist_separators",
    "local_excluded",
    "local_folders",
    "local_shortest",
    "locale",
    "lyrics_prefer_words",
    "lyrics_providers",
    "mini_compact",
    "music_videos",
    "normalize_volume",
    "onboarding_genres",
    "own_auto_lists",
    "pause_search_history",
    "pinnedPodcasts",
    "play_on_start",
    "podcastProgress",
    "podcastRegion",
    "podcastSpeeds",
    "podcastVideos",
    "prevent_duplicates",
    "quality",
    "queue_focus",
    "radar_followed",
    "radar_notifications",
    "share_song_link",
    "shuffle_whole_queue",
    "sponsorblock",
    "start_minimized",
    "sticky_shuffle",
    "system_titlebar",
    "track_notifications",
    "track_notifications_focused",
    "update_banner",
    "video_quality",
    "videos_first",
    "volume",
];
/// Settings rows named per playlist: the link an imported playlist follows.
const SETTING_PREFIXES: &[&str] = &["spotify_source:"];

const WEB_KEYS: &[&str] = &[
    "appearance",
    "aura:effect-presets",
    "aura:personal",
    "aura_design",
    "aura_locale",
    "custom-theme",
    "lyrics_romanized",
    "lyrics_size",
    "lyrics_translated",
    "mode-watcher-mode",
    "new_playlist_where",
    "playlist_sort",
    "playlist_suggestions_hidden",
    "primary-theme",
    "sidebar_collapsed",
    "track_columns",
    "zoom",
];

const FORBIDDEN: &[&str] = &[
    "license",
    "licence",
    "master",
    "cookie",
    "session",
    "token",
    "visitor",
    "data_sync",
    "account",
    "identity",
    "rclone",
    "credential",
    "secret",
    "password",
    "proxy",
    "email",
];

fn forbidden(name: &str) -> bool {
    let name = name.to_lowercase();
    FORBIDDEN.iter().any(|w| name.contains(w))
}

fn setting_allowed(key: &str) -> bool {
    !forbidden(key)
        && (SETTINGS.contains(&key) || SETTING_PREFIXES.iter().any(|p| key.starts_with(p)))
}

fn web_allowed(key: &str) -> bool {
    !forbidden(key) && WEB_KEYS.contains(&key)
}

/// A setting by its exact name, not one named per playlist.
pub fn is_preference(key: &str) -> bool {
    SETTINGS.contains(&key)
}

pub fn is_web_preference(key: &str) -> bool {
    WEB_KEYS.contains(&key)
}

pub fn web_preferences() -> impl Iterator<Item = &'static str> {
    WEB_KEYS.iter().copied()
}

pub type Web = BTreeMap<String, String>;

/// What the user can pick for a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Part {
    Playlists,
    Likes,
    History,
    /// What the shuffle of each list has already played.
    Shuffle,
    /// Artists, radio stations and podcasts.
    Following,
    /// What Aura learned about the listener, and what they hid.
    Taste,
    Lyrics,
    Settings,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Choice {
    pub parts: Vec<Part>,
    /// Which playlists, by id.
    pub playlists: Vec<i64>,
}

/// The part a table belongs to. `None`: it says nothing outside a whole copy (playlist ids that are
/// only good on this computer).
fn table_part(table: &str) -> Option<Part> {
    Some(match table {
        "local_playlists" | "local_playlist_tracks" | "import_matches" => Part::Playlists,
        "liked_songs" => Part::Likes,
        "listens" | "listen_songs" | "recognitions" => Part::History,
        "shuffle_laps" | "shuffle_heard" => Part::Shuffle,
        "live_stations" => Part::Following,
        // Its `followed_artists` are Following; see `choose`.
        "reco_store" => Part::Taste,
        "lyrics_cache" => Part::Lyrics,
        _ => return None,
    })
}

fn setting_part(key: &str) -> Part {
    match key {
        "pinnedPodcasts" | "podcastProgress" | "podcastSpeeds" | "radar_followed" => {
            Part::Following
        }
        "blocked_artists" | "onboarding_genres" => Part::Taste,
        "own_auto_lists" => Part::Playlists,
        _ if SETTING_PREFIXES.iter().any(|p| key.starts_with(p)) => Part::Playlists,
        _ => Part::Settings,
    }
}

/// The window's own list of what is saved in the library, shortcuts and pins.
const PERSONAL: &str = "aura:personal";

/// The window's entries that name playlists by an id only this computer knows.
const WEB_BY_ID: &[&str] = &[PERSONAL, "playlist_sort", "playlist_suggestions_hidden"];

/// The playlist a `spotify_source:` setting is for, when it is one of ours.
pub fn source_of(key: &str) -> Option<(&str, i64)> {
    let (prefix, id) = key.rsplit_once(':')?;
    prefix.ends_with(":LOCALPLAYLIST").then_some(())?;
    Some((prefix, id.parse().ok()?))
}

/// The names the playlists here have on the user's other devices, by their number: Aura's own and
/// YouTube's.
pub type Names = HashMap<i64, (String, Option<String>)>;

/// The name every device knows a shuffled list by; `None` when it is only on this computer.
fn shared_list(ctx: &str, names: &Names) -> Option<String> {
    let Some((kind, id)) = ctx.split_once(':') else { return Some(ctx.to_owned()) };
    if id.starts_with(crate::local::ALBUM_PREFIX) {
        return None;
    }
    let plain = id.strip_prefix("VL").unwrap_or(id);
    let shared = |(own, browse): &(String, Option<String>)| {
        let browse = browse.as_deref().map(|b| b.strip_prefix("VL").unwrap_or(b));
        format!("PL:{}", browse.unwrap_or(own))
    };
    match (kind, id.strip_prefix(crate::state::LOCAL_PLAYLIST_PREFIX)) {
        ("PL", Some(number)) => names.get(&number.parse().ok()?).map(shared),
        // The YouTube list this computer has a copy of.
        ("OL", _)
            if names.values().any(|(_, b)| {
                b.as_deref().is_some_and(|b| b.strip_prefix("VL").unwrap_or(b) == plain)
            }) =>
        {
            Some(format!("PL:{plain}"))
        }
        _ => Some(ctx.to_owned()),
    }
}

/// The shuffle's rows with their lists named as every device knows them.
fn share_lists(rows: &mut Rows, names: &Names) {
    let Some(at) = rows.columns.iter().position(|c| c == "ctx") else { return };
    rows.rows.retain_mut(|r| {
        let shared = r[at].as_str().and_then(|ctx| shared_list(ctx, names));
        shared.map(|ctx| r[at] = ctx.into()).is_some()
    });
}

/// Of the library's own cards, the artists, albums and playlists any device can open.
fn cards_to_share(personal: &str) -> Option<String> {
    let page: Value = serde_json::from_str(personal).ok()?;
    let travels = |c: &&Value| {
        let id = c["id"].as_str().unwrap_or_default();
        match c["kind"].as_str() {
            Some("artist") => id.starts_with("UC"),
            Some("album") => id.starts_with("MPRE"),
            Some("playlist") => id.starts_with("VL"),
            _ => false,
        }
    };
    let saved: Vec<Value> = page["saved"].as_array()?.iter().filter(travels).cloned().collect();
    (!saved.is_empty()).then(|| serde_json::json!({ "saved": saved }).to_string())
}

/// Leave in `data` only what was picked.
fn choose(data: &mut Data, choice: &Choice, names: &Names) {
    let has = |p: Part| choice.parts.contains(&p);
    let picked = |v: &Value| v.as_i64().is_some_and(|id| choice.playlists.contains(&id));
    data.tables.retain(|name, rows| {
        let Some(part) = table_part(name) else { return false };
        let column = |c: &str| rows.columns.iter().position(|x| x == c);
        match name.as_str() {
            "reco_store" => {
                let Some(at) = column("name") else { return false };
                rows.rows.retain(|r| {
                    let follows = r[at] == "followed_artists";
                    has(if follows { Part::Following } else { Part::Taste })
                });
                !rows.rows.is_empty()
            }
            "local_playlists" | "local_playlist_tracks" => {
                let id = if name == "local_playlists" { "id" } else { "playlist_id" };
                let Some(at) = column(id) else { return false };
                rows.rows.retain(|r| picked(&r[at]));
                if name == "local_playlists" {
                    // What each is called elsewhere, which is how the shuffle's part names it.
                    rows.columns.extend(["sync_id".to_owned(), "browse_id".to_owned()]);
                    for r in &mut rows.rows {
                        let called = r[at].as_i64().and_then(|id| names.get(&id));
                        r.push(called.map(|(sync, _)| sync.clone()).into());
                        r.push(called.and_then(|(_, browse)| browse.clone()).into());
                    }
                }
                has(part)
            }
            "shuffle_laps" | "shuffle_heard" => {
                share_lists(rows, names);
                has(part)
            }
            _ => has(part),
        }
    });
    data.settings.retain(|key, _| {
        has(setting_part(key))
            && (!key.starts_with(SETTING_PREFIXES[0])
                || source_of(key).is_some_and(|(_, id)| choice.playlists.contains(&id)))
    });
    let cards = data.web.get(PERSONAL).and_then(|p| cards_to_share(p));
    data.web.retain(|key, _| has(Part::Settings) && !WEB_BY_ID.contains(&key.as_str()));
    if let Some(cards) = cards.filter(|_| has(Part::Following)) {
        data.web.insert(PERSONAL.into(), cards);
    }
}

/// Settings that are lists of the user's own things: a copy with parts adds to them. The rest are
/// choices, where the copy's is the one that stays.
fn is_list(key: &str) -> bool {
    setting_part(key) != Part::Settings
}

/// `theirs` added to `mine`, two values of a setting that is a list. What is in both stays as here.
fn join_lists(mine: &str, theirs: &str) -> String {
    let (a, b) = (serde_json::from_str(mine), serde_json::from_str(theirs));
    match (a, b) {
        (Ok(Value::Array(mut a)), Ok(Value::Array(b))) => {
            let name = |v: &Value| match v.get("id").filter(|id| !id.is_null()) {
                Some(id) => id.clone(),
                None => v.get("name").unwrap_or(v).clone(),
            };
            for v in b {
                if !a.iter().any(|x| name(x) == name(&v)) {
                    a.push(v);
                }
            }
            Value::Array(a).to_string()
        }
        (Ok(Value::Object(mut a)), Ok(Value::Object(b))) => {
            for (k, v) in b {
                a.entry(k).or_insert(v);
            }
            Value::Object(a).to_string()
        }
        // `onboarding_genres`: ids with commas between them.
        (Err(_), _) | (_, Err(_)) => {
            let mut all: Vec<&str> = mine.split(',').filter(|s| !s.is_empty()).collect();
            for id in theirs.split(',').filter(|s| !s.is_empty()) {
                if !all.contains(&id) {
                    all.push(id);
                }
            }
            all.join(",")
        }
        _ => mine.to_owned(),
    }
}

/// The library's cards in `theirs` added after the ones in `mine`, two values of [`PERSONAL`].
fn join_saved(mine: &str, theirs: &str) -> String {
    let read = |s: &str| serde_json::from_str::<Value>(s).ok().filter(Value::is_object);
    let mut mine = read(mine).unwrap_or_else(|| serde_json::json!({}));
    let mut saved = mine["saved"].as_array().cloned().unwrap_or_default();
    for card in read(theirs).and_then(|t| t["saved"].as_array().cloned()).unwrap_or_default() {
        if !saved.iter().any(|c| c["id"] == card["id"]) {
            saved.push(card);
        }
    }
    mine["saved"] = saved.into();
    mine.to_string()
}

/// `theirs` added to `mine`, two values of a memory (`reco_store`) that is one text; `None` for the
/// memories of many rows, where the one here stays.
pub fn join_memory(name: &str, key: &str, mine: &str, theirs: &str) -> Option<String> {
    use aura_reco::dislikes::Disliked;
    if key != android::WHOLE {
        return None;
    }
    if name == "dislikes" {
        let mut all = Disliked::parse(Some(mine));
        all.merge(&Disliked::parse(Some(theirs)));
        return Some(all.to_json());
    }
    // A line for each thing that happened, the newest last.
    android::LOGS.contains(&name).then(|| {
        let here: std::collections::HashSet<&str> = mine.lines().collect();
        let theirs = theirs.lines().filter(|l| !l.trim().is_empty() && !here.contains(l));
        theirs.chain(mine.lines()).collect::<Vec<_>>().join("\n")
    })
}

/// What there is to pick from, for the question asked before saving.
#[derive(Debug, Serialize)]
pub struct Contents {
    playlists: Vec<PlaylistEntry>,
    likes: usize,
    history: usize,
    /// Songs its shuffles will not repeat yet.
    shuffle: usize,
    following: usize,
    lyrics: usize,
}

#[derive(Debug, Serialize)]
struct PlaylistEntry {
    id: i64,
    title: String,
    songs: i64,
}

pub fn contents(db: &Db) -> Result<Contents, String> {
    let count = |table: &str, filter: &str| -> Result<usize, String> {
        Ok(db.count_rows(table, filter).map_err(|_| "database")?)
    };
    let podcasts = db
        .get_setting("pinnedPodcasts")
        .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
        .map_or(0, |l| l.len());
    let lyrics = TABLES.iter().find(|(t, _)| *t == "lyrics_cache").map_or("0", |(_, f)| f);
    Ok(Contents {
        playlists: db
            .local_playlists()
            .into_iter()
            .map(|p| PlaylistEntry { id: p.id, title: p.title, songs: p.count })
            .collect(),
        likes: count("liked_songs", "1")?,
        history: count("listens", "1")?,
        shuffle: count("shuffle_heard", "1")?,
        following: count("reco_store", "name = 'followed_artists'")?
            + count("live_stations", "favorite_at IS NOT NULL")?
            + podcasts,
        lyrics: count("lyrics_cache", lyrics)?,
    })
}

/// One table's rows, by the columns they had when they were written.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

impl Rows {
    /// One value of a row, null when the copy has no such column.
    pub fn get<'a>(&self, row: &'a [Value], column: &str) -> &'a Value {
        let at = self.columns.iter().position(|c| c == column);
        at.and_then(|i| row.get(i)).unwrap_or(&Value::Null)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Data {
    pub tables: BTreeMap<String, Rows>,
    pub settings: BTreeMap<String, String>,
    #[serde(default)]
    pub web: Web,
}

/// What a copy holds, for the question asked before restoring it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Summary {
    pub created_at: i64,
    pub app_version: String,
    pub playlists: usize,
    pub songs: usize,
    pub listens: usize,
    pub likes: usize,
    /// What was picked for it; empty when it holds everything.
    pub parts: Vec<Part>,
    /// Made by Aura for Android; `parts` is then what of it has a place here.
    pub android: bool,
}

impl Summary {
    /// How much would be lost with this copy. Settings don't count: they are never empty.
    fn size(&self) -> usize {
        self.playlists + self.songs + self.listens + self.likes
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    sha256: String,
    summary: Summary,
}

/// Everything that belongs in a copy, as it is right now.
fn collect(db: &Db, web: &Web) -> Result<Data, String> {
    let mut tables = BTreeMap::new();
    for (name, filter) in TABLES {
        if let Some(rows) = db.dump_table(name, filter).map_err(|_| "database")? {
            tables.insert(name.to_owned(), rows);
        }
    }
    Ok(Data {
        tables,
        settings: db.all_settings().into_iter().filter(|(k, _)| setting_allowed(k)).collect(),
        web: web
            .iter()
            .filter(|(k, _)| web_allowed(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    })
}

fn summarize(data: &Data, now: i64) -> Summary {
    let count = |t: &str| data.tables.get(t).map_or(0, |r| r.rows.len());
    Summary {
        created_at: now,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        playlists: count("local_playlists"),
        songs: count("local_playlist_tracks"),
        listens: count("listens"),
        likes: count("liked_songs"),
        parts: Vec::new(),
        android: false,
    }
}

/// `more`: entries that aren't for this app.
fn pack(data: &Data, summary: &Summary, more: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(data).map_err(|e| e.to_string())?;
    let manifest = Manifest {
        format: FORMAT.into(),
        version: if summary.parts.is_empty() { WHOLE_VERSION } else { VERSION },
        sha256: format!("{:x}", Sha256::digest(&json)),
        summary: summary.clone(),
    };
    let manifest = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    let ours = [("manifest.json".to_owned(), manifest), ("data.json".to_owned(), json)];
    for (name, bytes) in ours.into_iter().chain(more) {
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

fn entry(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Result<Vec<u8>, String> {
    let file = zip.by_name(name).map_err(|_| "not_a_backup")?;
    let mut out = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut out).map_err(|_| "damaged")?;
    if out.len() as u64 > MAX_BYTES {
        return Err("not_a_backup".into());
    }
    Ok(out)
}

fn open(path: &Path) -> Result<(zip::ZipArchive<std::fs::File>, Manifest), String> {
    let file = std::fs::File::open(path).map_err(|_| "unreadable")?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| "not_a_backup")?;
    let manifest: Manifest =
        serde_json::from_slice(&entry(&mut zip, "manifest.json")?).map_err(|_| "not_a_backup")?;
    if manifest.format != FORMAT {
        return Err("not_a_backup".into());
    }
    if manifest.version > VERSION {
        return Err("newer".into());
    }
    Ok((zip, manifest))
}

/// What a whole copy carries for Android. One without it is still a good copy here.
fn for_android(db: &Db, data: &Data, now: i64) -> Vec<(String, Vec<u8>)> {
    let names = db.playlist_names().map_err(|e| e.to_string());
    names.and_then(|names| android::entries(data, &names, now)).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "backup: the copy has no part for Android");
        Vec::new()
    })
}

/// The same for a copy with parts, which Android adds to its library. An error is one that would
/// leave the user with a copy that only this computer opens.
fn parts_for_android(
    data: &Data,
    names: &Names,
    summary: &Summary,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    // Settings are each app's own.
    let entries = match summary.parts[..] {
        [Part::Settings] => Vec::new(),
        _ => android::entries(data, names, summary.created_at)?,
    };
    let about = android::About::new(summary);
    let about = serde_json::to_vec_pretty(&about).map_err(|e| e.to_string())?;
    let inside = entries.into_iter().map(|(name, b)| (format!("{}{name}", android::INSIDE), b));
    Ok(std::iter::once((android::ABOUT.to_owned(), about)).chain(inside).collect())
}

/// A copy from Aura for Android, or `None` when it isn't one.
fn unpack_android(path: &Path) -> Option<Result<(Data, Summary), String>> {
    let file = std::fs::File::open(path).ok()?;
    let made = file.metadata().and_then(|m| m.modified()).ok()?;
    let mut made = made.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let data = match zip::ZipArchive::new(file) {
        Ok(zip) if zip.index_for_name("manifest.json").is_some() => return None,
        Ok(mut zip) if zip.index_for_name(android::ABOUT).is_some() => {
            let about = entry(&mut zip, android::ABOUT)
                .and_then(|json| serde_json::from_slice(&json).map_err(|_| "damaged".into()));
            about.and_then(|a: android::About| a.check()).and_then(|at| {
                made = at.unwrap_or(made);
                android::read(&mut zip, android::INSIDE, made)
            })
        }
        Ok(zip) if !android::is_copy(&zip) => return None,
        Ok(mut zip) => android::read(&mut zip, "", made),
        Err(_) => match std::fs::File::open(path).map(|f| android::read_selective(f, made)) {
            Ok(Ok(data)) => Ok(data),
            Ok(Err(e)) if e == "nothing_inside" => Err(e),
            _ => return None,
        },
    };
    Some(data.map(|data| {
        let summary =
            Summary { parts: android::parts(&data), android: true, ..summarize(&data, made) };
        (data, summary)
    }))
}

/// Read and check a whole copy. Nothing from it is trusted beyond the allow-lists: a file edited to
/// carry a session row, or one from elsewhere, can't plant one here.
fn unpack(path: &Path) -> Result<(Data, Summary), String> {
    if let Some(found) = unpack_android(path) {
        return found;
    }
    let (mut zip, manifest) = open(path)?;
    let json = entry(&mut zip, "data.json")?;
    if format!("{:x}", Sha256::digest(&json)) != manifest.sha256 {
        return Err("damaged".into());
    }
    let mut data: Data = serde_json::from_slice(&json).map_err(|_| "damaged")?;
    data.settings.retain(|k, _| setting_allowed(k));
    data.web.retain(|k, _| web_allowed(k));
    data.tables.retain(|k, _| TABLES.iter().any(|(t, _)| t == k));
    if data.tables.values().any(|t| t.rows.iter().any(|r| r.len() != t.columns.len())) {
        return Err("damaged".into());
    }
    Ok((data, manifest.summary))
}

/// Written beside its final name first, so a full disk or a pulled USB stick never leaves half a
/// copy where a good one was.
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let part = path.with_extension("part");
    let written = std::fs::File::create(&part)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&part, path));
    written.map_err(|_| {
        let _ = std::fs::remove_file(&part);
        "write_failed".to_owned()
    })
}

/// `choice`: only that; everything without one.
pub fn save(
    db: &Db,
    web: &Web,
    path: &Path,
    choice: Option<&Choice>,
    now: i64,
) -> Result<Summary, String> {
    let mut data = collect(db, web)?;
    let mut names = Names::new();
    if let Some(choice) = choice {
        if choice.parts.is_empty() {
            return Err("nothing_chosen".into());
        }
        names = db.playlist_names().map_err(|_| "database")?;
        choose(&mut data, choice, &names);
    }
    let mut summary = summarize(&data, now);
    if let Some(choice) = choice {
        summary.parts = choice.parts.clone();
        summary.parts.sort_unstable();
        summary.parts.dedup();
    }
    let more = match choice {
        Some(_) => parts_for_android(&data, &names, &summary).map_err(|e| {
            tracing::warn!(error = %e, "backup: no part for Android");
            "database"
        })?,
        None => for_android(db, &data, now),
    };
    write_file(path, &pack(&data, &summary, more)?)?;
    Ok(summary)
}

pub fn inspect(path: &Path) -> Result<Summary, String> {
    unpack(path).map(|(_, summary)| summary)
}

/// What the window has to do after a restore.
#[derive(Debug, Serialize)]
pub struct Restored {
    /// What to write into localStorage.
    pub entries: Web,
    /// What to clear first, so what a whole copy lacks goes back to its default.
    pub keys: &'static [&'static str],
}

/// Put a copy back, all of it or none of it: a whole one replaces what is here, one with parts is
/// added to it.
/// What was here is written to `safety` first. The app has to restart afterwards: the open window
/// and the player still hold the old data.
pub fn restore(
    db: &Db,
    web: &Web,
    path: &Path,
    safety: &Path,
    now: i64,
) -> Result<Restored, String> {
    let (mut data, summary) = unpack(path)?;
    if let Some(dir) = safety.parent() {
        std::fs::create_dir_all(dir).map_err(|_| "write_failed")?;
    }
    save(db, web, safety, None, now)?;
    let whole = summary.parts.is_empty() && !summary.android;
    if let Some(theirs) = data.web.get_mut(PERSONAL).filter(|_| !whole) {
        *theirs = join_saved(web.get(PERSONAL).map_or("", String::as_str), theirs);
    }
    let done = if whole {
        db.restore_backup(&data, &TABLES, setting_allowed)
    } else {
        db.merge_backup(&data, &TABLES, |key, mine, theirs| match mine {
            Some(mine) if is_list(key) => join_lists(mine, theirs),
            _ => theirs.to_owned(),
        })
    };
    done.map_err(|e| {
        tracing::warn!(error = %e, "backup: restore rolled back");
        "database".to_owned()
    })?;
    tracing::info!(whole, android = summary.android, "backup: restored");
    Ok(Restored { entries: data.web, keys: if whole { WEB_KEYS } else { &[] } })
}

// --- the scheduled copy --------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub weekly: bool,
    /// Where they go: the folder picked, else Aura's own.
    pub folder: PathBuf,
    pub last_at: Option<i64>,
    /// Where the last one was written.
    pub last_folder: Option<String>,
    /// How the last try went: `ok`, `shrunk`, `elsewhere` (the folder picked failed), `empty`,
    /// `write_failed`, `database`.
    pub outcome: Option<String>,
}

/// Aura's own folders for the copies, the first one that can be written: `Documents/Aura`, then the
/// app's data. Each account has its own, or one's copies would push another's out.
pub fn own_folders(app: &AppHandle) -> Vec<PathBuf> {
    let paths = app.path();
    // macOS asks for permission to touch Documents; the downloads are already in Music.
    let docs = if cfg!(target_os = "macos") { paths.audio_dir() } else { paths.document_dir() };
    let docs = docs.or_else(|_| paths.home_dir()).ok().map(|d| d.join("Aura"));
    let data = paths.app_data_dir().ok();
    let home = data.as_deref().map(crate::profiles::home);
    let account = home.as_ref().filter(|h| Some(*h) != data.as_ref()).and_then(|h| h.file_name());
    let docs = docs.map(|d| account.map_or(d.clone(), |a| d.join(a)));
    docs.into_iter().chain(home.map(|h| h.join("backups"))).collect()
}

fn chosen(db: &Db) -> Option<PathBuf> {
    db.get_setting(AUTO_FOLDER).filter(|f| !f.is_empty()).map(PathBuf::from)
}

pub fn status(db: &Db, own: &[PathBuf]) -> Status {
    Status {
        weekly: db.get_setting(AUTO_WEEKLY).as_deref() != Some("false"),
        folder: chosen(db).or_else(|| own.first().cloned()).unwrap_or_default(),
        last_at: db.get_setting(AUTO_LAST).and_then(|s| s.parse().ok()),
        last_folder: db.get_setting(AUTO_LAST_FOLDER),
        outcome: db.get_setting(AUTO_OUTCOME),
    }
}

/// `folder`: `None` leaves the one there is.
pub fn set_auto(db: &Db, weekly: bool, folder: Option<&str>) {
    db.set_setting(AUTO_WEEKLY, if weekly { "true" } else { "false" });
    if let Some(folder) = folder {
        // The same one again after it failed counts as new: the last copy is somewhere else.
        let failed = db.get_setting(AUTO_OUTCOME).as_deref() == Some("elsewhere");
        if failed || db.get_setting(AUTO_FOLDER).as_deref() != Some(folder) {
            db.set_setting(AUTO_FOLDER, folder);
            // A new folder has no copy in it yet.
            db.delete_setting(AUTO_LAST);
            db.delete_setting(AUTO_OUTCOME);
        }
    }
}

/// Whether the schedule asks for a copy now. A clock set back counts as due rather than as "wait
/// until that date comes round again".
fn due(s: &Status, now: i64) -> bool {
    let every = if s.weekly { 7 * DAY } else { DAY };
    s.last_at.is_none_or(|at| at > now + DAY || now - at >= every)
}

/// `Aura_auto_20261224153000.backup`: the name is the date, so names sort as dates and nothing but
/// our own copies is ever deleted.
fn stamp<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    let stamp = name.strip_prefix(prefix)?.strip_suffix(".backup")?;
    (stamp.len() == 14 && stamp.bytes().all(|b| b.is_ascii_digit())).then_some(stamp)
}

/// Which copies to delete, newest first in `copies` as (name, how much it holds): all past the
/// newest [`KEEP`], except the newest one that holds over twice what the latest does. A library
/// that suddenly halves (a bad restore, a wiped profile) must not age out the last full copy.
fn stale(copies: &[(String, usize)]) -> Vec<String> {
    let Some((_, latest)) = copies.first() else { return Vec::new() };
    let anchor = copies.iter().find(|(_, size)| *size > latest * 2).map(|(name, _)| name);
    copies.iter().skip(KEEP).map(|(n, _)| n).filter(|n| Some(*n) != anchor).cloned().collect()
}

/// The copies made here, oldest first. Versions that kept no list wrote only to the folder picked.
fn mine(db: &Db) -> Vec<String> {
    if let Some(list) = db.get_setting(AUTO_MINE) {
        return list.lines().map(str::to_owned).collect();
    }
    let before = chosen(db).filter(|_| db.get_setting(AUTO_LAST).is_some());
    let mut names: Vec<String> = before
        .and_then(|f| std::fs::read_dir(f).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| stamp(n, AUTO_PREFIX).is_some())
        .collect();
    names.sort_unstable();
    names
}

fn copies(folder: &Path, prefix: &str, mine: &[String]) -> Vec<(String, usize)> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| stamp(n, prefix).is_some() && mine.contains(n))
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    names
        .into_iter()
        .map(|n| {
            let size = open(&folder.join(&n)).map_or(0, |(_, m)| m.summary.size());
            (n, size)
        })
        .collect()
}

/// Write the scheduled copy if it is due (or `force`d by "Back up now").
pub fn auto(db: &Db, web: &Web, own: &[PathBuf], force: bool, now: i64) -> Status {
    let s = status(db, own);
    if !(force || due(&s, now)) {
        return s;
    }
    if !force && s.last_at.is_some_and(|at| (0..MIN_GAP).contains(&(now - at))) {
        return s;
    }
    let (outcome, folder) =
        copy(db, web, AUTO_PREFIX, own, now).unwrap_or_else(|e| (e, PathBuf::new()));
    tracing::info!(outcome, "backup: scheduled copy");
    // A failed try is not a copy: the next launch or the next hour tries again.
    if folder != Path::new("") {
        db.set_setting(AUTO_LAST, &now.to_string());
        db.set_setting(AUTO_LAST_FOLDER, &folder.to_string_lossy());
    }
    db.set_setting(AUTO_OUTCOME, &outcome);
    status(db, own)
}

/// The copy written right before an update. An error is one that could not be made, and the update
/// waits for the user to say what to do; an empty library has nothing to lose.
pub fn before_update(db: &Db, web: &Web, own: &[PathBuf], now: i64) -> Result<(), String> {
    let done = copy(db, web, UPDATE_PREFIX, own, now);
    let outcome = done.as_ref().map_or_else(String::as_str, |(o, _)| o);
    tracing::info!(outcome, "backup: copy before the update");
    done.map(|_| ())
}

/// Write a copy to the folder picked or, failing that, to the first of Aura's own that takes it.
/// Answers how it went and where it is (nowhere when there is nothing to copy).
fn copy(
    db: &Db,
    web: &Web,
    prefix: &str,
    own: &[PathBuf],
    now: i64,
) -> Result<(String, PathBuf), String> {
    let data = collect(db, web)?;
    let summary = summarize(&data, now);
    if summary.size() == 0 {
        return Ok(("empty".into(), PathBuf::new()));
    }
    let name = format!("{prefix}{}.{EXTENSION}", db.local_stamp(now));
    let more = for_android(db, &data, now);
    let bytes = pack(&data, &summary, more)?;
    let picked = chosen(db);
    // The one picked is not created when missing: that is an unplugged drive.
    let folder = picked
        .iter()
        .filter(|f| f.is_dir())
        .chain(own.iter().filter(|f| std::fs::create_dir_all(f).is_ok()))
        .find(|f| write_file(&f.join(&name), &bytes).is_ok())
        .ok_or("write_failed")?;
    let mut mine = mine(db);
    mine.push(name);
    let copies = copies(folder, prefix, &mine);
    let shrunk = copies.get(1).is_some_and(|(_, before)| *before > summary.size() * 2);
    for old in stale(&copies) {
        if std::fs::remove_file(folder.join(&old)).is_ok() {
            mine.retain(|n| *n != old);
        }
    }
    let newest = mine.len().saturating_sub(MINE_KEPT);
    db.set_setting(AUTO_MINE, &mine[newest..].join("\n"));
    let elsewhere = picked.as_ref().is_some_and(|p| p != folder);
    let outcome = match (elsewhere, shrunk) {
        (true, _) => "elsewhere",
        (_, true) => "shrunk",
        _ => "ok",
    };
    Ok((outcome.into(), folder.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aura-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn names_in(folder: &Path, prefix: &str) -> Vec<String> {
        let names = std::fs::read_dir(folder).into_iter().flatten().flatten();
        names
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| stamp(n, prefix).is_some())
            .collect()
    }

    fn filled(path: &Path) -> Db {
        let db = Db::open(path).unwrap();
        let id = db.create_local_playlist("Road trip", 10).unwrap();
        let song = |v: &str| (v.to_owned(), format!(r#"{{"video_id":"{v}"}}"#));
        db.add_local_playlist_tracks(id, &[song("a"), song("b")], 11).unwrap();
        db.record_listen("a", r#"{"video_id":"a"}"#, 1_000, 200);
        db.put_lyrics("a", Some(r#"{"pinned":true,"source":"LRCLIB"}"#), 5);
        db.put_lyrics("b", Some(r#"{"source":"LRCLIB"}"#), 5);
        db.set_setting("crossfade", "true");
        db.set_setting("spotify_source:LOCALPLAYLIST:1", "{}");
        db.set_setting("session_cookie", "SAPISID=hush");
        db.set_setting("license_key", "hush");
        db.set_setting("proxy", "http://me:hush@host");
        db.set_setting("lastfm_session_key", "hush");
        db
    }

    fn web() -> Web {
        Web::from([
            ("appearance".into(), "{\"accent\":1}".into()),
            ("aura:mood-art".into(), "cache".into()),
            ("some_token".into(), "hush".into()),
        ])
    }

    #[test]
    fn nothing_on_the_lists_is_a_secret() {
        for name in SETTINGS.iter().chain(SETTING_PREFIXES).chain(WEB_KEYS) {
            assert!(!forbidden(name), "{name}");
        }
        for (table, _) in TABLES {
            assert!(!forbidden(table), "{table}");
        }
        for key in [
            "session_cookie",
            "visitor_data",
            "account_json",
            "license_key",
            "license_email",
            "device_sync_code",
            "potoken_session",
            "listenbrainz_token",
            "proxy",
        ] {
            assert!(!setting_allowed(key), "{key}");
        }
    }

    #[test]
    fn a_copy_comes_back_whole_and_carries_no_session() {
        let d = dir("roundtrip");
        let from = filled(&d.join("a.db"));
        let file = d.join("copy.backup");
        let summary = save(&from, &web(), &file, None, 99).unwrap();
        assert_eq!((summary.playlists, summary.songs, summary.listens), (1, 2, 1));
        assert_eq!(inspect(&file).unwrap(), summary);

        let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        let json = String::from_utf8(entry(&mut zip, "data.json").unwrap()).unwrap();
        assert!(!json.contains("hush"), "a secret reached the copy");
        assert!(!json.contains("mood-art"));

        let to = Db::open(&d.join("b.db")).unwrap();
        to.create_local_playlist("Old one", 1).unwrap();
        to.set_setting("session_cookie", "SAPISID=mine");
        to.set_setting("autoplay", "false");
        let back = restore(&to, &Web::new(), &file, &d.join("safe/before.backup"), 100).unwrap();
        assert_eq!(back.keys, WEB_KEYS);
        assert_eq!(back.entries, Web::from([("appearance".into(), "{\"accent\":1}".into())]));
        let lists = to.local_playlists();
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].title, "Road trip");
        assert_eq!(to.local_playlist_tracks(lists[0].id).len(), 2);
        assert_eq!(to.get_setting("crossfade").as_deref(), Some("true"));
        assert_eq!(to.get_setting("autoplay"), None, "back to its default, as in the copy");
        assert_eq!(to.get_setting("session_cookie").as_deref(), Some("SAPISID=mine"));
        assert!(to.get_lyrics("a", 6, 100).is_some());
        assert!(to.get_lyrics("b", 6, 100).is_none(), "a cached lyric is not the user's data");
        assert_eq!(inspect(&d.join("safe/before.backup")).unwrap().playlists, 1);
    }

    #[test]
    fn a_copy_with_parts_is_added_and_deletes_nothing() {
        let d = dir("parts");
        let from = filled(&d.join("a.db"));
        let second = from.create_local_playlist("Left out", 20).unwrap();
        from.set_setting(&format!("spotify_source:LOCALPLAYLIST:{second}"), "{}");
        from.set_setting("blocked_artists", r#"[{"id":"UC1","name":"X"},{"name":"Y"}]"#);
        from.reco_put("followed_artists", &[("UCf".into(), "f".into())]);
        from.reco_put("dislikes", &[("bad".into(), "1".into())]);
        let file = d.join("part.backup");
        let choice = |parts: &[Part], playlists: &[i64]| Choice {
            parts: parts.to_vec(),
            playlists: playlists.to_vec(),
        };
        let none = save(&from, &web(), &file, Some(&choice(&[], &[1])), 9);
        assert_eq!(none.unwrap_err(), "nothing_chosen");

        let parts = [Part::Taste, Part::Playlists, Part::History];
        let s = save(&from, &web(), &file, Some(&choice(&parts, &[1])), 99).unwrap();
        assert_eq!((s.playlists, s.songs, s.listens), (1, 2, 1));
        assert_eq!(s.parts, [Part::Playlists, Part::History, Part::Taste]);
        assert_eq!(open(&file).unwrap().1.version, VERSION, "refused by an older Aura");
        let (data, _) = unpack(&file).unwrap();
        assert!(data.web.is_empty() && !data.settings.contains_key("crossfade"));
        assert!(!data.tables.contains_key("lyrics_cache"));
        assert_eq!(data.tables["reco_store"].rows.len(), 1, "who is followed was not picked");
        assert_eq!(data.settings.keys().filter(|k| k.starts_with("spotify_source")).count(), 1);

        let to = Db::open(&d.join("b.db")).unwrap();
        let mine = to.create_local_playlist("Mine", 1).unwrap();
        to.add_local_playlist_tracks(mine, &[("m".into(), "{}".into())], 2).unwrap();
        to.record_listen("m", r#"{"video_id":"m"}"#, 500, 100);
        to.set_setting("crossfade", "false");
        to.set_setting("blocked_artists", r#"[{"id":"UC1","name":"mine"}]"#);
        to.reco_put("dislikes", &[("other".into(), "1".into())]);
        for _ in 0..2 {
            let back = restore(&to, &Web::new(), &file, &d.join("safe.backup"), 100).unwrap();
            assert!(back.keys.is_empty() && back.entries.is_empty());
            let lists = to.local_playlists();
            assert_eq!(lists.len(), 2, "added once, and mine is still here");
            let added = lists.iter().find(|p| p.title == "Road trip").unwrap();
            assert_ne!(added.id, mine);
            assert_eq!(to.local_playlist_tracks(added.id).len(), 2);
            assert_eq!(to.local_playlist_tracks(mine).len(), 1);
            let source = format!("spotify_source:LOCALPLAYLIST:{}", added.id);
            assert!(to.get_setting(&source).is_some(), "the link follows the new id");
            assert_eq!(to.count_rows("listens", "1").unwrap(), 2);
            assert_eq!(to.count_rows("reco_store", "name = 'dislikes'").unwrap(), 2);
            assert_eq!(to.get_setting("crossfade").as_deref(), Some("false"));
            assert_eq!(
                to.get_setting("blocked_artists").as_deref(),
                Some(r#"[{"id":"UC1","name":"mine"},{"name":"Y"}]"#)
            );
        }
    }

    #[test]
    fn picked_settings_and_lyrics_land_over_the_ones_here() {
        let d = dir("parts-settings");
        let from = filled(&d.join("a.db"));
        let file = d.join("part.backup");
        let mut page = web();
        page.insert("aura:personal".into(), "{}".into());
        let choice = Choice { parts: vec![Part::Settings, Part::Lyrics], playlists: vec![1] };
        let s = save(&from, &page, &file, Some(&choice), 99).unwrap();
        assert_eq!((s.playlists, s.songs, s.listens), (0, 0, 0));
        let to = Db::open(&d.join("b.db")).unwrap();
        to.put_lyrics("a", Some(r#"{"source":"cached"}"#), 5);
        to.set_setting("crossfade", "false");
        to.set_setting("autoplay", "false");
        let back = restore(&to, &Web::new(), &file, &d.join("safe.backup"), 100).unwrap();
        assert_eq!(back.entries.keys().collect::<Vec<_>>(), ["appearance"], "no pins by id");
        assert_eq!(to.get_setting("crossfade").as_deref(), Some("true"));
        assert_eq!(to.get_setting("autoplay").as_deref(), Some("false"), "not in the copy");
        assert_eq!(contents(&to).unwrap().lyrics, 1, "a picked lyric beats a cached one");
    }

    #[test]
    fn lists_are_joined_by_what_names_them() {
        assert_eq!(join_lists("rock,pop", "pop,jazz"), "rock,pop,jazz");
        assert_eq!(join_lists(r#"{"a":1}"#, r#"{"a":2,"b":3}"#), r#"{"a":1,"b":3}"#);
        assert_eq!(
            join_lists(r#"[{"id":"1"}]"#, r#"[{"id":"1"},{"id":"2"}]"#),
            r#"[{"id":"1"},{"id":"2"}]"#
        );
    }

    #[test]
    fn a_damaged_or_foreign_file_changes_nothing() {
        let d = dir("damaged");
        let db = filled(&d.join("a.db"));
        let safe = d.join("safe.backup");
        let junk = d.join("junk.backup");
        std::fs::write(&junk, b"not a zip").unwrap();
        assert_eq!(restore(&db, &web(), &junk, &safe, 1).unwrap_err(), "not_a_backup");

        // Same shape, another checksum.
        let mut data = collect(&db, &web()).unwrap();
        let summary = summarize(&data, 1);
        let json = serde_json::to_vec(&data).unwrap();
        let good = pack(&data, &summary, Vec::new()).unwrap();
        data.settings.insert("crossfade".into(), "false".into());
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        let mut src = zip::ZipArchive::new(Cursor::new(good)).unwrap();
        let mut manifest = Vec::new();
        src.by_name("manifest.json").unwrap().read_to_end(&mut manifest).unwrap();
        zip.start_file("manifest.json", opts).unwrap();
        zip.write_all(&manifest).unwrap();
        zip.start_file("data.json", opts).unwrap();
        zip.write_all(&json[..json.len() - 1]).unwrap();
        std::fs::write(&junk, zip.finish().unwrap().into_inner()).unwrap();
        assert_eq!(restore(&db, &web(), &junk, &safe, 1).unwrap_err(), "damaged");
        assert_eq!(db.local_playlists().len(), 1);
        assert!(!safe.exists());
    }

    /// A copy edited by hand to carry a session must not plant it.
    #[test]
    fn a_planted_session_is_ignored() {
        let d = dir("planted");
        let db = filled(&d.join("a.db"));
        let mut data = collect(&db, &Web::new()).unwrap();
        data.settings.insert("session_cookie".into(), "theirs".into());
        data.tables.insert(
            "accounts".into(),
            Rows { columns: vec!["id".into()], rows: vec![vec!["x".into()]] },
        );
        data.tables.get_mut("listens").unwrap().columns[0] = "id) SELECT 1; --".into();
        let file = d.join("planted.backup");
        std::fs::write(&file, pack(&data, &summarize(&data, 1), Vec::new()).unwrap()).unwrap();
        restore(&db, &Web::new(), &file, &d.join("safe.backup"), 2).unwrap();
        assert_eq!(db.get_setting("session_cookie").as_deref(), Some("SAPISID=hush"));
        assert!(db.list_accounts().iter().all(|a| a.id != "x"));
    }

    #[test]
    fn a_copy_is_due_by_the_day_or_the_week() {
        let mut s = Status {
            weekly: true,
            folder: "/x".into(),
            last_at: None,
            last_folder: None,
            outcome: None,
        };
        assert!(due(&s, 100), "never made");
        s.last_at = Some(100);
        assert!(!due(&s, 100 + 6 * DAY));
        assert!(due(&s, 100 + 7 * DAY));
        s.weekly = false;
        assert!(due(&s, 100 + DAY));
        s.last_at = Some(100 + 30 * DAY);
        assert!(due(&s, 100), "the clock was set back");
    }

    #[test]
    fn only_our_own_copies_are_pruned_and_the_last_full_one_stays() {
        assert!(stamp("Aura_auto_20261224153000.backup", AUTO_PREFIX).is_some());
        for other in ["Aura_auto_2026.backup", "Aura_20261224153000.backup", "photo.jpg"] {
            assert!(stamp(other, AUTO_PREFIX).is_none(), "{other}");
        }
        let list = |sizes: &[usize]| -> Vec<(String, usize)> {
            sizes.iter().enumerate().map(|(i, s)| (format!("c{i}"), *s)).collect()
        };
        assert_eq!(stale(&list(&[10, 10, 10, 10, 10, 10, 10])), ["c5", "c6"]);
        assert_eq!(stale(&list(&[4, 4, 4, 4, 4, 4, 10, 10])), ["c5", "c7"]);
    }

    #[test]
    fn the_schedule_needs_nobody_to_turn_it_on_and_skips_an_empty_library() {
        let d = dir("auto");
        let own = [d.join("Documents/Aura"), d.join("data/backups")];
        let empty = Db::open(&d.join("empty.db")).unwrap();
        let s = auto(&empty, &Web::new(), &own, false, 1_000);
        assert_eq!((s.outcome.as_deref(), s.last_at), (Some("empty"), None));
        assert!(before_update(&empty, &Web::new(), &own, 1_000).is_ok(), "nothing to lose");

        let db = filled(&d.join("a.db"));
        db.set_setting("backup_auto", "false"); // the switch older versions had
        let s = auto(&db, &web(), &own, false, 1_700_000_000);
        assert_eq!((s.outcome.as_deref(), s.last_at), (Some("ok"), Some(1_700_000_000)));
        assert_eq!(s.folder, own[0]);
        assert_eq!(names_in(&own[0], AUTO_PREFIX).len(), 1);
        auto(&db, &web(), &own, false, 1_700_000_100);
        assert_eq!(names_in(&own[0], AUTO_PREFIX).len(), 1, "not due again");
    }

    #[test]
    fn a_folder_that_fails_sends_the_copy_to_auras_own() {
        let d = dir("elsewhere");
        let own = [d.join("Documents/Aura"), d.join("data/backups")];
        let db = filled(&d.join("a.db"));
        let usb = d.join("usb");
        set_auto(&db, true, usb.to_str());
        let s = auto(&db, &web(), &own, false, 1_700_000_000);
        assert_eq!(s.outcome.as_deref(), Some("elsewhere"));
        assert_eq!(s.last_folder.as_deref(), own[0].to_str());
        assert!(!usb.exists(), "an unplugged drive is not made up");
        set_auto(&db, true, usb.to_str());
        assert!(due(&status(&db, &own), 1_700_000_100), "picking it again tries it again");
        assert_eq!(s.folder, usb, "still the one picked");

        std::fs::create_dir_all(&usb).unwrap();
        assert_eq!(auto(&db, &web(), &own, true, 1_700_000_100).outcome.as_deref(), Some("ok"));
        assert_eq!(names_in(&usb, AUTO_PREFIX).len(), 1);

        // Documents can't be written either: a file stands where the folder goes.
        std::fs::remove_dir_all(&usb).unwrap();
        std::fs::remove_dir_all(&own[0]).unwrap();
        std::fs::write(&own[0], b"").unwrap();
        before_update(&db, &web(), &own, 1_700_000_200).unwrap();
        assert_eq!(names_in(&own[1], UPDATE_PREFIX).len(), 1);
        assert_eq!(before_update(&db, &web(), &own[..1], 1).unwrap_err(), "write_failed");
    }

    /// Two computers whose Documents is the same OneDrive.
    #[test]
    fn copies_of_another_computer_are_never_pruned() {
        let d = dir("shared");
        let own = [d.join("Aura")];
        let (a, b) = (filled(&d.join("a.db")), filled(&d.join("b.db")));
        auto(&a, &web(), &own, true, 1_700_000_000);
        for i in 1..9 {
            auto(&b, &web(), &own, true, 1_700_000_000 + i * DAY);
        }
        assert_eq!(names_in(&own[0], AUTO_PREFIX).len(), KEEP + 1);
        assert_eq!(copies(&own[0], AUTO_PREFIX, &mine(&a)).len(), 1);

        // From a version with no list: what it wrote to the folder picked is still pruned.
        let old = filled(&d.join("old.db"));
        let picked = d.join("picked");
        std::fs::create_dir_all(&picked).unwrap();
        set_auto(&old, true, picked.to_str());
        old.set_setting(AUTO_LAST, "1");
        for i in 0..5 {
            std::fs::write(picked.join(format!("{AUTO_PREFIX}2020010112000{i}.backup")), b"")
                .unwrap();
        }
        auto(&old, &web(), &own, true, 1_700_000_000);
        assert_eq!(names_in(&picked, AUTO_PREFIX).len(), KEEP);
    }

    #[test]
    fn updates_in_a_row_leave_the_scheduled_copies_alone() {
        let d = dir("update");
        let own = [d.join("Aura")];
        let db = filled(&d.join("a.db"));
        auto(&db, &web(), &own, false, 1_700_000_000);
        for i in 0..8 {
            before_update(&db, &web(), &own, 1_700_000_000 + i * 60).unwrap();
        }
        assert_eq!(names_in(&own[0], UPDATE_PREFIX).len(), KEEP);
        let kept = names_in(&own[0], AUTO_PREFIX);
        assert_eq!(kept.len(), 1);
        assert_eq!(inspect(&own[0].join(&kept[0])).unwrap().playlists, 1);
    }
}
