//! What a request looks up on YouTube Music, as the songs the music rules (`aura_reco`) work with.
//! A lookup that fails is an empty answer: a request goes on with what it has.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use aura_reco::request::artist::{admits, same_name, Lock};
use aura_reco::request::era::Range;
use aura_reco::request::length;
use aura_reco::request::song::{Artist, Song};
use aura_reco::request::titles::pick_search_hit;
use innertube::models::metadata::split_artists;
use innertube::{BrowseItem, Clients, Error, InnerTube, SongItem, YouTubeClient};
use tokio::time::{Duration, Instant};

use crate::db::Db;
use crate::lookup;
use crate::state::AppState;

const MOODS_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const CATALOGUE_PAGES: usize = 2;
const SEARCH_WAIT: Duration = Duration::from_secs(6);

/// Told of the songs each lookup finds, as they arrive.
pub type OnRows = Box<dyn Fn(&[SongItem]) + Send + Sync>;

/// One lookup session. It keeps the full row of every song it hands out.
pub struct YouTube {
    pub it: InnerTube,
    /// The account's session, when there is one. A request is what the listener typed, so it is asked
    /// as them, as on Android: YouTube refuses many searches of no one.
    account: Option<InnerTube>,
    pub clients: Clients,
    pub db: Arc<Db>,
    /// The request is for hours of music in one piece, so a recording that long may answer it.
    pub long_too: bool,
    pub on_rows: Option<OnRows>,
    rows: Mutex<HashMap<String, SongItem>>,
    search_answered: AtomicBool,
    search_failed: AtomicBool,
}

/// A playlist a search or a category offers.
#[derive(Debug, Clone)]
pub struct List {
    pub id: String,
    pub title: String,
}

pub struct ArtistPage {
    pub songs: Vec<Song>,
    /// The `VL…` list with all of their songs.
    pub all_songs: Option<String>,
    pub similar: Vec<Artist>,
}

impl YouTube {
    pub fn new(it: InnerTube, clients: Clients, db: Arc<Db>) -> Self {
        Self {
            it,
            account: None,
            clients,
            db,
            long_too: false,
            on_rows: None,
            rows: Mutex::default(),
            search_answered: AtomicBool::new(false),
            search_failed: AtomicBool::new(false),
        }
    }

    pub fn of(state: &AppState) -> Self {
        let locale = lookup::locale(&state.db);
        let it = state.it.anonymous_in(locale.clone());
        let account = state.it.as_account_in(locale);
        Self { account, ..Self::new(it, state.clients.clone(), state.db.clone()) }
    }

    /// Searches were made and not one was answered: that is no "nothing found".
    pub fn refused(&self) -> bool {
        self.search_failed.load(Ordering::Relaxed) && !self.search_answered.load(Ordering::Relaxed)
    }

    pub fn has_account(&self) -> bool {
        self.account.is_some()
    }

    /// A search, which YouTube may refuse when it still answers for everything else.
    async fn search<T, F>(&self, search: impl Fn(InnerTube) -> F) -> Result<T, Error>
    where
        F: Future<Output = Result<T, Error>>,
    {
        let mut answer = Err(Error::Other("no account".into()));
        if let Some(account) = &self.account {
            answer = lookup::within(SEARCH_WAIT, account, &search).await;
            if let Err(e) = &answer {
                tracing::warn!(error = %e, "request: a search as the account failed");
            }
        }
        if answer.is_err() {
            answer = lookup::ask(&self.it, None, search).await;
        }
        let flag = if answer.is_ok() { &self.search_answered } else { &self.search_failed };
        flag.store(true, Ordering::Relaxed);
        answer
    }

    /// Any other page.
    async fn page<T, F>(&self, page: impl Fn(InnerTube) -> F) -> Result<T, Error>
    where
        F: Future<Output = Result<T, Error>>,
    {
        let first = self.account.as_ref().unwrap_or(&self.it);
        let mut answer = lookup::within(lookup::LOOKUP_WAIT, first, &page).await;
        if answer.is_err() && self.has_account() {
            answer = lookup::within(lookup::LOOKUP_WAIT, &self.it, page).await;
        }
        if let Err(e) = &answer {
            tracing::warn!(error = %e, "request: a page could not be read");
        }
        answer
    }

