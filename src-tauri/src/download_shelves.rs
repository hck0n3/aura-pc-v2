//! What Aura has downloaded, sorted into albums, EPs, singles and playlists for the Local tab.
//!
//! A song counts under what it was asked for with. Asked for alone, or before that was kept, it goes
//! with the other downloads of its album; the only one of its album is a single. What kind of release
//! an album is, YouTube Music says: it is asked once per album and kept (`download_records`).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use innertube::{AlbumPage, BrowseItem, PlaylistPage, SongItem};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use tauri::Emitter;

use crate::db::{now_secs, Db};
use crate::downloads::{Kind, List};
use crate::local::primary_artist;
use crate::state::AppState;

pub const SCHEMA: &str = r#"
    -- What each song was asked for with, in the order of the list. '' is on its own.
    CREATE TABLE IF NOT EXISTS download_members (
        list_id  TEXT NOT NULL,
        video_id TEXT NOT NULL,
        PRIMARY KEY (list_id, video_id)
    );
    -- `kind` is `single`, `ep`, `album` or `playlist`; none until it is known.
    CREATE TABLE IF NOT EXISTS download_records (
        id         TEXT PRIMARY KEY,
        title      TEXT,
        artist     TEXT,
        kind       TEXT,
        thumbnail  TEXT,
        cover      TEXT,
        checked_at INTEGER NOT NULL DEFAULT 0
    );
"#;

const LIMIT: Duration = Duration::from_secs(20);
/// Albums learnt between two updates of the screen.
const TELL_EVERY: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Release {
    Album,
    Ep,
    Single,
}

