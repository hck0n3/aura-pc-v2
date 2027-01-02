//! The user's own music, on this disk or in their clouds, as a collection to browse: sorted, filtered
//! and searched as a whole, and handed to the page a screenful at a time.
//!
//! Two terabytes are some 250,000 songs. Everything that has to look at all of them works on an
//! [`Index`] kept in memory: some sixty bytes a song and its name, built from the database in about a
//! second and thrown away when the collection changes. A question to it ([`Ask`]) is answered with a
//! list of numbers that stays here (an [`Answer`]); the page gets its length, and asks for the rows
//! it is about to draw. Playing takes the songs around the one picked, and the queue is given more
//! as it goes ([`Feed`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use innertube::models::metadata::Rating;
use innertube::{BrowseItem, SongItem};
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

use crate::db::{Db, Facts, LocalTrack};
use crate::download_shelves::Release;
use crate::local::{self, primary_artist, ALBUM_PREFIX, ARTIST_PREFIX};
use crate::own_marks::{Mark, Marked, Marks};
use crate::state::AppState;

pub mod rules;
pub mod twice;

use rules::Rule;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Local,
    Cloud,
}

const SOURCES: [Source; 2] = [Source::Local, Source::Cloud];

// --- what changed -----------------------------------------------------------------------------------

static CHANGES: [AtomicU64; 2] = [AtomicU64::new(1), AtomicU64::new(1)];

static NEWS: [tokio::sync::Notify; 2] =
    [tokio::sync::Notify::const_new(), tokio::sync::Notify::const_new()];

/// The songs of `source` are not what they were: the next question reads them again.
pub fn changed(source: Source) {
    CHANGES[source as usize].fetch_add(1, Ordering::SeqCst);
    NEWS[source as usize].notify_one();
}

/// A song of theirs was liked, or not any more: the lists of the liked ones are others.
pub fn marks_changed(app: &tauri::AppHandle) {
    let _ = app.emit("own-marks", ());
}

/// Something was marked "Not interested", or taken back: both collections leave it out, or have it.
pub fn hidden_changed(app: &tauri::AppHandle) {
    SOURCES.into_iter().for_each(changed);
    let Some(state) = app.try_state::<Arc<AppState>>().map(|s| s.inner().clone()) else { return };
    tauri::async_runtime::spawn(async move {
        for source in SOURCES {
            state.own.renew(&state, source).await;
        }
    });
}

/// Tell the page when a collection changed. While one is being read it changes all the time, and the
/// page is told every few seconds: less often the longer it takes to put together.
pub fn spawn_news(state: Arc<AppState>) {
    for source in SOURCES {
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                NEWS[source as usize].notified().await;
                tokio::time::sleep(state.own.pause(source)).await;
                let _ = state.app.emit("own-changed", serde_json::json!({ "source": source }));
            }
        });
    }
}

// --- words ------------------------------------------------------------------------------------------

/// Text as it is searched and sorted: no capitals and no accents, so "Rosalía" is found as "rosalia"
/// and sits with the other R's.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.trim().to_ascii_lowercase();
    }
    text.trim().nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

/// What an artist's songs are gathered by.
pub fn lead_key(artist: &str) -> String {
    fold(primary_artist(artist))
}

/// Everyone else on a song, as `Db::own_tracks_by` looks them up: each between line breaks.
pub fn guest_keys(artist: &str) -> String {
    let guests = crate::artist_split::artists(artist).into_iter().skip(1).map(fold);
    let keys: String = guests.map(|g| format!("{g}\n")).collect();
    if keys.is_empty() {
        keys
    } else {
        format!("\n{keys}")
    }
}

/// The letter a name is under: A to Z, `#` for digits and signs, `…` for every other script.
fn letter(folded: &str) -> char {
    match folded.chars().find(|c| c.is_alphanumeric()) {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase(),
        Some(c) if !c.is_ascii() => '…',
        _ => '#',
    }
}

pub(crate) fn is_lossless(f: &Facts) -> bool {
    matches!(f.format.as_str(), "FLAC" | "ALAC" | "WAV" | "AIFF" | "APE" | "WV" | "DSD")
}

fn is_hires(f: &Facts) -> bool {
    f.format == "DSD" || (is_lossless(f) && (f.bits > 16 || f.hz > 48_000))
}

/// "FLAC 24/96", "MP3 320", "DSD 64".
fn quality(f: &Facts) -> String {
    let khz = |hz: i64| match hz % 1000 {
        0 => format!("{}", hz / 1000),
        rest => format!("{}.{}", hz / 1000, rest / 100),
    };
    match f.format.as_str() {
        "DSD" if f.hz > 0 => format!("DSD {}", f.hz / 44_100),
        format if is_lossless(f) && f.hz > 0 && f.bits > 0 => {
            format!("{format} {}/{}", f.bits, khz(f.hz))
        }
        format if !is_lossless(f) && f.kbps > 0 => format!("{format} {}", f.kbps),
        format => format.to_owned(),
    }
}

/// The least number of a lossless one.
const LOSSLESS: u32 = 2_000_000;

/// Better sound is a bigger number.
fn quality_rank(f: &Facts) -> u32 {
    let bits = if f.format == "DSD" { 24 } else { f.bits };
    match is_lossless(f) {
        true => (LOSSLESS as i64 + bits * 10_000 + (f.hz / 100).min(9_999)) as u32,
        false => f.kbps.clamp(0, 1_999_999) as u32,
    }
}

// --- the index --------------------------------------------------------------------------------------

const NONE: u32 = u32::MAX;

struct Entry {
    /// The row in the database, or where it is in `Index::downloads`.
    row: i64,
    download: bool,
    album: u32,
    artist: u32,
    folder: u32,
    /// Where its text starts in `Index::text`, how much of that is the title, and all of it.
    at: u32,
    title: u16,
    len: u16,
    by_title: u32,
    year: u16,
    disc: u16,
    track: u16,
    secs: u32,
    size: i64,
    added: i64,
    quality: u32,
    /// Where it is in `Index::formats`.
    format: u8,
    hires: bool,
}

/// An album, artist, genre or year: what it is called and what there is of it.
#[derive(Default)]
struct Group {
    id: String,
    name: String,
    folded: String,
    /// Who an album is by.
    by: String,
    cover: Option<String>,
    year: u16,
    songs: u32,
    size: i64,
    secs: i64,
    added: i64,
    hires: bool,
    kind: Option<Release>,
    /// The card of an album Aura downloaded, which knows more than its files.
    card: Option<BrowseItem>,
    /// Up to four albums, for a picture of it.
    faces: Vec<u32>,
}

impl Group {
    fn count(&mut self, e: &Entry) {
        self.songs += 1;
        self.size += e.size;
        self.secs += e.secs as i64;
        self.added = self.added.max(e.added);
        self.hires |= e.hires;
        if self.faces.len() < FACES && e.album != NONE && !self.faces.contains(&e.album) {
            self.faces.push(e.album);
        }
    }
}

const FACES: usize = 4;

struct Folder {
    group: Group,
    parent: u32,
    /// The first folder that is not inside this one: they are kept in the order of a tree.
    end: u32,
}

#[derive(Default)]
pub struct Index {
    songs: Vec<Entry>,
    text: String,
    albums: Vec<Group>,
    artists: Vec<Group>,
    genres: Vec<Group>,
    /// The songs each artist is on as a guest.
    guest_on: Vec<Vec<u32>>,
    /// The songs of each genre; one can be in several.
    of_genre: Vec<Vec<u32>>,
    years: Vec<Group>,
    folders: Vec<Folder>,
    downloads: Vec<SongItem>,
    playlists: Vec<BrowseItem>,
    /// Downloaded albums and playlists YouTube Music has yet to be asked about.
    unknown: Vec<String>,
    /// "FLAC", "MP3"; empty for what doesn't say.
    formats: Vec<String>,
    size: i64,
    secs: i64,
    hires: usize,
}

struct Row {
    row: i64,
    path: String,
    /// Where it is, for the folders: the path itself, or `<remote>/<file>`.
    place: String,
    title: String,
    artist: String,
    album: String,
    album_key: String,
    album_artist: Option<String>,
    track: i64,
    disc: i64,
    secs: i64,
    cover: Option<String>,
    facts: Facts,
    added: i64,
    twin: Option<String>,
}

/// Rows read under one lock: the player asks the same database, and doesn't wait for all of them.
const CHUNK: i64 = 10_000;

fn each_row(db: &Db, source: Source, mut on: impl FnMut(Row)) {
    let (table, id, place, size) = match source {
        Source::Local => ("local_tracks", "path", "t.path", "t.size"),
        Source::Cloud => ("cloud_tracks", "id", "t.remote || '/' || t.file", "t.size"),
    };
    let sql = format!(
        "SELECT t.rowid, t.{id}, {place}, t.title, t.artist, t.album, t.album_key, t.album_artist,
                t.track_no, t.disc_no, t.duration_secs, t.cover, t.genre, t.year, t.format, t.kbps,
                t.hz, t.bits, {size}, t.gain, t.added, w.video_id
         FROM {table} t LEFT JOIN local_twins w ON w.path = t.{id}
         WHERE t.rowid > ?1 ORDER BY t.rowid LIMIT {CHUNK}"
    );
    let mut last = i64::MIN;
    loop {
        let rows: Vec<Row> = {
            let conn = db.conn();
            let Ok(mut stmt) = conn.prepare_cached(&sql) else { return };
            let read = stmt.query_map([last], |r| {
                Ok(Row {
                    row: r.get(0)?,
                    path: r.get(1)?,
                    place: r.get(2)?,
                    title: r.get(3)?,
                    artist: r.get(4)?,
                    album: r.get(5)?,
                    album_key: r.get(6)?,
                    album_artist: r.get(7)?,
                    track: r.get(8)?,
                    disc: r.get(9)?,
                    secs: r.get(10)?,
                    cover: r.get(11)?,
                    facts: Facts {
                        genre: r.get(12)?,
                        year: r.get(13)?,
                        format: r.get(14)?,
                        kbps: r.get(15)?,
                        hz: r.get(16)?,
                        bits: r.get(17)?,
                        size: r.get(18)?,
                        gain: r.get(19)?,
                    },
                    added: r.get(20)?,
                    twin: r.get::<_, Option<String>>(21)?.filter(|id| !id.is_empty()),
                })
            });
            read.map(|rows| rows.flatten().collect()).unwrap_or_default()
        };
        let Some(end) = rows.last().map(|r| r.row) else { return };
        last = end;
        rows.into_iter().for_each(&mut on);
    }
}

/// Groups while they are being gathered, found by their key.
#[derive(Default)]
struct Gather {
    at: HashMap<String, u32>,
    groups: Vec<Group>,
}

