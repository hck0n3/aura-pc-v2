//! An artist's discography, completed as Aura on Android does it: what Apple Music, iTunes, Spotify
//! and Deezer list and YouTube Music doesn't show is looked for there and added to the artist page
//! and to its "See all" lists. The rules are in `crates/discography`; this is the door to them.
//!
//! Each command answers through a channel as it finds things, and runs until it is done or the page
//! that asked is left (`stop_completing`).

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use ::discography::about::{translate, Bio, Translation};
use ::discography::build::PREFIX;
use ::discography::engine::Engine;
use ::discography::item::{Artist, Item};
use ::discography::kept::{Shelf, View};
use ::discography::list::Ask;
use ::discography::lists::{Listed, PREFIX as LIST_PREFIX};
use ::discography::memory::Memory;
use ::discography::page::{facts, is_singles_shelf, Labels};
use ::discography::prepared::{Lists, Wait};
use ::discography::videos::is_official_title;
use ::discography::youtube::YouTube;
use innertube::models::metadata::ArtistRun;
use innertube::{AlbumPage, ArtistPage, BrowseItem, PlaylistContinuation, PlaylistPage, SongItem};
use serde::Deserialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tokio::sync::oneshot;

use crate::commands::metadata_client;
use crate::state::AppState;

type St<'a> = State<'a, Arc<AppState>>;

static MEMORY: LazyLock<Memory> = LazyLock::new(Memory::default);
/// The runs in progress, by the id the page gave them. Dropping the sender ends the run.
static RUNS: LazyLock<Mutex<HashMap<String, oneshot::Sender<()>>>> = LazyLock::new(Mutex::default);

fn runs() -> MutexGuard<'static, HashMap<String, oneshot::Sender<()>>> {
    RUNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What `work` gives, on a thread of its own: the completion
/// looks up many things at a time through borrowed closures, which the compiler can't prove `Send`.
async fn aside<T, F>(work: impl FnOnce() -> F + Send + 'static) -> Result<T, String>
where
    T: Send + 'static,
    F: Future<Output = Result<T, String>>,
{
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || runtime.block_on(work()))
        .await
        .map_err(|e| e.to_string())?
}

/// `work` until it ends or the page that asked for it stops it.
async fn until_stopped<F>(
    run: String,
    work: impl FnOnce() -> F + Send + 'static,
) -> Result<(), String>
where
    F: Future<Output = Result<(), String>>,
{
    let (keep, stopped) = oneshot::channel::<()>();
    runs().insert(run.clone(), keep);
    let result = aside(move || async move {
        tokio::select! {
            r = work() => r,
            _ = stopped => Ok(()),
        }
    })
    .await;
    runs().remove(&run);
    result
}

/// A card as the UI holds it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    kind: String,
    id: String,
    title: String,
    subtitle: Option<String>,
    thumbnail: Option<String>,
    #[serde(default)]
    artist_runs: Vec<ArtistRun>,
    #[serde(default)]
    explicit: bool,
    #[serde(default)]
    is_video: bool,
    duration: Option<String>,
    album_id: Option<String>,
    play_count: Option<String>,
}

impl From<Card> for Item {
    fn from(c: Card) -> Self {
        Item::card(&BrowseItem {
            kind: match c.kind.as_str() {
                "album" => "album",
                "song" => "song",
                "artist" => "artist",
                _ => "playlist",
            },
            id: c.id,
            title: c.title,
            subtitle: c.subtitle,
            thumbnail: c.thumbnail,
            duration: c.duration,
            album_id: c.album_id,
            artist_runs: c.artist_runs,
            play_count: c.play_count,
            is_video: c.is_video,
            is_upload: false,
            explicit: c.explicit,
        })
    }
}

#[tauri::command]
pub fn stop_completing(run: String) {
    runs().remove(&run);
}

/// Keep an artist page as YouTube Music gave it, so completing it doesn't fetch it again.
pub fn remember(id: &str, page: &ArtistPage) {
    MEMORY.pages.put(id, page.clone());
}

/// How many popular songs an artist's page has, as on Android.
const POPULAR: usize = 80;

