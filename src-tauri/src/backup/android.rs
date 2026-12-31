//! The copies of Aura for Android, both ways: reading one (`BackupRestoreViewModel.kt`), and what a
//! copy made here carries so that Android can restore it.
//!
//! An Android copy is a zip with the phone's library as an SQLite file (`song.db`), the hidden lists
//! (`aura_dislikes.json`) and what Aura learned (`shared_prefs/*.xml`, `learned/*.tsv`). The smaller
//! "Migración selectiva" is one JSON file. Neither knows about this computer's settings, so both are
//! added to what is here and never take its place.
//!
//! A copy with only some parts, of either app, has the same entries inside a folder ([`INSIDE`]) and
//! says what it is in [`ABOUT`]: a phone from before them finds nothing it knows and leaves its
//! library alone. Both apps add it to what they have.
//!
//! Android skips the entries it doesn't know, and so does this computer: a whole copy made here
//! holds both libraries side by side, and each app reads its own.
//!
//! A phone writes its times as the wall clock read as UTC, in milliseconds.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use aura_reco::dislikes::{Disliked, Kind};
use innertube::models::metadata::{ArtistRun, Rating};
use innertube::SongItem;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{shared_list, Data, Names, Part, Rows, Summary};
use crate::devicesync::travels;
use crate::discover::recognize::Recognized;
use crate::lyrics::{self, Lyrics};
use crate::taste;

const DATABASE: &str = "song.db";
const DISLIKES: &str = "aura_dislikes.json";
const SCHEMA: &str = include_str!("android_schema.sql");
/// The folder and the label of a copy with parts.
pub const INSIDE: &str = "parts/";
pub const ABOUT: &str = "aura_parts.json";
const PARTS: &str = "aura-parts";
const PARTS_VERSION: u32 = 1;
const SELECTIVE: &str = "aura-selective-backup";
/// Every entry but the library: text the phone keeps small.
const MAX_TEXT: u64 = 64 * 1024 * 1024;

/// What Aura learned, under the same names and in the same text on both sides. On the phone each
/// is a preferences file.
const PREFS: [&str; 10] = [
    "artist_taste_edits",
    "continuation_skip_memory",
    "home_impressions",
    "queue_hit_stats",
    "queue_model",
    "queue_tuning",
    "route_taste",
    "search_memory",
    "song_chain_memory",
    "user_artist_faith",
];
/// The one that holds yes or no instead of text.
const FAITH: &str = "user_artist_faith";
/// The same, one text each.
pub const LOGS: [&str; 3] = ["quick_skip_log", "soft_like_log", "suggestion_memory"];
/// The key those texts have here.
pub const WHOLE: &str = "all";

/// Lists the phone fills by itself.
const MADE_BY_AURA: &str = "'LP_LIKED', 'LP_DOWNLOADED', 'AURA_AI_RECS', 'AURA_WEEKLY'";

pub fn is_copy<R: Read + std::io::Seek>(zip: &zip::ZipArchive<R>) -> bool {
    zip.index_for_name(DATABASE).is_some() || zip.index_for_name(DISLIKES).is_some()
}

/// What a copy with parts says of itself.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct About {
    r#type: String,
    version: u32,
    /// For a person who opens the file: what is inside is what counts.
    #[serde(default)]
    parts: Value,
    /// Milliseconds.
    #[serde(default)]
    created_at: i64,
}

impl About {
    pub fn new(summary: &Summary) -> Self {
        Self {
            r#type: PARTS.into(),
            version: PARTS_VERSION,
            parts: json!(summary.parts),
            created_at: summary.created_at * 1000,
        }
    }

    /// When it was made, in seconds.
    pub fn check(&self) -> Result<Option<i64>, String> {
        if self.r#type != PARTS {
            return Err("not_a_backup".into());
        }
        if self.version > PARTS_VERSION {
            return Err("newer".into());
        }
        Ok(Some(self.created_at / 1000).filter(|at| *at > 0))
    }
}

fn https(url: Option<String>) -> Option<String> {
    url.filter(|u| u.starts_with("https://") || u.starts_with("http://"))
}

fn is_channel(id: &str) -> bool {
    id.starts_with("UC")
}

/// How the phone names a playlist made in Aura, and how the user's devices tell each other.
pub fn is_own_playlist(id: &str) -> bool {
    id.strip_prefix("LP")
        .is_some_and(|t| t.len() == 8 && t.bytes().all(|b| b.is_ascii_alphabetic()))
}

fn rows(columns: &[&str], rows: Vec<Vec<Value>>) -> Rows {
    Rows { columns: columns.iter().map(|c| (*c).to_owned()).collect(), rows }
}

// --- reading a phone's copy ----------------------------------------------------------------------

/// Everything of a phone's copy that has a place here, from the `folder` of the file it is in.
/// `now` dates what the phone left undated.
pub fn read<R: Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    folder: &str,
    now: i64,
) -> Result<Data, String> {
    let mut out = Out::default();
    let database = format!("{folder}{DATABASE}");
    if zip.index_for_name(&database).is_some() {
        // SQLite only reads files. It is gone again when this returns.
        let dir = tempfile::tempdir().map_err(|_| "write_failed")?;
        let path = dir.path().join(DATABASE);
        let entry = zip.by_name(&database).map_err(|_| "damaged")?;
        let mut file = std::fs::File::create(&path).map_err(|_| "write_failed")?;
        let size = std::io::copy(&mut entry.take(super::MAX_BYTES + 1), &mut file)
            .map_err(|_| "damaged")?;
        drop(file);
        if size > super::MAX_BYTES {
            return Err("not_a_backup".into());
        }
        read_database(&path, now, &mut out)?;
    }
    let mut text = |name: &str| -> Option<String> {
        let mut out = String::new();
        zip.by_name(&format!("{folder}{name}"))
            .ok()?
            .take(MAX_TEXT)
            .read_to_string(&mut out)
            .ok()?;
        Some(out)
    };
    if let Some(json) = text(DISLIKES) {
        out.disliked = Disliked::parse(Some(&json));
    }
    for name in PREFS {
        if let Some(xml) = text(&format!("shared_prefs/{name}.xml")) {
            for (key, value) in read_prefs(&xml, name == FAITH) {
                out.learned.push([name.into(), key, value]);
            }
        }
    }
    for name in LOGS {
        if let Some(log) = text(&format!("learned/{name}.tsv")).filter(|t| !t.trim().is_empty()) {
            out.learned.push([name.into(), WHOLE.into(), log]);
        }
    }
    out.into_data()
}

/// What was found, in this computer's shapes.
#[derive(Default)]
struct Out {
    tables: BTreeMap<String, Rows>,
    /// `reco_store`: which memory, key, value.
    learned: Vec<[String; 3]>,
    disliked: Disliked,
    /// Song, artist, album or playlist by id, for the names of what is hidden.
    names: HashMap<(Kind, String), taste::HiddenName>,
    /// The Library page's own cards: albums, artists and playlists.
    saved: Vec<Value>,
}

impl Out {
    fn into_data(mut self) -> Result<Data, String> {
        if !self.disliked.is_empty() {
            for (kind, named) in [
                (Kind::Song, Kind::Song),
                (Kind::SoftSong, Kind::Song),
                (Kind::Artist, Kind::Artist),
                (Kind::SoftArtist, Kind::Artist),
                (Kind::Album, Kind::Album),
                (Kind::Playlist, Kind::Playlist),
            ] {
                for id in self.disliked.set(kind) {
                    let Some(name) = self.names.get(&(named, id.clone())) else { continue };
                    if let Ok(json) = serde_json::to_string(name) {
                        self.learned.push(["hidden_names".into(), taste::name_row(kind, id), json]);
                    }
                }
            }
            self.learned.push(["dislikes".into(), WHOLE.into(), self.disliked.to_json()]);
        }
        if !self.learned.is_empty() {
            let values = self.learned.into_iter().map(|r| r.map(Value::from).to_vec()).collect();
            self.tables.insert("reco_store".into(), rows(&["name", "key", "value"], values));
        }
        self.tables.retain(|_, t| !t.rows.is_empty());
        let mut data = Data { tables: self.tables, ..Data::default() };
        if !self.saved.is_empty() {
            data.web.insert(super::PERSONAL.into(), json!({ "saved": self.saved }).to_string());
        }
        if data.tables.is_empty() && data.web.is_empty() {
            return Err("nothing_inside".into());
        }
        Ok(data)
    }
}

/// What of a phone's copy there is, for the question asked before adding it.
pub fn parts(data: &Data) -> Vec<Part> {
    let has = |t: &str| data.tables.contains_key(t);
    let learned = |follows: bool| {
        data.tables.get("reco_store").is_some_and(|t| {
            t.rows.iter().any(|r| (t.get(r, "name") == "followed_artists") == follows)
        })
    };
    [
        (Part::Playlists, has("local_playlists")),
        (Part::Likes, has("liked_songs")),
        (Part::History, has("listens") || has("recognitions")),
        (Part::Shuffle, has("shuffle_heard")),
        (Part::Following, learned(true) || !data.web.is_empty()),
        (Part::Taste, learned(false)),
        (Part::Lyrics, has("lyrics_cache")),
    ]
    .into_iter()
    .filter_map(|(part, there)| there.then_some(part))
    .collect()
}