impl Gather {
    fn of(&mut self, key: &str, new: impl FnOnce() -> Group) -> u32 {
        if let Some(at) = self.at.get(key) {
            return *at;
        }
        let at = self.groups.len() as u32;
        self.groups.push(new());
        self.at.insert(key.to_owned(), at);
        at
    }

    /// In the order of their names, and where each one went.
    fn sorted(self) -> (Vec<Group>, Vec<u32>) {
        let mut order: Vec<u32> = (0..self.groups.len() as u32).collect();
        let g = &self.groups;
        order.sort_by(|a, b| {
            let (a, b) = (&g[*a as usize], &g[*b as usize]);
            (&a.folded, &a.by, &a.id).cmp(&(&b.folded, &b.by, &b.id))
        });
        let mut went = vec![0u32; order.len()];
        for (to, from) in order.iter().enumerate() {
            went[*from as usize] = to as u32;
        }
        let mut groups: Vec<Option<Group>> = self.groups.into_iter().map(Some).collect();
        let sorted = order.iter().filter_map(|i| groups[*i as usize].take()).collect();
        (sorted, went)
    }
}

/// Who an album is by, as its songs are read. An AlbumArtist tag they agree on wins: an album with
/// guests on half its tracks is still that artist's (issue #96). Failing that, the one artist on it.
#[derive(Default)]
struct Credit {
    tagged: Option<String>,
    disagree: bool,
    artist: Option<String>,
    various: bool,
    /// The title of its only song, by which a single is told.
    only: Option<String>,
}

impl Credit {
    fn song(&mut self, r: &Row) {
        if let Some(a) = &r.album_artist {
            match &self.tagged {
                None => self.tagged = Some(a.clone()),
                Some(had) => self.disagree |= had != a,
            }
        }
        match &self.artist {
            None => {
                self.artist = Some(r.artist.clone());
                self.only = Some(r.title.clone());
            }
            Some(had) => {
                // Guests on some of its songs don't make it anybody's.
                if *had != r.artist {
                    self.various |= lead_key(had) != lead_key(&r.artist);
                    self.artist = Some(primary_artist(had).to_owned());
                }
                self.only = None;
            }
        }
    }

    fn name(self) -> String {
        match (self.tagged, self.artist) {
            (Some(a), _) if !self.disagree => a,
            (_, Some(a)) if !self.various => a,
            _ => "Various artists".into(),
        }
    }
}

const SEP: char = '\u{1}';

/// A folder as something that sorts like a tree: what is inside it comes right after it.
fn tree_key(place: &str) -> String {
    place.replace(['/', '\\'], "\u{1}")
}

fn genres_in(tag: &str) -> impl Iterator<Item = &str> {
    tag.split([';', '\0']).map(str::trim).filter(|g| !g.is_empty())
}

impl Index {
    pub fn build(db: &Db, source: Source) -> Index {
        let mut ix = Index::default();
        let (mut albums, mut artists) = (Gather::default(), Gather::default());
        let (mut genres, mut years) = (Gather::default(), Gather::default());
        let mut credits: Vec<Credit> = Vec::new();
        let mut folder_at: HashMap<String, u32> = HashMap::new();
        let mut places: Vec<String> = Vec::new();
        let mut song_genres: Vec<Vec<u32>> = Vec::new();
        let mut guests: Vec<(u32, u32)> = Vec::new();
        let mut credited: HashMap<String, (u32, Vec<u32>)> = HashMap::new();

        // What Aura downloaded has its own cards, and is in the folders too once it is an MP3.
        let (shelves, unknown) = match source {
            Source::Local => {
                crate::local_web::link_downloads(db);
                crate::download_shelves::build(db)
            }
            Source::Cloud => Default::default(),
        };
        ix.unknown = unknown;
        // What is marked "Not interested" is in no list, and what came with a hidden album neither.
        let hidden = crate::taste::hidden_from_home(db);
        let mut left_out: HashSet<String> = HashSet::new();
        let mut card_of: HashMap<String, u32> = HashMap::new();
        for (kind, items) in [
            (Release::Album, shelves.albums),
            (Release::Ep, shelves.eps),
            (Release::Single, shelves.singles),
        ] {
            for item in items {
                let by = item.subtitle.as_deref().unwrap_or("");
                if hidden.hides(&item.id) || by.split(" • ").any(|part| hidden.blocks_line(part))
                {
                    left_out.extend(shelves.members.get(&item.id).into_iter().flatten().cloned());
                    continue;
                }
                let at = albums.of(&format!("card:{}", item.id), || Group {
                    id: item.id.clone(),
                    name: item.title.clone(),
                    folded: fold(&item.title),
                    by: item.subtitle.as_deref().unwrap_or("").split(" • ").next().unwrap().into(),
                    cover: item.thumbnail.clone(),
                    kind: Some(kind),
                    ..Default::default()
                });
                credits.resize_with(albums.groups.len(), Credit::default);
                for id in shelves.members.get(&item.id).into_iter().flatten() {
                    card_of.entry(id.clone()).or_insert(at);
                }
                albums.groups[at as usize].card = Some(item);
            }
        }
        let covered: HashSet<String> = shelves.paths;
        // An MP3 of Aura's is one of the files as well.
        let mut twice = 0;
        let mut have: HashSet<String> = HashSet::new();

        let mut add = |ix: &mut Index, r: &Row, album: u32, artist: u32, download: bool| {
            let at = ix.text.len() as u32;
            let title = fold(&r.title);
            // A name longer than this is no name; the lengths fit their two bytes.
            let title: String = title.chars().take(2_000).collect();
            ix.text.push_str(&title);
            let title_len = ix.text.len() as u32 - at;
            for part in [&r.artist, &r.album, r.album_artist.as_ref().unwrap_or(&r.artist)] {
                ix.text.push('\n');
                ix.text.extend(fold(part).chars().take(2_000));
            }
            let format =
                ix.formats.iter().position(|f| *f == r.facts.format).unwrap_or_else(|| {
                    ix.formats.push(r.facts.format.clone());
                    ix.formats.len() - 1
                });
            let e = Entry {
                row: r.row,
                download,
                album,
                artist,
                folder: NONE,
                at,
                title: title_len as u16,
                len: (ix.text.len() as u32 - at) as u16,
                by_title: 0,
                year: r.facts.year.clamp(0, 9_999) as u16,
                disc: r.disc.clamp(0, 9_999) as u16,
                track: r.track.clamp(0, 9_999) as u16,
                secs: r.secs.max(0) as u32,
                size: r.facts.size.max(0),
                added: r.added,
                quality: quality_rank(&r.facts),
                // There are not so many.
                format: format.min(255) as u8,
                hires: is_hires(&r.facts),
            };
            let mut mine = Vec::new();
            for name in genres_in(&r.facts.genre) {
                let key = fold(name);
                let g = genres.of(&key, || Group {
                    id: key.clone(),
                    name: name.to_owned(),
                    folded: key.clone(),
                    ..Default::default()
                });
                if !mine.contains(&g) {
                    genres.groups[g as usize].count(&e);
                    mine.push(g);
                }
            }
            song_genres.push(mine);
            if e.year > 0 {
                let name = e.year.to_string();
                let y = years.of(&name, || Group {
                    id: name.clone(),
                    name: name.clone(),
                    folded: name.clone(),
                    year: e.year,
                    ..Default::default()
                });
                years.groups[y as usize].count(&e);
            }
            ix.size += e.size;
            ix.secs += e.secs as i64;
            ix.hires += e.hires as usize;
            ix.songs.push(e);
        };

        let shortest = match source {
            Source::Local => local::shortest(db),
            Source::Cloud => 0,
        };
        each_row(db, source, |r| {
            // One that doesn't say how long it is stays.
            if (1..shortest).contains(&r.secs) {
                return;
            }
            if hidden.blocks_line(&r.artist)
                || hidden.hides(&format!("{ALBUM_PREFIX}{}", r.album_key))
                || r.twin.as_ref().is_some_and(|id| left_out.contains(id))
            {
                return;
            }
            let own = |r: &Row| Group {
                id: format!("{ALBUM_PREFIX}{}", r.album_key),
                name: r.album.clone(),
                folded: fold(&r.album),
                ..Default::default()
            };
            let card = r.twin.as_ref().filter(|_| covered.contains(&r.path));
            let album = match card.and_then(|id| card_of.get(id)) {
                Some(at) => *at,
                // Downloaded with a playlist: its album was not asked for.
                None if covered.contains(&r.path) => NONE,
                None => albums.of(&r.album_key, || own(&r)),
            };
            credits.resize_with(albums.groups.len(), Credit::default);
            if album != NONE {
                credits[album as usize].song(&r);
            }
            if covered.contains(&r.path) {
                twice += r.facts.size;
            }
            // The first of its artists, and the others: worked out once for each way they are written.
            if !credited.contains_key(&r.artist) {
                let mut at = |name: &str| {
                    artists.of(&fold(name), || Group {
                        id: format!("{ARTIST_PREFIX}{name}"),
                        name: name.to_owned(),
                        folded: fold(name),
                        ..Default::default()
                    })
                };
                let lead = at(primary_artist(&r.artist));
                let mut others: Vec<u32> = Vec::new();
                for name in crate::artist_split::artists(&r.artist).into_iter().skip(1) {
                    let guest = at(name);
                    if guest != lead && !others.contains(&guest) {
                        others.push(guest);
                    }
                }
                credited.insert(r.artist.clone(), (lead, others));
            }
            let (artist, others) = &credited[&r.artist];
            let artist = *artist;
            add(&mut ix, &r, album, artist, false);
            let song = ix.songs.len() as u32 - 1;
            let e = ix.songs.last_mut().unwrap();
            let dir = r.place.rfind(['/', '\\']).map_or("", |i| &r.place[..i]);
            e.folder = *folder_at.entry(dir.to_owned()).or_insert_with(|| {
                places.push(dir.to_owned());
                places.len() as u32 - 1
            });
            if let Some(g) = albums.groups.get_mut(album as usize) {
                g.count(e);
                if g.cover.is_none() {
                    g.cover = r.cover.clone();
                }
                g.year = g.year.max(e.year);
            }
            artists.groups[artist as usize].count(e);
            for guest in others {
                artists.groups[*guest as usize].count(e);
                guests.push((*guest, song));
            }
            have.extend(r.twin);
        });

        for song in shelves.songs {
            if have.contains(&song.video_id)
                || left_out.contains(&song.video_id)
                || hidden.leaves_out(&song)
            {
                continue;
            }
            let r = Row {
                row: ix.downloads.len() as i64,
                path: String::new(),
                place: String::new(),
                title: song.title.clone(),
                artist: song.artists.clone(),
                album: song.album.clone().unwrap_or_default(),
                album_key: String::new(),
                album_artist: None,
                track: 0,
                disc: 0,
                secs: crate::state::parse_duration_ms(song.duration.as_deref()) / 1000,
                cover: song.thumbnail.clone(),
                facts: Facts::default(),
                added: 0,
                twin: None,
            };
            let album = match card_of.get(&song.video_id) {
                Some(at) => *at,
                // Of a playlist, and of no album that was asked for.
                None => NONE,
            };
            let lead = song.artist_runs.iter().find(|r| r.id.is_some());
            let id = lead.and_then(|r| r.id.clone()).or_else(|| song.artist_id.clone());
            let name = crate::download_shelves::lead_of(&song).to_owned();
            let artist = artists.of(&fold(&name), || Group {
                id: id.unwrap_or_else(|| format!("{ARTIST_PREFIX}{name}")),
                name: name.clone(),
                folded: fold(&name),
                cover: song.thumbnail.clone(),
                ..Default::default()
            });
            add(&mut ix, &r, album, artist, true);
            let e = ix.songs.last().unwrap();
            if album != NONE {
                albums.groups[album as usize].count(e);
            }
            artists.groups[artist as usize].count(e);
            ix.downloads.push(song);
        }
        ix.size += (shelves.bytes - twice).max(0);
        ix.playlists = shelves.playlists;
        ix.playlists.retain(|p| !hidden.hides(&p.id));

        for (g, c) in albums.groups.iter_mut().zip(credits) {
            if g.card.is_none() {
                let only = c.only.clone();
                g.by = c.name();
                g.kind = Some(Release::of_files(&g.name, only.as_deref()));
            }
        }
        let (sorted, album_to) = albums.sorted();
        ix.albums = sorted;
        let (sorted, artist_to) = artists.sorted();
        ix.artists = sorted;
        let (sorted, genre_to) = genres.sorted();
        ix.genres = sorted;
        ix.years = years.sorted().0;
        for g in ix.artists.iter_mut().chain(&mut ix.genres).chain(&mut ix.years) {
            g.faces.iter_mut().for_each(|a| *a = album_to[*a as usize]);
        }
        ix.guest_on.resize_with(ix.artists.len(), Vec::new);
        for (artist, song) in guests {
            ix.guest_on[artist_to[artist as usize] as usize].push(song);
        }
        ix.of_genre.resize_with(ix.genres.len(), Vec::new);
        for (i, e) in ix.songs.iter_mut().enumerate() {
            if e.album != NONE {
                e.album = album_to[e.album as usize];
            }
            e.artist = artist_to[e.artist as usize];
            for g in &song_genres[i] {
                ix.of_genre[genre_to[*g as usize] as usize].push(i as u32);
            }
        }
        let mut order: Vec<u32> = (0..ix.songs.len() as u32).collect();
        order.sort_by(|a, b| ix.title(*a).cmp(ix.title(*b)).then(a.cmp(b)));
        for (rank, i) in order.into_iter().enumerate() {
            ix.songs[i as usize].by_title = rank as u32;
        }
        let roots = match source {
            Source::Local => local::folders(db),
            Source::Cloud => Vec::new(),
        };
        ix.plant(places, &roots);
        ix
    }