/// The popular songs of an artist whose own list is `listed`: the ones the page shows, then the
/// rest. Kept, so completing the page puts all of them in order.
pub fn popular(id: &str, listed: Vec<SongItem>) -> Vec<SongItem> {
    let shown = MEMORY.pages.get(id).map(|p| p.top_songs).unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let all = shown.into_iter().chain(listed);
    let songs: Vec<SongItem> =
        all.filter(|s| seen.insert(s.video_id.clone())).take(POPULAR).collect();
    MEMORY.popular.put(id, songs.clone());
    songs
}

fn folder(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir()).join("discography")
}

/// A country code for the stores, from what the UI read off the system's language.
fn country(region: &str) -> String {
    let r = region.trim().to_ascii_lowercase();
    if r.len() == 2 && r.bytes().all(|b| b.is_ascii_lowercase()) {
        r
    } else {
        "us".to_owned()
    }
}

/// A language tag as the web writes it ("pt-BR"), from the app's own ("pt_BR").
fn tag(language: &str) -> String {
    let tag = language.trim().replace('_', "-");
    if !tag.is_empty() && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        tag
    } else {
        "en".to_owned()
    }
}

/// `view` without what the user's settings hide: it may have been kept before they were changed.
fn screened(mut view: View, it: &innertube::InnerTube) -> View {
    let (mut n, mut before) = (0, [0, 0]);
    let marks = [view.library, view.tail];
    view.sections.retain_mut(|s| {
        s.items.retain(|i| it.may_show(i));
        let gone = s.items.is_empty();
        for (gone_before, mark) in before.iter_mut().zip(marks) {
            *gone_before += usize::from(gone && n < mark);
        }
        n += 1;
        !gone
    });
    view.library -= before[0];
    view.tail -= before[1];
    view
}

async fn page_of(state: &Arc<AppState>, id: &str) -> Result<ArtistPage, String> {
    if let Some(page) = MEMORY.pages.get(id) {
        return Ok(page);
    }
    let client = metadata_client(state)?;
    let page = state.it.artist(client, id).await.map_err(|e| e.to_string())?;
    remember(id, &page);
    Ok(page)
}

/// Each once: the UI keys its grid by id.
fn cards(items: &[Item]) -> Vec<BrowseItem> {
    let mut seen = std::collections::HashSet::new();
    items.iter().filter(|i| seen.insert(i.id.as_str())).map(Item::to_browse).collect()
}

/// Complete an artist page. `guests` is the "Appears on" shelf the page already shows.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn complete_artist(
    app: AppHandle,
    state: St<'_>,
    run: String,
    id: String,
    guests: Vec<Card>,
    labels: Labels,
    region: String,
    language: String,
    found: Channel<View>,
) -> Result<(), String> {
    let state = state.inner().clone();
    until_stopped(run, move || async move {
        let mut page = page_of(&state, &id).await?;
        if let Some(songs) = MEMORY.popular.get(&id) {
            page.top_songs = songs;
        }
        let yt = YouTube { it: &state.it, client: metadata_client(&state)? };
        let (region, language) = (country(&region), tag(&language));
        let engine = Engine {
            yt: &yt,
            web: crate::http::client(),
            memory: &*MEMORY,
            region: &region,
            language: &language,
        };
        let artist = Artist::new(&id, page.name.as_deref().unwrap_or_default());
        let guests: Vec<Item> = guests.into_iter().map(Item::from).collect();
        let folder = folder(&app);
        engine
            .open_page(&Shelf(&folder), &artist, &page, &guests, &labels, &|view| {
                let _ = found.send(screened(view, &state.it));
            })
            .await;
        Ok(())
    })
    .await
}

