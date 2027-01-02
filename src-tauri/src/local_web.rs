//! What the web knows of the user's own music. Each file, album and artist on this computer or in
//! their cloud is matched to the one YouTube Music has, and from then on it is that song, album or
//! artist everywhere in the app, only played from the user's file: with its likes, radio, artist
//! page and the tracks of the album they don't have. Aura on Android does it in `CloudStreamingLink`.
//!
//! A wrong match is worse than none: a song has to agree in title, version, artist and length, and an
//! album in its title and in the songs the user has of it. An artist is the one of that very name;
//! when there are several, the one whose page has something of what the user has of them.
//!
//! Nothing is written to the user's files. What is looked up stays out of the account's search
//! history, and what was found is kept, so it is there offline.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ::discography::item::{seconds, Item};
use ::discography::titles::{fold, is_live, same_title, version_markers};
use aura_reco::no_repeat_key::{normalize_artist, version_of};
use innertube::models::metadata::ArtistRun;
use innertube::{AlbumPage, ArtistCarousel, BrowseItem, InnerTube, SongItem};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::{now_secs, Db, LocalTrack};
use crate::local::{self, primary_artist, ALBUM_PREFIX, ARTIST_PREFIX, UNKNOWN_ARTIST};
use crate::lookup;
use crate::orchestrator::ResolveError;
use crate::state::AppState;

pub const SCHEMA: &str = r#"
    -- The song each file is on YouTube Music. An empty `video_id` is "looked for and not found".
    CREATE TABLE IF NOT EXISTS local_twins (
        path      TEXT PRIMARY KEY,
        video_id  TEXT NOT NULL,
        song_json TEXT NOT NULL,
        at        INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS local_twins_video ON local_twins(video_id);
    -- The same for `LOCALALBUM:` and `LOCALARTIST:` ids.
    CREATE TABLE IF NOT EXISTS local_web (
        id     TEXT PRIMARY KEY,
        web_id TEXT NOT NULL,
        json   TEXT NOT NULL,
        at     INTEGER NOT NULL
    );
"#;

/// `stream_client` of a song played from the user's disk, and from their cloud.
pub const LOCAL: &str = "local";
pub const CLOUD: &str = "cloud";

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// An album's page is read again after this long.
const FRESH: i64 = DAY;
/// Something not found is looked for again after this long: sooner when the user opens its page.
const NOT_FOUND_OPENED: i64 = HOUR;
const NOT_FOUND: i64 = 7 * DAY;
/// A rip and the stream of the same recording differ by a second or two of silence.
const LENGTH_SLACK: u32 = 6;
/// Songs of an album asked about to find it, and albums read to tell which one it is.
const ALBUM_SONGS: usize = 4;
const ALBUM_READS: usize = 6;
/// Songs looked for one by one when a page opens. The rest wait for [`spawn_links`].
const SONGS_AT_ONCE: usize = 12;
const BETWEEN_LINKS: Duration = Duration::from_secs(8);
/// Albums, and artists, asked about in one pass.
const LINKS_A_PASS: usize = 100;
const LINK_PASS: Duration = Duration::from_secs(30 * 60);

/// YouTube Music did not answer. Not the same as having no such thing.
#[derive(Debug)]
struct NoAnswer;

/// An album's web page as it is kept. [`AlbumPage`] itself does not read back from JSON.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Kept {
    title: Option<String>,
    artist: Option<String>,
    artist_id: Option<String>,
    artist_runs: Vec<ArtistRun>,
    artist_thumbnail: Option<String>,
    description: Option<String>,
    thumbnail: Option<String>,
    items: Vec<SongItem>,
    explicit: bool,
    playlist_id: Option<String>,
    in_library: bool,
    sections: Vec<KeptShelf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeptShelf {
    title: String,
    items: Vec<Item>,
    more_browse_id: Option<String>,
    more_params: Option<String>,
}

impl From<AlbumPage> for Kept {
    fn from(p: AlbumPage) -> Self {
        let shelf = |s: ArtistCarousel| KeptShelf {
            title: s.title,
            items: s.items.iter().map(Item::card).collect(),
            more_browse_id: s.more_browse_id,
            more_params: s.more_params,
        };
        Self {
            title: p.title,
            artist: p.artist,
            artist_id: p.artist_id,
            artist_runs: p.artist_runs,
            artist_thumbnail: p.artist_thumbnail,
            description: p.description,
            thumbnail: p.thumbnail,
            items: p.items,
            explicit: p.explicit,
            playlist_id: p.playlist_id,
            in_library: p.in_library,
            sections: p.sections.into_iter().map(shelf).collect(),
        }
    }
}

struct Web {
    /// Empty when it was looked for and not found.
    id: String,
    json: String,
    at: i64,
}

impl Web {
    fn album(&self) -> Option<Kept> {
        (!self.id.is_empty()).then(|| serde_json::from_str(&self.json).ok()).flatten()
    }
}

// --- the tables ----------------------------------------------------------------------------------

impl Db {
    /// What is known of these files. `None` is one looked for a while ago and not found; one that is
    /// not in the answer has yet to be looked for.
    pub(crate) fn twins_of(&self, paths: &[&str]) -> HashMap<String, Option<SongItem>> {
        let conn = self.conn();
        let now = now_secs();
        let mut out = HashMap::with_capacity(paths.len());
        for part in paths.chunks(500) {
            let holes = vec!["?"; part.len()].join(",");
            let sql = format!(
                "SELECT path, video_id, song_json, at FROM local_twins WHERE path IN ({holes})"
            );
            let Ok(mut stmt) = conn.prepare(&sql) else { continue };
            let rows = stmt.query_map(rusqlite::params_from_iter(part), |r| {
                let (path, id): (String, String) = (r.get(0)?, r.get(1)?);
                let (json, at): (String, i64) = (r.get(2)?, r.get(3)?);
                Ok((path, id, json, at))
            });
            let Ok(rows) = rows else { continue };
            let known =
                rows.flatten().filter(|(_, id, _, at)| !id.is_empty() || now - at < NOT_FOUND);
            out.extend(known.map(|(path, _, json, _)| (path, serde_json::from_str(&json).ok())));
        }
        out
    }

    fn twins_in(&self, tracks: &[LocalTrack]) -> HashMap<String, Option<SongItem>> {
        self.twins_of(&tracks.iter().map(|t| t.path.as_str()).collect::<Vec<_>>())
    }

    fn twins_for(&self, rows: &[SongItem]) -> HashMap<String, Option<SongItem>> {
        let paths = rows.iter().filter_map(|r| local::song_path(&r.video_id));
        self.twins_of(&paths.collect::<Vec<_>>())
    }

    /// `None` is a song that was looked for and not found.
    fn put_twins(&self, twins: &[(String, Option<SongItem>)]) {
        let mut conn = self.conn();
        let Ok(tx) = conn.transaction() else { return };
        for (path, song) in twins {
            let id = song.as_ref().map_or("", |s| s.video_id.as_str());
            let json = song.as_ref().and_then(|s| serde_json::to_string(s).ok());
            let _ = tx.execute(
                "INSERT OR REPLACE INTO local_twins(path, video_id, song_json, at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![path, id, json.unwrap_or_default(), now_secs()],
            );
        }
        let _ = tx.commit();
    }

    /// The best sounding of a kind first, and one here before one in the cloud.
    pub fn files_of(&self, video_id: &str) -> Vec<String> {
        let conn = self.conn();
        let sql = "SELECT path FROM local_twins WHERE video_id = ?1 ORDER BY path";
        let Ok(mut stmt) = conn.prepare_cached(sql) else { return Vec::new() };
        let rows = stmt.query_map([video_id], |r| r.get::<_, String>(0));
        let mut paths: Vec<String> = rows.into_iter().flatten().flatten().collect();
        drop(stmt);
        drop(conn);
        if paths.len() > 1 {
            paths.sort_by_cached_key(|p| std::cmp::Reverse(rank(self.own_track(p).as_ref())));
        }
        paths
    }

    /// A file that would not play as this song: the web's copy does from now on.
    pub fn distrust_own_files(&self, video_id: &str) {
        let paths = self.files_of(video_id);
        self.put_twins(&paths.into_iter().map(|p| (p, None)).collect::<Vec<_>>());
    }

    fn web_of(&self, id: &str) -> Option<Web> {
        self.conn()
            .query_row("SELECT web_id, json, at FROM local_web WHERE id = ?1", [id], |r| {
                Ok(Web { id: r.get(0)?, json: r.get(1)?, at: r.get(2)? })
            })
            .optional()
            .ok()
            .flatten()
    }

    fn put_web(&self, id: &str, web_id: &str, json: &str) {
        let _ = self.conn().execute(
            "INSERT OR REPLACE INTO local_web(id, web_id, json, at) VALUES (?1, ?2, ?3, ?4)",
            params![id, web_id, json, now_secs()],
        );
    }

    /// The cover or photo found for a local album or artist.
    pub(crate) fn web_picture(&self, id: &str) -> Option<String> {
        let conn = self.conn();
        let sql = "SELECT json_extract(json, '$.thumbnail') FROM local_web
                   WHERE id = ?1 AND web_id != ''";
        let mut stmt = conn.prepare_cached(sql).ok()?;
        stmt.query_row([id], |r| r.get(0)).ok().flatten()
    }

    /// The YouTube Music id found for a local album or artist.
    pub(crate) fn web_id(&self, id: &str) -> Option<String> {
        self.web_of(id).map(|w| w.id).filter(|id| !id.is_empty())
    }

    /// The user's albums, by their key, and their artists, that are not known on the web and were
    /// not asked about lately: `n` of each at most, those with most songs first.
    /// What older rules did not find is worth another look.
    fn look_again(&self) {
        const KEY: &str = "local_web_rules";
        if self.get_setting(KEY).as_deref() != Some(RULES) {
            let sql = "DELETE FROM local_twins WHERE video_id = '';
                       DELETE FROM local_web WHERE web_id = '';";
            if self.conn().execute_batch(sql).is_ok() {
                self.set_setting(KEY, RULES);
            }
        }
    }

    fn unlinked(&self, n: usize) -> (Vec<String>, Vec<String>) {
        let most = |column: &str| -> Vec<String> {
            let conn = self.conn();
            let sql = format!(
                "SELECT {column} FROM (
                    SELECT {column} FROM local_tracks UNION ALL SELECT {column} FROM cloud_tracks
                 ) GROUP BY {column} ORDER BY COUNT(*) DESC"
            );
            let Ok(mut stmt) = conn.prepare(&sql) else { return Vec::new() };
            stmt.query_map([], |r| r.get(0)).map(|r| r.flatten().collect()).unwrap_or_default()
        };
        let pending = |id: String| {
            let web = self.web_of(&id);
            web.is_none_or(|w| w.id.is_empty() && now_secs() - w.at >= NOT_FOUND)
        };
        let albums = most("album_key").into_iter();
        let albums = albums.filter(|key| pending(format!("{ALBUM_PREFIX}{key}"))).take(n);
        let albums = albums.collect();
        let mut seen = HashSet::new();
        let artists = most("artist").into_iter().map(|line| primary_artist(&line).to_owned());
        let artists = artists.filter(|name| name != UNKNOWN_ARTIST && seen.insert(name.clone()));
        let artists = artists.filter(|name| pending(format!("{ARTIST_PREFIX}{name}"))).take(n);
        (albums, artists.collect())
    }
}

