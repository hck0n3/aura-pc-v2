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
use innertube::{BrowseItem, Clients, Error, InnerTube, Locale, SongItem, YouTubeClient};
use tokio::time::{timeout, Duration, Instant};

use crate::db::Db;
use crate::state::AppState;

const MOODS_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const CATALOGUE_PAGES: usize = 2;
/// An answer comes in about one second.
const ANONYMOUS_WAIT: Duration = Duration::from_secs(4);
const LOOKUP_WAIT: Duration = Duration::from_secs(9);
/// How long the anonymous lookups are left alone after one was refused.
const REFUSED_FOR: Duration = Duration::from_secs(30 * 60);

/// One lookup session. It keeps the full row of every song it hands out.
pub struct YouTube {
    pub it: InnerTube,
    /// The account's session, for the lookups YouTube refuses or leaves waiting without one.
    account: Option<InnerTube>,
    pub clients: Clients,
    pub db: Arc<Db>,
    /// The request is for hours of music in one piece, so a recording that long may answer it.
    pub long_too: bool,
    rows: Mutex<HashMap<String, SongItem>>,
    answered: AtomicBool,
    failed: AtomicBool,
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
            rows: Mutex::default(),
            answered: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        }
    }

    pub fn of(state: &AppState) -> Self {
        let locale = locale(&state.db);
        let it = state.it.anonymous_in(locale.clone());
        let account = state.it.as_account_in(locale);
        Self { account, ..Self::new(it, state.clients.clone(), state.db.clone()) }
    }

    /// Lookups were made and not one was answered: that is no "nothing found".
    pub fn unreachable(&self) -> bool {
        self.failed.load(Ordering::Relaxed) && !self.answered.load(Ordering::Relaxed)
    }

    /// One lookup: with no account, so that it stays out of the account's search history, and with
    /// it when YouTube does not answer that. YouTube limits the anonymous ones by address, slowly:
    /// it can take many seconds to refuse each.
    async fn ask<T, F>(&self, lookup: impl Fn(InnerTube) -> F) -> Result<T, Error>
    where
        F: Future<Output = Result<T, Error>>,
    {
        static REFUSED: Mutex<Option<Instant>> = Mutex::new(None);
        let refused = || REFUSED.lock().unwrap_or_else(|e| e.into_inner());
        let within = |wait: Duration, it: &InnerTube| {
            // Waiting for the session to heal would take longer than the whole request has.
            let answer = timeout(wait, innertube::without_healing(lookup(it.clone())));
            async move { answer.await.unwrap_or_else(|_| Err(Error::Other("no answer".into()))) }
        };
        let answer = match &self.account {
            None => within(LOOKUP_WAIT, &self.it).await,
            Some(account) => {
                let lately = refused().is_some_and(|at| at.elapsed() < REFUSED_FOR);
                let first = match lately {
                    true => None,
                    false => Some(within(ANONYMOUS_WAIT, &self.it).await),
                };
                match first {
                    Some(Ok(answer)) => Ok(answer),
                    first => {
                        if let Some(Err(e)) = first {
                            tracing::warn!(error = %e, "request: asking as the account instead");
                            *refused() = Some(Instant::now());
                        }
                        within(LOOKUP_WAIT, account).await
                    }
                }
            }
        };
        let flag = if answer.is_ok() { &self.answered } else { &self.failed };
        flag.store(true, Ordering::Relaxed);
        if let Err(e) = &answer {
            tracing::warn!(error = %e, "request: a lookup failed");
        }
        answer
    }

    fn client(&self) -> Option<&YouTubeClient> {
        self.clients.get(innertube::METADATA_CLIENT)
    }

    pub fn keep(&self, items: Vec<SongItem>) -> Vec<Song> {
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        items
            .into_iter()
            .filter(|i| !i.video_id.is_empty() && !i.is_episode)
            .filter(|i| self.long_too || !length::is_compilation(secs(i)))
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
        let found = self.ask(|it| async move { it.search_songs(client, query, false).await }).await;
        self.keep(found.map(|r| r.items).unwrap_or_default())
    }

    pub async fn videos(&self, query: &str) -> Vec<Song> {
        let Some(client) = self.client() else { return Vec::new() };
        let found = self.ask(|it| async move { it.search_videos(client, query).await }).await;
        self.keep(found.map(|r| r.items).unwrap_or_default())
    }

    async fn cards(&self, client: &YouTubeClient, query: &str, kind: &str) -> Vec<BrowseItem> {
        let found = self.ask(|it| async move { it.search_cards(client, query, kind).await }).await;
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
        first(featured).chain(first(community)).collect()
    }

    /// `None` when the list could not be read.
    pub async fn playlist(&self, id: &str) -> Option<Vec<Song>> {
        let id = if id.starts_with("VL") { id.to_owned() } else { format!("VL{id}") };
        let (client, id) = (self.client()?, id.as_str());
        let page = self.ask(|it| async move { it.playlist(client, id, None).await }).await;
        Some(self.keep(page.ok()?.items))
    }

    /// The songs YouTube would play after this one, without it.
    pub async fn radio(&self, id: &str) -> Vec<Song> {
        let Some(client) = self.client() else { return Vec::new() };
        let radio = &format!("RDAMVM{id}");
        let page = self.ask(|it| async move { it.next(client, Some(id), Some(radio)).await }).await;
        let mut songs = self.keep(page.map(|p| p.items).unwrap_or_default());
        songs.retain(|s| s.id != id);
        songs
    }

    /// The artist with exactly this name.
    pub async fn artist_named(&self, name: &str) -> Option<Artist> {
        let cards = self.cards(self.client()?, name, "artists").await;
        let mut artists = cards.into_iter().filter(|c| c.kind == "artist");
        let card = artists.find(|c| same_name(&c.title, name))?;
        Some(Artist { name: card.title, id: Some(card.id) })
    }

    pub async fn artist_page(&self, id: &str) -> Option<ArtistPage> {
        let client = self.client()?;
        let page = self.ask(|it| async move { it.artist(client, id).await }).await.ok()?;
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
        let page = self.ask(|it| async move { it.playlist(client, id, None).await }).await;
        let Ok(page) = page else { return false };
        into.extend(self.keep(page.items));
        let mut next = page.continuation;
        for _ in 0..CATALOGUE_PAGES {
            let Some(token) = next else { break };
            let token = token.as_str();
            let page = self.ask(|it| async move { it.playlist_continuation(client, token).await });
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
        let page = self.ask(|it| async move { it.album(client, id).await }).await.ok()?;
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
            self.ask(|it| async move { it.moods(client).await }).await.unwrap_or_default();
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
            self.ask(|it| async move { it.browse_grid(client, PAGE, Some(params)).await }).await;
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

/// The app's language and the computer's country: "rock de los 80" in English finds other lists, and
/// a country has its own charts. The rest of the app asks YouTube in English.
fn locale(db: &Db) -> Locale {
    let system = sys_locale::get_locale();
    locale_from(db.get_setting("locale").as_deref(), system.as_deref())
}

fn locale_from(app: Option<&str>, system: Option<&str>) -> Locale {
    let system: Vec<&str> = system.unwrap_or_default().split(['-', '_', '.']).collect();
    let mut subtags = system.iter().skip(1);
    let country = subtags.find(|t| t.len() == 2 && t.bytes().all(|b| b.is_ascii_uppercase()));
    let hl = match app.filter(|l| !l.is_empty()).unwrap_or(system[0]) {
        "" => "en",
        "zh_Hans" => "zh-CN",
        "zh_Hant" => "zh-TW",
        "he" => "iw",
        other => other.split(['-', '_']).next().unwrap_or(other),
    };
    Locale { gl: country.map_or("US", |c| c).into(), hl: hl.into() }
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
    use super::*;

    #[test]
    fn the_year_is_read_from_the_line_under_an_album() {
        assert_eq!(year_in(Some("Album • Queen • 1975")), Some(1975));
        assert_eq!(year_in(Some("1999 • Prince")), Some(1999));
        assert_eq!(year_in(Some("Single • Abba")), None);
    }

    /// The anonymous lookup is refused or never answered; the account's is what the request gets.
    #[tokio::test(start_paused = true)]
    async fn a_lookup_goes_on_as_the_account() {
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
        assert!(!youtube.unreachable(), "nothing was asked");
        assert!(youtube.ask(silent).await.is_err(), "it does not wait for ever");
        assert!(youtube.unreachable());

        youtube.account = app.as_account_in(spanish);
        let from = Instant::now();
        assert_eq!(youtube.ask(silent).await.unwrap(), 1);
        assert!(from.elapsed() <= ANONYMOUS_WAIT + Duration::from_secs(1));
        assert!(!youtube.unreachable());
        let from = Instant::now();
        assert_eq!(youtube.ask(silent).await.unwrap(), 1);
        assert!(from.elapsed() < Duration::from_secs(1), "it waits for the anonymous one once");
    }

    #[test]
    fn asks_in_the_listeners_language_and_country() {
        let of = |app, system| {
            let l = locale_from(app, system);
            format!("{}/{}", l.hl, l.gl)
        };
        assert_eq!(of(Some("es"), Some("es-HN")), "es/HN");
        assert_eq!(of(Some("pt_BR"), Some("en-US")), "pt/US");
        assert_eq!(of(None, Some("zh-Hans-CN")), "zh/CN");
        assert_eq!(of(None, None), "en/US");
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