    fn title(&self, song: u32) -> &str {
        let e = &self.songs[song as usize];
        &self.text[e.at as usize..e.at as usize + e.title as usize]
    }

    fn words(&self, song: u32) -> &str {
        let e = &self.songs[song as usize];
        &self.text[e.at as usize..e.at as usize + e.len as usize]
    }

    /// The tree of the folders with songs in them, up to the ones the user added.
    fn plant(&mut self, places: Vec<String>, roots: &[String]) {
        let root_of = |dir: &str| {
            let root = roots.iter().find(|r| Path::new(dir).starts_with(r));
            root.map(|r| r.trim_end_matches(['/', '\\']).len())
                // A cloud's own root.
                .or_else(|| dir.find('/').filter(|i| *i > 0))
                .unwrap_or(dir.len())
        };
        let mut all: HashMap<String, String> = HashMap::new();
        for dir in &places {
            let root = root_of(dir).min(dir.len());
            let mut at = dir.as_str();
            loop {
                if all.insert(tree_key(at), at.to_owned()).is_some() || at.len() <= root {
                    break;
                }
                match at.rfind(['/', '\\']) {
                    Some(i) if i >= root => at = &at[..i],
                    _ => break,
                }
            }
        }
        let mut sorted: Vec<(String, String)> = all.into_iter().collect();
        sorted.sort_by_cached_key(|(key, _)| fold_tree(key));
        let mut open: Vec<u32> = Vec::new();
        let mut at: HashMap<&str, u32> = HashMap::new();
        for (i, (key, path)) in sorted.iter().enumerate() {
            let i = i as u32;
            while let Some(top) = open.last() {
                let parent = &sorted[*top as usize].0;
                if key.strip_prefix(parent.as_str()).is_some_and(|r| r.starts_with(SEP)) {
                    break;
                }
                self.folders[*top as usize].end = i;
                open.pop();
            }
            let parent = open.last().copied().unwrap_or(NONE);
            let name = match parent {
                // An added folder says where it is: two of them can be called "Music".
                NONE => path.as_str(),
                _ => path.rsplit(['/', '\\']).next().unwrap_or(path),
            };
            let group = Group {
                id: path.clone(),
                name: name.to_owned(),
                folded: fold(name),
                ..Default::default()
            };
            self.folders.push(Folder { group, parent, end: 0 });
            open.push(i);
            at.insert(path, i);
        }
        for i in open {
            self.folders[i as usize].end = sorted.len() as u32;
        }
        let to: Vec<u32> =
            places.iter().map(|p| at.get(p.as_str()).copied().unwrap_or(NONE)).collect();
        for e in &mut self.songs {
            if e.folder == NONE {
                continue;
            }
            e.folder = to[e.folder as usize];
            let mut up = e.folder;
            while up != NONE {
                self.folders[up as usize].group.count(e);
                up = self.folders[up as usize].parent;
            }
        }
    }

    fn groups(&self, view: View) -> &[Group] {
        match view {
            View::Albums => &self.albums,
            View::Artists => &self.artists,
            View::Genres => &self.genres,
            View::Years => &self.years,
            _ => &[],
        }
    }

    fn folder(&self, path: &str) -> Option<u32> {
        self.folders.iter().position(|f| f.group.id == path).map(|i| i as u32)
    }
}

/// The tree's order without capitals or accents, but with every folder still right before its own.
fn fold_tree(key: &str) -> (Vec<String>, String) {
    (key.split(SEP).map(fold).collect(), key.to_owned())
}

// --- asking -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    Songs,
    Albums,
    Artists,
    Genres,
    Years,
    Folders,
    Playlists,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Name,
    Artist,
    Album,
    Year,
    Quality,
    Duration,
    Size,
    Added,
    Songs,
    /// The most listened to, and what was listened to last.
    Plays,
    Heard,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub source: Source,
    pub view: View,
    #[serde(default)]
    pub query: String,
    /// By the ids of the cards.
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub year: Option<u16>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    /// With everything inside it. For [`View::Folders`], the one that is open.
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub hires: bool,
    #[serde(default)]
    pub lossless: bool,
    #[serde(default)]
    pub mark: Option<Mark>,
    #[serde(default)]
    pub kind: Option<Release>,
    /// Those of a list that fills itself.
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub sort: Sort,
    #[serde(default)]
    pub desc: bool,
}

impl Ask {
    /// Whether the answer depends on what the listener did with the songs.
    fn by_marks(&self) -> bool {
        self.mark.is_some()
            || matches!(self.sort, Sort::Plays | Sort::Heard)
            || self.rules.iter().any(Rule::by_marks)
    }

    /// Everything of `source`.
    fn all(source: Source, view: View) -> Ask {
        Ask {
            source,
            view,
            query: String::new(),
            genre: None,
            year: None,
            artist: None,
            album: None,
            folder: None,
            hires: false,
            lossless: false,
            mark: None,
            kind: None,
            rules: Vec::new(),
            sort: Sort::default(),
            desc: false,
        }
    }
}

struct Answer {
    index: Arc<Index>,
    source: Source,
    view: View,
    rows: Vec<u32>,
    /// Where each song ends, in a list of the copies there are of them (`twice.rs`).
    ends: Vec<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    token: u64,
    total: usize,
    secs: i64,
    size: i64,
    /// Where each letter starts, when the list goes by a name.
    letters: Vec<(char, usize)>,
}

impl Index {
    /// Up to `n` songs to go on with after the one of row `playing`, none of `heard`.
    fn after(&self, playing: Option<i64>, heard: &HashSet<i64>, n: usize) -> Vec<u32> {
        let own = |i: &u32| {
            let e = &self.songs[*i as usize];
            !e.download && Some(e.row) != playing && !heard.contains(&e.row)
        };
        let all = || (0..self.songs.len() as u32).filter(own);
        let at = playing
            .and_then(|row| self.songs.iter().position(|e| !e.download && e.row == row))
            .map(|at| at as u32);
        let singer = at.map(|at| self.songs[at as usize].artist).filter(|a| *a != NONE);
        let theirs = all().filter(|i| Some(self.songs[*i as usize].artist) == singer).collect();
        let genres = self.of_genre.iter().filter(|of| at.is_some_and(|at| of.contains(&at)));
        let alike = genres.flatten().copied().filter(own).collect();
        let mut out: Vec<u32> = Vec::new();
        for mut from in [theirs, alike, all().collect::<Vec<_>>()] {
            from.retain(|i| !out.contains(i));
            out.extend(draw(&mut from, n - out.len(), true));
        }
        out
    }

    fn marked(&self, marks: &Marks, song: u32) -> Marked {
        let e = &self.songs[song as usize];
        match e.download {
            true => marks.online(&self.downloads[e.row as usize].video_id),
            false => marks.own(e.row),
        }
    }

    fn answer(&self, ask: &Ask, marks: &Marks) -> Vec<u32> {
        match ask.view {
            View::Songs => self.songs_for(ask, marks),
            View::Folders => self.folders_for(ask),
            View::Playlists => {
                let query = fold(&ask.query);
                let all = 0..self.playlists.len() as u32;
                all.filter(|i| fold(&self.playlists[*i as usize].title).contains(&query)).collect()
            }
            view => self.groups_for(ask, view, marks),
        }
    }