/// The phone's library. Columns came and went with its versions: one that is missing reads as
/// nothing, so a copy from years ago opens as well as today's.
fn read_database(path: &Path, now: i64, out: &mut Out) -> Result<(), String> {
    let conn = Connection::open(path).map_err(|_| "damaged")?;
    // The file comes from outside: nothing in its schema gets to run.
    let _ = conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false);
    let _ = conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true);
    let healthy: Option<String> = conn
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .optional()
        .map_err(|_| "damaged")?;
    if healthy.as_deref() != Some("ok") {
        return Err("damaged".into());
    }
    let phone = Phone { conn: &conn, now, songs: HashMap::new() };
    if !phone.has("song", "title") {
        return Err("not_a_backup".into());
    }
    phone.read(out).map_err(|e| {
        tracing::warn!(error = %e, "backup: an Android copy could not be read");
        "damaged".to_owned()
    })
}

/// A phone's wall clock (see the module's comment), as seconds in the real time of this computer.
fn real(column: &str) -> String {
    format!("CAST(strftime('%s', {column} / 1000, 'unixepoch', 'utc') AS INTEGER)")
}

struct Phone<'a> {
    conn: &'a Connection,
    now: i64,
    /// Songs already read, as the text they are kept in here.
    songs: HashMap<String, Option<(SongItem, String)>>,
}