// --- playing ---------------------------------------------------------------------------------------

/// Which copy of a song to play: lossless here, lossless in the cloud, any here, any in the cloud.
fn rank(t: Option<&LocalTrack>) -> u8 {
    t.map_or(0, |t| {
        1 + u8::from(!t.path.starts_with(crate::cloud::SCHEME))
            + 2 * u8::from(crate::own::is_lossless(&t.facts))
    })
}

/// The file on this disk of a cloud song, when it is no worse than the cloud's.
pub(crate) fn nearer_copy(db: &Db, id: &str) -> Option<String> {
    if !id.starts_with(crate::cloud::SCHEME) {
        return None;
    }
    let cloud = db.own_track(id)?;
    if cloud.duration_secs == 0 || cloud.artist == UNKNOWN_ARTIST {
        return None;
    }
    let key = track_key(&cloud);
    let same = |t: &LocalTrack| {
        t.duration_secs > 0
            && t.duration_secs.abs_diff(cloud.duration_secs) <= 2
            && track_key(t) == key
            && rank(Some(t)) > rank(Some(&cloud))
            && Path::new(&t.path).is_file()
    };
    let near = db.local_tracks_led_by(&crate::own::lead_key(&cloud.artist));
    near.into_iter().filter(same).max_by_key(|t| rank(Some(t))).map(|t| t.path)
}

/// The user's own file of this song, to play instead of the stream. When it can't be opened now,
/// why; `Err(None)` when there is none.
pub async fn own_file(
    db: &Db,
    video_id: &str,
) -> Result<crate::orchestrator::PlaybackData, Option<ResolveError>> {
    let mut why = None;
    for path in db.files_of(video_id) {
        if path.starts_with(crate::cloud::SCHEME) {
            match crate::cloud::playback_data(db, video_id, &path).await {
                Ok(data) => return Ok(data),
                Err("missing") => {}
                Err(code) => why = Some(ResolveError::cloud(code)),
            }
        } else if let Ok(data) = local::playback_data(video_id, &path) {
            return Ok(data);
        } else if local::is_out_of_reach(db, &path) {
            why = Some(ResolveError::DriveUnplugged);
        }
    }
    Err(why)
}