    /// The songs the filters leave, in no order yet.
    fn left(&self, ask: &Ask, marks: &Marks) -> Vec<u32> {
        let id_at = |groups: &[Group], id: &str| {
            groups.iter().position(|g| g.id == id).map_or(NONE - 1, |i| i as u32)
        };
        let album = ask.album.as_deref().map(|id| id_at(&self.albums, id));
        // By their name when it is not one of the cards: a page of YouTube's writes it its own way.
        let artist = ask.artist.as_deref().map(|id| match id_at(&self.artists, id) {
            at if at != NONE - 1 => at,
            _ => {
                let name = id.strip_prefix(ARTIST_PREFIX).map(fold);
                let at = self.artists.iter().position(|g| Some(&g.folded) == name.as_ref());
                at.map_or(NONE - 1, |i| i as u32)
            }
        });
        let folder = ask.folder.as_deref().map(|path| match self.folder(path) {
            Some(i) => i..self.folders[i as usize].end,
            None => 0..0,
        });
        let guest_on = artist.and_then(|a| self.guest_on.get(a as usize));
        let on = |a: u32, i: u32| {
            self.songs[i as usize].artist == a
                || guest_on.is_some_and(|songs| songs.binary_search(&i).is_ok())
        };
        let fits = |i: &u32| {
            let e = &self.songs[*i as usize];
            album.is_none_or(|a| e.album == a)
                && artist.is_none_or(|a| on(a, *i))
                && ask.year.is_none_or(|y| e.year == y)
                && (!ask.hires || e.hires)
                && (!ask.lossless || e.quality >= LOSSLESS)
                && ask.mark.is_none_or(|m| self.marked(marks, *i).has(m))
                && folder.as_ref().is_none_or(|f| f.contains(&e.folder))
        };
        let mut rows: Vec<u32> = match &ask.genre {
            Some(id) => match self.genres.iter().position(|g| g.id == *id) {
                Some(g) => self.of_genre[g].iter().copied().filter(fits).collect(),
                None => Vec::new(),
            },
            None => (0..self.songs.len() as u32).filter(fits).collect(),
        };
        if !ask.rules.is_empty() {
            self.keep_ruled(&mut rows, &ask.rules, marks, crate::db::now_secs());
        }
        rows
    }

    fn songs_for(&self, ask: &Ask, marks: &Marks) -> Vec<u32> {
        let mut rows = self.left(ask, marks);
        let query = fold(&ask.query);
        if !query.is_empty() {
            let terms: Vec<&str> = query.split_whitespace().collect();
            rows.retain(|i| {
                let words = self.words(*i);
                terms.iter().all(|t| words.contains(t))
            });
        }
        let e = |i: &u32| &self.songs[*i as usize];
        // The order of the record, whichever it is asked by.
        let on_album = |i: &u32| {
            let e = e(i);
            (e.album, e.disc, e.folder, e.track, e.by_title)
        };
        match ask.sort {
            Sort::Name | Sort::Songs => rows.sort_unstable_by_key(|i| e(i).by_title),
            Sort::Artist => rows.sort_by_cached_key(|i| {
                let year = self.albums.get(e(i).album as usize).map_or(0, |a| a.year);
                (e(i).artist, year, on_album(i))
            }),
            Sort::Album => rows.sort_unstable_by_key(on_album),
            Sort::Year => rows.sort_unstable_by_key(|i| (e(i).year, on_album(i))),
            Sort::Quality => rows.sort_unstable_by_key(|i| (e(i).quality, on_album(i))),
            Sort::Duration => rows.sort_unstable_by_key(|i| (e(i).secs, e(i).by_title)),
            Sort::Size => rows.sort_unstable_by_key(|i| (e(i).size, e(i).by_title)),
            // Among the liked ones, by when each was.
            Sort::Added if ask.mark == Some(Mark::Liked) => {
                rows.sort_by_cached_key(|i| (self.marked(marks, *i).liked, on_album(i)))
            }
            Sort::Added => rows.sort_unstable_by_key(|i| (e(i).added, on_album(i))),
            Sort::Plays => rows.sort_by_cached_key(|i| {
                let m = self.marked(marks, *i);
                (m.plays, m.heard, m.last, std::cmp::Reverse(e(i).by_title))
            }),
            Sort::Heard => rows.sort_by_cached_key(|i| {
                (self.marked(marks, *i).last, std::cmp::Reverse(e(i).by_title))
            }),
        }
        if ask.desc {
            rows.reverse();
        }
        // Searching, what is called that comes before what is by, or on, something called that.
        if !query.is_empty() && ask.sort == Sort::Name {
            rows.sort_by_cached_key(|i| match self.title(*i) {
                t if t == query => 0,
                t if t.starts_with(&query) => 1,
                t if t.contains(&query) => 2,
                _ => 3,
            });
        }
        rows
    }

    fn groups_for(&self, ask: &Ask, view: View, marks: &Marks) -> Vec<u32> {
        let groups = self.groups(view);
        let g = |i: &u32| &groups[*i as usize];
        let narrowed = ask.genre.is_some()
            || ask.year.is_some()
            || ask.artist.is_some()
            || ask.album.is_some()
            || ask.folder.is_some()
            || ask.mark.is_some()
            || !ask.rules.is_empty()
            || ask.lossless
            || ask.hires;
        let mut rows: Vec<u32> = if narrowed {
            let mut there = vec![false; groups.len()];
            let left = self.left(ask, marks);
            for i in &left {
                let e = &self.songs[*i as usize];
                match view {
                    View::Albums if e.album != NONE => there[e.album as usize] = true,
                    View::Artists => there[e.artist as usize] = true,
                    View::Years => {
                        let year = e.year.to_string();
                        if let Ok(at) = groups.binary_search_by(|g| g.folded.as_str().cmp(&year)) {
                            there[at] = true;
                        }
                    }
                    _ => {}
                }
            }
            if view == View::Artists {
                let left: HashSet<u32> = left.iter().copied().collect();
                for (at, songs) in self.guest_on.iter().enumerate() {
                    there[at] |= songs.iter().any(|s| left.contains(s));
                }
            }
            if view == View::Genres {
                let left: HashSet<u32> = left.into_iter().collect();
                for (at, songs) in self.of_genre.iter().enumerate() {
                    there[at] = songs.iter().any(|s| left.contains(s));
                }
            }
            (0..groups.len() as u32).filter(|i| there[*i as usize]).collect()
        } else {
            (0..groups.len() as u32).filter(|i| g(i).songs > 0 || g(i).card.is_some()).collect()
        };
        if let Some(kind) = ask.kind.filter(|_| view == View::Albums) {
            rows.retain(|i| g(i).kind == Some(kind));
        }
        let query = fold(&ask.query);
        if !query.is_empty() {
            rows.retain(|i| {
                let by = fold(&g(i).by);
                query.split_whitespace().all(|t| g(i).folded.contains(t) || by.contains(t))
            });
        }
        match ask.sort {
            Sort::Artist => rows.sort_by_cached_key(|i| (fold(&g(i).by), g(i).year, *i)),
            Sort::Year => rows.sort_by_key(|i| (g(i).year, *i)),
            Sort::Added => rows.sort_by_key(|i| (g(i).added, *i)),
            Sort::Songs => rows.sort_by_key(|i| (g(i).songs, *i)),
            Sort::Size => rows.sort_by_key(|i| (g(i).size, *i)),
            Sort::Duration => rows.sort_by_key(|i| (g(i).secs, *i)),
            // They are kept by name.
            _ => {}
        }
        if ask.desc {
            rows.reverse();
        }
        rows
    }

    /// What is right inside the open folder, or the ones the user added. Searching looks inside all
    /// of them.
    fn folders_for(&self, ask: &Ask) -> Vec<u32> {
        let query = fold(&ask.query);
        let open = ask.folder.as_deref().map(|p| self.folder(p).unwrap_or(NONE - 1));
        let inside = |i: &u32| match open {
            Some(o) => self.folders.get(o as usize).is_some_and(|f| *i > o && *i < f.end),
            None => true,
        };
        let all = 0..self.folders.len() as u32;
        if query.is_empty() {
            let parent = open.unwrap_or(NONE);
            return all.filter(|i| self.folders[*i as usize].parent == parent).collect();
        }
        all.filter(inside)
            .filter(|i| self.folders[*i as usize].group.folded.contains(&query))
            .collect()
    }

    fn letters(&self, ask: &Ask, rows: &[u32]) -> Vec<(char, usize)> {
        let name = |i: u32| -> &str {
            match (ask.view, ask.sort) {
                (View::Songs, Sort::Name) => self.title(i),
                (View::Songs, Sort::Artist) => {
                    &self.artists[self.songs[i as usize].artist as usize].folded
                }
                (View::Songs, Sort::Album) => {
                    self.albums.get(self.songs[i as usize].album as usize).map_or("", |a| &a.folded)
                }
                (View::Folders, _) => &self.folders[i as usize].group.folded,
                (view, _) => &self.groups(view)[i as usize].folded,
            }
        };
        let by_name = match ask.view {
            View::Songs => matches!(ask.sort, Sort::Name | Sort::Artist | Sort::Album),
            View::Albums | View::Artists | View::Genres => ask.sort == Sort::Name,
            _ => false,
        };
        // The best match first is no alphabet.
        if !by_name || (ask.view == View::Songs && !ask.query.trim().is_empty()) {
            return Vec::new();
        }
        let mut out: Vec<(char, usize)> = Vec::new();
        for (at, i) in rows.iter().enumerate() {
            let l = letter(name(*i));
            if !out.iter().any(|(had, _)| *had == l) {
                out.push((l, at));
            }
        }
        out
    }
}

// --- keeping it ---------------------------------------------------------------------------------------

/// The collections as they were last read, and the lists the page is looking at.
#[derive(Default)]
pub struct Library {
    built: [tokio::sync::Mutex<Option<(Stamp, Instant, Arc<Index>)>>; 2],
    answers: Mutex<VecDeque<(u64, Arc<Answer>)>>,
    feed: Mutex<Option<Feed>>,
    /// What [`Self::after`] has given a queue, by its epoch.
    heard: Mutex<(u64, HashSet<i64>)>,
    /// How long the last one took to build.
    took: [AtomicU64; 2],
}

/// What an index was made from: the songs, and what Aura has downloaded.
type Stamp = (u64, (i64, i64, i64));

/// Lists kept. The page looks at two or three at a time, and at the first songs of a few more.
const ANSWERS: usize = 48;
/// Readings of a collection kept for them: each is all of its songs, and while a disk is being read
/// there is another one every few seconds.
const READINGS: usize = 2;

impl Library {
    fn pause(&self, source: Source) -> Duration {
        Duration::from_millis(
            (self.took[source as usize].load(Ordering::Relaxed) * 6).clamp(1_500, 20_000),
        )
    }