/// Who the artist `id` is, when YouTube Music doesn't say.
#[tauri::command]
pub async fn artist_bio(
    app: AppHandle,
    state: St<'_>,
    id: String,
    region: String,
    language: String,
) -> Result<Option<Bio>, String> {
    let state = state.inner().clone();
    let page = page_of(&state, &id).await?;
    let yt = YouTube { it: &state.it, client: metadata_client(&state)? };
    let (region, language) = (country(&region), tag(&language));
    let engine = Engine {
        yt: &yt,
        web: crate::http::client(),
        memory: &*MEMORY,
        region: &region,
        language: &language,
    };
    let artist = Artist::new(&id, page.name.as_deref().unwrap_or_default());
    Ok(engine.bio(&Shelf(&folder(&app)), &artist, &page).await)
}

/// `text` in the app's language, `None` when it already is in it. `from` is its language, if known.
#[tauri::command]
pub async fn translate_about(
    text: String,
    language: String,
    from: Option<String>,
) -> Result<Option<Translation>, String> {
    let language = tag(&language);
    let key = format!("{language}|{text}");
    if let Some(known) = MEMORY.translations.get(&key) {
        return Ok(known);
    }
    let done = translate(crate::http::client(), &text, &language, from.as_deref())
        .await
        .ok_or("Could not translate this text.")?;
    MEMORY.translations.put(&key, done.clone());
    Ok(done)
}

/// Look for the guest records the page left for its "See all".
#[tauri::command]
pub async fn complete_guests(
    app: AppHandle,
    state: St<'_>,
    run: String,
    id: String,
    region: String,
    language: String,
    found: Channel<Vec<BrowseItem>>,
) -> Result<(), String> {
    let state = state.inner().clone();
    until_stopped(run, move || async move {
        let page = page_of(&state, &id).await?;
        let yt = YouTube { it: &state.it, client: metadata_client(&state)? };
        let (region, language) = (country(&region), tag(&language));
        let engine = Engine {
            yt: &yt,
            web: crate::http::client(),
            memory: &*MEMORY,
            region: &region,
            language: &language,
        };
        let artist = Artist::new(&id, page.name.as_deref().unwrap_or_default());
        let folder = folder(&app);
        engine
            .open_guests(&Shelf(&folder), &artist, &|items| {
                let _ = found.send(items);
            })
            .await;
        Ok(())
    })
    .await
}

/// Complete the "See all" list an artist's shelf called `title` opens. `base` is what YouTube Music
/// lists. A shelf that isn't of albums or singles is left as it is.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn complete_list(
    app: AppHandle,
    state: St<'_>,
    run: String,
    id: String,
    title: String,
    base: Vec<Card>,
    region: String,
    language: String,
    found: Channel<Vec<BrowseItem>>,
) -> Result<(), String> {
    let base: Vec<Item> = base.into_iter().map(Item::from).collect();
    if !base.is_empty() && base.iter().all(|i| i.is_video) {
        // The list behind the videos holds the same lyric videos and audio uploads the shelf did.
        let official: Vec<Item> =
            base.into_iter().filter(|i| is_official_title(&i.title)).collect();
        let _ = found.send(cards(&official));
        return Ok(());
    }
    if base.is_empty() || !base.iter().all(Item::is_album) {
        return Ok(());
    }
    let state = state.inner().clone();
    until_stopped(run, move || async move {
        let page = page_of(&state, &id).await?;
        if MEMORY.facts.get(&id).is_none() {
            MEMORY.facts.put(&id, facts(&page));
        }
        let yt = YouTube { it: &state.it, client: metadata_client(&state)? };
        let (region, language) = (country(&region), tag(&language));
        let engine = Engine {
            yt: &yt,
            web: crate::http::client(),
            memory: &*MEMORY,
            region: &region,
            language: &language,
        };
        let ask = Ask {
            artist: Artist::new(&id, page.name.as_deref().unwrap_or_default()),
            singles: is_singles_shelf(&page.sections, &title),
            base,
        };
        let folder = folder(&app);
        engine
            .open_list(&Shelf(&folder), &ask, &|items| {
                let _ = found.send(cards(&items));
            })
            .await;
        Ok(())
    })
    .await
}

/// The card of a page opened by an id of ours.
async fn card(app: &AppHandle, id: &str) -> Result<Item, String> {
    let (folder, wanted) = (folder(app), id.to_owned());
    tokio::task::spawn_blocking(move || MEMORY.card(&Shelf(&folder), &wanted))
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "This is no longer in the artist's discography.".to_owned())
}

