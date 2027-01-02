//! What the app learned about artists while it runs, so no store or album is asked twice.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::item::Item;
use crate::itunes::Hit;
use crate::page::Extras;
use crate::prepared::Searches;
use crate::quality::Quality;
use crate::release::{Release, Track};
use crate::spotify::{Info, Token};
use crate::web::{Request, Web};

/// A bounded cache. Full, it starts over: everything in it can be asked again.
pub struct Memo<T>(Mutex<HashMap<String, T>>, usize);

impl<T: Clone> Memo<T> {
    fn new(max: usize) -> Self {
        Self(Mutex::new(HashMap::new()), max)
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, T>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, key: &str) -> Option<T> {
        self.map().get(key).cloned()
    }

    pub fn put(&self, key: &str, value: T) {
        let mut map = self.map();
        if map.len() >= self.1 && !map.contains_key(key) {
            map.clear();
        }
        map.insert(key.to_owned(), value);
    }

    pub fn forget(&self, key: &str) {
        self.map().remove(key);
    }
}

/// What YouTube Music itself says of an artist: the proof a store's catalogue is theirs. Never
/// anything the completion added.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub name: String,
    /// Releases on the page's own shelves and behind their "See all".
    pub releases: Vec<Item>,
    /// Everything else titled on the page (songs, videos) and the name.
    pub others: Vec<String>,
    pub singles_shelf: bool,
}

impl Facts {
    /// Titles that are the artist's own: a release or a song.
    pub fn titles(&self) -> Vec<String> {
        self.releases.iter().map(|r| r.title.clone()).chain(self.others.iter().cloned()).collect()
    }
}

/// iTunes answers about twenty requests a minute, so one is made every three seconds.
const ITUNES_SPACING: Duration = Duration::from_secs(3);

pub struct Memory {
    /// Artist pages as YouTube Music gave them, by the id they were opened with.
    pub pages: Memo<innertube::ArtistPage>,
    /// The artist's own list of popular songs, of which the page shows the first five.
    pub popular: Memo<Vec<innertube::SongItem>>,
    pub facts: Memo<Facts>,
    pub quality: Memo<Quality>,
    /// Albums read whole, by id: the card and the verdict.
    pub albums: Memo<(Item, Option<Quality>)>,
    pub catalogues: Memo<Vec<Hit>>,
    pub spotify: Memo<Info>,
    pub deezer: Memo<Vec<Release>>,
    pub apple: Memo<crate::apple::Page>,
    pub extras: Memo<Extras>,
    pub tracks: Memo<Vec<Track>>,
    /// The cards of built releases and stores' lists shown so far: their pages open by id alone.
    pub cards: Memo<Item>,
    /// What each release turned out to be on YouTube Music, `None` when it is not there.
    pub matches: Memo<Option<Item>>,
    /// The song each built track plays.
    pub songs: Memo<Option<innertube::SongItem>>,
    /// The tracks of the stores' lists, and when the store said them.
    pub lists: Memo<(u64, Vec<Track>)>,
    /// Lists whose file on disk is newer than what is here.
    pub renewed: Memo<bool>,
    pub searches: Searches,
    /// Tracks taken for missing while searches were refused, so not to be kept as such.
    pub unsure: Memo<bool>,
    /// Texts translated for the user, by language and text.
    pub translations: Memo<Option<crate::about::Translation>>,
    /// Who each artist is, by id and language, `None` when nobody says.
    pub bios: Memo<Option<crate::about::Bio>>,
    pub token: Token,
    itunes: tokio::sync::Mutex<Option<Instant>>,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            pages: Memo::new(50),
            popular: Memo::new(50),
            facts: Memo::new(300),
            quality: Memo::new(2_000),
            albums: Memo::new(500),
            catalogues: Memo::new(400),
            spotify: Memo::new(100),
            deezer: Memo::new(100),
            apple: Memo::new(32),
            extras: Memo::new(60),
            tracks: Memo::new(500),
            cards: Memo::new(5_000),
            matches: Memo::new(3_000),
            songs: Memo::new(8_000),
            lists: Memo::new(100),
            renewed: Memo::new(200),
            searches: Searches::default(),
            unsure: Memo::new(8_000),
            translations: Memo::new(100),
            bios: Memo::new(100),
            token: Token::default(),
            itunes: tokio::sync::Mutex::new(None),
        }
    }
}

impl Memory {
    /// A verdict is never made worse by a later, poorer read of the same album.
    pub fn judge(&self, id: &str, q: Quality) -> Quality {
        let best = self.quality.get(id).filter(|old| !q.better_than(*old)).unwrap_or(q);
        self.quality.put(id, best);
        best
    }

    /// One iTunes request in its turn. The outer `None`: nothing answered.
    pub async fn itunes(&self, web: &impl Web, request: Request) -> Option<crate::web::Answer> {
        let mut last = self.itunes.lock().await;
        if let Some(wait) = last.and_then(|l| ITUNES_SPACING.checked_sub(l.elapsed())) {
            tokio::time::sleep(wait).await;
        }
        let answer = web.send(request).await;
        *last = Some(Instant::now());
        answer
    }
}