    pub async fn index(&self, state: &Arc<AppState>, source: Source) -> Arc<Index> {
        // One builds it, and whoever asks meanwhile waits for that one.
        let mut kept = self.built[source as usize].lock().await;
        let stamp = {
            let changes = CHANGES[source as usize].load(Ordering::SeqCst);
            let downloads = match source {
                Source::Local => state.db.downloads_stamp(),
                Source::Cloud => Default::default(),
            };
            (changes, downloads)
        };
        // While a disk is being read it is out of date all the time. One made a moment ago will do:
        // the page asks again when it is told of the change ([`spawn_news`]).
        let good =
            |(of, at, _): &&(Stamp, Instant, _)| *of == stamp || at.elapsed() < self.pause(source);
        if let Some((.., index)) = kept.as_ref().filter(good) {
            return index.clone();
        }
        let st = state.clone();
        let started = Instant::now();
        let built =
            tauri::async_runtime::spawn_blocking(move || Index::build(&st.db, source)).await;
        let index = Arc::new(built.unwrap_or_default());
        crate::download_shelves::learn(state, index.unknown.clone());
        let took = started.elapsed().as_millis() as u64;
        self.took[source as usize].store(took, Ordering::Relaxed);
        if index.songs.len() > 5_000 {
            tracing::info!(songs = index.songs.len(), took, "own music: read");
        }
        *kept = Some((stamp, Instant::now(), index.clone()));
        index
    }

    /// What the user asked for is done, or a read is over: the page shows it at once.
    pub async fn renew(&self, state: &AppState, source: Source) {
        let now = CHANGES[source as usize].load(Ordering::SeqCst);
        let had =
            self.built[source as usize].lock().await.take_if(|((changes, _), ..)| *changes != now);
        if had.is_none() {
            return;
        }
        let _ = state.app.emit("own-changed", serde_json::json!({ "source": source }));
    }

    fn keep(&self, answer: Answer) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut answers = self.answers.lock().unwrap();
        let mut read: Vec<*const Index> = vec![Arc::as_ptr(&answer.index)];
        let source = answer.source;
        for (_, a) in answers.iter().rev().filter(|(_, a)| a.source == source) {
            let index = Arc::as_ptr(&a.index);
            if read.len() < READINGS && !read.contains(&index) {
                read.push(index);
            }
        }
        answers.retain(|(_, a)| a.source != source || read.contains(&Arc::as_ptr(&a.index)));
        answers.push_back((token, Arc::new(answer)));
        while answers.len() > ANSWERS {
            answers.pop_front();
        }
        token
    }

    /// `None` once it was pushed out by newer ones: the page asks again.
    fn answer(&self, token: u64) -> Option<Arc<Answer>> {
        let mut answers = self.answers.lock().unwrap();
        let at = answers.iter().position(|(t, _)| *t == token)?;
        // The one in use is the last to go.
        let had = answers.remove(at)?;
        answers.push_back(had.clone());
        Some(had.1)
    }
}

impl Db {
    fn downloads_stamp(&self) -> (i64, i64, i64) {
        let conn = self.conn();
        let sql = "SELECT COUNT(*), COALESCE(SUM(status = 'done'), 0),
                          (SELECT COUNT(*) + COALESCE(SUM(checked_at), 0) FROM download_records)
                   FROM downloads";
        conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap_or_default()
    }
}

// --- the rows -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongRow {
    song: SongItem,
    year: i64,
    genre: String,
    quality: String,
    hires: bool,
    size: i64,
    /// The path or cloud id of the file, whatever the song's own id is.
    file: String,
    /// A cloud song kept here: `false` while it is on its way.
    kept: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardRow {
    item: BrowseItem,
    songs: u32,
    size: i64,
    year: u16,
    hires: bool,
    /// Pictures for one that has none of its own.
    faces: Vec<String>,
}

/// One of a list. `Gone` keeps the place of a song that was deleted since the list was made.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Line {
    Song(Box<SongRow>),
    Card(Box<CardRow>),
    Gone,
}

fn card(kind: &'static str, g: &Group) -> BrowseItem {
    let count = format!("{} song{}", g.songs, if g.songs == 1 { "" } else { "s" });
    BrowseItem {
        kind,
        id: g.id.clone(),
        title: g.name.clone(),
        subtitle: Some(if g.by.is_empty() { count } else { g.by.clone() }),
        thumbnail: g.cover.clone(),
        duration: None,
        album_id: None,
        artist_runs: Vec::new(),
        play_count: None,
        is_video: false,
        is_upload: false,
        explicit: false,
    }
}

impl Answer {
    fn lines(&self, db: &Db, rows: &[u32]) -> Vec<Line> {
        let ix = &self.index;
        if self.view == View::Songs {
            return self.songs(db, rows);
        }
        let faces = |g: &Group| -> Vec<String> {
            g.faces.iter().filter_map(|a| ix.albums[*a as usize].cover.clone()).collect()
        };
        let line = |item: BrowseItem, g: &Group| {
            Line::Card(Box::new(CardRow {
                item,
                songs: g.songs,
                size: g.size,
                year: g.year,
                hires: g.hires,
                faces: faces(g),
            }))
        };
        rows.iter()
            .map(|i| *i as usize)
            .map(|i| match self.view {
                View::Albums => {
                    let g = &ix.albums[i];
                    let mut item = g.card.clone().unwrap_or_else(|| card("album", g));
                    if item.thumbnail.is_none() {
                        item.thumbnail = db.web_picture(&item.id);
                    }
                    line(item, g)
                }
                View::Artists => {
                    let g = &ix.artists[i];
                    let mut item = card("artist", g);
                    // A photo of them over the cover of one of their albums.
                    let photo = db.web_picture(&item.id).or(item.thumbnail.take());
                    item.thumbnail = photo.or_else(|| faces(g).into_iter().next());
                    line(item, g)
                }
                View::Folders => line(card("folder", &ix.folders[i].group), &ix.folders[i].group),
                View::Playlists => {
                    let none = Group::default();
                    line(ix.playlists[i].clone(), &none)
                }
                view => {
                    let g = &ix.groups(view)[i];
                    line(card(if view == View::Genres { "genre" } else { "year" }, g), g)
                }
            })
            .collect()
    }

    fn songs(&self, db: &Db, rows: &[u32]) -> Vec<Line> {
        let e = |i: &u32| &self.index.songs[*i as usize];
        let numbers: Vec<i64> = rows.iter().map(e).filter(|e| !e.download).map(|e| e.row).collect();
        let mut tracks: HashMap<i64, LocalTrack> =
            db.own_rows(self.source == Source::Cloud, &numbers).into_iter().collect();
        let paths: Vec<&str> = tracks.values().map(|t| t.path.as_str()).collect();
        let twins = db.twins_of(&paths);
        let liked = db.liked_of(&paths);
        let kept = match self.source {
            Source::Cloud => db.kept_of(&paths),
            Source::Local => HashMap::new(),
        };
        let mut out: Vec<Line> = Vec::with_capacity(rows.len());
        let mut own: Vec<(usize, SongItem)> = Vec::new();
        for i in rows {
            let e = e(i);
            if e.download {
                let song = self.index.downloads[e.row as usize].clone();
                out.push(Line::Song(Box::new(SongRow {
                    song,
                    year: 0,
                    genre: String::new(),
                    quality: String::new(),
                    hires: false,
                    size: 0,
                    file: String::new(),
                    kept: None,
                })));
                continue;
            }
            let Some(t) = tracks.remove(&e.row) else {
                out.push(Line::Gone);
                continue;
            };
            own.push((out.len(), local::to_song(&t)));
            out.push(Line::Song(Box::new(SongRow {
                song: SongItem::default(),
                year: t.facts.year,
                quality: quality(&t.facts),
                hires: is_hires(&t.facts),
                size: t.facts.size,
                genre: t.facts.genre,
                kept: kept.get(&t.path).copied(),
                file: t.path,
            })));
        }
        let (at, mut songs): (Vec<usize>, Vec<SongItem>) = own.into_iter().unzip();
        crate::local_web::link_rows(&mut songs, &twins);
        for (at, song) in at.into_iter().zip(songs) {
            if let Line::Song(row) = &mut out[at] {
                row.song = song;
                if liked.contains(&row.file) {
                    row.song.rating = Some(Rating::Like);
                }
            }
        }
        out
    }

    fn items(&self, db: &Db, rows: &[u32]) -> Vec<SongItem> {
        let songs = self.songs(db, rows).into_iter();
        songs.filter_map(|l| if let Line::Song(s) = l { Some(s.song) } else { None }).collect()
    }
}

// --- playing ------------------------------------------------------------------------------------------

/// The rest of a list too long to be a queue: the page is sent the queue whole, and it is saved.
pub struct Feed {
    epoch: u64,
    answer: Arc<Answer>,
    /// What is still to come, in its order.
    rest: Vec<u32>,
}

/// Songs a queue starts with behind the one picked, before it, and added at a time.
const AHEAD: usize = 300;
const BEHIND: usize = 50;
/// More are added when fewer than this are left.
const LOW: usize = 60;
/// Songs added at a time behind a list that ended.
const AFTER: usize = 30;

/// `n` of `rest`, taken out of it: the next ones, or any.
fn draw(rest: &mut Vec<u32>, n: usize, shuffled: bool) -> Vec<u32> {
    let n = n.min(rest.len());
    if !shuffled {
        return rest.drain(..n).collect();
    }
    let mut rng = rand::thread_rng();
    let mut picked = rand::seq::index::sample(&mut rng, rest.len(), n).into_vec();
    let taken: HashSet<usize> = picked.iter().copied().collect();
    picked.shuffle(&mut rng);
    let out = picked.into_iter().map(|i| rest[i]).collect();
    let mut at = 0;
    rest.retain(|_| {
        at += 1;
        !taken.contains(&(at - 1))
    });
    out
}

impl Library {
    /// The next songs of the list queue `epoch` came from.
    pub fn more(&self, db: &Db, epoch: u64, left: usize, shuffled: bool) -> Vec<SongItem> {
        if left >= LOW {
            return Vec::new();
        }
        let (answer, rows) = {
            let mut feed = self.feed.lock().unwrap();
            let Some(f) = feed.as_mut().filter(|f| f.epoch == epoch) else { return Vec::new() };
            let rows = draw(&mut f.rest, AHEAD, shuffled);
            if rows.is_empty() {
                *feed = None;
                return Vec::new();
            }
            (f.answer.clone(), rows)
        };
        answer.items(db, &rows)
    }

    pub fn follow(&self, feed: Option<Feed>) {
        *self.feed.lock().unwrap() = feed;
    }