/// Where a song plays from, as the player says it: "cloud", "computer" or "streaming"; and whether
/// that is a copy Aura downloaded. `client` is what served it, when it has been loaded.
pub fn source_of(db: &Db, song: &SongItem, client: &str) -> (&'static str, bool) {
    let own = song.own || client == LOCAL || client == CLOUD;
    let path = match local::song_path(&song.video_id) {
        Some(path) => Some(path.to_owned()),
        None if own => db.files_of(&song.video_id).into_iter().next(),
        None => None,
    };
    match path {
        Some(id) if id.starts_with(crate::cloud::SCHEME) => {
            // Downloaded from there, it is still the cloud's song.
            if crate::cloud::offline::file_of(db, &id).is_some() {
                return ("cloud", true);
            }
            // The same song on this disk plays in its place when it sounds as good.
            if local::is_local_song(&song.video_id) && nearer_copy(db, &id).is_some() {
                return ("computer", false);
            }
            ("cloud", false)
        }
        Some(_) => ("computer", false),
        None => {
            let kept = db.downloaded_file(&song.video_id, crate::downloads::Kind::Offline);
            ("streaming", client == crate::downloads::OFFLINE || kept.is_some())
        }
    }
}

/// Whether [`own_file`] has one on this disk: it plays with no connection.
pub fn on_disk(db: &Db, video_id: &str) -> bool {
    db.files_of(video_id).iter().any(|p| Path::new(p).is_file())
}

// --- the same thing or not ---------------------------------------------------------------------------

/// A title without what every store writes its own way. Live versions and remixes keep their mark.
pub(crate) fn title_key(title: &str, artist: &str) -> String {
    let key = version_of(title, Some(artist));
    let key = key.split('|').next().unwrap_or_default().trim();
    if key.is_empty() {
        title.trim().to_lowercase()
    } else {
        key.to_owned()
    }
}

fn track_key(t: &LocalTrack) -> String {
    title_key(&t.title, primary_artist(&t.artist))
}

fn song_key(s: &SongItem) -> String {
    title_key(&s.title, s.artist_names().first().copied().unwrap_or_default())
}

/// `None` when either doesn't say how long it is.
fn length_gap(t: &LocalTrack, s: &SongItem) -> Option<u32> {
    let own = u32::try_from(t.duration_secs).ok().filter(|d| *d > 0)?;
    Some(own.abs_diff(seconds(s.duration.as_deref())?))
}

/// Within an album already known to be the right one: the title, and no other length.
fn same_track(t: &LocalTrack, s: &SongItem) -> bool {
    track_key(t) == song_key(s) && length_gap(t, s).is_none_or(|gap| gap <= LENGTH_SLACK)
}

/// Whether `names` credits `artist`. The whole line counts too: a duo is one name in a file's tag
/// and two on the web.
pub(crate) fn credits(artist: &str, line: &str, runs: &[ArtistRun]) -> bool {
    // "The Jackson 5" in one place is "Jackson 5" in the other.
    let name = |raw: &str| {
        let name = normalize_artist(raw);
        name.strip_prefix("the ").map(str::to_owned).unwrap_or(name)
    };
    let wanted = name(artist);
    !wanted.is_empty() && (name(line) == wanted || runs.iter().any(|r| name(&r.text) == wanted))
}

/// The ways to type a song or an album into the search box, best first. YouTube Music suggests
/// nothing at all for a long line, or for one with a version and an artist in it.
fn phrases(title: &str, artist: &str) -> Vec<String> {
    let bare = title.split(['(', '[']).next().unwrap_or_default().trim();
    let bare = if bare.is_empty() { title } else { bare };
    let mut all: Vec<String> = Vec::new();
    for text in [format!("{bare} {artist}"), bare.to_owned(), title.to_owned()] {
        if !all.contains(&text) {
            all.push(text);
        }
    }
    all
}

/// The same recording with nothing else to go by: title, version, artist and length.
fn same_song(t: &LocalTrack, s: &SongItem) -> bool {
    track_key(t) == song_key(s)
        && sung_by(t, s)
        && length_gap(t, s).is_some_and(|gap| gap <= LENGTH_SLACK)
}

fn sung_by(t: &LocalTrack, s: &SongItem) -> bool {
    credits(&t.artist, &s.artists, &s.artist_runs)
        || credits(primary_artist(&t.artist), &s.artists, &s.artist_runs)
        || s.artist_names().iter().any(|n| credits(primary_artist(&t.artist), n, &[]))
}

fn same_record(own: &str, web: &str) -> bool {
    let markers = |t: &str| {
        let mut m = version_markers(t);
        m.remove("feat");
        m
    };
    same_title(own, web) && is_live(own) == is_live(web) && markers(own) == markers(web)
}

/// Which web song each of `tracks` is, by index, each used once. A song that comes twice in an album
/// goes to the file of its place.
fn pair(tracks: &[LocalTrack], songs: &[SongItem]) -> Vec<Option<usize>> {
    let mut taken = HashSet::new();
    tracks
        .iter()
        .map(|t| {
            let near = |i: &usize| {
                let place = usize::try_from(t.track_no).is_ok_and(|n| n == i + 1);
                (!place, length_gap(t, &songs[*i]).unwrap_or(LENGTH_SLACK))
            };
            let at = (0..songs.len())
                .filter(|i| !taken.contains(i) && same_track(t, &songs[*i]))
                .min_by_key(near)?;
            taken.insert(at);
            Some(at)
        })
        .collect()
}

/// How well a web album fits the user's: `None` when it is another record.
fn fit(tracks: &[LocalTrack], page: &AlbumPage) -> Option<(usize, bool)> {
    let first = tracks.first()?;
    let title = page.title.as_deref()?;
    if !same_record(&first.album, title) {
        return None;
    }
    let found = pair(tracks, &page.items).iter().flatten().count();
    let line = page.artist.as_deref().unwrap_or_default();
    let owner = tracks.iter().filter_map(|t| t.album_artist.as_deref());
    let by = owner
        .chain(tracks.iter().map(|t| primary_artist(&t.artist)))
        .any(|a| a != UNKNOWN_ARTIST && credits(a, line, &page.artist_runs));
    // Three songs of the same names and lengths are proof enough of a compilation.
    let enough = found * 2 >= tracks.len() && (found >= 3 || (by && found >= 1));
    enough.then(|| (found, fold(&first.album) == fold(title)))
}

// --- looking -----------------------------------------------------------------------------------------

/// Raised when more is found than before, for what was not found to be looked for again.
const RULES: &str = "2";

/// Whether this can be an artist's name: not a track number, nor the site a file came from.
fn is_name(name: &str) -> bool {
    let number = name.len() < 3 && name.bytes().all(|b| b.is_ascii_digit());
    let varied = matches!(
        fold(name).as_str(),
        "" | "various"
            | "various artists"
            | "varios"
            | "varios artistas"
            | "unknown"
            | "desconocido"
    );
    !(number || varied || name == UNKNOWN_ARTIST || name.contains(".com") || name.contains('/'))
}

/// The names to look an artist up by: theirs, and the first one's when a line credits several or
/// ends in the site it came from.
fn names_of(line: &str) -> Vec<&str> {
    let clean = line.split('|').next().unwrap_or(line).trim();
    let mut names = vec![clean];
    // A duo is found whole; two who only sing together are not.
    for first in [primary_artist(clean), clean.split(" & ").next().unwrap_or(clean)] {
        if !names.contains(&first) {
            names.push(first);
        }
    }
    names.retain(|n| is_name(n));
    names
}

struct Finder<'a> {
    state: &'a Arc<AppState>,
    client: &'a innertube::YouTubeClient,
    /// Someone is looking at the page: searches may go as the account when they have to.
    opened: bool,
}