    fn client(&self) -> Option<&YouTubeClient> {
        self.clients.get(innertube::METADATA_CLIENT)
    }

    pub fn keep(&self, items: Vec<SongItem>) -> Vec<Song> {
        let mut items = items;
        items.retain(|i| {
            let song = !i.video_id.is_empty() && !i.is_episode;
            song && (self.long_too || !length::is_compilation(secs(i)))
        });
        if let Some(on_rows) = &self.on_rows {
            on_rows(&items);
        }
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        items
            .into_iter()
            .map(|item| {
                let song = song_of(&item);
                rows.entry(item.video_id.clone()).or_insert(item);
                song
            })
            .collect()
    }

    /// The rows behind these songs, ready to play.
    pub fn items(&self, songs: &[Song]) -> Vec<SongItem> {
        let rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        songs.iter().filter_map(|s| rows.get(&s.id).cloned()).collect()
    }

    pub async fn songs(&self, query: &str) -> Vec<Song> {
        let Some(client) = self.client() else { return Vec::new() };
        let found =
            self.search(|it| async move { it.search_songs(client, query, false).await }).await;
        match found {
            Ok(found) => self.keep(found.items),
            Err(_) => self.suggested(query).await,
        }
    }

    /// What the search field offers for these words, when YouTube refuses to search: the songs of
    /// the artist with exactly this name, or else the songs it completes them to.
    async fn suggested(&self, query: &str) -> Vec<Song> {
        let cards = self.suggestions(query).await;
        let artist = cards.iter().find(|c| c.kind == "artist" && same_name(&c.title, query));
        if let Some(artist) = artist {
            if let Some(page) = self.artist_page(&artist.id).await {
                let mut songs = page.songs;
                if let Some(list) = page.all_songs {
                    self.whole_list(&list, &mut songs).await;
                }
                if !songs.is_empty() {
                    return songs;
                }
            }
        }
        self.keep(cards.into_iter().filter(|c| c.kind == "song").map(row_of).collect())
    }

    /// The songs the search field completes these words to, the best known first.
    pub async fn completed(&self, words: &str) -> Vec<Song> {
        let cards = self.suggestions(words).await;
        self.keep(cards.into_iter().filter(|c| c.kind == "song").map(row_of).collect())
    }

    async fn suggestions(&self, words: &str) -> Vec<BrowseItem> {
        let Some(client) = self.client() else { return Vec::new() };
        let found = self.page(|it| async move { it.search_suggestions(client, words).await }).await;
        found.map(|f| f.items).unwrap_or_default()
    }

    pub async fn videos(&self, query: &str) -> Vec<Song> {
        let Some(client) = self.client() else { return Vec::new() };
        let found = self.search(|it| async move { it.search_videos(client, query).await }).await;
        self.keep(found.map(|r| r.items).unwrap_or_default())
    }

    async fn cards(&self, client: &YouTubeClient, query: &str, kind: &str) -> Vec<BrowseItem> {
        let found =
            self.search(|it| async move { it.search_cards(client, query, kind).await }).await;
        found.unwrap_or_default()
    }

    /// The artists a search finds, as cards.
    pub async fn artists(&self, query: &str) -> Vec<BrowseItem> {
        let Some(client) = self.client() else { return Vec::new() };
        let mut found = self.cards(client, query, "artists").await;
        found.retain(|c| c.kind == "artist");
        found
    }

    /// YouTube Music's own playlists.
    pub async fn featured(&self, query: &str) -> Vec<List> {
        let Some(client) = self.client() else { return Vec::new() };
        let found = self.cards(client, query, "featured_playlists").await;
        found.into_iter().filter_map(list_of).collect()
    }