    /// What goes on once a queue of the user's own music has ended: more of it, from the same place
    /// as `playing` (a path or a cloud id). Their singer's first, then the same genre, then any;
    /// nothing twice in a queue. Empty when all of it was heard.
    pub async fn after(&self, state: &Arc<AppState>, epoch: u64, playing: String) -> Vec<SongItem> {
        let cloud = playing.starts_with(crate::cloud::SCHEME);
        let source = if cloud { Source::Cloud } else { Source::Local };
        let index = self.index(state, source).await;
        let mut heard = {
            let mut kept = self.heard.lock().unwrap();
            if kept.0 != epoch {
                *kept = (epoch, HashSet::new());
            }
            std::mem::take(&mut kept.1)
        };
        let db = state.clone();
        let work = move || {
            let rows = index.after(db.db.own_row(cloud, &playing), &heard, AFTER);
            heard.extend(rows.iter().map(|i| index.songs[*i as usize].row));
            let answer =
                Answer { index, source, view: View::Songs, rows: Vec::new(), ends: Vec::new() };
            (answer.items(&db.db, &rows), heard)
        };
        let Ok((songs, heard)) = tauri::async_runtime::spawn_blocking(work).await else {
            return Vec::new();
        };
        let mut kept = self.heard.lock().unwrap();
        if kept.0 == epoch {
            kept.1.extend(heard);
        }
        songs
    }
}

// --- commands -------------------------------------------------------------------------------------------

type St<'a> = State<'a, Arc<AppState>>;

const OLD: &str = "stale";

#[tauri::command]
pub async fn own_find(state: St<'_>, ask: Ask) -> Result<Found, String> {
    let index = state.own.index(&state, ask.source).await;
    let (rows, letters, secs, size) = {
        let index = index.clone();
        let (st, ask) = (state.inner().clone(), ask.clone());
        let work = move || {
            let marks = match ask.by_marks() {
                true => Marks::read(&st.db, ask.source),
                false => Marks::default(),
            };
            let rows = index.answer(&ask, &marks);
            let letters = index.letters(&ask, &rows);
            let sum = |f: &dyn Fn(&Entry) -> i64| match ask.view {
                View::Songs => rows.iter().map(|i| f(&index.songs[*i as usize])).sum::<i64>(),
                _ => 0,
            };
            let (secs, size) = (sum(&|e| e.secs as i64), sum(&|e| e.size));
            (rows, letters, secs, size)
        };
        tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?
    };
    let total = rows.len();
    let token = state.own.keep(Answer {
        index,
        source: ask.source,
        view: ask.view,
        rows,
        ends: Vec::new(),
    });
    Ok(Found { token, total, secs, size, letters })
}

/// Rows of a list. Errs with `stale` when it is not kept any more.
#[tauri::command]
pub async fn own_rows(
    state: St<'_>,
    token: u64,
    offset: usize,
    limit: usize,
) -> Result<Vec<Line>, String> {
    let answer = state.own.answer(token).ok_or(OLD)?;
    let st = state.inner().clone();
    let work = move || {
        let from = offset.min(answer.rows.len());
        let to = (from + limit.min(500)).min(answer.rows.len());
        answer.lines(&st.db, &answer.rows[from..to])
    };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())
}

/// Play a list of songs from `index`, or from the top; all of it, however long.
#[tauri::command]
pub async fn own_play(
    state: St<'_>,
    token: u64,
    index: Option<usize>,
    shuffle: bool,
    name: Option<String>,
) -> Result<(), String> {
    let answer = state.own.answer(token).filter(|a| a.view == View::Songs).ok_or(OLD)?;
    if answer.rows.is_empty() {
        return Ok(());
    }
    let (st, of) = (state.inner().clone(), answer.clone());
    let work = move || {
        let mut rest = of.rows.clone();
        let (rows, at) = if shuffle {
            let mut rows = Vec::new();
            if let Some(i) = index.filter(|i| *i < rest.len()) {
                rows.push(rest.remove(i));
            }
            rows.extend(draw(&mut rest, AHEAD, true));
            (rows, 0)
        } else {
            let at = index.unwrap_or(0).min(rest.len() - 1);
            let mut later = rest.split_off(at);
            let before = rest.split_off(at.saturating_sub(BEHIND));
            let next = draw(&mut later, AHEAD, false);
            rest = later;
            let at = before.len();
            ([before, next].concat(), at)
        };
        // Where the song picked is once those that are gone are left out.
        let items = of.items(&st.db, &rows);
        let at = at.min(of.items(&st.db, &rows[..at]).len());
        (items, at, rest)
    };
    let (items, at, rest) =
        tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?;
    let start = (index.is_some() || !shuffle).then_some(at);
    if let Some(epoch) = state.play_own(items, start, name, shuffle).await {
        state.own.follow((!rest.is_empty()).then_some(Feed { epoch, answer, rest }));
    }
    Ok(())
}

/// The cloud songs, or the files, of a list.
async fn files_in(state: &Arc<AppState>, ask: Ask) -> Result<Vec<String>, String> {
    let index = state.own.index(state, ask.source).await;
    let st = state.clone();
    let work = move || {
        let ask = Ask { view: View::Songs, ..ask };
        let marks = if ask.by_marks() { Marks::read(&st.db, ask.source) } else { Marks::default() };
        let rows = index.answer(&ask, &marks);
        let rows = rows.iter().map(|i| &index.songs[*i as usize]).filter(|e| !e.download);
        st.db.files_at(ask.source == Source::Cloud, &rows.map(|e| e.row).collect::<Vec<_>>())
    };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())
}

/// Which songs a button is about: some of them, or all that a list asks for.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Which {
    /// By [`SongRow::file`].
    Files(Vec<String>),
    Ask(Box<Ask>),
}

impl Which {
    async fn files(self, state: &Arc<AppState>) -> Result<Vec<String>, String> {
        match self {
            Which::Files(files) => Ok(files),
            Which::Ask(ask) => files_in(state, *ask).await,
        }
    }
}

/// Keep these cloud songs on this computer, for when there is no connection.
#[tauri::command]
pub async fn own_keep(state: St<'_>, which: Which) -> Result<usize, String> {
    let album = match &which {
        Which::Ask(ask) => ask.album.clone(),
        Which::Files(_) => None,
    };
    let files = which.files(&state).await?;
    let n = files.len();
    crate::cloud::offline::keep(&state, files, album).await;
    Ok(n)
}

#[tauri::command]
pub async fn own_let_go(state: St<'_>, which: Which) -> Result<(), String> {
    let files = which.files(&state).await?;
    crate::cloud::offline::let_go(&state, files).await
}

/// The user's own file a song plays from.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnFile {
    file: String,
    cloud: bool,
    /// As in `SongRow`.
    kept: Option<bool>,
}

#[tauri::command]
pub async fn own_file(state: St<'_>, id: String) -> Result<Option<OwnFile>, String> {
    let file = match local::song_path(&id) {
        Some(path) => Some(path.to_owned()),
        None => state.db.files_of(&id).into_iter().next(),
    };
    Ok(file.map(|file| {
        let cloud = file.starts_with(crate::cloud::SCHEME);
        let kept = match cloud {
            true => state.db.kept_of(&[file.as_str()]).remove(&file),
            false => None,
        };
        OwnFile { file, cloud, kept }
    }))
}

#[tauri::command]
pub async fn own_kept(state: St<'_>) -> Result<crate::cloud::offline::Kept, String> {
    Ok(crate::cloud::offline::status(&state.db))
}

/// The songs of a list as the queue takes them, for "Play next" and "Add to queue".
#[tauri::command]
pub async fn own_songs(state: St<'_>, ask: Ask) -> Result<Vec<SongItem>, String> {
    let index = state.own.index(&state, ask.source).await;
    let st = state.inner().clone();
    let work = move || {
        let ask = Ask { view: View::Songs, ..ask };
        let marks = if ask.by_marks() { Marks::read(&st.db, ask.source) } else { Marks::default() };
        let mut rows = index.answer(&ask, &marks);
        rows.truncate(QUEUED_AT_ONCE);
        let answer = Answer {
            index,
            source: ask.source,
            view: View::Songs,
            rows: Vec::new(),
            ends: Vec::new(),
        };
        answer.items(&st.db, &rows)
    };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())
}

/// The queue goes to the page whole.
const QUEUED_AT_ONCE: usize = 1_000;

/// Save the song's own file wherever the user picks. `false` when they changed their mind. The
/// dialog opens here, so the page never hands over a path to write to.
#[tauri::command]
pub async fn own_save_copy(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: St<'_>,
    file: String,
) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;

    let cloud = file.starts_with(crate::cloud::SCHEME);
    let place = match cloud {
        true => state.db.cloud_file(&file).ok_or("missing")?.1,
        false if state.db.own_has(&file) => file.clone(),
        false => return Err("missing".into()),
    };
    let name = place.rsplit(['/', '\\']).next().unwrap_or(&place).to_owned();
    let mut dialog = app.dialog().file().set_parent(&window);
    if let Some((_, ext)) = name.rsplit_once('.') {
        dialog = dialog.add_filter(ext.to_uppercase(), &[ext]);
    }
    let Some(to) = dialog.set_file_name(name).blocking_save_file() else { return Ok(false) };
    let to = to.into_path().map_err(|e| e.to_string())?;
    if cloud {
        crate::cloud::save_copy(&state.db, &file, &to).await?;
    } else if to != Path::new(&file) {
        tokio::fs::copy(&file, &to).await.map_err(|_| "disk")?;
    }
    Ok(true)
}

#[derive(Debug, Serialize)]
pub struct Lead {
    name: String,
    /// Their channel, whose page has a bigger picture.
    channel: Option<String>,
    picture: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Root {
    path: String,
    songs: u32,
    size: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    songs: usize,
    albums: usize,
    eps: usize,
    singles: usize,
    artists: usize,
    genres: usize,
    folders: usize,
    playlists: usize,
    hires: usize,
    /// The first and the last.
    years: Option<(u16, u16)>,
    size: i64,
    secs: i64,
    /// The artists there is most of, for the picture on top.
    leads: Vec<Lead>,
    /// The newest albums' covers.
    covers: Vec<String>,
    /// The folders the user added, or their clouds.
    roots: Vec<Root>,
    /// Two pictures for each way in, by its name.
    faces: HashMap<&'static str, Vec<String>>,
}

const LEADS: usize = 5;
const COVERS: usize = 7;

#[tauri::command]
pub async fn own_overview(state: St<'_>, source: Source) -> Result<Overview, String> {
    let index = state.own.index(&state, source).await;
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || overview(&st.db, index, source))
        .await
        .map_err(|e| e.to_string())
}