impl Phone<'_> {
    fn has(&self, table: &str, column: &str) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2",
                [table, column],
                |_| Ok(()),
            )
            .is_ok()
    }

    /// The column, or `other` where this version of the phone's library has none.
    fn or<'s>(&self, table: &str, column: &'s str, other: &'s str) -> &'s str {
        if self.has(table, column) {
            column
        } else {
            other
        }
    }

    fn read(mut self, out: &mut Out) -> rusqlite::Result<()> {
        self.likes(out)?;
        self.playlists(out)?;
        self.listens(out)?;
        self.shuffle(out)?;
        self.saved(out)?;
        self.lyrics(out)?;
        self.recognized(out)?;
        self.names(out)
    }

    /// A song as it is kept here, or `None` for one only the phone can play.
    fn song(&mut self, id: &str) -> rusqlite::Result<Option<(SongItem, String)>> {
        if let Some(known) = self.songs.get(id) {
            return Ok(known.clone());
        }
        let song = self.read_song(id)?.and_then(|s| {
            let json = serde_json::to_string(&s).ok()?;
            Some((s, json))
        });
        self.songs.insert(id.to_owned(), song.clone());
        Ok(song)
    }

    fn read_song(&self, id: &str) -> rusqlite::Result<Option<SongItem>> {
        if !travels(id) {
            return Ok(None);
        }
        let c = |column, other| self.or("song", column, other);
        let sql = format!(
            "SELECT title, {}, {}, {}, {}, {}, {}, {}, {}, {} FROM song WHERE id = ?1",
            c("duration", "-1"),
            c("thumbnailUrl", "NULL"),
            c("albumId", "NULL"),
            c("albumName", "NULL"),
            c("explicit", "0"),
            c("year", "NULL"),
            c("isVideo", "0"),
            c("isUploaded", "0"),
            c("isLocal", "0"),
        );
        let found = self
            .conn
            .prepare_cached(&sql)?
            .query_row([id], |r| {
                let length: i64 = r.get(1)?;
                let song = SongItem {
                    video_id: id.to_owned(),
                    title: r.get(0)?,
                    duration: (length > 0).then(|| clock(length)),
                    thumbnail: https(r.get(2)?),
                    album_id: r.get::<_, Option<String>>(3)?.filter(|a| a.starts_with("MPRE")),
                    album: r.get(4)?,
                    explicit: r.get(5)?,
                    year: r.get::<_, Option<i64>>(6)?.map(|y| y.to_string()),
                    is_video: r.get(7)?,
                    is_upload: r.get(8)?,
                    ..SongItem::default()
                };
                Ok((song, r.get::<_, bool>(9)?))
            })
            .optional()?;
        let Some((mut song, false)) = found else { return Ok(None) };
        let artists: Vec<(String, String)> = self
            .conn
            .prepare_cached(
                "SELECT a.id, a.name FROM song_artist_map m JOIN artist a ON a.id = m.artistId
                 WHERE m.songId = ?1 ORDER BY m.position",
            )?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let names: Vec<&str> = artists.iter().map(|(_, n)| n.as_str()).collect();
        song.artists = names.join(", ");
        song.artist_id = artists.iter().map(|(id, _)| id).find(|id| is_channel(id)).cloned();
        if song.artist_id.is_some() {
            for (id, name) in artists {
                if !song.artist_runs.is_empty() {
                    song.artist_runs.push(ArtistRun { text: ", ".into(), id: None });
                }
                let id = Some(id).filter(|id| is_channel(id));
                song.artist_runs.push(ArtistRun { text: name, id });
            }
        }
        Ok(Some(song))
    }

    fn likes(&mut self, out: &mut Out) -> rusqlite::Result<()> {
        let sql = format!(
            "SELECT id, {} FROM song WHERE liked = 1",
            if self.has("song", "likedDate") { real("likedDate") } else { "NULL".into() }
        );
        let liked: Vec<(String, Option<i64>)> = self
            .conn
            .prepare(&sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut found = Vec::new();
        for (id, at) in liked {
            let Some((mut song, _)) = self.song(&id)? else { continue };
            song.rating = Some(Rating::Like);
            let Ok(json) = serde_json::to_string(&song) else { continue };
            found.push(vec![id.into(), json.into(), (at.unwrap_or(self.now) * 1000).into()]);
        }
        out.tables
            .insert("liked_songs".into(), rows(&["video_id", "song_json", "liked_at"], found));
        Ok(())
    }

    fn playlists(&mut self, out: &mut Out) -> rusqlite::Result<()> {
        let c = |column, other| self.or("playlist", column, other);
        let time = |column| match self.has("playlist", column) {
            true => real(column),
            false => "NULL".into(),
        };
        let sql = format!(
            "SELECT id, name, {}, {}, {}, {}, {} FROM playlist
             WHERE {} IS NOT NULL AND id NOT IN ({MADE_BY_AURA}) ORDER BY rowid",
            c("browseId", "NULL"),
            c("isEditable", "1"),
            c("thumbnailUrl", "NULL"),
            time("createdAt"),
            time("lastUpdateTime"),
            c("bookmarkedAt", "1"),
        );
        type List =
            (String, String, Option<String>, bool, Option<String>, Option<i64>, Option<i64>);
        let lists: Vec<List> = self
            .conn
            .prepare(&sql)?
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let (mut found, mut tracks) = (Vec::new(), Vec::new());
        for (id, title, browse, editable, cover, created, updated) in lists {
            let browse = browse.map(|b| b.trim_start_matches("VL").to_owned());
            let browse = browse.filter(|b| !b.is_empty());
            let songs: Vec<String> = self
                .conn
                .prepare_cached(
                    "SELECT songId FROM playlist_song_map WHERE playlistId = ?1
                     ORDER BY position, id",
                )?
                .query_map([&id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            // Somebody else's, or one of the account's that the phone never opened: a card in the
            // library that opens the list on YouTube.
            if let Some(b) = browse.as_ref().filter(|_| !editable || songs.is_empty()) {
                out.saved.push(card("playlist", &format!("VL{b}"), &title, None, https(cover)));
                continue;
            }
            let number = found.len() as i64 + 1;
            let created = created.or(updated).unwrap_or(self.now);
            for (pos, song) in songs.iter().enumerate() {
                if let Some((_, json)) = self.song(song)? {
                    tracks.push(vec![
                        number.into(),
                        song.as_str().into(),
                        json.into(),
                        created.into(),
                        (pos as i64 + 1).into(),
                    ]);
                }
            }
            found.push(vec![
                number.into(),
                title.into(),
                created.into(),
                updated.unwrap_or(created).into(),
                Some(id).filter(|id| is_own_playlist(id)).into(),
                browse.into(),
            ]);
        }
        let lists = ["id", "title", "created_at", "updated_at", "sync_id", "browse_id"];
        out.tables.insert("local_playlists".into(), rows(&lists, found));
        let columns = ["playlist_id", "video_id", "song_json", "added_at", "pos"];
        out.tables.insert("local_playlist_tracks".into(), rows(&columns, tracks));
        Ok(())
    }

    fn listens(&mut self, out: &mut Out) -> rusqlite::Result<()> {
        if !self.has("event", "playTime") {
            return Ok(());
        }
        let sql = format!(
            "SELECT songId, {}, MAX(playTime) / 1000 FROM event WHERE timestamp IS NOT NULL
             GROUP BY 1, 2 ORDER BY 2",
            real("timestamp")
        );
        let events: Vec<(String, i64, i64)> = self
            .conn
            .prepare(&sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let (mut plays, mut songs, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
        for (id, at, secs) in events {
            let Some((_, json)) = self.song(&id)? else { continue };
            if seen.insert(id.clone()) {
                songs.push(vec![id.as_str().into(), json.into()]);
            }
            plays.push(vec![id.into(), at.into(), secs.max(0).into()]);
        }
        out.tables.insert("listens".into(), rows(&["video_id", "played_at", "secs"], plays));
        out.tables.insert("listen_songs".into(), rows(&["video_id", "song_json"], songs));
        Ok(())
    }

    /// What the shuffle of each list has already played, by the name every device knows the list by.
    fn shuffle(&mut self, out: &mut Out) -> rusqlite::Result<()> {
        if !self.has("enhanced_shuffle_played", "playedAt") {
            return Ok(());
        }
        let browse = self.or("playlist", "browseId", "NULL");
        let lists: HashMap<String, String> = self
            .conn
            .prepare(&format!("SELECT id, {browse} FROM playlist"))?
            .query_map([], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?)))?
            .filter_map(|r| r.map(|(id, b)| Some((id, b.filter(|b| !b.is_empty())?))).transpose())
            .collect::<rusqlite::Result<_>>()?;
        let shared = |ctx: String| match ctx.strip_prefix("PL:").and_then(|id| lists.get(id)) {
            Some(browse) => format!("PL:{}", browse.strip_prefix("VL").unwrap_or(browse)),
            None => ctx,
        };
        let (mut heard, mut laps) = (Vec::new(), BTreeMap::new());
        let mut stmt = self.conn.prepare(
            "SELECT contextId, songId FROM enhanced_shuffle_played ORDER BY playedAt, rowid",
        )?;
        let mut found = stmt.query([])?;
        while let Some(r) = found.next()? {
            let (ctx, song): (String, String) = (shared(r.get(0)?), r.get(1)?);
            if travels(&song) {
                laps.insert(ctx.clone(), (0_i64, None));
                heard.push(vec![ctx.into(), song.into()]);
            }
        }
        if self.has("enhanced_shuffle_context", "cycleCount") {
            let sql = "SELECT contextId, cycleCount, lastSongId FROM enhanced_shuffle_context";
            let mut stmt = self.conn.prepare(sql)?;
            let mut found = stmt.query([])?;
            while let Some(r) = found.next()? {
                let last = r.get::<_, Option<String>>(2)?.filter(|id| travels(id));
                laps.insert(shared(r.get(0)?), (r.get(1)?, last));
            }
        }
        let laps = laps.into_iter().map(|(ctx, (n, last))| vec![ctx.into(), n.into(), last.into()]);
        out.tables.insert("shuffle_heard".into(), rows(&["ctx", "video_id"], heard));
        out.tables.insert("shuffle_laps".into(), rows(&["ctx", "epoch", "last"], laps.collect()));
        Ok(())
    }

    /// Who is followed, and the albums in the library.
    fn saved(&mut self, out: &mut Out) -> rusqlite::Result<()> {
        // Before this column a follow and an artist with a song in the library were one mark.
        let follow = self.or("artist", "followedByUserAt", "bookmarkedAt");
        if self.has("artist", follow) {
            let sql = format!(
                "SELECT id, name, thumbnailUrl, {} FROM artist WHERE {follow} IS NOT NULL
                 ORDER BY {follow} DESC",
                real(follow)
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let mut found = stmt.query([])?;
            while let Some(r) = found.next()? {
                let (id, name): (String, String) = (r.get(0)?, r.get(1)?);
                if !is_channel(&id) {
                    continue;
                }
                let at = r.get::<_, Option<i64>>(3)?.unwrap_or(self.now) * 1000;
                out.saved.push(card("artist", &id, &name, None, https(r.get(2)?)));
                out.learned.push(["followed_artists".into(), id, format!("{at}|{name}")]);
            }
        }
        if self.has("album", "bookmarkedAt") {
            let mut stmt = self.conn.prepare(
                "SELECT l.id, l.title, l.thumbnailUrl, (SELECT group_concat(name, ', ') FROM (
                     SELECT a.name FROM album_artist_map m JOIN artist a ON a.id = m.artistId
                     WHERE m.albumId = l.id ORDER BY m.\"order\"))
                 FROM album l WHERE l.bookmarkedAt IS NOT NULL AND l.id LIKE 'MPRE%'
                 ORDER BY l.bookmarkedAt DESC",
            )?;
            let mut found = stmt.query([])?;
            while let Some(r) = found.next()? {
                let (id, title): (String, String) = (r.get(0)?, r.get(1)?);
                out.saved.push(card("album", &id, &title, r.get(3)?, https(r.get(2)?)));
            }
        }
        Ok(())
    }

    /// The lyrics the user wrote or corrected. The rest can be looked up again.
    fn lyrics(&mut self, out: &mut Out) -> rusqlite::Result<()> {
        if !self.has("lyrics", "userEdited") {
            return Ok(());
        }
        let mut stmt =
            self.conn.prepare("SELECT id, lyrics, provider FROM lyrics WHERE userEdited = 1")?;
        let mut found = stmt.query([])?;
        let mut kept = Vec::new();
        while let Some(r) = found.next()? {
            let (id, text, source): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let Some(l) = lyrics::from_text(&text, &source).filter(|_| travels(&id)) else {
                continue;
            };
            if let Ok(json) = serde_json::to_string(&Lyrics { pinned: true, ..l }) {
                kept.push(vec![id.into(), json.into(), self.now.into()]);
            }
        }
        let columns = ["video_id", "lyrics", "fetched_at"];
        out.tables.insert("lyrics_cache".into(), rows(&columns, kept));
        Ok(())
    }

    fn recognized(&mut self, out: &mut Out) -> rusqlite::Result<()> {
        if !self.has("recognition_history", "recognizedAt") {
            return Ok(());
        }
        let sql = format!(
            "SELECT title, artist, album, coverArtHqUrl, coverArtUrl, {} FROM recognition_history
             ORDER BY recognizedAt, id",
            real("recognizedAt")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut found = stmt.query([])?;
        let mut kept = Vec::new();
        while let Some(r) = found.next()? {
            let at: i64 = r.get(5)?;
            let cover = https(r.get(3)?);
            let cover = if cover.is_some() { cover } else { https(r.get(4)?) };
            let song = Recognized {
                id: 0,
                at,
                title: r.get(0)?,
                artist: r.get(1)?,
                album: r.get(2)?,
                cover,
            };
            if let Ok(json) = serde_json::to_string(&song) {
                kept.push(vec![at.into(), json.into()]);
            }
        }
        out.tables.insert("recognitions".into(), rows(&["at", "json"], kept));
        Ok(())
    }

    /// The names of everything, in case some of it is hidden: the phone keeps those by id alone.
    fn names(&mut self, out: &mut Out) -> rusqlite::Result<()> {
        for (kind, sql) in [
            (
                Kind::Song,
                "SELECT s.id, s.title, s.thumbnailUrl, (SELECT a.name FROM song_artist_map m
                 JOIN artist a ON a.id = m.artistId WHERE m.songId = s.id
                 ORDER BY m.position LIMIT 1) FROM song s",
            ),
            (Kind::Artist, "SELECT id, name, thumbnailUrl, NULL FROM artist"),
            (Kind::Album, "SELECT id, title, thumbnailUrl, NULL FROM album"),
            (Kind::Playlist, "SELECT browseId, name, NULL, NULL FROM playlist"),
        ] {
            // A version of the library without one of these only leaves the names out.
            let Ok(mut stmt) = self.conn.prepare(sql) else { continue };
            let mut found = stmt.query([])?;
            while let Some(r) = found.next()? {
                let Some(id) = r.get::<_, Option<String>>(0)? else { continue };
                let name = taste::HiddenName {
                    title: r.get(1)?,
                    subtitle: r.get(3)?,
                    thumbnail: https(r.get(2)?),
                };
                out.names.insert((kind, id), name);
            }
        }
        Ok(())
    }
}

fn card(
    kind: &str,
    id: &str,
    title: &str,
    subtitle: Option<String>,
    cover: Option<String>,
) -> Value {
    let mut card = json!({ "kind": kind, "id": id, "title": title });
    if let Some(s) = subtitle {
        card["subtitle"] = s.into();
    }
    if let Some(c) = cover {
        card["thumbnail"] = c.into();
    }
    card
}

/// `3:47`, as YouTube writes a length.
fn clock(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

// --- the preferences files -----------------------------------------------------------------------

/// The texts of an Android preferences file, or its yes-or-no values with `flags`.
fn read_prefs(xml: &str, flags: bool) -> Vec<(String, String)> {
    use quick_xml::events::{BytesStart, Event};
    let mut reader = quick_xml::Reader::from_str(xml);
    let attribute = |e: &BytesStart, name: &str| {
        let found = e.try_get_attribute(name).ok()??;
        Some(found.unescape_value().ok()?.into_owned())
    };
    let mut out = Vec::new();
    let mut open: Option<(String, String)> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"string" && !flags => {
                open = attribute(&e, "name").map(|k| (k, String::new()));
            }
            Ok(Event::Empty(e)) if e.name().as_ref() == b"boolean" && flags => {
                out.extend(attribute(&e, "name").zip(attribute(&e, "value")));
            }
            Ok(Event::Text(t)) => {
                if let (Some((_, value)), Ok(text)) = (&mut open, t.decode()) {
                    value.push_str(&text);
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let Some((_, value)) = &mut open {
                    let named = r.decode().ok().and_then(|n| {
                        quick_xml::escape::resolve_predefined_entity(&n).map(str::to_owned)
                    });
                    match (r.resolve_char_ref(), named) {
                        (Ok(Some(c)), _) => value.push(c),
                        (_, Some(text)) => value.push_str(&text),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => out.extend(open.take()),
            // A half-written file gives what it had up to there.
            Ok(Event::Eof) | Err(_) => return out,
            Ok(_) => {}
        }
    }
}

fn write_prefs(rows: &[(&str, &str)], flags: bool) -> String {
    let escape = |s: &str| {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\n' | '\r' | '\t' => out.push_str(&format!("&#{};", c as u32)),
                // Not a character XML has, not even as a number.
                c if c < ' ' || c == '\u{fffe}' || c == '\u{ffff}' => {}
                c => out.push(c),
            }
        }
        out
    };
    let mut xml = String::from("<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n");
    for (key, value) in rows {
        let key = escape(key);
        if flags {
            let on = *value == "true";
            xml.push_str(&format!("    <boolean name=\"{key}\" value=\"{on}\" />\n"));
        } else {
            xml.push_str(&format!("    <string name=\"{key}\">{}</string>\n", escape(value)));
        }
    }
    xml.push_str("</map>\n");
    xml
}

// --- "Migración selectiva" -----------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[derive(Default)]
struct Selective {
    r#type: String,
    playlists: Vec<SelectiveList>,
    artists: Vec<SelectiveArtist>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SelectiveList {
    name: String,
    tracks: Vec<SelectiveTrack>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct SelectiveTrack {
    title: String,
    artist: String,
    youtube_video_id: Option<String>,
    thumbnail_url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct SelectiveArtist {
    id: String,
    name: String,
    thumbnail_url: Option<String>,
}

/// The phone's smaller export. It has no dates, so `made` (the file's own) stands for all of them:
/// the same file added twice is then known to be the same.
pub fn read_selective(file: impl Read, made: i64) -> Result<Data, String> {
    let mut text = String::new();
    file.take(MAX_TEXT).read_to_string(&mut text).map_err(|_| "not_a_backup")?;
    let from: Selective = serde_json::from_str(&text).map_err(|_| "not_a_backup")?;
    if from.r#type != SELECTIVE && (from.playlists.is_empty() && from.artists.is_empty()) {
        return Err("not_a_backup".into());
    }
    let mut out = Out::default();
    let (mut lists, mut tracks) = (Vec::new(), Vec::new());
    for (list, number) in from.playlists.into_iter().zip(1_i64..) {
        lists.push(vec![number.into(), list.name.into(), made.into(), made.into()]);
        for (track, pos) in list.tracks.into_iter().zip(1_i64..) {
            let Some(id) = track.youtube_video_id.filter(|id| travels(id)) else { continue };
            let song = SongItem {
                video_id: id.clone(),
                title: track.title,
                artists: track.artist,
                thumbnail: https(track.thumbnail_url),
                ..SongItem::default()
            };
            if let Ok(json) = serde_json::to_string(&song) {
                tracks.push(vec![number.into(), id.into(), json.into(), made.into(), pos.into()]);
            }
        }
    }
    let columns = ["id", "title", "created_at", "updated_at"];
    out.tables.insert("local_playlists".into(), rows(&columns, lists));
    let columns = ["playlist_id", "video_id", "song_json", "added_at", "pos"];
    out.tables.insert("local_playlist_tracks".into(), rows(&columns, tracks));
    for a in from.artists.into_iter().filter(|a| is_channel(&a.id)) {
        out.saved.push(card("artist", &a.id, &a.name, None, https(a.thumbnail_url)));
        let value = format!("{}|{}", made * 1000, a.name);
        out.learned.push(["followed_artists".into(), a.id, value]);
    }
    out.into_data()
}

// --- what a copy made here carries for the phone -------------------------------------------------

/// The entries that let Android restore a whole copy made here, by name. `names` are the ones the
/// user's playlists have on their other devices: its own and YouTube's, by its number here.
pub fn entries(data: &Data, names: &Names, now: i64) -> Result<Vec<(String, Vec<u8>)>, String> {
    let library = write_database(data, names, now).map_err(|e| e.to_string())?;
    let mut out = vec![(DATABASE.to_owned(), library)];
    let empty = Rows::default();
    let learned = data.tables.get("reco_store").unwrap_or(&empty);
    let of = |name: &str| -> Vec<(&str, &str)> {
        let rows = learned.rows.iter().filter(|r| learned.get(r, "name") == name);
        rows.filter_map(|r| {
            Some((learned.get(r, "key").as_str()?, learned.get(r, "value").as_str()?))
        })
        .collect()
    };
    for name in PREFS {
        let rows = of(name);
        if !rows.is_empty() {
            let xml = write_prefs(&rows, name == FAITH);
            out.push((format!("shared_prefs/{name}.xml"), xml.into_bytes()));
        }
    }
    for name in LOGS {
        if let Some((_, log)) = of(name).into_iter().find(|(k, v)| *k == WHOLE && !v.is_empty()) {
            out.push((format!("learned/{name}.tsv"), log.as_bytes().to_vec()));
        }
    }
    let mut hidden =
        Disliked::parse(of("dislikes").iter().find(|(k, _)| *k == WHOLE).map(|(_, v)| *v));
    let blocked: Vec<crate::blocked::BlockedArtist> = data
        .settings
        .get("blocked_artists")
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    for id in blocked.into_iter().filter_map(|b| b.id) {
        hidden.add(Kind::Artist, &id);
    }
    if !hidden.is_empty() {
        out.push((DISLIKES.to_owned(), hidden.to_json().into_bytes()));
    }
    Ok(out)
}

fn write_database(data: &Data, names: &Names, now: i64) -> rusqlite::Result<Vec<u8>> {
    let failed = |e: std::io::Error| rusqlite::Error::ToSqlConversionFailure(Box::new(e));
    let dir = tempfile::tempdir().map_err(failed)?;
    let path = dir.path().join(DATABASE);
    let mut conn = Connection::open(&path)?;
    conn.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")?;
    let tx = conn.transaction()?;
    tx.execute_batch(SCHEMA)?;
    Library { tx: &tx, now, artists: HashSet::new() }.write(data, names)?;
    tx.commit()?;
    conn.close().map_err(|(_, e)| e)?;
    std::fs::read(&path).map_err(failed)
}

/// Seconds of this computer, as the phone's wall clock (see the module's comment).
fn wall(at: &str) -> String {
    format!("(CAST(strftime('%s', {at}, 'unixepoch', 'localtime') AS INTEGER) * 1000)")
}

struct Library<'a> {
    tx: &'a Connection,
    now: i64,
    /// The artists written so far.
    artists: HashSet<String>,
}

impl Library<'_> {
    fn write(mut self, data: &Data, names: &Names) -> rusqlite::Result<()> {
        let empty = Rows::default();
        let table = |name: &str| data.tables.get(name).unwrap_or(&empty);
        let of = |t: &str, columns: [&str; 3]| -> Vec<(String, String, i64)> {
            let t = table(t);
            t.rows
                .iter()
                .filter_map(|r| {
                    let [id, json, at] = columns.map(|c| t.get(r, c));
                    Some((id.as_str()?.into(), json.as_str()?.into(), at.as_i64().unwrap_or(0)))
                })
                .collect()
        };

        // The fullest row of a song is where it was liked or added; the history's fills the gaps.
        for (id, json, at) in of("liked_songs", ["video_id", "song_json", "liked_at"]) {
            if self.song(&id, &json)? {
                let at_secs = at.div_euclid(1000);
                self.tx.execute(
                    &format!(
                        "UPDATE song SET liked = 1, likedDate = {0}, inLibrary = {0} WHERE id = ?1",
                        wall("?2")
                    ),
                    params![id, at_secs],
                )?;
            }
        }
        self.playlists(table("local_playlists"), table("local_playlist_tracks"), names)?;
        self.shuffle(table("shuffle_heard"), table("shuffle_laps"), names)?;
        for (id, json, _) in of("listen_songs", ["video_id", "song_json", ""]) {
            self.song(&id, &json)?;
        }
        let listens = table("listens");
        let mut play = self.tx.prepare(&format!(
            "INSERT INTO event(songId, timestamp, playTime)
             SELECT id, {}, ?3 FROM song WHERE id = ?1",
            wall("?2")
        ))?;
        for r in &listens.rows {
            let get = |c| listens.get(r, c);
            let (Some(id), Some(at)) = (get("video_id").as_str(), get("played_at").as_i64()) else {
                continue;
            };
            play.execute(params![id, at, get("secs").as_i64().unwrap_or(0) * 1000])?;
        }
        drop(play);
        self.tx.execute(
            "UPDATE song SET totalPlayTime =
             (SELECT COALESCE(SUM(playTime), 0) FROM event WHERE songId = song.id)",
            [],
        )?;
        self.followed(table("reco_store"))?;
        self.saved(data)?;
        self.lyrics(table("lyrics_cache"))?;
        self.recognized(table("recognitions"))
    }

    /// Whether the phone can have it; written once.
    fn song(&mut self, id: &str, json: &str) -> rusqlite::Result<bool> {
        let Ok(song) = serde_json::from_str::<SongItem>(json) else { return Ok(false) };
        if !travels(id) || song.is_episode {
            return Ok(false);
        }
        let length = song.duration.as_deref().map_or(0, taste::seconds);
        let added = self
            .tx
            .prepare_cached(
                "INSERT OR IGNORE INTO song(id, title, duration, thumbnailUrl, albumId, albumName,
                 explicit, year, liked, totalPlayTime, isLocal, romanizeLyrics, isUploaded, isVideo)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 0, 0, 1, ?9, ?10)",
            )?
            .execute(params![
                id,
                song.title,
                if length > 0 { length } else { -1 },
                https(song.thumbnail.clone()),
                song.album_id,
                song.album,
                song.explicit,
                song.year.as_deref().and_then(|y| y.parse::<i64>().ok()),
                song.is_upload,
                song.is_video,
            ])?;
        if added == 0 {
            return Ok(true);
        }
        let linked = song.artist_runs.iter().filter_map(|r| {
            let id = r.id.clone().filter(|id| is_channel(id))?;
            Some((id, r.text.trim().to_owned()))
        });
        let mut artists: Vec<(String, String)> = linked.filter(|(_, n)| !n.is_empty()).collect();
        if artists.is_empty() && !song.artists.trim().is_empty() {
            let names = song.artist_names();
            let one = names.len() == 1;
            let known =
                |name: &str| song.artist_id.clone().filter(|_| one).unwrap_or(nameless(name));
            artists = names.iter().map(|n| (known(n), (*n).to_owned())).collect();
        }
        for ((artist, name), position) in artists.into_iter().zip(0_i64..) {
            self.artist(&artist, &name)?;
            self.tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO song_artist_map(songId, artistId, position)
                     VALUES(?1, ?2, ?3)",
                )?
                .execute(params![id, artist, position])?;
        }
        Ok(true)
    }

    fn artist(&mut self, id: &str, name: &str) -> rusqlite::Result<()> {
        if self.artists.insert(id.to_owned()) {
            // Never updated: the phone looks up the picture the first time it shows them.
            self.tx.execute(
                "INSERT INTO artist(id, name, lastUpdateTime, isLocal) VALUES(?1, ?2, 0, 0)",
                [id, name],
            )?;
        }
        Ok(())
    }

    fn playlists(&mut self, lists: &Rows, tracks: &Rows, names: &Names) -> rusqlite::Result<()> {
        let mut songs: Vec<_> = tracks.rows.iter().collect();
        songs.sort_by_key(|r| (tracks.get(r, "pos").as_i64(), tracks.get(r, "id").as_i64()));
        let mut of: HashMap<i64, Vec<(&str, &str)>> = HashMap::new();
        for r in songs {
            let get = |c| tracks.get(r, c);
            if let (Some(list), Some(id), Some(json)) =
                (get("playlist_id").as_i64(), get("video_id").as_str(), get("song_json").as_str())
            {
                of.entry(list).or_default().push((id, json));
            }
        }
        for r in &lists.rows {
            let get = |c| lists.get(r, c);
            let (Some(number), Some(title)) = (get("id").as_i64(), get("title").as_str()) else {
                continue;
            };
            let Some((id, browse)) = names.get(&number) else { continue };
            let created = get("created_at").as_i64().unwrap_or(self.now);
            self.tx.execute(
                &format!(
                    "INSERT OR IGNORE INTO playlist(id, name, browseId, createdAt, lastUpdateTime,
                     isEditable, bookmarkedAt, isLocal, isAutoSync, autoDownload)
                     VALUES(?1, ?2, ?3, {0}, {1}, 1, {0}, ?6, 0, 0)",
                    wall("?4"),
                    wall("?5")
                ),
                params![
                    id,
                    title,
                    browse,
                    created,
                    get("updated_at").as_i64().unwrap_or(created),
                    // Only one the account has goes to the account.
                    browse.is_none(),
                ],
            )?;
            let mut position = 0;
            for (song, json) in of.remove(&number).unwrap_or_default() {
                if self.song(song, json)? {
                    self.tx.execute(
                        "INSERT INTO playlist_song_map(playlistId, songId, position)
                         VALUES(?1, ?2, ?3)",
                        params![id, song, position],
                    )?;
                    position += 1;
                }
            }
        }
        Ok(())
    }

    /// After the playlists: the phone files a list's shuffle under the number the list has there.
    fn shuffle(&mut self, heard: &Rows, laps: &Rows, names: &Names) -> rusqlite::Result<()> {
        let mut known: HashMap<String, Option<String>> = HashMap::new();
        let mut list = |ctx: Option<&str>| -> rusqlite::Result<Option<String>> {
            let Some(ctx) = ctx else { return Ok(None) };
            if let Some(found) = known.get(ctx) {
                return Ok(found.clone());
            }
            let shared = shared_list(ctx, names);
            let there: Option<String> = match shared.as_deref().and_then(|s| s.strip_prefix("PL:"))
            {
                Some(key) => self
                    .tx
                    .query_row(
                        "SELECT 'PL:' || id FROM playlist WHERE id = ?1 OR browseId = ?1",
                        [key],
                        |r| r.get(0),
                    )
                    .optional()?,
                None => None,
            };
            let found = there.or(shared);
            known.insert(ctx.to_owned(), found.clone());
            Ok(found)
        };
        // One moment for each, in order: the phone takes many with the same one for a mistake of
        // an old version, and drops them.
        let first = self.now * 1000 - heard.rows.len() as i64;
        for (r, at) in heard.rows.iter().zip(first..) {
            let song = heard.get(r, "video_id").as_str().filter(|id| travels(id));
            if let (Some(song), Some(ctx)) = (song, list(heard.get(r, "ctx").as_str())?) {
                self.tx.execute(
                    "INSERT OR IGNORE INTO enhanced_shuffle_played(contextId, songId, playedAt)
                     VALUES(?1, ?2, ?3)",
                    params![ctx, song, at],
                )?;
            }
        }
        for r in &laps.rows {
            let Some(ctx) = list(laps.get(r, "ctx").as_str())? else { continue };
            let last = laps.get(r, "last").as_str().filter(|id| travels(id));
            self.tx.execute(
                "INSERT OR IGNORE INTO enhanced_shuffle_context(contextId, lastSongId,
                 lastPositionMs, cycleCount, updatedAt) VALUES(?1, ?2, 0, ?3, ?4)",
                params![ctx, last, laps.get(r, "epoch").as_i64().unwrap_or(0), self.now * 1000],
            )?;
        }
        Ok(())
    }

    fn followed(&mut self, learned: &Rows) -> rusqlite::Result<()> {
        for r in learned.rows.iter().filter(|r| learned.get(r, "name") == "followed_artists") {
            let (Some(id), Some((at, name))) = (
                learned.get(r, "key").as_str().filter(|id| is_channel(id)),
                learned.get(r, "value").as_str().and_then(|v| v.split_once('|')),
            ) else {
                continue;
            };
            let at = at.parse::<i64>().map_or(self.now, |ms| ms.div_euclid(1000));
            self.follow(id, name, at)?;
        }
        Ok(())
    }

    fn follow(&mut self, id: &str, name: &str, at: i64) -> rusqlite::Result<()> {
        self.artist(id, name)?;
        let sql = format!(
            "UPDATE artist SET bookmarkedAt = {0}, followedByUserAt = {0}
             WHERE id = ?1 AND followedByUserAt IS NULL",
            wall("?2")
        );
        self.tx.execute(&sql, params![id, at]).map(|_| ())
    }

    /// The Library page's own cards.
    fn saved(&mut self, data: &Data) -> rusqlite::Result<()> {
        let page: Value = data
            .web
            .get(super::PERSONAL)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let cards = page["saved"].as_array().map(Vec::as_slice).unwrap_or_default();
        // The first is the newest, and the phone sorts by date.
        for (card, age) in cards.iter().zip(0_i64..) {
            let text = |k: &str| card[k].as_str();
            let (Some(id), Some(title)) = (text("id"), text("title")) else { continue };
            let cover = https(text("thumbnail").map(str::to_owned));
            let at = self.now - age;
            match text("kind") {
                Some("artist") if is_channel(id) => self.follow(id, title, at)?,
                Some("album") if id.starts_with("MPRE") => {
                    let sql = format!(
                        "INSERT OR IGNORE INTO album(id, title, thumbnailUrl, songCount, duration,
                         lastUpdateTime, bookmarkedAt, isLocal, isUploaded)
                         VALUES(?1, ?2, ?3, 0, 0, 0, {}, 0, 0)",
                        wall("?4")
                    );
                    self.tx.execute(&sql, params![id, title, cover, at])?;
                }
                Some("playlist") if id.starts_with("VL") => {
                    let browse = &id[2..];
                    let sql = format!(
                        "INSERT INTO playlist(id, name, browseId, createdAt, lastUpdateTime,
                         isEditable, bookmarkedAt, thumbnailUrl, isLocal, isAutoSync, autoDownload)
                         SELECT ?1, ?2, ?3, {0}, {0}, 0, {0}, ?5, 0, 0, 0
                         WHERE NOT EXISTS (SELECT 1 FROM playlist WHERE browseId = ?3)",
                        wall("?4")
                    );
                    let row = crate::devicesync::new_playlist_id();
                    self.tx.execute(&sql, params![row, title, browse, at, cover])?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn lyrics(&mut self, kept: &Rows) -> rusqlite::Result<()> {
        for r in &kept.rows {
            let (Some(id), Some(json)) =
                (kept.get(r, "video_id").as_str(), kept.get(r, "lyrics").as_str())
            else {
                continue;
            };
            let Ok(l) = serde_json::from_str::<Lyrics>(json) else { continue };
            let text = lyrics::to_text(&l);
            if travels(id) && !text.is_empty() {
                self.tx.execute(
                    "INSERT OR IGNORE INTO lyrics(id, lyrics, provider, userEdited,
                     matchRulesVersion) VALUES(?1, ?2, ?3, 1, 1)",
                    [id, &text, &l.source],
                )?;
            }
        }
        Ok(())
    }

    fn recognized(&mut self, found: &Rows) -> rusqlite::Result<()> {
        let sql = format!(
            "INSERT INTO recognition_history(trackId, title, artist, album, coverArtUrl,
             recognizedAt, liked) VALUES(?1, ?2, ?3, ?4, ?5, {}, 0)",
            wall("?6")
        );
        for r in &found.rows {
            let song = found.get(r, "json").as_str().and_then(|j| serde_json::from_str(j).ok());
            let (Some(song), Some(at)) = (song, found.get(r, "at").as_i64()) else { continue };
            let song: Recognized = song;
            let track = format!("aura-pc-{at}");
            let row = params![track, song.title, song.artist, song.album, song.cover, at];
            self.tx.execute(&sql, row)?;
        }
        Ok(())
    }
}