impl<'a> Finder<'a> {
    fn new(state: &'a Arc<AppState>, opened: bool) -> Result<Self, String> {
        Ok(Self { state, client: crate::commands::metadata_client(state)?, opened })
    }

    async fn search<T, F>(&self, search: impl Fn(InnerTube) -> F) -> Result<T, NoAnswer>
    where
        F: Future<Output = Result<T, innertube::Error>>,
    {
        let locale = lookup::locale(&self.state.db);
        let account = self.state.it.as_account_in(locale.clone()).filter(|_| self.opened);
        let anonymous = self.state.it.anonymous_in(locale);
        lookup::ask(&anonymous, account.as_ref(), search).await.map_err(|_| NoAnswer)
    }

    async fn cards(&self, text: &str, kind: &str) -> Result<Vec<BrowseItem>, NoAnswer> {
        self.search(|it| async move { it.search_cards(self.client, text, kind).await }).await
    }

    /// The channel of the artist called `name`, who made `tracks`.
    async fn artist_named(
        &self,
        name: &str,
        tracks: &[LocalTrack],
    ) -> Result<Option<String>, NoAnswer> {
        for name in names_of(name) {
            let mut same = self.cards(name, "artists").await?;
            same.retain(|c| c.id.starts_with("UC") && credits(name, &c.title, &[]));
            same.truncate(3);
            if same.len() > 1 {
                let titles: HashSet<String> = tracks
                    .iter()
                    .flat_map(|t| [track_key(t), fold(&t.album)])
                    .filter(|t| !t.is_empty())
                    .collect();
                for card in &same {
                    let Ok(page) = self.state.it.artist(self.client, &card.id).await else {
                        continue;
                    };
                    let records = page.sections.iter().flat_map(|s| &s.items);
                    let mut records = records.filter(|i| i.kind == "album");
                    if page.top_songs.iter().any(|s| titles.contains(&song_key(s)))
                        || records.any(|r| titles.contains(&fold(&r.title)))
                    {
                        return Ok(Some(card.id.clone()));
                    }
                }
            }
            // The first is the one most people mean.
            if let Some(card) = same.into_iter().next() {
                return Ok(Some(card.id));
            }
        }
        Ok(None)
    }

    async fn suggested(&self, text: &str) -> Result<Vec<BrowseItem>, NoAnswer> {
        let (it, db) = (&self.state.it, &self.state.db);
        let found = lookup::while_typing(it, self.client, db, text.trim()).await;
        found.map(|s| s.items).map_err(|_| NoAnswer)
    }

    async fn album(&self, id: &str) -> Result<AlbumPage, NoAnswer> {
        self.state.it.album(self.client, id).await.map_err(|_| NoAnswer)
    }

    /// The songs suggested for a file that may be it. They don't say how long they are.
    async fn candidates(&self, t: &LocalTrack) -> Result<Vec<SongItem>, NoAnswer> {
        for text in phrases(&t.title, primary_artist(&t.artist)) {
            let found = self.suggested(&text).await?;
            let songs = found.into_iter().filter(|b| b.kind == "song").map(as_song);
            let songs: Vec<_> =
                songs.filter(|s| track_key(t) == song_key(s) && sung_by(t, s)).collect();
            if !songs.is_empty() {
                return Ok(songs);
            }
        }
        Ok(Vec::new())
    }

    /// The song a file is. Its album's page says how long the web's is.
    async fn song(&self, t: &LocalTrack) -> Result<Option<SongItem>, NoAnswer> {
        if t.duration_secs <= 0 || t.artist == UNKNOWN_ARTIST {
            return Ok(None);
        }
        if self.opened {
            // A search says how long each is. One that is refused is no reason to give up.
            let text = format!("{} {}", t.title, primary_artist(&t.artist));
            let text = text.as_str();
            let found =
                self.search(|it| async move { it.search_songs(self.client, text, false).await });
            let mut songs = found.await.map(|r| r.items).unwrap_or_default().into_iter();
            if let Some(song) = songs.find(|s| same_song(t, s)) {
                return Ok(Some(song));
            }
        }
        let mut read = HashSet::new();
        for song in self.candidates(t).await? {
            if same_song(t, &song) {
                return Ok(Some(song));
            }
            let Some(album) = song.album_id.filter(|a| read.len() < 2 && read.insert(a.clone()))
            else {
                continue;
            };
            let page = self.album(&album).await?;
            if let Some(hit) = page.items.into_iter().find(|s| same_song(t, s)) {
                return Ok(Some(hit));
            }
        }
        Ok(None)
    }

    /// The album `tracks` are, wherever they lead: the downloads they came from, the search box, the
    /// albums of their songs, and the artist's own page.
    async fn find_album(
        &self,
        tracks: &[LocalTrack],
        known: &[SongItem],
    ) -> Result<Option<(String, AlbumPage)>, NoAnswer> {
        let Some(first) = tracks.first() else { return Ok(None) };
        let owner = first.album_artist.as_deref().unwrap_or(primary_artist(&first.artist));
        let mut look = Look { finder: self, tracks, read: HashSet::new(), best: None };
        for song in known {
            if look.at(song.album_id.as_deref()).await? {
                return Ok(look.found());
            }
        }
        let is_it = |i: &&BrowseItem| i.kind == "album" && same_record(&first.album, &i.title);
        for text in phrases(&first.album, owner) {
            for card in self.suggested(&text).await?.iter().filter(is_it) {
                if look.at(Some(&card.id)).await? {
                    return Ok(look.found());
                }
            }
            if look.best.is_some() {
                return Ok(look.found());
            }
        }
        let text = format!("{} {owner}", first.album);
        for card in self.cards(&text, "albums").await.unwrap_or_default().iter().filter(is_it) {
            if look.at(Some(&card.id)).await? {
                return Ok(look.found());
            }
        }
        if look.best.is_some() {
            return Ok(look.found());
        }
        let mut artists: Vec<String> = known.iter().filter_map(|s| s.artist_id.clone()).collect();
        let step = tracks.len().div_ceil(ALBUM_SONGS).max(1);
        for track in tracks.iter().step_by(step) {
            for song in self.candidates(track).await? {
                if look.at(song.album_id.as_deref()).await? {
                    return Ok(look.found());
                }
                artists.extend(song.artist_id);
            }
            if look.best.is_some() {
                return Ok(look.found());
            }
        }
        let mut asked = HashSet::new();
        artists.retain(|a| a.starts_with("UC") && asked.insert(a.clone()));
        for id in artists.iter().take(2) {
            for card in self.records_of(id).await?.iter().filter(is_it) {
                if look.at(Some(&card.id)).await? {
                    return Ok(look.found());
                }
            }
        }
        Ok(look.found())
    }