    /// The first `each` of YouTube Music's own playlists, then of the ones people made.
    pub async fn playlists(&self, query: &str, each: usize) -> Vec<List> {
        let Some(client) = self.client() else { return Vec::new() };
        let (featured, community) = tokio::join!(
            self.cards(client, query, "featured_playlists"),
            self.cards(client, query, "playlists"),
        );
        let first = |cards: Vec<BrowseItem>| cards.into_iter().filter_map(list_of).take(each);
        let found: Vec<List> = first(featured).chain(first(community)).collect();
        if !found.is_empty() || !self.refused() {
            return found;
        }
        // "Bachata" is completed to songs, "bachata mix" to lists, and a sentence to nothing: the
        // words at its end go until something comes.
        let mut words: Vec<&str> = query.split_whitespace().collect();
        while !words.is_empty() {
            let (whole, mix) = (words.join(" "), format!("{} mix", words.join(" ")));
            let (whole, mix) = tokio::join!(self.suggestions(&whole), self.suggestions(&mix));
            let mut seen = HashSet::new();
            let lists = whole.into_iter().chain(mix).filter_map(list_of);
            let lists: Vec<List> =
                lists.filter(|l| seen.insert(l.id.clone())).take(2 * each).collect();
            if !lists.is_empty() {
                return lists;
            }
            words.pop();
        }
        Vec::new()
    }

    /// `None` when the list could not be read.
    pub async fn playlist(&self, id: &str) -> Option<Vec<Song>> {
        let id = if id.starts_with("VL") { id.to_owned() } else { format!("VL{id}") };
        let (client, id) = (self.client()?, id.as_str());
        let page = self.page(|it| async move { it.playlist(client, id, None).await }).await;
        Some(self.keep(page.ok()?.items))
    }

    /// The songs YouTube would play after this one, without it.
    pub async fn radio(&self, id: &str) -> Vec<Song> {
        let Some(client) = self.client() else { return Vec::new() };
        let radio = &format!("RDAMVM{id}");
        let page =
            self.page(|it| async move { it.next(client, Some(id), Some(radio)).await }).await;
        let mut songs = self.keep(page.map(|p| p.items).unwrap_or_default());
        songs.retain(|s| s.id != id);
        songs
    }

    /// The artist with exactly this name.
    pub async fn artist_named(&self, name: &str) -> Option<Artist> {
        let mut cards = self.cards(self.client()?, name, "artists").await;
        if cards.is_empty() && self.refused() {
            cards = self.suggestions(name).await;
        }
        let mut artists = cards.into_iter().filter(|c| c.kind == "artist");
        let card = artists.find(|c| same_name(&c.title, name))?;
        Some(Artist { name: card.title, id: Some(card.id) })
    }

    pub async fn artist_page(&self, id: &str) -> Option<ArtistPage> {
        let client = self.client()?;
        let page = self.page(|it| async move { it.artist(client, id).await }).await.ok()?;
        let similar = page
            .sections
            .iter()
            .find(|s| !s.items.is_empty() && s.items.iter().all(|i| i.kind == "artist"));
        let similar = similar.map(|s| s.items.iter());
        let similar = similar.into_iter().flatten();
        let similar =
            similar.map(|c| Artist { name: c.title.clone(), id: Some(c.id.clone()) }).collect();
        Some(ArtistPage { songs: self.keep(page.top_songs), all_songs: page.top_songs_id, similar })
    }

    /// Every song of the artist a request is locked to, as far as YouTube lists them.
    pub async fn catalogue(&self, lock: &Lock) -> Vec<Song> {
        let mut songs = Vec::new();
        let mut whole = false;
        if let Some(id) = lock.id.as_deref().filter(|id| id.starts_with("UC")) {
            if let Some(page) = self.artist_page(id).await {
                songs = page.songs;
                whole = match page.all_songs {
                    Some(list) => self.whole_list(&list, &mut songs).await,
                    None => true,
                };
            }
        }
        if songs.is_empty() || !whole {
            songs.extend(self.songs(&lock.name).await);
        }
        let mut seen = HashSet::new();
        songs.retain(|s| admits(Some(lock), &s.artists) && seen.insert(s.id.clone()));
        songs
    }