/// How the phone numbers an artist it only knows by name (`LA` and 8 letters): the same letters
/// every time for the same name.
fn nameless(name: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(aura_reco::types::key(name).as_bytes());
    let letters = hash.iter().take(8).map(|b| char::from(b'a' + b % 26));
    std::iter::once('L').chain(['A']).chain(letters).collect()
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::PathBuf;

    use super::super::{inspect, restore, save, Choice, Web};
    use super::*;
    use crate::db::Db;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aura-android-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn zipped(file: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(file).unwrap());
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn library(d: &Path, sql: &str) -> Vec<u8> {
        let path = d.join("phone.db");
        let _ = std::fs::remove_file(&path);
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        std::fs::read(&path).unwrap()
    }

    /// Midday on a winter's day by the clock on the wall, as the phone stores it.
    const NOON: i64 = 1_767_355_200_000;

    /// The same moment here, whatever the time zone the tests run in.
    fn noon() -> i64 {
        let sql = format!("SELECT {}", real("?1"));
        Connection::open_in_memory().unwrap().query_row(&sql, [NOON], |r| r.get(0)).unwrap()
    }

    fn phone(d: &Path) -> PathBuf {
        let rows = format!(
            "{SCHEMA}
             INSERT INTO artist(id, name, thumbnailUrl, lastUpdateTime, bookmarkedAt,
                 followedByUserAt) VALUES
                 ('UCone', 'One', 'https://i/one', 0, {NOON}, {NOON}),
                 ('UCtwo', 'Two', NULL, 0, {NOON}, NULL),
                 ('LAabcdefgh', 'Nobody', NULL, 0, NULL, NULL);
             INSERT INTO song(id, title, duration, thumbnailUrl, albumId, albumName, explicit, year,
                 liked, likedDate, totalPlayTime, isLocal) VALUES
                 ('aaaaaaaaaaa', 'First', 227, 'https://i/a', 'MPREb_1', 'Album', 1, 2024,
                     1, {NOON}, 0, 0),
                 ('bbbbbbbbbbb', 'Second', -1, NULL, NULL, NULL, 0, NULL, 0, NULL, 0, 0),
                 ('content://media/7', 'On the phone', 100, NULL, NULL, NULL, 0, NULL,
                     1, {NOON}, 0, 1);
             INSERT INTO song_artist_map VALUES ('aaaaaaaaaaa', 'UCtwo', 1),
                 ('aaaaaaaaaaa', 'UCone', 0), ('bbbbbbbbbbb', 'LAabcdefgh', 0);
             INSERT INTO playlist(id, name, browseId, createdAt, lastUpdateTime, isEditable,
                 bookmarkedAt) VALUES
                 ('LPabcdefgh', 'Mine', NULL, {NOON}, {NOON}, 1, {NOON}),
                 ('LPqwertyui', 'On YouTube', 'PLmine', {NOON}, {NOON}, 1, {NOON}),
                 ('LPzxcvbnma', 'Theirs', 'PLtheirs', {NOON}, {NOON}, 0, {NOON}),
                 ('AURA_WEEKLY', 'Weekly', NULL, {NOON}, {NOON}, 0, {NOON}),
                 ('LPremovedd', 'Taken out', NULL, {NOON}, {NOON}, 1, NULL);
             INSERT INTO playlist_song_map(playlistId, songId, position) VALUES
                 ('LPabcdefgh', 'aaaaaaaaaaa', 1), ('LPabcdefgh', 'bbbbbbbbbbb', 0),
                 ('LPabcdefgh', 'content://media/7', 2), ('LPqwertyui', 'aaaaaaaaaaa', 0);
             INSERT INTO album(id, title, songCount, duration, lastUpdateTime, bookmarkedAt)
                 VALUES ('MPREb_1', 'Album', 1, 1, 0, {NOON}), ('MPREb_2', 'No', 1, 1, 0, NULL);
             INSERT INTO album_artist_map VALUES ('MPREb_1', 'UCone', 0);
             INSERT INTO event(songId, timestamp, playTime) VALUES
                 ('aaaaaaaaaaa', {NOON}, 200500), ('content://media/7', {NOON}, 1000);
             INSERT INTO lyrics(id, lyrics, provider, userEdited) VALUES
                 ('aaaaaaaaaaa', '[00:01.50]Hi\n[00:03.00]there', 'LrcLib', 1),
                 ('bbbbbbbbbbb', 'found by itself', 'LrcLib', 0);
             INSERT INTO enhanced_shuffle_played(contextId, songId, playedAt) VALUES
                 ('PL:LPabcdefgh', 'bbbbbbbbbbb', 2), ('PL:LPabcdefgh', 'aaaaaaaaaaa', 1),
                 ('PL:LPqwertyui', 'aaaaaaaaaaa', 3), ('PL:LPabcdefgh', 'content://media/7', 4);
             INSERT INTO enhanced_shuffle_context(contextId, lastSongId, lastPositionMs, cycleCount,
                 updatedAt) VALUES ('PL:LPabcdefgh', 'bbbbbbbbbbb', 0, 3, 2);
             INSERT INTO recognition_history(trackId, title, artist, recognizedAt, liked)
                 VALUES ('1', 'Heard', 'Someone', {NOON}, 0);"
        );
        let file = d.join("phone.backup");
        let faith = write_prefs(&[("one", "true")], true);
        let skips = write_prefs(&[("a<b>\"&", "x|1\ny")], false);
        let secret = write_prefs(&[("key", "hush")], false);
        zipped(
            &file,
            &[
                (DATABASE, &library(d, &rows)),
                ("shared_prefs/user_artist_faith.xml", faith.as_bytes()),
                ("shared_prefs/continuation_skip_memory.xml", skips.as_bytes()),
                ("shared_prefs/echo_eq_prefs.xml", secret.as_bytes()),
                ("shared_prefs/jr_license.xml", secret.as_bytes()),
                (DISLIKES, br#"{"songs":["bbbbbbbbbbb"],"artists":["UCtwo"],"songKeys":{}}"#),
                ("learned/quick_skip_log.tsv", b"theirs"),
                ("aura_pins.json", b"[]"),
            ],
        );
        file
    }

    #[test]
    fn a_phones_copy_is_added_to_what_is_here() {
        let d = dir("phone");
        let file = phone(&d);
        let s = inspect(&file).unwrap();
        assert!(s.android);
        assert_eq!((s.playlists, s.songs, s.listens, s.likes), (2, 3, 1, 1));
        use Part::{Following, History, Likes, Lyrics as Words, Playlists, Shuffle, Taste};
        assert_eq!(s.parts, [Playlists, Likes, History, Shuffle, Following, Taste, Words]);

        let db = Db::open(&d.join("pc.db")).unwrap();
        db.create_local_playlist("Here", 1).unwrap();
        db.set_setting("crossfade", "true");
        db.reco_put("dislikes", &[(WHOLE.into(), r#"{"songs":["mine"]}"#.into())]);
        db.reco_put("quick_skip_log", &[(WHOLE.into(), "ours".into())]);
        let page = Web::from([(
            super::super::PERSONAL.into(),
            r#"{"pins":["x"],"saved":[{"kind":"album","id":"MPREb_1","title":"Mine"}]}"#.into(),
        )]);
        // Twice: the second time there is nothing left to add.
        for _ in 0..2 {
            let back = restore(&db, &page, &file, &d.join("safe.backup"), 9).unwrap();
            assert!(back.keys.is_empty(), "nothing of the window's is cleared");
            let personal: Value =
                serde_json::from_str(&back.entries[super::super::PERSONAL]).unwrap();
            assert_eq!(personal["pins"], json!(["x"]));
            let saved = personal["saved"].as_array().unwrap();
            let ids: Vec<_> = saved.iter().map(|c| c["id"].as_str().unwrap()).collect();
            assert_eq!(ids, ["MPREb_1", "VLPLtheirs", "UCone"]);
            assert_eq!(saved[0]["title"], "Mine");

            let lists = db.local_playlists();
            assert_eq!(lists.len(), 3, "the phone's two and the one here");
            let mine = lists.iter().find(|l| l.title == "Mine").unwrap().id;
            let songs: Vec<SongItem> = db
                .local_playlist_tracks(mine)
                .iter()
                .map(|t| serde_json::from_str(&t.1).unwrap())
                .collect();
            let ids: Vec<_> = songs.iter().map(|s| s.video_id.as_str()).collect();
            assert_eq!(ids, ["bbbbbbbbbbb", "aaaaaaaaaaa"], "in order, without the phone's file");
            let first = &songs[1];
            assert_eq!((first.artists.as_str(), first.year.as_deref()), ("One, Two", Some("2024")));
            assert_eq!(first.artist_names(), ["One", "Two"]);
            assert_eq!(first.artist_id.as_deref(), Some("UCone"));
            assert_eq!(first.duration.as_deref(), Some("3:47"));
            assert!(first.explicit);
            assert_eq!(songs[0].artist_names(), ["Nobody"]);
            let names = db.playlist_names().unwrap();
            assert_eq!(names[&mine], ("LPabcdefgh".into(), None), "as the phone calls it");
            let linked = lists.iter().find(|l| l.title == "On YouTube").unwrap().id;
            assert_eq!(names[&linked].1.as_deref(), Some("PLmine"));
            let lap = db.shuffle_lap(&format!("PL:LOCALPLAYLIST:{mine}"));
            assert_eq!(lap.ids, ["aaaaaaaaaaa", "bbbbbbbbbbb"], "in the order they played");
            assert_eq!((lap.epoch, lap.last.as_deref()), (3, Some("bbbbbbbbbbb")));
            assert_eq!(db.shuffle_lap(&format!("PL:LOCALPLAYLIST:{linked}")).ids.len(), 1);

            let likes = taste::likes(&db);
            assert_eq!(likes.len(), 1);
            assert_eq!(likes[0].at_ms, noon() * 1000);
            assert_eq!(db.own_listens_since(0, 9).len(), 1);
            assert_eq!(db.own_listens_since(0, 9)[0].0, noon());
            assert_eq!(db.own_listens_since(0, 9)[0].1, 200);
            assert!(taste::follows(&db, "UCone") && !taste::follows(&db, "UCtwo"));
            let hidden = taste::dislikes(&db);
            assert!(hidden.songs.contains("mine") && hidden.songs.contains("bbbbbbbbbbb"));
            assert!(hidden.artists.contains("UCtwo"));
            assert_eq!(taste::hidden_name(&db, Kind::Artist, "UCtwo").unwrap().title, "Two");
            assert_eq!(db.reco_get("user_artist_faith", "one").as_deref(), Some("true"));
            let skip = db.reco_get("continuation_skip_memory", "a<b>\"&");
            assert_eq!(skip.as_deref(), Some("x|1\ny"));
            assert_eq!(db.reco_get("quick_skip_log", WHOLE).as_deref(), Some("theirs\nours"));
            assert_eq!(db.recognized().len(), 1);
            let words: Lyrics = serde_json::from_str(
                &db.get_lyrics("aaaaaaaaaaa", crate::db::now_secs(), 1).unwrap().unwrap(),
            )
            .unwrap();
            assert!(words.pinned && words.synced);
            assert_eq!(words.lines[1].time_ms, Some(3000));
            assert_eq!(db.get_setting("crossfade").as_deref(), Some("true"));
            assert!(!db.all_settings().iter().any(|(_, v)| v.contains("hush")));
            assert!(db.reco("echo_eq_prefs").is_empty());
        }
    }

    #[test]
    fn an_old_phones_copy_opens_too() {
        let d = dir("old");
        let sql = format!(
            "CREATE TABLE song(id TEXT PRIMARY KEY, title TEXT NOT NULL, liked INTEGER NOT NULL);
             CREATE TABLE artist(id TEXT PRIMARY KEY, name TEXT NOT NULL, thumbnailUrl TEXT,
                 bookmarkedAt INTEGER);
             CREATE TABLE song_artist_map(songId TEXT, artistId TEXT, position INTEGER);
             CREATE TABLE playlist(id TEXT PRIMARY KEY, name TEXT NOT NULL);
             CREATE TABLE playlist_song_map(id INTEGER PRIMARY KEY, playlistId TEXT, songId TEXT,
                 position INTEGER);
             INSERT INTO song VALUES('aaaaaaaaaaa', 'First', 1);
             INSERT INTO artist VALUES('UCone', 'One', NULL, {NOON});
             INSERT INTO playlist VALUES('LPabcdefgh', 'Mine');
             INSERT INTO playlist_song_map VALUES(1, 'LPabcdefgh', 'aaaaaaaaaaa', 0);"
        );
        let file = d.join("old.backup");
        zipped(&file, &[("settings.preferences_pb", b"x"), (DATABASE, &library(&d, &sql))]);
        let db = Db::open(&d.join("pc.db")).unwrap();
        restore(&db, &Web::new(), &file, &d.join("safe.backup"), 9).unwrap();
        assert_eq!(db.local_playlists()[0].count, 1);
        assert_eq!(taste::likes(&db).len(), 1);
        assert!(taste::follows(&db, "UCone"));
    }

    #[test]
    fn the_phones_smaller_export_is_added_once() {
        let d = dir("selective");
        let file = d.join("aura-migracion.json");
        let text = r#"{"type":"aura-selective-backup","version":1,"playlists":[{"name":"Road",
            "tracks":[{"title":"First","artist":"One","youtubeVideoId":"aaaaaaaaaaa"},
                      {"title":"No id","artist":"One"}]}],
            "artists":[{"id":"UCone","name":"One"}],"eqPresets":[{"name":"Loud"}]}"#;
        std::fs::write(&file, text).unwrap();
        let db = Db::open(&d.join("pc.db")).unwrap();
        for _ in 0..2 {
            restore(&db, &Web::new(), &file, &d.join("safe.backup"), 9).unwrap();
            assert_eq!(db.local_playlists().len(), 1);
            assert_eq!(db.local_playlists()[0].count, 1);
            assert!(taste::follows(&db, "UCone"));
        }
        std::fs::write(&file, r#"{"type":"aura-selective-backup"}"#).unwrap();
        assert_eq!(inspect(&file).unwrap_err(), "nothing_inside");
        for other in ["{}", "[1]", "hello"] {
            std::fs::write(&file, other).unwrap();
            assert_eq!(inspect(&file).unwrap_err(), "not_a_backup", "{other}");
        }
    }

    #[test]
    fn a_broken_library_changes_nothing() {
        let d = dir("broken");
        let db = Db::open(&d.join("pc.db")).unwrap();
        let safe = d.join("safe.backup");
        let file = d.join("x.backup");
        let whole = library(&d, SCHEMA);
        for (bytes, error) in [
            (b"not a library".to_vec(), "damaged"),
            (whole[..whole.len() / 2].to_vec(), "damaged"),
            (library(&d, "CREATE TABLE other(x)"), "not_a_backup"),
            (whole, "nothing_inside"),
        ] {
            zipped(&file, &[(DATABASE, &bytes)]);
            assert_eq!(restore(&db, &Web::new(), &file, &safe, 9).unwrap_err(), error);
            assert!(!safe.exists());
        }
    }

    /// A whole copy made here, read by what reads the phone's: everything is where the phone looks.
    #[test]
    fn a_copy_made_here_opens_on_the_phone_and_comes_back() {
        let d = dir("both");
        let db = Db::open(&d.join("pc.db")).unwrap();
        let page =
            restore(&db, &Web::new(), &phone(&d), &d.join("safe.backup"), 9).unwrap().entries;
        db.set_setting("blocked_artists", r#"[{"id":"UCblocked","name":"X"},{"name":"Y"}]"#);
        db.set_setting("session_cookie", "hush");
        db.record_listen("LOCAL:/a.mp3", r#"{"video_id":"LOCAL:/a.mp3"}"#, 50, 9);
        let file = d.join("pc.backup");
        save(&db, &page, &file, None, 1_800_000_000).unwrap();
        assert!(!inspect(&file).unwrap().android, "its own copy, first of all");

        let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        let mut bytes = Vec::new();
        zip.by_name(DATABASE).unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(&bytes[60..64], 48_u32.to_be_bytes(), "the version the phone checks first");
        let path = d.join("on-the-phone.db");
        std::fs::write(&path, &bytes).unwrap();
        let conn = Connection::open(&path).unwrap();
        let one = |sql: &str| -> String {
            conn.query_row(&format!("SELECT CAST(({sql}) AS TEXT)"), [], |r| r.get(0)).unwrap()
        };
        assert_eq!(one("SELECT integrity_check FROM pragma_integrity_check"), "ok");
        assert_eq!(one("SELECT COUNT(*) FROM pragma_foreign_key_check"), "0");
        assert_eq!(
            one("SELECT identity_hash FROM room_master_table WHERE id = 42"),
            "2a865da04524f0b4bc50ce1cf35c708c"
        );
        assert_eq!(one("SELECT likedDate FROM song WHERE liked"), NOON.to_string());
        assert_eq!(one("SELECT timestamp FROM event"), NOON.to_string());
        assert_eq!(one("SELECT playTime FROM event"), "200000");
        assert_eq!(one("SELECT COUNT(*) FROM song WHERE id LIKE 'LOCAL%'"), "0");
        assert_eq!(one("SELECT followedByUserAt FROM artist WHERE id = 'UCone'"), NOON.to_string());
        assert_eq!(one("SELECT COUNT(*) FROM artist WHERE followedByUserAt IS NOT NULL"), "1");
        assert_eq!(one("SELECT browseId FROM playlist WHERE NOT isEditable"), "PLtheirs");
        assert_eq!(one("SELECT isLocal FROM playlist WHERE id = 'LPabcdefgh'"), "1");
        assert_eq!(one("SELECT isLocal FROM playlist WHERE browseId = 'PLmine'"), "0");
        assert_eq!(
            one("SELECT group_concat(contextId || ' ' || songId, ',') FROM
                 (SELECT * FROM enhanced_shuffle_played WHERE contextId = 'PL:LPabcdefgh'
                  ORDER BY playedAt)"),
            "PL:LPabcdefgh aaaaaaaaaaa,PL:LPabcdefgh bbbbbbbbbbb"
        );
        assert_eq!(
            one("SELECT COUNT(DISTINCT playedAt) FROM enhanced_shuffle_played"),
            one("SELECT COUNT(*) FROM enhanced_shuffle_played")
        );
        assert_eq!(
            one(
                "SELECT cycleCount FROM enhanced_shuffle_context WHERE contextId = 'PL:LPabcdefgh'"
            ),
            "3"
        );
        assert_eq!(
            one("SELECT lyrics FROM lyrics WHERE userEdited"),
            "[00:01.50]Hi\n[00:03.00]there"
        );

        let back = read(&mut zip, "", 9).unwrap();
        let hidden = back.tables["reco_store"].clone();
        let hidden = hidden.rows.iter().find(|r| r[0] == "dislikes").unwrap()[2].to_string();
        assert!(hidden.contains("UCblocked"));
        let other = Db::open(&d.join("other.db")).unwrap();
        let phone_only = d.join("phone-only.backup");
        let entries: Vec<(String, Vec<u8>)> = (0..zip.len())
            .map(|i| {
                let mut e = zip.by_index(i).unwrap();
                let mut bytes = Vec::new();
                e.read_to_end(&mut bytes).unwrap();
                assert!(!String::from_utf8_lossy(&bytes).contains("hush"), "{}", e.name());
                (e.name().to_owned(), bytes)
            })
            .filter(|(name, _)| name != "manifest.json" && name != "data.json")
            .collect();
        let entries: Vec<_> = entries.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        zipped(&phone_only, &entries);
        restore(&other, &Web::new(), &phone_only, &d.join("safe.backup"), 9).unwrap();
        let titles = |db: &Db| {
            let mut all: Vec<_> =
                db.local_playlists().into_iter().map(|p| (p.title, p.count)).collect();
            all.sort();
            all
        };
        assert_eq!(titles(&other), titles(&db));
        assert_eq!(taste::likes(&other)[0].at_ms, taste::likes(&db)[0].at_ms);
        assert_eq!(db.reco("continuation_skip_memory"), other.reco("continuation_skip_memory"));
        assert_eq!(db.reco("user_artist_faith"), other.reco("user_artist_faith"));

        let some = Choice { parts: vec![Part::Likes], playlists: vec![] };
        save(&db, &page, &file, Some(&some), 1).unwrap();
        let zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        assert!(!is_copy(&zip), "the phone would replace its library with only this");
    }

    /// What was picked, for every Aura: the same file, with its own part or with only the phone's.
    #[test]
    fn a_copy_with_parts_goes_to_the_phone_and_to_another_computer() {
        let d = dir("parts");
        let db = Db::open(&d.join("pc.db")).unwrap();
        db.create_local_playlist("Takes the first number", 1).unwrap();
        let page =
            restore(&db, &Web::new(), &phone(&d), &d.join("safe.backup"), 9).unwrap().entries;
        db.shuffle_mark("OL:PLother", "aaaaaaaaaaa").unwrap();
        db.shuffle_mark("OL:PLnew", "aaaaaaaaaaa").unwrap();
        db.shuffle_mark("AL:LOCALALBUM:x", "LOCAL:/a.mp3").unwrap();
        db.shuffle_mark("PL:LOCALPLAYLIST:99", "aaaaaaaaaaa").unwrap();
        let ids: Vec<i64> = db.local_playlists().iter().map(|p| p.id).collect();
        let parts = vec![Part::Playlists, Part::Shuffle, Part::Following];
        let file = d.join("pc.backup");
        let choice = Choice { parts: parts.clone(), playlists: ids };
        save(&db, &page, &file, Some(&choice), 1_800_000_000).unwrap();

        let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        assert!(!is_copy(&zip));
        let names: Vec<String> = zip.file_names().map(str::to_owned).collect();
        let own = ["manifest.json", "data.json", ABOUT];
        assert!(names.iter().all(|n| own.contains(&n.as_str()) || n.starts_with(INSIDE)));
        let entries: Vec<(String, Vec<u8>)> = names
            .iter()
            .filter(|n| *n != "manifest.json" && *n != "data.json")
            .map(|n| (n.clone(), super::super::entry(&mut zip, n).unwrap()))
            .collect();
        let entries: Vec<_> = entries.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        let phones = d.join("phones.backup");
        zipped(&phones, &entries);
        assert_eq!(inspect(&phones).unwrap().created_at, 1_800_000_000);

        for (i, copy) in [&file, &phones].into_iter().enumerate() {
            let other = Db::open(&d.join(format!("other{i}.db"))).unwrap();
            other.shuffle_mark("OL:PLother", "bbbbbbbbbbb").unwrap();
            other.shuffle_mark("OL:PLnew", "bbbbbbbbbbb").unwrap();
            other.shuffle_restart("OL:PLnew").unwrap();
            for _ in 0..2 {
                let back = restore(&other, &Web::new(), copy, &d.join("safe.backup"), 9).unwrap();
                assert!(back.entries[super::super::PERSONAL].contains("MPREb_1"));
                let mine = other.local_playlists().into_iter().find(|l| l.title == "Mine").unwrap();
                let lap = other.shuffle_lap(&format!("PL:LOCALPLAYLIST:{}", mine.id));
                assert_eq!(lap.ids, ["aaaaaaaaaaa", "bbbbbbbbbbb"], "the same list, by its name");
                assert_eq!(lap.epoch, 3);
                let theirs = other.shuffle_lap("OL:PLother");
                assert_eq!(theirs.ids, ["bbbbbbbbbbb", "aaaaaaaaaaa"], "added to what played here");
                assert!(other.shuffle_lap("OL:PLnew").ids.is_empty(), "a lap that ended stays so");
                assert_eq!(other.shuffle_laps().len(), 4, "nothing of a list that is not here");
                assert!(taste::follows(&other, "UCone"));
                assert!(taste::likes(&other).is_empty(), "not picked");
            }
        }

        // The same list, that goes here by another name.
        let other = Db::open(&d.join("named.db")).unwrap();
        let conn = rusqlite::Connection::open(d.join("pc.db")).unwrap();
        let sql = "SELECT created_at FROM local_playlists WHERE title = 'Mine'";
        let created = conn.query_row(sql, [], |r| r.get(0)).unwrap();
        drop(conn);
        let id = other.create_local_playlist("Mine", created).unwrap();
        restore(&other, &Web::new(), &file, &d.join("safe.backup"), 9).unwrap();
        assert_eq!(other.shuffle_lap(&format!("PL:LOCALPLAYLIST:{id}")).ids.len(), 2);

        let newer = br#"{"type":"aura-parts","version":2}"#;
        zipped(&phones, &[(ABOUT, newer)]);
        assert_eq!(inspect(&phones).unwrap_err(), "newer");
    }

    #[test]
    fn lyrics_go_and_come_back_as_text() {
        let text = "[00:01.00]{agent:v2}<00:01.00>One <00:01.50>two\n[00:03.00]Plain";
        let l = lyrics::from_text(text, "x").unwrap();
        assert_eq!(l.lines[0].agent.as_deref(), Some("v2"));
        assert_eq!(l.lines[0].text, "One two");
        assert_eq!(l.lines[0].words.as_ref().unwrap().len(), 2);
        assert_eq!(lyrics::to_text(&l), text);
        let later = Lyrics { offset_ms: 500, ..l };
        assert!(lyrics::to_text(&later).ends_with("[00:03.50]Plain"));
        assert_eq!(lyrics::to_text(&lyrics::from_text("a\nb", "x").unwrap()), "a\nb");
        assert!(lyrics::from_text("LYRICS_NOT_FOUND", "x").is_none());
    }
}
