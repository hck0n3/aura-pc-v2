//! The year of a song, taken from its album.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard};

use aura_reco::request::era::{trustworthy_album_year, Range};
use aura_reco::request::song::Song;
use futures_util::StreamExt;
use tokio::time::{timeout, Duration};

use super::youtube::YouTube;

const KEPT: usize = 600;
const AT_ONCE: usize = 5;
const MAX_ALBUMS: usize = 24;
const ERA_ALBUMS: usize = 4;
const SONGS_PER_ALBUM: usize = 8;

#[derive(Default)]
struct Years {
    /// `None`: the album says no year.
    albums: HashMap<String, Option<i32>>,
    songs: HashMap<String, i32>,
}

static YEARS: LazyLock<Mutex<Years>> = LazyLock::new(Mutex::default);

fn years() -> MutexGuard<'static, Years> {
    let mut years = YEARS.lock().unwrap_or_else(|e| e.into_inner());
    if years.albums.len() > KEPT {
        years.albums.clear();
    }
    if years.songs.len() > KEPT {
        years.songs.clear();
    }
    years
}

pub fn year_of(song: &Song) -> Option<i32> {
    let years = years();
    if let Some(year) = years.songs.get(&song.id) {
        return Some(*year);
    }
    let year = *years.albums.get(song.album_id.as_ref()?)?;
    trustworthy_album_year(song.album.as_deref(), year)
}

/// Looks the albums of these songs up, for as long as `wait`.
pub async fn learn(youtube: &YouTube, songs: &[Song], wait: Duration) {
    let mut seen = HashSet::new();
    let pending: Vec<String> = {
        let years = years();
        let ids = songs.iter().filter_map(|s| s.album_id.as_ref());
        let ids = ids.filter(|id| !years.albums.contains_key(*id) && seen.insert(*id));
        ids.take(MAX_ALBUMS).cloned().collect()
    };
    let lookups =
        futures_util::stream::iter(pending).for_each_concurrent(AT_ONCE, |id| async move {
            if let Some((_, year)) = youtube.album(&id).await {
                years().albums.insert(id, year);
            }
        });
    let _ = timeout(wait, lookups).await;
}

/// Songs from albums of those years.
pub async fn songs_in(youtube: &YouTube, query: &str, range: Range) -> Vec<Song> {
    let albums = youtube.albums_in(query, range, ERA_ALBUMS).await;
    let pages = albums.iter().map(|(id, _)| youtube.album(id));
    let pages = futures_util::future::join_all(pages).await;
    let mut out = Vec::new();
    let mut years = years();
    for ((id, year), page) in albums.into_iter().zip(pages) {
        years.albums.insert(id, Some(year));
        let Some((songs, _)) = page else { continue };
        for song in songs.into_iter().take(SONGS_PER_ALBUM) {
            years.songs.insert(song.id.clone(), year);
            out.push(song);
        }
    }
    out
}