    /// Every album and single on an artist's page, and on the lists behind it.
    async fn records_of(&self, artist: &str) -> Result<Vec<BrowseItem>, NoAnswer> {
        let it = &self.state.it;
        let page = it.artist(self.client, artist).await.map_err(|_| NoAnswer)?;
        let mut out = Vec::new();
        for shelf in page.sections {
            if shelf.items.first().is_none_or(|i| i.kind != "album") {
                continue;
            }
            out.extend(shelf.items);
            if let Some(more) = shelf.more_browse_id {
                let grid = it.browse_grid(self.client, &more, shelf.more_params.as_deref()).await;
                out.extend(grid.unwrap_or_default());
            }
        }
        Ok(out)
    }
}

/// The albums read so far while looking for one.
struct Look<'a> {
    finder: &'a Finder<'a>,
    tracks: &'a [LocalTrack],
    read: HashSet<String>,
    best: Option<((usize, bool), String, AlbumPage)>,
}

impl Look<'_> {
    /// Read this one, if it wasn't. True once there is nothing better to look for.
    async fn at(&mut self, id: Option<&str>) -> Result<bool, NoAnswer> {
        let Some(id) = id.filter(|i| i.starts_with("MPRE")) else { return Ok(false) };
        if self.read.len() >= ALBUM_READS || !self.read.insert(id.to_owned()) {
            return Ok(false);
        }
        let page = self.finder.album(id).await?;
        let Some(fit) = fit(self.tracks, &page) else { return Ok(false) };
        if self.best.as_ref().is_none_or(|(best, ..)| fit > *best) {
            self.best = Some((fit, id.to_owned(), page));
        }
        Ok(fit == (self.tracks.len(), true))
    }

    fn found(self) -> Option<(String, AlbumPage)> {
        self.best.map(|(_, id, page)| (id, page))
    }
}

fn as_song(b: BrowseItem) -> SongItem {
    SongItem {
        video_id: b.id,
        title: b.title,
        artists: b.subtitle.unwrap_or_default(),
        artist_id: b.artist_runs.iter().find_map(|r| r.id.clone()),
        artist_runs: b.artist_runs,
        album_id: b.album_id,
        thumbnail: b.thumbnail,
        duration: b.duration,
        explicit: b.explicit,
        is_video: b.is_video,
        ..SongItem::default()
    }
}

// --- the pages ---------------------------------------------------------------------------------------

/// The row of a file that is known on the web: the web's song, as the user's file names it.
fn linked(own: SongItem, web: &SongItem) -> SongItem {
    SongItem {
        title: own.title,
        album: own.album.or_else(|| web.album.clone()),
        duration: own.duration.or_else(|| web.duration.clone()),
        // On this disk, so it is there with no connection.
        thumbnail: own.thumbnail.or_else(|| web.thumbnail.clone()),
        set_video_id: None,
        own: true,
        ..web.clone()
    }
}

/// Put the web's identity on the rows that have one. The second file of the same song keeps its own:
/// lists are keyed by it.
pub(crate) fn link_rows(rows: &mut [SongItem], twins: &HashMap<String, Option<SongItem>>) {
    let mut seen = HashSet::new();
    for row in rows {
        let twin = local::song_path(&row.video_id).and_then(|p| twins.get(p)?.as_ref());
        if let Some(twin) = twin.filter(|t| seen.insert(t.video_id.clone())) {
            *row = linked(std::mem::take(row), twin);
        }
    }
}

/// A file Aura wrote is the song it was asked for: nothing to look up.
pub(crate) fn link_downloads(db: &Db) {
    let songs = downloaded_songs(db);
    let paths: Vec<&str> = songs.keys().map(String::as_str).collect();
    let twins = db.twins_of(&paths);
    let known = |path: &str| twins.get(path).is_some_and(|s| s.is_some());
    let new = songs.iter().filter(|(path, _)| !known(path) && db.own_has(path));
    let new: Vec<_> = new.map(|(path, song)| (path.clone(), Some(song.clone()))).collect();
    if !new.is_empty() {
        db.put_twins(&new);
    }
}

fn downloaded_songs(db: &Db) -> HashMap<String, SongItem> {
    let audio = db.downloads().into_iter().filter(|d| {
        d.status == "done" && d.kind == crate::downloads::Kind::Mp3 && !d.song.is_video
    });
    audio.filter_map(|d| Some((d.path?, SongItem { rating: None, ..d.song }))).collect()
}

/// The album page: the user's own tracks and no others, in the order of the web's edition and with
/// what the web says of the album. Tracks that edition doesn't have come last. The whole album is a
/// page of its own (`web_id`).
fn album_page(db: &Db, key: &str, web: Option<&Web>) -> AlbumPage {
    let mut page = local::album_page(db, key);
    let kept = web.and_then(|w| Some((w.id.clone(), w.album()?)));
    let Some((web_id, kept)) = kept else {
        let twins = db.twins_for(&page.items);
        link_rows(&mut page.items, &twins);
        return page;
    };
    let tracks = album_tracks(db, key);
    merge(page, &tracks, web_id, kept)
}

fn album_tracks(db: &Db, key: &str) -> Vec<LocalTrack> {
    let mut tracks = db.local_tracks(Some(key));
    tracks.extend(db.cloud_tracks(Some(key)));
    tracks
}

fn merge(page: AlbumPage, tracks: &[LocalTrack], web_id: String, kept: Kept) -> AlbumPage {
    let pairs = pair(tracks, &kept.items);
    let owned: HashSet<usize> = pairs.iter().flatten().copied().collect();
    let left = tracks.iter().zip(&pairs).filter(|(_, at)| at.is_none());
    let left: Vec<SongItem> = left.map(|(track, _)| local::to_song(track)).collect();
    let cover = page.thumbnail.clone().or(kept.thumbnail);
    let mut items: Vec<SongItem> = Vec::new();
    for (i, mut item) in kept.items.into_iter().enumerate() {
        if owned.contains(&i) {
            item.thumbnail = cover.clone().or(item.thumbnail.take());
            item.own = true;
            items.push(item);
        }
    }
    items.extend(left);
    let own = items.iter().map(|i| i.video_id.clone()).collect();
    let total: i64 =
        items.iter().filter_map(|s| seconds(s.duration.as_deref())).map(i64::from).sum();
    AlbumPage {
        second_subtitle: Some(local::songs_line(items.len(), total)),
        artist: kept.artist.or(page.artist),
        artist_id: kept.artist_id,
        artist_runs: kept.artist_runs,
        artist_thumbnail: kept.artist_thumbnail,
        description: kept.description,
        thumbnail: cover,
        explicit: kept.explicit,
        playlist_id: kept.playlist_id,
        in_library: kept.in_library,
        sections: kept
            .sections
            .into_iter()
            .map(|s| ArtistCarousel {
                title: s.title,
                items: s.items.iter().map(Item::to_browse).collect(),
                more_browse_id: s.more_browse_id,
                more_params: s.more_params,
            })
            .collect(),
        web_id: Some(web_id),
        own,
        items,
        ..page
    }
}