    /// Whether the list could be read.
    async fn whole_list(&self, id: &str, into: &mut Vec<Song>) -> bool {
        let Some(client) = self.client() else { return false };
        let page = self.page(|it| async move { it.playlist(client, id, None).await }).await;
        let Ok(page) = page else { return false };
        into.extend(self.keep(page.items));
        let mut next = page.continuation;
        for _ in 0..CATALOGUE_PAGES {
            let Some(token) = next else { break };
            let token = token.as_str();
            let page = self.page(|it| async move { it.playlist_continuation(client, token).await });
            let Ok(page) = page.await else { break };
            into.extend(self.keep(page.items));
            next = page.continuation;
        }
        true
    }

    /// Some albums of those years, with the year of each.
    pub async fn albums_in(&self, query: &str, range: Range, max: usize) -> Vec<(String, i32)> {
        let Some(client) = self.client() else { return Vec::new() };
        let cards = self.cards(client, query, "albums").await;
        let dated = cards.into_iter().filter(|c| c.kind == "album");
        let dated = dated.filter_map(|c| Some((c.id, year_in(c.subtitle.as_deref())?)));
        dated.filter(|(_, year)| range.contains(*year)).take(max).collect()
    }

    /// An album's songs and year.
    pub async fn album(&self, id: &str) -> Option<(Vec<Song>, Option<i32>)> {
        let client = self.client()?;
        let page = self.page(|it| async move { it.album(client, id).await }).await.ok()?;
        let year = year_in(page.subtitle.as_deref());
        Some((self.keep(page.items), year))
    }

    /// The names and keys of YouTube Music's moods and genres.
    pub async fn categories(&self) -> Vec<(String, String)> {
        type Cached = Option<(Instant, Vec<(String, String)>)>;
        static MOODS: Mutex<Cached> = Mutex::new(None);
        let cached = MOODS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some((_, moods)) = cached.filter(|(at, _)| at.elapsed() < MOODS_TTL) {
            return moods;
        }
        let Some(client) = self.client() else { return Vec::new() };
        let sections =
            self.page(|it| async move { it.moods(client).await }).await.unwrap_or_default();
        let moods: Vec<_> =
            sections.into_iter().flat_map(|s| s.items).map(|m| (m.title, m.params)).collect();
        if !moods.is_empty() {
            let kept = Some((Instant::now(), moods.clone()));
            *MOODS.lock().unwrap_or_else(|e| e.into_inner()) = kept;
        }
        moods
    }

    pub async fn category_lists(&self, params: &str) -> Vec<List> {
        const PAGE: &str = "FEmusic_moods_and_genres_category";
        let Some(client) = self.client() else { return Vec::new() };
        let cards =
            self.page(|it| async move { it.browse_grid(client, PAGE, Some(params)).await }).await;
        let cards = cards.unwrap_or_default();
        cards.into_iter().filter_map(list_of).collect()
    }

    /// The YouTube song with this title by this artist.
    pub async fn find(&self, title: &str, artist: &str) -> Option<Song> {
        if title.trim().is_empty() {
            return None;
        }
        let query = format!("{title} {artist}");
        let pick = |mut songs: Vec<Song>| {
            pick_search_hit(&songs, title, artist).map(|at| songs.swap_remove(at))
        };
        match pick(self.songs(query.trim()).await) {
            Some(song) => Some(song),
            None => pick(self.videos(query.trim()).await),
        }
    }
}

/// A song's card as a row of the queue.
fn row_of(card: BrowseItem) -> SongItem {
    SongItem {
        video_id: card.id,
        title: card.title,
        artists: card.subtitle.unwrap_or_default(),
        artist_id: card.artist_runs.iter().find_map(|r| r.id.clone()),
        artist_runs: card.artist_runs,
        album_id: card.album_id,
        duration: card.duration,
        thumbnail: card.thumbnail,
        is_video: card.is_video,
        explicit: card.explicit,
        ..SongItem::default()
    }
}