fn overview(db: &Db, ix: Arc<Index>, source: Source) -> Overview {
    let kinds = |k: Release| ix.albums.iter().filter(|g| g.kind == Some(k)).count();
    let most = |groups: &[Group], n: usize| -> Vec<u32> {
        let mut order: Vec<u32> = (0..groups.len() as u32).collect();
        order.sort_by_key(|i| std::cmp::Reverse(groups[*i as usize].songs));
        order.truncate(n);
        order
    };
    let nobody = fold(local::UNKNOWN_ARTIST);
    let mut leads = most(&ix.artists, LEADS + 1);
    leads.retain(|i| ix.artists[*i as usize].folded != nobody);
    leads.truncate(LEADS);
    let answer = Answer {
        index: ix.clone(),
        source,
        view: View::Artists,
        rows: Vec::new(),
        ends: Vec::new(),
    };
    let lines = answer.lines(db, &leads).into_iter();
    let lead = |l| match l {
        Line::Card(c) => Some(Lead {
            channel: Some(c.item.id.clone())
                .filter(|id| id.starts_with("UC"))
                .or_else(|| db.web_id(&c.item.id)),
            picture: c.item.thumbnail,
            name: c.item.title,
        }),
        _ => None,
    };
    let leads: Vec<Lead> = lines.filter_map(lead).collect();

    // A different pair for each: the same two covers six times over say nothing.
    let mut used: HashSet<u32> = HashSet::new();
    let mut pair = |of: Vec<u32>| -> Vec<String> {
        let fresh: Vec<u32> = of
            .into_iter()
            .filter(|a| ix.albums[*a as usize].cover.is_some() && !used.contains(a))
            .take(2)
            .collect();
        used.extend(&fresh);
        fresh.iter().filter_map(|a| ix.albums[*a as usize].cover.clone()).collect()
    };
    let faces_of = |groups: &[Group]| -> Vec<u32> {
        most(groups, 6).iter().flat_map(|i| groups[*i as usize].faces.clone()).collect()
    };
    let folders: Vec<u32> =
        ix.folders.iter().flat_map(|f| f.group.faces.clone()).take(24).collect();
    let mut newest: Vec<u32> = (0..ix.albums.len() as u32).collect();
    newest.sort_by_key(|i| std::cmp::Reverse(ix.albums[*i as usize].added));
    let covers = newest.iter().filter_map(|i| ix.albums[*i as usize].cover.clone());
    let covers = covers.take(COVERS).collect();
    let hires = newest.iter().copied().filter(|i| ix.albums[*i as usize].hires).take(40).collect();
    let mut years = faces_of(&ix.years);
    years.reverse();
    let mut faces = HashMap::new();
    faces.insert("genres", pair(faces_of(&ix.genres)));
    faces.insert("years", pair(years));
    faces.insert("hires", pair(hires));
    faces.insert("folders", pair(folders));
    faces.insert("albums", pair(newest));
    let photos = leads.iter().filter_map(|l| l.picture.clone()).take(2).collect();
    faces.insert("artists", photos);

    let top = ix.folders.iter().filter(|f| f.parent == NONE).map(|f| &f.group);
    let root = |g: &Group| Root { path: g.id.clone(), songs: g.songs, size: g.size };
    let roots = top.map(root).collect();
    Overview {
        songs: ix.songs.len(),
        albums: ix.albums.len(),
        eps: kinds(Release::Ep),
        singles: kinds(Release::Single),
        artists: ix.artists.len(),
        genres: ix.genres.len(),
        folders: ix.folders.iter().filter(|f| f.parent == NONE).count(),
        playlists: ix.playlists.len(),
        hires: ix.hires,
        years: ix.years.first().zip(ix.years.last()).map(|(a, b)| (a.year, b.year)),
        size: ix.size,
        secs: ix.secs,
        leads,
        covers,
        roots,
        faces,
    }
}

/// The names of the artists the user is subscribed to: their own files know an artist by name only.
#[tauri::command]
pub async fn followed_names(state: St<'_>) -> Result<Vec<String>, String> {
    Ok(crate::taste::followed(&state.db).into_iter().map(|f| f.artist.name).collect())
}