/// What was downloaded in Aura of an artist is with their files, as in Library ▸ Local, where most of
/// it is no file of the collection. An MP3 is one, and is linked to its song (`link_downloads`).
fn add_downloads(db: &Db, name: &str, page: &mut AlbumPage) {
    let have: HashSet<String> = page.items.iter().map(|i| i.video_id.clone()).collect();
    let mut more = crate::download_shelves::songs_by(db, name);
    more.retain(|s| !have.contains(&s.video_id));
    if more.is_empty() {
        return;
    }
    let liked: HashSet<String> =
        crate::taste::likes(db).into_iter().map(|l| l.song.video_id).collect();
    for song in more.iter_mut().filter(|s| liked.contains(&s.video_id)) {
        song.rating = Some(innertube::models::metadata::Rating::Like);
    }
    if page.items.is_empty() {
        page.subtitle = Some("On this device".into());
    }
    page.thumbnail =
        page.thumbnail.take().or_else(|| more.iter().find_map(|s| s.thumbnail.clone()));
    page.items.extend(more);
    let secs =
        page.items.iter().filter_map(|s| seconds(s.duration.as_deref())).map(i64::from).sum();
    page.second_subtitle = Some(local::songs_line(page.items.len(), secs));
}

fn artist_page(db: &Db, name: &str, web: Option<&Web>) -> AlbumPage {
    let mut page = local::artist_page(db, name);
    let twins = db.twins_for(&page.items);
    link_rows(&mut page.items, &twins);
    add_downloads(db, name, &mut page);
    if let Some(web) = web.filter(|w| !w.id.is_empty()) {
        page.artist_id = Some(web.id.clone());
        page.web_id = Some(web.id.clone());
    }
    page.own = page.items.iter().map(|i| i.video_id.clone()).collect();
    page
}

/// A `LOCALALBUM:` or `LOCALARTIST:` page with what is already known of it. `None` for other ids.
pub fn page(db: &Db, id: &str) -> Option<AlbumPage> {
    let web = db.web_of(id);
    if let Some(key) = id.strip_prefix(ALBUM_PREFIX) {
        return Some(album_page(db, key, web.as_ref()));
    }
    id.strip_prefix(ARTIST_PREFIX).map(|name| artist_page(db, name, web.as_ref()))
}

/// Ask the web about a local album. What was not found is asked about again sooner when its page is
/// `opened`.
async fn link_album(state: &Arc<AppState>, key: &str, opened: bool) -> Result<(), NoAnswer> {
    let again = if opened { NOT_FOUND_OPENED } else { NOT_FOUND };
    let db = &state.db;
    let id = format!("{ALBUM_PREFIX}{key}");
    let web = db.web_of(&id);
    let age = web.as_ref().map(|w| now_secs() - w.at);
    let tracks = album_tracks(db, key);
    let finder = Finder::new(state, opened).map_err(|_| NoAnswer)?;
    let known = web.as_ref().is_some_and(|w| !w.id.is_empty());
    let page = match web {
        Some(w) if known => {
            // Files added since still have to find their place in it.
            let fresh = age.is_some_and(|a| a < FRESH);
            if fresh {
                w.album().map(|kept| (w.id, kept))
            } else {
                Some((w.id.clone(), finder.album(&w.id).await?.into()))
            }
        }
        _ if age.is_some_and(|a| a < again) => None,
        _ => {
            let twins = db.twins_in(&tracks);
            let songs: Vec<SongItem> =
                tracks.iter().filter_map(|t| twins.get(&t.path)?.clone()).collect();
            let found = finder.find_album(&tracks, &songs).await?;
            if found.is_none() {
                db.put_web(&id, "", "");
            }
            found.map(|(id, page)| (id, page.into()))
        }
    };
    let page = page.filter(|(_, kept): &(String, Kept)| !kept.items.is_empty());
    if let Some((web_id, kept)) = &page {
        if age.is_none_or(|a| !known || a >= FRESH) {
            if let Ok(json) = serde_json::to_string(kept) {
                db.put_web(&id, web_id, &json);
            }
        }
        let pairs = pair(&tracks, &kept.items);
        let found = tracks.iter().zip(pairs).filter_map(|(t, at)| {
            let mut song = kept.items[at?].clone();
            song.album = song.album.or_else(|| kept.title.clone());
            song.rating = None;
            Some((t.path.clone(), Some(song)))
        });
        db.put_twins(&found.collect::<Vec<_>>());
    } else {
        link_songs(&finder, &tracks, SONGS_AT_ONCE).await?;
    }
    Ok(())
}

/// Look for the songs nothing is known of, one by one.
async fn link_songs(
    finder: &Finder<'_>,
    tracks: &[LocalTrack],
    most: usize,
) -> Result<(), NoAnswer> {
    let db = &finder.state.db;
    let twins = db.twins_in(tracks);
    for t in tracks.iter().filter(|t| !twins.contains_key(&t.path)).take(most) {
        let song = finder.song(t).await?;
        db.put_twins(&[(t.path.clone(), song)]);
    }
    Ok(())
}

/// Ask the web who a local artist is: one of their songs tells, or their name.
async fn link_artist(state: &Arc<AppState>, name: &str, opened: bool) -> Result<(), NoAnswer> {
    #[derive(Serialize)]
    struct Artist {
        thumbnail: Option<String>,
    }
    let db = &state.db;
    let id = format!("{ARTIST_PREFIX}{name}");
    let web = db.web_of(&id);
    let age = web.as_ref().map(|w| now_secs() - w.at);
    let known = web.as_ref().is_some_and(|w| !w.id.is_empty());
    let limit = if known || !opened { NOT_FOUND } else { NOT_FOUND_OPENED };
    if name == UNKNOWN_ARTIST || age.is_some_and(|a| a < limit) {
        return Ok(());
    }
    let finder = Finder::new(state, opened).map_err(|_| NoAnswer)?;
    let tracks = db.own_tracks_by(&crate::own::lead_key(name));
    let channel = |song: &SongItem| {
        let run = song.artist_runs.iter().find(|r| credits(name, &r.text, &[]));
        run.and_then(|r| r.id.clone())
            .or_else(|| song.artist_id.clone().filter(|_| credits(name, &song.artists, &[])))
    };
    let known = |twins: &HashMap<String, Option<SongItem>>| {
        tracks.iter().find_map(|t| channel(twins.get(&t.path)?.as_ref()?))
    };
    let mut found = known(&db.twins_in(&tracks));
    if found.is_none() {
        found = finder.artist_named(name, &tracks).await?;
    }
    if found.is_none() {
        link_songs(&finder, &tracks, ALBUM_SONGS).await?;
        found = known(&db.twins_in(&tracks));
    }
    let Some(channel) = found.filter(|c| c.starts_with("UC")) else {
        db.put_web(&id, "", "");
        return Ok(());
    };
    // Who they are is what matters: the photo can wait for the next look.
    let page = state.it.artist(finder.client, &channel).await.ok();
    let artist = Artist { thumbnail: page.and_then(|p| p.avatar.or(p.thumbnail)) };
    db.put_web(&id, &channel, &serde_json::to_string(&artist).unwrap_or_default());
    Ok(())
}

// --- commands ----------------------------------------------------------------------------------------

type St<'a> = State<'a, Arc<AppState>>;