/// The artist's songs a search finds and their own list leaves out. `listed` is that list.
#[tauri::command]
pub async fn missing_songs(
    state: St<'_>,
    id: String,
    listed: Vec<Listed>,
) -> Result<Vec<SongItem>, String> {
    let state = state.inner().clone();
    aside(move || async move {
        let page = page_of(&state, &id).await?;
        let yt = YouTube { it: &state.it, client: metadata_client(&state)? };
        let engine = Engine {
            yt: &yt,
            web: crate::http::client(),
            memory: &*MEMORY,
            region: "us",
            language: "en",
        };
        let artist = Artist::new(&id, page.name.as_deref().unwrap_or_default());
        let mut songs = engine.missing_songs(&artist, &listed).await.unwrap_or_default();
        let video = crate::state::wants_video(&state.db);
        for item in &mut songs {
            crate::state::prefer_version(item, video);
        }
        Ok(songs)
    })
    .await
}

/// The folder of the stores' lists (`prepared`).
fn lists_folder(app: &AppHandle) -> PathBuf {
    folder(app).join("lists")
}

/// How many of an artist's lists are looked for to the end before one is opened.
const WHOLE_LISTS: usize = 2;

/// Look for the first songs of the lists an artist page shows, so they open at once. `ids` are the
/// cards'.
#[tauri::command]
pub async fn prepare_lists(
    app: AppHandle,
    state: St<'_>,
    run: String,
    ids: Vec<String>,
) -> Result<(), String> {
    let state = state.inner().clone();
    until_stopped(run, move || async move {
        let yt = YouTube { it: &state.it, client: metadata_client(&state)? };
        let engine = Engine {
            yt: &yt,
            web: crate::http::client(),
            memory: &*MEMORY,
            region: "us",
            language: "en",
        };
        let ids: Vec<String> =
            ids.iter().filter_map(|id| id.strip_prefix(LIST_PREFIX)).map(str::to_owned).collect();
        engine.prepare(&Lists(&lists_folder(&app)), &ids, WHOLE_LISTS).await;
        Ok(())
    })
    .await
}

/// A playlist of Apple Music's or Spotify's, with the first of its songs found on YouTube Music. The
/// rest come through [`continuation`].
pub async fn playlist_page(
    app: &AppHandle,
    state: &Arc<AppState>,
    id: &str,
) -> Result<PlaylistPage, String> {
    let card = card(app, id).await?;
    MEMORY.reopen(id.strip_prefix(LIST_PREFIX).unwrap_or(id));
    let first = list_page(state, format!("{id}#0"), Wait::First).await?;
    Ok(PlaylistPage {
        title: Some(card.title),
        subtitle: card.subtitle,
        thumbnail: card.thumbnail,
        description: None,
        privacy: None,
        cover: None,
        items: first.items,
        continuation: first.continuation,
        owned: false,
        collaborative: false,
        contributor: false,
        sort_menu: None, // the order is the store's, and YouTube knows nothing of it
        suggestions: None,
    })
}

/// The next page of a playlist, whoever's it is: a list of ours has a token of ours. `wait` is how
/// much of a page of ours to wait for.
pub async fn continuation(
    state: &Arc<AppState>,
    client: &innertube::YouTubeClient,
    token: &str,
    wait: Wait,
) -> Result<PlaylistContinuation, String> {
    if token.starts_with(LIST_PREFIX) {
        return list_page(state, token.to_owned(), wait).await;
    }
    state.it.playlist_continuation(client, token).await.map_err(|e| e.to_string())
}