/// Of these song, album and artist ids, the ones with nothing behind them any more.
#[tauri::command]
pub async fn own_missing(state: St<'_>, ids: Vec<String>) -> Result<Vec<String>, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || local::missing(&st.db, ids))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn song(path: &str, title: &str, artist: &str, album: &str) -> LocalTrack {
        LocalTrack {
            path: path.into(),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            album_key: format!("{}--{}", fold(artist), fold(album)),
            album_artist: None,
            track_no: 0,
            disc_no: 0,
            duration_secs: 100,
            cover: None,
            mtime: 1,
            facts: Facts { size: 10, ..Facts::default() },
        }
    }

    pub(super) fn collection() -> (Db, Vec<LocalTrack>) {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set_setting("local_folders", r#"["/m","/n"]"#);
        let mut all = vec![
            song("/m/R/Motomami/01.flac", "Saoko", "ROSALÍA", "Motomami"),
            song("/m/R/Motomami/02.flac", "Candy", "ROSALÍA feat. Otra", "Motomami"),
            song("/m/R/Malamente/1.mp3", "Malamente", "Rosalía", "Malamente"),
            song("/m/a b/x.mp3", "Ángel", "Ana", "Uno EP"),
            song("/n/z.mp3", "zeta", "Beto", "Dos"),
        ];
        all[1].album_key = all[0].album_key.clone();
        for (i, t) in all.iter_mut().enumerate() {
            t.track_no = i as i64 + 1;
            t.mtime = 100 + i as i64;
        }
        all[0].facts = Facts {
            genre: "Pop; Flamenco".into(),
            year: 2022,
            format: "FLAC".into(),
            hz: 96_000,
            bits: 24,
            size: 50,
            ..Facts::default()
        };
        all[2].facts = Facts {
            genre: "pop".into(),
            year: 2018,
            format: "MP3".into(),
            kbps: 320,
            ..Facts::default()
        };
        db.put_local_tracks(&all);
        (db, all)
    }

    pub(super) fn ask(view: View) -> Ask {
        serde_json::from_value(serde_json::json!({
            "source": "local", "view": serde_json::Value::from(match view {
                View::Songs => "songs",
                View::Albums => "albums",
                View::Artists => "artists",
                View::Genres => "genres",
                View::Years => "years",
                View::Folders => "folders",
                View::Playlists => "playlists",
            }),
        }))
        .unwrap()
    }

    pub(super) struct Bench {
        pub(super) db: Db,
        pub(super) index: Arc<Index>,
    }

    impl Bench {
        pub(super) fn new(db: Db) -> Self {
            let index = Arc::new(Index::build(&db, Source::Local));
            Self { db, index }
        }

        pub(super) fn names(&self, ask: &Ask) -> Vec<String> {
            let rows = self.index.answer(ask, &Marks::read(&self.db, ask.source));
            let answer = Answer {
                index: self.index.clone(),
                source: ask.source,
                view: ask.view,
                rows,
                ends: Vec::new(),
            };
            let name = |l| match l {
                Line::Song(s) => s.song.title,
                Line::Card(c) => c.item.title,
                Line::Gone => "gone".into(),
            };
            answer.lines(&self.db, &answer.rows).into_iter().map(name).collect()
        }

        fn cards(&self, view: View) -> Vec<(String, String)> {
            let rows = self.index.answer(&ask(view), &Marks::default());
            let answer = Answer {
                index: self.index.clone(),
                source: Source::Local,
                view,
                rows,
                ends: Vec::new(),
            };
            let card = |l| match l {
                Line::Card(c) => (c.item.title, c.item.subtitle.unwrap_or_default()),
                _ => panic!("not a card"),
            };
            answer.lines(&self.db, &answer.rows).into_iter().map(card).collect()
        }
    }

    #[test]
    fn songs_are_sorted_without_accents_or_capitals() {
        let b = Bench::new(collection().0);
        let songs = ask(View::Songs);
        assert_eq!(b.names(&songs), ["Ángel", "Candy", "Malamente", "Saoko", "zeta"]);
        let by = |sort| b.names(&Ask { sort, ..songs.clone() });
        assert_eq!(by(Sort::Artist), ["Ángel", "zeta", "Malamente", "Saoko", "Candy"]);
        assert_eq!(by(Sort::Quality).last().unwrap(), "Saoko");
        assert_eq!(by(Sort::Added)[0], "Saoko");
        let down = Ask { sort: Sort::Year, desc: true, ..songs.clone() };
        assert_eq!(b.names(&down)[..2], ["Saoko", "Malamente"]);
        let rows = b.index.answer(&songs, &Marks::default());
        assert_eq!(
            b.index.letters(&songs, &rows),
            [('A', 0), ('C', 1), ('M', 2), ('S', 3), ('Z', 4)]
        );
    }

    #[test]
    fn a_search_finds_names_as_they_are_typed() {
        let b = Bench::new(collection().0);
        let find = |q: &str| b.names(&Ask { query: q.into(), ..ask(View::Songs) });
        assert_eq!(find("angel"), ["Ángel"]);
        // The song called that, then what is on an album or by someone called that.
        assert_eq!(find("malamente"), ["Malamente"]);
        assert_eq!(find("rosalia moto"), ["Candy", "Saoko"]);
        assert!(find("nothing like it").is_empty());
        let albums = Ask { query: "ROSALIA".into(), ..ask(View::Albums) };
        assert_eq!(b.names(&albums), ["Malamente", "Motomami"]);
    }

    #[test]
    fn filters_narrow_every_view() {
        let b = Bench::new(collection().0);
        assert_eq!(
            b.cards(View::Genres),
            [("Flamenco".into(), "1 song".into()), ("Pop".into(), "2 songs".into())]
        );
        assert_eq!(b.names(&ask(View::Years)), ["2018", "2022"]);
        let pop = |view| Ask { genre: Some("pop".into()), ..ask(view) };
        assert_eq!(b.names(&pop(View::Songs)), ["Malamente", "Saoko"]);
        assert_eq!(b.names(&pop(View::Albums)), ["Malamente", "Motomami"]);
        assert_eq!(b.names(&pop(View::Artists)), ["ROSALÍA"]);
        assert_eq!(b.names(&Ask { hires: true, ..ask(View::Songs) }), ["Saoko"]);
        assert_eq!(b.names(&Ask { year: Some(2018), ..pop(View::Songs) }), ["Malamente"]);
        let kind = |k| Ask { kind: Some(k), ..ask(View::Albums) };
        assert_eq!(b.names(&kind(Release::Ep)), ["Uno EP"]);
        assert_eq!(b.names(&kind(Release::Single)), ["Malamente"]);
        assert_eq!(b.names(&Ask { genre: Some("none".into()), ..ask(View::Songs) }).len(), 0);
    }

    #[test]
    fn what_was_done_with_a_song_narrows_and_orders() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let t = |n: &str| song(&format!("/m/{n}.mp3"), n, "Drake", "Views");
        db.put_local_tracks(&[t("a"), t("b"), t("c")]);
        let id = |n: &str| format!("{}/m/{n}.mp3", local::SONG_PREFIX);
        db.conn()
            .execute_batch(&format!(
                "INSERT INTO listens(video_id, played_at, secs) VALUES
                     ('{b}', 10, 60), ('{b}', 20, 60), ('{c}', 30, 60);
                 INSERT INTO liked_songs(video_id, song_json, liked_at) VALUES ('{a}', '{{}}', 5);",
                a = id("a"),
                b = id("b"),
                c = id("c"),
            ))
            .unwrap();
        let b = Bench::new(db);
        let names =
            |mark, sort| b.names(&Ask { mark: Some(mark), sort, desc: true, ..ask(View::Songs) });
        assert_eq!(names(Mark::Liked, Sort::Name), ["a"]);
        assert_eq!(names(Mark::Played, Sort::Plays), ["b", "c"]);
        assert_eq!(names(Mark::Played, Sort::Heard), ["c", "b"]);
        assert!(names(Mark::Kept, Sort::Name).is_empty());
    }

    #[test]
    fn what_is_hidden_is_in_no_list() {
        let (db, all) = collection();
        crate::taste::remember_name(
            &db,
            aura_reco::dislikes::Kind::Artist,
            "UCrosalia",
            &crate::taste::HiddenName { title: "rosalía".into(), ..Default::default() },
        );
        crate::taste::edit_dislikes(&db, |d| {
            d.artists.insert("UCrosalia".into());
            d.albums.insert(format!("{ALBUM_PREFIX}{}", all[4].album_key));
        });
        let b = Bench::new(db);
        assert_eq!(b.names(&ask(View::Songs)), ["Ángel"]);
        assert_eq!(b.names(&ask(View::Artists)), ["Ana"]);
        assert_eq!(b.names(&ask(View::Albums)), ["Uno EP"]);
        crate::taste::edit_dislikes(&b.db, |d| *d = Default::default());
        assert_eq!(Bench::new(b.db).names(&ask(View::Songs)).len(), all.len());
    }

    #[test]
    fn folders_open_one_into_another() {
        let b = Bench::new(collection().0);
        let open = |at: Option<&str>| Ask { folder: at.map(Into::into), ..ask(View::Folders) };
        assert_eq!(b.names(&open(None)), ["/m", "/n"]);
        assert_eq!(b.names(&open(Some("/m"))), ["a b", "R"]);
        assert_eq!(b.names(&open(Some("/m/R"))), ["Malamente", "Motomami"]);
        assert!(b.names(&open(Some("/gone"))).is_empty());
        let songs = |at: &str| Ask { folder: Some(at.into()), ..ask(View::Songs) };
        assert_eq!(b.names(&songs("/m/R")), ["Candy", "Malamente", "Saoko"]);
        assert_eq!(b.names(&songs("/m")).len(), 4);
        assert_eq!(b.index.folders[0].group.songs, 4, "with everything inside it");
        assert_eq!(b.names(&Ask { query: "moto".into(), ..open(None) }), ["Motomami"]);
    }

    #[test]
    fn an_album_is_whose_its_tags_say() {
        let by = |tracks: &[LocalTrack]| {
            let db = Db::open(Path::new(":memory:")).unwrap();
            db.put_local_tracks(tracks);
            Bench::new(db).cards(View::Albums)[0].1.clone()
        };
        let t = |n: &str, artist: &str, owner: Option<&str>| LocalTrack {
            album_key: "k".into(),
            album_artist: owner.map(Into::into),
            ..song(&format!("/m/{n}.mp3"), n, artist, "Views")
        };
        // A folder of loose files is one album, by nobody in particular.
        assert_eq!(by(&[t("a", "Drake", None), t("b", "Other", None)]), "Various artists");
        assert_eq!(by(&[t("a", "Drake", None)]), "Drake");
        // Issue #96: features made every real album read as a compilation.
        let drake = Some("Drake");
        let guests = [t("a", "Drake", drake), t("b", "Drake, Future", drake)];
        assert_eq!(by(&guests), "Drake");
    }

    #[test]
    fn a_collaboration_counts_under_each_artist() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let t = |n: &str, artist: &str| song(&format!("/m/{n}.mp3"), n, artist, "Views");
        db.put_local_tracks(&[
            t("a", "Drake"),
            t("b", "Drake; 21 Savage"),
            t("c", "Drake Feat. Future"),
            t("d", "Tyler, The Creator"),
        ]);
        let b = Bench::new(db);
        assert_eq!(
            b.cards(View::Artists),
            [
                ("21 Savage".into(), "1 song".into()),
                ("Drake".into(), "3 songs".into()),
                ("Future".into(), "1 song".into()),
                ("Tyler, The Creator".into(), "1 song".into()),
            ]
        );
        // The id is the name, and it has to find its way back to exactly those files.
        assert_eq!(local::artist_page(&b.db, "Drake").items.len(), 3);
    }

    #[test]
    fn a_song_deleted_meanwhile_keeps_its_place() {
        let (db, all) = collection();
        let b = Bench::new(db);
        b.db.delete_local_tracks(&[all[1].path.clone()]);
        assert_eq!(b.names(&ask(View::Songs)), ["Ángel", "gone", "Malamente", "Saoko", "zeta"]);
    }

    #[test]
    fn a_long_list_is_drawn_whole_and_once() {
        for shuffled in [false, true] {
            let mut rest: Vec<u32> = (0..1_000).collect();
            let mut out = Vec::new();
            while !rest.is_empty() {
                out.extend(draw(&mut rest, AHEAD, shuffled));
            }
            assert_eq!(out.is_sorted(), !shuffled);
            out.sort();
            assert_eq!(out, (0..1_000).collect::<Vec<_>>());
        }
    }

    #[test]
    fn quality_reads_as_a_label() {
        let f = |format: &str, bits, hz, kbps| Facts {
            format: format.into(),
            bits,
            hz,
            kbps,
            ..Facts::default()
        };
        assert_eq!(quality(&f("FLAC", 24, 96_000, 3_000)), "FLAC 24/96");
        assert_eq!(quality(&f("FLAC", 16, 44_100, 900)), "FLAC 16/44.1");
        assert_eq!(quality(&f("MP3", 0, 44_100, 320)), "MP3 320");
        assert_eq!(quality(&f("DSD", 1, 2_822_400, 0)), "DSD 64");
        assert!(is_hires(&f("DSD", 1, 2_822_400, 0)) && is_hires(&f("FLAC", 24, 44_100, 0)));
        assert!(!is_hires(&f("FLAC", 16, 44_100, 0)) && !is_hires(&f("AAC", 0, 96_000, 256)));
    }

    /// `AURA_TEST_MUSIC` names a folder, `AURA_TEST_DB` where to keep what was read of it.
    #[test]
    #[ignore = "a collection of its own"]
    fn a_big_collection_answers_at_once() {
        let music = std::env::var("AURA_TEST_MUSIC").expect("AURA_TEST_MUSIC");
        let at = std::path::PathBuf::from(std::env::var("AURA_TEST_DB").expect("AURA_TEST_DB"));
        std::fs::create_dir_all(&at).unwrap();
        let db = Db::open(&at.join("aura.db")).unwrap();
        local::add_folder(&db, music);
        let timed = |what: &str, f: &mut dyn FnMut() -> usize| {
            let started = Instant::now();
            let n = f();
            println!("{what}: {n} in {:?}", started.elapsed());
        };
        for pass in ["first scan", "again"] {
            let last = Mutex::new((0, None));
            timed(pass, &mut || {
                let started = Instant::now();
                local::scan(&db, &at.join("covers"), None, &|| false, &|p| {
                    let mut last = last.lock().unwrap();
                    last.0 = p.found;
                    if p.read > 0 && last.1.is_none() {
                        last.1 = Some(started.elapsed());
                    }
                });
                last.lock().unwrap().0
            });
            println!("  first songs there after {:?}", last.lock().unwrap().1);
        }
        let mut index = Index::default();
        timed("index", &mut || {
            index = Index::build(&db, Source::Local);
            index.songs.len()
        });
        let index = Arc::new(index);
        let songs = ask(View::Songs);
        for (what, ask) in [
            ("by name", songs.clone()),
            ("by artist", Ask { sort: Sort::Artist, ..songs.clone() }),
            ("by album", Ask { sort: Sort::Album, ..songs.clone() }),
            ("search", Ask { query: "am 12".into(), ..songs.clone() }),
            ("search albums", Ask { query: "12".into(), ..ask(View::Albums) }),
        ] {
            timed(what, &mut || index.answer(&ask, &Marks::default()).len());
        }
        let rows = index.answer(&songs, &Marks::default());
        let answer = Answer {
            index: index.clone(),
            source: Source::Local,
            view: View::Songs,
            rows,
            ends: Vec::new(),
        };
        let half = answer.rows.len() / 2;
        timed("a screenful", &mut || answer.lines(&db, &answer.rows[half..half + 100]).len());
        timed("overview", &mut || overview(&db, index.clone(), Source::Local).songs);
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        status.lines().filter(|l| l.starts_with("Vm")).for_each(|l| println!("{l}"));
    }

    #[test]
    fn a_list_that_ended_goes_on_with_the_rest_of_the_users_music() {
        let (db, all) = collection();
        let ix = Index::build(&db, Source::Local);
        let row = |i: usize| db.own_row(false, &all[i].path).unwrap();
        let rows = |songs: Vec<u32>| -> Vec<i64> {
            songs.into_iter().map(|i| ix.songs[i as usize].row).collect()
        };
        // Malamente: the two of the same singer, in any order, then everything else.
        let mut heard = HashSet::new();
        let got = rows(ix.after(Some(row(2)), &heard, 30));
        assert_eq!(got.len(), 4, "all but the one playing, each once");
        assert_eq!(HashSet::from([got[0], got[1]]), HashSet::from([row(0), row(1)]));
        heard.extend(rows(ix.after(Some(row(2)), &heard, 3)));
        assert_eq!(rows(ix.after(Some(row(2)), &heard, 3)).len(), 1, "and none again");
        heard.extend([row(3), row(4)]);
        assert!(ix.after(Some(row(2)), &heard, 3).is_empty(), "all of it was heard");
    }
}