/// A local album's or artist's page once the web was asked about it. With no answer it is the page
/// as it was known.
#[tauri::command]
pub async fn complete_local(state: St<'_>, id: String) -> Result<AlbumPage, String> {
    let asked = if let Some(key) = id.strip_prefix(ALBUM_PREFIX) {
        link_album(&state, key, true).await
    } else if let Some(name) = id.strip_prefix(ARTIST_PREFIX) {
        link_artist(&state, name, true).await
    } else {
        return Err("not a local page".into());
    };
    if asked.is_err() {
        tracing::info!("local music: YouTube Music did not answer");
    }
    page(&state.db, &id).ok_or_else(|| "not a local page".into())
}

/// Where the names on one of the user's songs lead.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnLinks {
    artist_runs: Vec<ArtistRun>,
    album_id: Option<String>,
}

/// Nothing for a file that is not in the collection. The song itself carries no links: they mean
/// nothing to all that reads a song's ids as YouTube Music's.
#[tauri::command]
pub async fn own_links(state: St<'_>, id: String) -> Result<OwnLinks, String> {
    let track = local::song_path(&id).and_then(|path| state.db.own_track(path));
    Ok(track.map_or_else(OwnLinks::default, |t| OwnLinks {
        artist_runs: local::artist_links(&t.artist),
        album_id: (!t.album.is_empty()).then(|| format!("{ALBUM_PREFIX}{}", t.album_key)),
    }))
}

/// The song a file is on YouTube Music, for the actions that need one. `None` when it isn't there,
/// or it isn't certain which one it is.
#[tauri::command]
pub async fn local_song_on_web(state: St<'_>, id: String) -> Result<Option<SongItem>, String> {
    let Some(path) = local::song_path(&id) else { return Ok(None) };
    if let Some(known) = state.db.twins_of(&[path]).remove(path) {
        return Ok(known);
    }
    if let Some(track) = state.db.own_track(path) {
        return song_of(&state, &track).await;
    }
    // Opened from outside the Local folders (open_files.rs): only the file itself knows it.
    let (file, covers) = (path.to_owned(), local::covers_dir(&state.app));
    let read = tauri::async_runtime::spawn_blocking(move || {
        let at = Path::new(&file);
        at.is_file().then(|| local::read_track(at, &file, local::mtime_of(at), &covers))
    });
    let Ok(Some(track)) = read.await else { return Ok(None) };
    song_of(&state, &track).await
}

/// The song `track` is on YouTube Music, which is remembered. The file needn't be in the collection.
pub async fn song_of(
    state: &Arc<AppState>,
    track: &LocalTrack,
) -> Result<Option<SongItem>, String> {
    if let Some(known) = state.db.twins_of(&[&track.path]).remove(&track.path) {
        return Ok(known);
    }
    let Ok(song) = Finder::new(state, true)?.song(track).await else { return Ok(None) };
    state.db.put_twins(&[(track.path.clone(), song.clone())]);
    Ok(song)
}

/// YouTube Music's own song of these names and this length, for one that is not a file.
pub(crate) async fn find_song(
    state: &Arc<AppState>,
    title: &str,
    artist: &str,
    secs: u32,
) -> Option<SongItem> {
    let track = LocalTrack {
        path: String::new(),
        title: title.to_owned(),
        artist: artist.to_owned(),
        album: String::new(),
        album_key: String::new(),
        album_artist: None,
        track_no: 0,
        disc_no: 0,
        duration_secs: secs.into(),
        cover: None,
        mtime: 0,
        facts: Default::default(),
    };
    Finder::new(state, true).ok()?.song(&track).await.ok()?
}

/// The channel of the artist called exactly `name`.
pub(crate) async fn artist_channel(
    state: &Arc<AppState>,
    name: &str,
) -> Result<Option<String>, String> {
    Finder::new(state, true)?.artist_named(name, &[]).await.map_err(|_| "no answer".to_owned())
}

/// Get to know the whole collection a little at a time, so that it is complete before it is opened.
pub fn spawn_links(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        state.db.look_again();
        tokio::time::sleep(Duration::from_secs(90)).await;
        loop {
            link_all(&state).await;
            tokio::time::sleep(LINK_PASS).await;
        }
    });
}