fn list_of(card: BrowseItem) -> Option<List> {
    (card.kind == "playlist").then_some(List { id: card.id, title: card.title })
}

/// The last word of "Album • Queen • 1975" that is a year.
fn year_in(subtitle: Option<&str>) -> Option<i32> {
    let parts = subtitle?.rsplit(['•', '·']).map(str::trim);
    parts.filter(|p| p.len() == 4).find_map(|p| p.parse().ok())
}

fn secs(item: &SongItem) -> i64 {
    item.duration.as_deref().map_or(0, crate::taste::seconds)
}

/// What joins two names in an artist line, and is no name.
fn is_separator(run: &str) -> bool {
    matches!(run.trim(), "" | "," | "&" | "•" | "y" | "e" | "and" | "x" | "feat." | "ft.")
}

pub fn song_of(item: &SongItem) -> Song {
    let runs = item.artist_runs.iter().filter(|r| r.id.is_some() || !is_separator(&r.text));
    let mut artists: Vec<Artist> =
        runs.map(|r| Artist { name: r.text.trim().into(), id: r.id.clone() }).collect();
    if artists.is_empty() {
        let names = split_artists(&item.artists).into_iter();
        artists = names.map(|n| Artist { name: n.into(), id: None }).collect();
        if let [only] = artists.as_mut_slice() {
            only.id = item.artist_id.clone();
        }
    }
    Song {
        id: item.video_id.clone(),
        title: item.title.clone(),
        artists,
        album: item.album.clone(),
        album_id: item.album_id.clone(),
    }
}

#[cfg(test)]
mod tests {
    use innertube::Locale;

    use super::*;

    #[test]
    fn the_year_is_read_from_the_line_under_an_album() {
        assert_eq!(year_in(Some("Album • Queen • 1975")), Some(1975));
        assert_eq!(year_in(Some("1999 • Prince")), Some(1999));
        assert_eq!(year_in(Some("Single • Abba")), None);
    }

    /// A request goes out as the account at once; with none, a refusal is waited for only once.
    #[tokio::test(start_paused = true)]
    async fn a_refused_search_does_not_hold_the_request() {
        let db = Arc::new(Db::open(std::path::Path::new(":memory:")).unwrap());
        let session = innertube::Session { cookie: Some("SAPISID=x".into()), ..Default::default() };
        let app = InnerTube::new(session, None).unwrap();
        let spanish = Locale { gl: "HN".into(), hl: "es".into() };
        let mut youtube =
            YouTube::new(app.anonymous_in(spanish.clone()), Clients::bundled(), db.clone());
        let silent = |it: InnerTube| async move {
            match it.is_logged_in() {
                true => Ok(1),
                false => std::future::pending().await,
            }
        };
        assert!(!youtube.refused(), "nothing was asked");
        let from = Instant::now();
        for _ in 0..5 {
            assert!(youtube.search(silent).await.is_err());
        }
        assert!(from.elapsed() < Duration::from_secs(5));
        assert!(youtube.refused());

        youtube.account = app.as_account_in(spanish);
        let from = Instant::now();
        assert_eq!(youtube.search(silent).await.unwrap(), 1);
        assert!(from.elapsed() < Duration::from_millis(100));
        assert!(!youtube.refused());
    }

    #[test]
    fn a_row_keeps_who_sings_it() {
        let row = serde_json::json!({
            "video_id": "a", "title": "T", "artists": "Simon & Garfunkel, Elvis",
            "artist_runs": [
                {"text": "Simon & Garfunkel", "id": "UC1"}, {"text": ", "}, {"text": "Elvis"},
            ],
        });
        let song = song_of(&serde_json::from_value(row).unwrap());
        assert_eq!(song.names(), ["Simon & Garfunkel", "Elvis"]);
        assert_eq!(song.artists[0].id.as_deref(), Some("UC1"));
    }
}