impl Release {
    fn key(self) -> &'static str {
        match self {
            Release::Album => "album",
            Release::Ep => "ep",
            Release::Single => "single",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Release::Album, Release::Ep, Release::Single].into_iter().find(|r| r.key() == s)
    }

    /// From an album page's "Single • 2022", in the app's language. The word is not known in every
    /// language, and the count settles those the way stores do.
    fn of(subtitle: Option<&str>, songs: usize) -> Self {
        let word = subtitle.and_then(|s| s.split('•').next()).unwrap_or("").trim().to_lowercase();
        match word.as_str() {
            "ep" => Release::Ep,
            "single" | "sencillo" | "singolo" | "singel" | "сингл" | "シングル" | "싱글"
            | "单曲" | "單曲" => Release::Single,
            "album" | "álbum" | "альбом" | "アルバム" | "앨범" | "专辑" | "專輯" => {
                Release::Album
            }
            _ => Release::by_count(songs),
        }
    }

    fn by_count(songs: usize) -> Self {
        match songs {
            0..=3 => Release::Single,
            4..=6 => Release::Ep,
            _ => Release::Album,
        }
    }

    /// Of an album of the user's own files, by what its tags say; `only` is the title of its one
    /// song, if it has no more. Its count says nothing: half an album is still an album.
    pub(crate) fn of_files(title: &str, only: Option<&str>) -> Self {
        let title = title.trim().to_lowercase();
        let ends = |words: [&str; 2]| words.iter().any(|w| title.ends_with(w));
        if ends([" ep", "(ep)"]) {
            Release::Ep
        } else if ends(["- single", "(single)"])
            || only.is_some_and(|song| song.trim().to_lowercase() == title)
        {
            Release::Single
        } else {
            Release::Album
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Shelves {
    pub albums: Vec<BrowseItem>,
    pub eps: Vec<BrowseItem>,
    /// Songs, and the singles of more than one.
    pub singles: Vec<BrowseItem>,
    pub playlists: Vec<BrowseItem>,
    /// Every downloaded song once, the newest first.
    pub songs: Vec<SongItem>,
    pub bytes: i64,
    /// The songs of each album, EP and single, by its id.
    pub members: HashMap<String, Vec<String>>,
    /// The MP3s among them, which the scan of the folders finds as well.
    pub paths: HashSet<String>,
}

#[derive(Debug, Default, Clone)]
struct Record {
    title: Option<String>,
    artist: Option<String>,
    kind: Option<String>,
    thumbnail: Option<String>,
    cover: Option<String>,
}

/// An album of YouTube Music's, as opposed to a playlist.
fn is_album(list_id: &str) -> bool {
    list_id.starts_with("MPRE") || list_id.starts_with(::discography::build::PREFIX)
}

impl Db {
    /// Keep what songs were asked for with. A song that was here before that was kept stays where it
    /// is as well.
    pub(crate) fn note_download_list(
        &self,
        songs: &[SongItem],
        list: Option<&List>,
    ) -> rusqlite::Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let id = list.map_or("", |l| &l.id);
        for s in songs {
            tx.execute(
                "INSERT OR IGNORE INTO download_members (list_id, video_id)
                 SELECT '', ?1 WHERE EXISTS (SELECT 1 FROM downloads WHERE video_id = ?1)
                    AND NOT EXISTS (SELECT 1 FROM download_members WHERE video_id = ?1)",
                [&s.video_id],
            )?;
        }
        Self::add_members(&tx, songs, id)?;
        if let Some(l) = list.filter(|l| !is_album(&l.id)) {
            tx.execute(
                "INSERT INTO download_records (id, title, kind, thumbnail)
                 VALUES (?1, ?2, 'playlist', ?3)
                 ON CONFLICT (id) DO UPDATE SET title = excluded.title,
                    thumbnail = COALESCE(excluded.thumbnail, thumbnail)",
                params![l.id, l.title, l.thumbnail],
            )?;
        }
        tx.commit()
    }

    /// The songs of a playlist that downloads itself. Those here before it are its own: nothing else
    /// tells where they came from.
    pub(crate) fn note_auto_list(&self, songs: &[SongItem], id: &str) -> rusqlite::Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        Self::add_members(&tx, songs, id)?;
        tx.execute(
            "INSERT OR IGNORE INTO download_records (id, kind) VALUES (?1, 'playlist')",
            [id],
        )?;
        tx.commit()
    }

    fn add_members(
        conn: &rusqlite::Connection,
        songs: &[SongItem],
        id: &str,
    ) -> rusqlite::Result<()> {
        let mut add = conn.prepare(
            "INSERT OR IGNORE INTO download_members (list_id, video_id) VALUES (?1, ?2)",
        )?;
        for s in songs {
            add.execute([id, &s.video_id])?;
        }
        Ok(())
    }

    /// In the order they were added.
    fn download_members(&self) -> Vec<(String, String)> {
        let conn = self.conn();
        let sql = "SELECT list_id, video_id FROM download_members ORDER BY rowid";
        let Ok(mut stmt) = conn.prepare(sql) else { return Vec::new() };
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    fn download_records(&self) -> HashMap<String, Record> {
        let conn = self.conn();
        let sql = "SELECT id, title, artist, kind, thumbnail, cover FROM download_records";
        let Ok(mut stmt) = conn.prepare(sql) else { return HashMap::new() };
        let row = |r: &rusqlite::Row| {
            let record = Record {
                title: r.get(1)?,
                artist: r.get(2)?,
                kind: r.get(3)?,
                thumbnail: r.get(4)?,
                cover: r.get(5)?,
            };
            Ok((r.get(0)?, record))
        };
        stmt.query_map([], row).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    fn put_download_record(&self, id: &str, r: &Record) {
        let _ = self.conn().execute(
            "INSERT OR REPLACE INTO download_records
                (id, title, artist, kind, thumbnail, cover, checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, r.title, r.artist, r.kind, r.thumbnail, r.cover, now_secs()],
        );
    }

    /// The last form of a song is gone, and with it where it belonged.
    pub(crate) fn forget_membership(&self, video_id: &str) {
        let _ = self.conn().execute(
            "DELETE FROM download_members WHERE video_id = ?1
                AND NOT EXISTS (SELECT 1 FROM downloads WHERE video_id = ?1)",
            [video_id],
        );
    }

    /// A list's downloaded songs, for opening it with no connection.
    fn downloaded_of(&self, list_id: &str) -> Vec<SongItem> {
        let songs = downloaded(self);
        let place: HashMap<String, usize> = self
            .download_members()
            .into_iter()
            .filter(|(l, _)| l == list_id)
            .enumerate()
            .map(|(i, (_, v))| (v, i))
            .collect();
        let mut found: Vec<(usize, SongItem)> = songs
            .songs
            .into_iter()
            .rev()
            .enumerate()
            .filter_map(|(i, s)| match place.get(&s.video_id) {
                Some(at) => Some((*at, s)),
                None => (s.album_id.as_deref() == Some(list_id)).then_some((place.len() + i, s)),
            })
            .collect();
        found.sort_by_key(|(at, _)| *at);
        found.into_iter().map(|(_, s)| s).collect()
    }
}

/// Who a downloaded song is filed under.
pub(crate) fn lead_of(song: &SongItem) -> &str {
    let run = song.artist_runs.iter().find(|r| r.id.is_some());
    run.map_or(primary_artist(&song.artists), |r| r.text.as_str())
}

/// The downloaded songs of the artist called `name`.
pub(crate) fn songs_by(db: &Db, name: &str) -> Vec<SongItem> {
    let name = crate::own::fold(name);
    let mut songs = downloaded(db).songs;
    songs.retain(|s| crate::own::fold(lead_of(s)) == name);
    songs
}

struct Downloaded {
    /// The newest first, each once however many forms it has.
    songs: Vec<SongItem>,
    bytes: i64,
    paths: HashSet<String>,
}

/// The songs with a file in place. A music video saved to the user's folder is not music here: it
/// has its own tab in Downloads.
fn downloaded(db: &Db) -> Downloaded {
    let mut out = Downloaded { songs: Vec::new(), bytes: 0, paths: HashSet::new() };
    let mut seen = HashSet::new();
    for d in db.downloads() {
        if d.kind == Kind::Video || d.status != "done" {
            continue;
        }
        let Some(path) = d.path.filter(|p| Path::new(p).is_file()) else { continue };
        if d.kind == Kind::Mp3 {
            out.paths.insert(path);
        }
        out.bytes += d.bytes;
        if seen.insert(d.video_id) {
            out.songs.push(d.song);
        }
    }
    out
}

fn card(kind: &'static str, id: &str, title: String, subtitle: Option<String>) -> BrowseItem {
    BrowseItem {
        kind,
        id: id.to_owned(),
        title,
        subtitle,
        thumbnail: None,
        duration: None,
        album_id: None,
        artist_runs: Vec::new(),
        play_count: None,
        is_video: false,
        is_upload: false,
        explicit: false,
    }
}

fn song_card(s: &SongItem) -> BrowseItem {
    BrowseItem {
        thumbnail: s.thumbnail.clone(),
        duration: s.duration.clone(),
        album_id: s.album_id.clone(),
        artist_runs: s.artist_runs.clone(),
        is_video: s.is_video,
        is_upload: s.is_upload,
        explicit: s.explicit,
        ..card("song", &s.video_id, s.title.clone(), Some(s.artists.clone()))
    }
}

/// "12 songs", worded by the UI.
fn count(n: usize) -> String {
    format!("{n} song{}", if n == 1 { "" } else { "s" })
}

/// Who an album's songs are by, as far as they agree.
fn common_artist(songs: &[&SongItem]) -> String {
    let first = primary_artist(&songs[0].artists);
    match songs.iter().all(|s| primary_artist(&s.artists) == first) {
        true => first.to_owned(),
        false => "Various artists".into(),
    }
}

/// The shelves, and the ids nothing is known about yet.
pub(crate) fn build(db: &Db) -> (Shelves, Vec<String>) {
    let have = downloaded(db);
    let records = db.download_records();
    let mut out = Shelves { bytes: have.bytes, ..Default::default() };
    let mut unknown = Vec::new();

    let mut lists: HashMap<String, Vec<String>> = HashMap::new();
    let mut of_song: HashMap<String, Vec<String>> = HashMap::new();
    for (list, video) in db.download_members() {
        lists.entry(list.clone()).or_default().push(video.clone());
        of_song.entry(video).or_default().push(list);
    }

    // Everything goes in the order of its newest song.
    let mut playlists: Vec<(&str, usize)> = Vec::new();
    let mut groups: Vec<(String, Vec<&SongItem>, bool)> = Vec::new();
    let mut group_at: HashMap<String, usize> = HashMap::new();
    let none = Vec::new();
    for s in &have.songs {
        let mine = of_song.get(&s.video_id).unwrap_or(&none);
        let mut alone = mine.is_empty();
        let mut albums: Vec<&str> = Vec::new();
        for l in mine {
            if l.is_empty() {
                alone = true;
            } else if is_album(l) {
                albums.push(l);
            } else if let Some(p) = playlists.iter_mut().find(|p| p.0 == l) {
                p.1 += 1;
            } else {
                playlists.push((l, 1));
            }
        }
        let asked = !albums.is_empty();
        if alone && !asked {
            // One with no album is a group of itself.
            albums.push(s.album_id.as_deref().unwrap_or(&s.video_id));
        }
        for id in albums {
            let at = *group_at.entry(id.to_owned()).or_insert_with(|| {
                groups.push((id.to_owned(), Vec::new(), false));
                groups.len() - 1
            });
            groups[at].1.push(s);
            groups[at].2 |= asked;
        }
    }

    for (id, n) in playlists {
        let r = records.get(id).cloned().unwrap_or_default();
        if r.title.is_none() {
            unknown.push(id.to_owned());
        }
        let face = lists[id].iter().find_map(|v| {
            have.songs.iter().find(|s| &s.video_id == v).and_then(|s| s.thumbnail.clone())
        });
        out.playlists.push(BrowseItem {
            thumbnail: r.thumbnail.or(face),
            ..card("playlist", id, r.title.unwrap_or_default(), Some(count(n)))
        });
    }

    for (id, songs, asked) in groups {
        let mut keep = |item: &BrowseItem| {
            let ids = songs.iter().map(|s| s.video_id.clone()).collect();
            out.members.insert(item.id.clone(), ids);
        };
        if songs.len() == 1 && (!asked || !is_album(&id)) {
            let one = song_card(songs[0]);
            keep(&one);
            out.singles.push(one);
            continue;
        }
        let r = records.get(&id).cloned().unwrap_or_else(|| {
            unknown.push(id.clone());
            Record::default()
        });
        let kind = r.kind.as_deref().and_then(Release::parse);
        let kind = kind.unwrap_or_else(|| Release::by_count(songs.len()));
        if kind == Release::Single && songs.len() == 1 {
            let mut one = song_card(songs[0]);
            one.thumbnail = r.cover.or(one.thumbnail);
            keep(&one);
            out.singles.push(one);
            continue;
        }
        let title = r.title.or_else(|| songs[0].album.clone());
        let title = title.unwrap_or_else(|| songs[0].title.clone());
        let artist = r.artist.unwrap_or_else(|| common_artist(&songs));
        let face = songs.iter().find_map(|s| s.thumbnail.clone());
        let item = BrowseItem {
            thumbnail: r.cover.or(r.thumbnail).or(face),
            ..card("album", &id, title, Some(format!("{artist} • {}", count(songs.len()))))
        };
        keep(&item);
        match kind {
            Release::Album => out.albums.push(item),
            Release::Ep => out.eps.push(item),
            Release::Single => out.singles.push(item),
        }
    }

    out.paths = have.paths;
    out.songs = have.songs;
    (out, unknown)
}

/// Ask YouTube Music about the albums and playlists nothing is known of, one at a time and once each
/// while the app runs.
pub(crate) fn learn(state: &Arc<AppState>, ids: Vec<String>) {
    static ASKED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let ids: Vec<String> = {
        let mut asked = ASKED.lock().unwrap();
        let asked = asked.get_or_insert_with(HashSet::new);
        ids.into_iter().filter(|id| asked.insert(id.clone())).collect()
    };
    if ids.is_empty() {
        return;
    }
    let state = state.clone();
    tauri::async_runtime::spawn(async move {
        let (mut found, total) = (0, ids.len());
        for id in ids {
            let Ok(Some(r)) = tokio::time::timeout(LIMIT, read(&state, &id)).await else {
                continue;
            };
            state.db.put_download_record(&id, &r);
            found += 1;
            if found % TELL_EVERY == 0 {
                let _ = state.app.emit("downloads-changed", ());
            }
        }
        tracing::info!(found, total, "downloads: albums and playlists looked up");
        if found % TELL_EVERY != 0 {
            let _ = state.app.emit("downloads-changed", ());
        }
    });
}

async fn read(state: &Arc<AppState>, id: &str) -> Option<Record> {
    let client = state.clients.get(innertube::METADATA_CLIENT)?;
    if !is_album(id) {
        let page = state.it.playlist(client, id, None).await.ok()?;
        return Some(Record {
            title: Some(page.title?),
            kind: Some("playlist".into()),
            thumbnail: page.thumbnail,
            ..Default::default()
        });
    }
    let page = state.it.album(client, id).await.ok()?;
    let kind = Release::of(page.subtitle.as_deref(), page.items.len());
    let cover = match &page.thumbnail {
        Some(url) => keep_cover(state, id, url).await,
        None => None,
    };
    Some(Record {
        title: Some(page.title?),
        artist: page.artist,
        kind: Some(kind.key().into()),
        thumbnail: page.thumbnail,
        cover,
    })
}

/// The album's cover on this disk, so the shelves have it with no connection.
async fn keep_cover(state: &Arc<AppState>, id: &str, url: &str) -> Option<String> {
    let name: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    let dir = crate::local::covers_dir(&state.app);
    let path = dir.join(format!("download-{name}.jpg"));
    let bytes = crate::song_tags::fetch_cover(url).await?;
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::write(&path, bytes).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// The downloaded songs of an album, for when its page can't be had.
pub fn album_page(db: &Db, id: &str) -> Option<AlbumPage> {
    let items = db.downloaded_of(id);
    let first = items.first()?;
    let r = db.download_records().remove(id).unwrap_or_default();
    let all: Vec<&SongItem> = items.iter().collect();
    Some(AlbumPage {
        title: r.title.or_else(|| first.album.clone()),
        artist: Some(r.artist.unwrap_or_else(|| common_artist(&all))),
        second_subtitle: Some(count(items.len())),
        thumbnail: r.cover.or(r.thumbnail).or_else(|| first.thumbnail.clone()),
        items,
        ..crate::local::page_of(None, None, &[])
    })
}

/// The same for a playlist.
pub fn playlist_page(db: &Db, id: &str) -> Option<PlaylistPage> {
    let items = db.downloaded_of(id);
    let first = items.first()?;
    let r = db.download_records().remove(id).unwrap_or_default();
    Some(PlaylistPage {
        title: Some(r.title?),
        subtitle: Some(count(items.len())),
        thumbnail: r.thumbnail.or_else(|| first.thumbnail.clone()),
        description: None,
        privacy: None,
        cover: None,
        items,
        continuation: None,
        owned: false,
        collaborative: false,
        contributor: false,
        sort_menu: None,
        suggestions: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, album: Option<&str>) -> SongItem {
        SongItem {
            video_id: id.into(),
            title: id.into(),
            artists: "A".into(),
            album_id: album.map(Into::into),
            ..Default::default()
        }
    }

    fn list(id: &str) -> List {
        List { id: id.into(), title: format!("T {id}"), thumbnail: None }
    }

    struct Bench {
        db: Db,
        dir: std::path::PathBuf,
    }

    impl Bench {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("aura-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self { db: Db::open(Path::new(":memory:")).unwrap(), dir }
        }

        /// A finished download, as one made before lists were kept.
        fn have(&self, s: &SongItem) {
            let path = self.dir.join(&s.video_id);
            std::fs::write(&path, b"x").unwrap();
            self.db
                .conn()
                .execute(
                    "INSERT INTO downloads (video_id, kind, status, song_json, path, added_at)
                     VALUES (?1, 'offline', 'done', ?2, ?3, 0)",
                    params![s.video_id, serde_json::to_string(s).unwrap(), path.to_string_lossy()],
                )
                .unwrap();
        }

        fn ask(&self, songs: &[SongItem], l: Option<List>) {
            self.db.note_download_list(songs, l.as_ref()).unwrap();
            songs.iter().for_each(|s| self.have(s));
        }

        fn kind(&self, id: &str, kind: Release) {
            let r = Record { kind: Some(kind.key().into()), ..Default::default() };
            self.db.put_download_record(id, &r);
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn ids(items: &[BrowseItem]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn downloads_go_where_they_were_asked_for_with() {
        let b = Bench::new("shelves-asked");
        b.ask(&[song("a1", Some("MPREa")), song("a2", Some("MPREa"))], Some(list("MPREa")));
        b.ask(&[song("p1", Some("MPREb")), song("p2", None)], Some(list("VLPL1")));
        b.ask(&[song("s1", Some("MPREc"))], None);
        b.kind("MPREa", Release::Album);
        let (s, unknown) = build(&b.db);
        assert_eq!(ids(&s.albums), ["MPREa"]);
        assert_eq!(ids(&s.playlists), ["VLPL1"]);
        assert_eq!(s.playlists[0].title, "T VLPL1");
        assert_eq!(s.playlists[0].subtitle.as_deref(), Some("2 songs"));
        // A playlist's songs are not singles as well.
        assert_eq!(ids(&s.singles), ["s1"]);
        assert_eq!(s.songs.len(), 5);
        assert!(unknown.is_empty());
    }

    /// «See all» of "Albums on your computer" said the album was empty: its songs were downloads.
    #[test]
    fn an_artists_own_page_has_what_was_downloaded_of_them() {
        let b = Bench::new("shelves-artist");
        for i in 0..3 {
            b.have(&song(&format!("d{i}"), Some("MPREd")));
        }
        b.have(&SongItem { artists: "B".into(), ..song("x", None) });
        crate::taste::like(&b.db, &song("d1", Some("MPREd")), 1);
        let page = crate::local_web::page(&b.db, "LOCALARTIST:A").unwrap();
        assert_eq!(page.items.len(), 3);
        assert_eq!(page.items.iter().filter(|s| s.rating.is_some()).count(), 1);
        assert_eq!(page.own.len(), 3);
        assert_eq!(page.subtitle.as_deref(), Some("On this device"));
        assert!(page.second_subtitle.unwrap().starts_with("3 songs"));
    }

    #[test]
    fn older_downloads_are_sorted_by_their_album() {
        let b = Bench::new("shelves-older");
        for i in 0..3 {
            b.have(&song(&format!("e{i}"), Some("MPREe")));
        }
        b.have(&song("one", Some("MPREo")));
        let (s, unknown) = build(&b.db);
        assert_eq!(ids(&s.singles), ["one", "MPREe"], "three songs, until it is known better");
        assert_eq!(unknown, ["MPREe"]);
        b.kind("MPREe", Release::Ep);
        let (s, unknown) = build(&b.db);
        assert_eq!((ids(&s.eps), ids(&s.singles)), (vec!["MPREe"], vec!["one"]));
        assert!(unknown.is_empty());

        // One of them comes in a playlist later: the EP stays whole.
        b.db.note_download_list(&[song("e1", Some("MPREe"))], Some(&list("VLPL2"))).unwrap();
        let (s, _) = build(&b.db);
        assert_eq!(s.eps[0].subtitle.as_deref(), Some("A • 3 songs"));
        assert_eq!(s.playlists[0].subtitle.as_deref(), Some("1 song"));
    }

    #[test]
    fn a_list_opens_without_a_connection_in_its_own_order() {
        let b = Bench::new("shelves-page");
        let songs = [song("x", None), song("y", None), song("z", None)];
        b.db.note_download_list(&songs, Some(&list("VLPL3"))).unwrap();
        for s in [&songs[1], &songs[2], &songs[0]] {
            b.have(s);
        }
        let page = playlist_page(&b.db, "VLPL3").unwrap();
        let order: Vec<_> = page.items.iter().map(|s| s.video_id.as_str()).collect();
        assert_eq!(order, ["x", "y", "z"]);
        assert!(album_page(&b.db, "MPREnone").is_none());
    }

    #[test]
    fn a_release_is_told_by_its_page() {
        assert_eq!(Release::of(Some("Sencillo • 2022"), 9), Release::Single);
        assert_eq!(Release::of(Some("EP • 2022"), 2), Release::Ep);
        assert_eq!(Release::of(Some("Álbum • 2022"), 2), Release::Album);
        assert_eq!(Release::of(Some("Плейлист"), 12), Release::Album);
        assert_eq!(Release::of(None, 5), Release::Ep);
    }
}