/// A pass asks about so many, the albums and artists there is most of first: a collection of twenty
/// thousand albums is known in days, and never makes YouTube Music tired of the user.
async fn link_all(state: &Arc<AppState>) {
    let st = state.clone();
    let pending = tauri::async_runtime::spawn_blocking(move || {
        link_downloads(&st.db);
        st.db.unlinked(LINKS_A_PASS)
    });
    let Ok((albums, artists)) = pending.await else { return };
    // Side by side: the songs of an album tell who its artist is.
    for i in 0..albums.len().max(artists.len()) {
        if let Some(key) = albums.get(i) {
            if link_album(state, key, false).await.is_err() {
                return; // offline, or asked too much: the next pass goes on from here
            }
            tokio::time::sleep(BETWEEN_LINKS).await;
        }
        if let Some(name) = artists.get(i) {
            if link_artist(state, name, false).await.is_err() {
                return;
            }
            tokio::time::sleep(BETWEEN_LINKS).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(no: i64, title: &str, artist: &str, secs: i64) -> LocalTrack {
        LocalTrack {
            path: format!("/m/{no}.mp3"),
            title: title.into(),
            artist: artist.into(),
            album: "Michael: Songs From The Motion Picture".into(),
            album_key: "k".into(),
            album_artist: Some("Michael Jackson".into()),
            track_no: no,
            disc_no: 0,
            duration_secs: secs,
            cover: Some("/covers/k.jpg".into()),
            mtime: 0,
            facts: Default::default(),
        }
    }

    #[test]
    fn an_artist_is_looked_up_by_a_name() {
        assert_eq!(names_of("Alex Zurdo"), ["Alex Zurdo"]);
        assert_eq!(names_of("Funky | musicacelestial.net"), ["Funky"]);
        assert_eq!(names_of("WHATUPRG & 1K Phew"), ["WHATUPRG & 1K Phew", "WHATUPRG"]);
        for no in ["05", "Varios Artistas", "facebook.com/Libreria", UNKNOWN_ARTIST, ""] {
            assert!(names_of(no).is_empty(), "{no}");
        }
        assert_eq!(names_of("311"), ["311"]);
    }

    fn song(id: &str, title: &str, artist: &str, length: &str) -> SongItem {
        SongItem {
            video_id: id.into(),
            title: title.into(),
            artists: artist.into(),
            artist_id: Some(format!("UC{artist}")),
            duration: Some(length.into()),
            ..Default::default()
        }
    }

    fn web_page() -> AlbumPage {
        let db = Db::open(Path::new(":memory:")).unwrap();
        AlbumPage {
            title: Some("Michael: Songs From The Motion Picture".into()),
            artist: Some("Michael Jackson".into()),
            artist_id: Some("UCmj".into()),
            description: Some("About it".into()),
            playlist_id: Some("OLAK5uy_x".into()),
            thumbnail: Some("https://x/y".into()),
            items: vec![
                song("a", "I'll Be There", "The Jackson 5", "3:57"),
                song("b", "Never Can Say Goodbye (Single Version)", "The Jackson 5", "3:00"),
                song("c", "Thriller", "Michael Jackson", "5:58"),
                song("d", "Ben (Live from the 1981 U.S. Tour)", "The Jacksons", "3:06"),
            ],
            ..local::album_page(&db, "none")
        }
    }

    fn files() -> Vec<LocalTrack> {
        vec![
            file(1, "I'll Be There", "The Jackson 5", 238),
            file(2, "Never Can Say Goodbye (Single Version)", "The Jackson 5", 180),
            file(4, "Ben (Live from the 1981 U.S. Tour)", "The Jacksons", 186),
        ]
    }

    #[test]
    fn an_album_is_the_one_with_its_title_and_its_songs() {
        let page = web_page();
        assert_eq!(fit(&files(), &page), Some((3, true)));
        let of = |title: &str| AlbumPage { title: Some(title.into()), ..page.clone() };
        assert_eq!(fit(&files(), &of("Number Ones")), None);
        assert_eq!(fit(&files(), &of("Michael: Songs From The Motion Picture (Live)")), None);
        let others = AlbumPage { items: vec![song("z", "Other", "Someone", "3:00")], ..page };
        assert_eq!(fit(&files(), &others), None, "the same title over other songs");
    }

    #[test]
    fn a_search_is_typed_the_short_way_first() {
        assert_eq!(
            phrases("Ben (Live)", "The Jacksons"),
            ["Ben The Jacksons", "Ben", "Ben (Live)"]
        );
        assert_eq!(
            phrases("Thriller", "Michael Jackson"),
            ["Thriller Michael Jackson", "Thriller"]
        );
        assert_eq!(phrases("(Intro)", "X"), ["(Intro) X", "(Intro)"]);
        assert!(credits("The Jackson 5", "Jackson 5", &[]));
        assert!(!credits("The Jackson 5", "The Jacksons", &[]));
    }

    #[test]
    fn a_song_has_to_agree_in_everything() {
        let own = file(1, "Ben", "Michael Jackson", 166);
        assert!(same_song(&own, &song("a", "Ben", "Michael Jackson", "2:45")));
        assert!(!same_song(&own, &song("a", "Ben", "Michael Jackson", "3:06")), "another length");
        assert!(!same_song(&own, &song("a", "Ben (Live)", "Michael Jackson", "2:46")));
        assert!(!same_song(&own, &song("a", "Ben", "Marti Webb", "2:46")), "a cover");
        let unsaid = SongItem { duration: None, ..song("a", "Ben", "Michael Jackson", "") };
        assert!(!same_song(&own, &unsaid), "no length to tell by");
    }

    #[test]
    fn the_page_is_what_the_user_has_of_the_album() {
        let mut tracks = files();
        tracks.push(file(9, "A Bonus Nobody Lists", "Michael Jackson", 100));
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.put_local_tracks(&tracks);
        let kept: Kept = web_page().into();
        // As it is after being kept.
        let kept = serde_json::from_str(&serde_json::to_string(&kept).unwrap()).unwrap();
        let page = merge(local::album_page(&db, "k"), &tracks, "MPREx".into(), kept);
        let ids: Vec<&str> = page.items.iter().map(|i| i.video_id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "d", "LOCAL:/m/9.mp3"], "not Thriller, which they don't have");
        assert_eq!(page.own, ids);
        assert!(page.items[..3].iter().all(|i| i.own), "they play from their files");
        assert_eq!(page.second_subtitle.as_deref(), Some("4 songs • 11:43"));
        assert_eq!(page.thumbnail.as_deref(), Some("/covers/k.jpg"));
        assert_eq!(page.web_id.as_deref(), Some("MPREx"));
        assert_eq!(page.description.as_deref(), Some("About it"));
    }

    #[test]
    fn a_retagged_file_is_looked_for_again() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let track = file(1, "Ben", "Michael Jackson", 166);
        db.put_local_tracks(std::slice::from_ref(&track));
        db.put_twins(&[(track.path.clone(), Some(song("a", "Ben", "Michael Jackson", "2:46")))]);
        assert_eq!(db.files_of("a"), [track.path.clone()]);
        assert!(db.twins_of(&[&track.path])[&track.path].is_some());
        db.forget_twins(std::slice::from_ref(&track.path));
        assert!(db.files_of("a").is_empty());
        db.put_twins(&[(track.path.clone(), Some(song("a", "Ben", "Michael Jackson", "2:46")))]);
        db.distrust_own_files("a");
        assert!(db.files_of("a").is_empty(), "a file that would not play");
        assert!(
            db.twins_of(&[&track.path])[&track.path].is_none(),
            "and it is not looked for at once"
        );
    }

    #[test]
    fn a_song_says_where_it_plays_from() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let of = |id: &str, own: bool, client: &str| {
            let item = SongItem { own, ..song(id, "Ben", "x", "2:46") };
            source_of(&db, &item, client).0
        };
        assert_eq!(of("a", false, "WEB_REMIX"), "streaming");
        assert_eq!(of("LOCAL:/m/1.mp3", false, "current"), "computer");
        assert_eq!(of("LOCAL:aura-cloud://x/1", false, "current"), "cloud");
        let twin = song("a", "Ben", "x", "2:46");
        db.put_twins(&[("aura-cloud://x/1".into(), Some(twin))]);
        assert_eq!(of("a", true, "current"), "cloud", "picked in their cloud");
        assert_eq!(of("a", false, CLOUD), "cloud", "or found there");
        assert_eq!(of("a", false, "WEB_REMIX"), "streaming", "and not when a stream plays");
    }

    #[test]
    fn two_files_of_one_song_stay_two_rows() {
        let twin = song("a", "Ben", "Michael Jackson", "2:46");
        let tracks = [file(1, "Ben", "x", 166), file(2, "Ben", "x", 166)];
        let twins = tracks.iter().map(|t| (t.path.clone(), Some(twin.clone()))).collect();
        let mut rows: Vec<SongItem> = tracks.iter().map(local::to_song).collect();
        link_rows(&mut rows, &twins);
        assert_eq!(rows[0].video_id, "a");
        assert!(rows[0].own, "it plays from the file it was picked as");
        assert_eq!(rows[0].artist_id.as_deref(), Some("UCMichael Jackson"));
        assert_eq!(rows[0].thumbnail.as_deref(), Some("/covers/k.jpg"));
        assert_eq!(rows[1].video_id, "LOCAL:/m/2.mp3");
    }

    #[tokio::test]
    async fn a_file_out_of_reach_says_so_and_one_nobody_has_does_not() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set_setting("local_folders", r#"["/no-such-drive"]"#);
        let track = LocalTrack {
            path: "/no-such-drive/1.mp3".into(),
            ..file(1, "Ben", "Michael Jackson", 166)
        };
        db.put_local_tracks(std::slice::from_ref(&track));
        db.put_twins(&[(track.path, Some(song("a", "Ben", "Michael Jackson", "2:46")))]);
        let why = own_file(&db, "a").await.unwrap_err();
        assert!(matches!(why, Some(ResolveError::DriveUnplugged)), "so no stream takes its place");
        assert!(own_file(&db, "b").await.unwrap_err().is_none());
    }
}