/// `token` is the list's id and the track the page starts at: `AURA-LIST:sp:…#20`.
async fn list_page(
    state: &Arc<AppState>,
    token: String,
    wait: Wait,
) -> Result<PlaylistContinuation, String> {
    let bad = || "Could not load this playlist.".to_owned();
    let (id, at) = token.rsplit_once('#').ok_or_else(bad)?;
    let at: usize = at.parse().map_err(|_| bad())?;
    let store_id = id.strip_prefix(LIST_PREFIX).ok_or_else(bad)?;
    if let Some(job) = MEMORY.searches.claim(store_id, at) {
        // On its own: it goes on when the page is left, and the pages after this one find it done.
        let (state, folder) = (state.clone(), lists_folder(&state.app));
        tauri::async_runtime::spawn(aside(move || async move {
            let yt = YouTube { it: &state.it, client: metadata_client(&state)? };
            let engine = Engine {
                yt: &yt,
                web: crate::http::client(),
                memory: &*MEMORY,
                region: "us",
                language: "en",
            };
            engine.search(&Lists(&folder), job).await;
            Ok(())
        }));
    }
    let (mut items, next) = MEMORY.list_page(store_id, at, wait).await.ok_or_else(bad)?;
    let video = crate::state::wants_video(&state.db);
    for item in &mut items {
        crate::state::prefer_version(item, video);
    }
    Ok(PlaylistContinuation { items, continuation: next.map(|n| format!("{id}#{n}")) })
}

/// The page of a release YouTube Music has no album for: the store's track list, each track played
/// by its song there. Tracks it doesn't have are left out.
pub async fn album_page(
    app: &AppHandle,
    state: &Arc<AppState>,
    id: &str,
) -> Result<AlbumPage, String> {
    let card = card(app, id).await?;
    let by = card.credits.first();
    let artist = Artist::new(
        by.and_then(|r| r.id.as_deref()).unwrap_or_default(),
        by.map_or("", |r| r.text.as_str()),
    );
    let yt = YouTube { it: &state.it, client: metadata_client(state)? };
    let engine = Engine {
        yt: &yt,
        web: crate::http::client(),
        memory: &*MEMORY,
        region: "us",
        language: "en",
    };
    let store_id = id.strip_prefix(PREFIX).unwrap_or(id);
    let mut items = engine.songs_of(store_id, &artist).await.ok_or("Could not load this album.")?;
    let video = crate::state::wants_video(&state.db);
    for item in &mut items {
        crate::state::prefer_version(item, video);
    }
    Ok(AlbumPage {
        title: Some(card.title),
        artist: Some(artist.name).filter(|n| !n.is_empty()),
        artist_id: Some(artist.id).filter(|i| !i.is_empty()),
        artist_runs: card.credits,
        artist_thumbnail: None,
        subtitle: card.subtitle,
        second_subtitle: None,
        description: None,
        thumbnail: card.thumbnail,
        items,
        continuation: None,
        explicit: card.explicit,
        // No YouTube playlist behind it: no radio to seed and nothing to save to the account.
        playlist_id: None,
        in_library: false,
        sections: Vec::new(),
        moved_to: None,
        web_id: None,
        own: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_country_code_reaches_the_stores() {
        assert_eq!(country("HN"), "hn");
        assert_eq!(country("419"), "us");
        assert_eq!(country(""), "us");
    }

    #[test]
    fn the_apps_language_is_written_as_the_web_does() {
        assert_eq!(tag("pt_BR"), "pt-BR");
        assert_eq!(tag("es"), "es");
        assert_eq!(tag("es&x=1"), "en");
        assert_eq!(tag(""), "en");
    }

    #[test]
    fn a_card_from_the_ui_keeps_its_year_and_artists() {
        let card: Card = serde_json::from_value(serde_json::json!({
            "kind": "album", "id": "MPREb_x", "title": "A", "subtitle": "Single • 2020",
            "artistRuns": [{ "text": "B", "id": "UCb" }],
        }))
        .unwrap();
        let item = Item::from(card);
        assert!(item.is_album());
        assert_eq!((item.year, item.credits.len()), (Some(2020), 1));
    }

    #[tokio::test]
    async fn leaving_the_page_ends_its_run() {
        let run = tokio::spawn(until_stopped("test-run".into(), std::future::pending));
        while !runs().contains_key("test-run") {
            tokio::task::yield_now().await;
        }
        stop_completing("test-run".into());
        assert!(run.await.unwrap().is_ok());
    }
}
