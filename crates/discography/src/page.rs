//! An artist's page completed: the albums, singles, live albums and compilations YouTube Music
//! lists elsewhere or nowhere, and the records of others they appear on
//! (`ArtistExtraSources.resolve` and `merge`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use futures_util::StreamExt;
use innertube::models::metadata::ArtistRun;
use innertube::{ArtistCarousel, ArtistPage};
use serde::{Deserialize, Serialize};

use crate::accept::*;
use crate::apple::{artist_pages, artist_search, Page, Shelves};
use crate::engine::{within, Engine, STORE_WAIT};
use crate::item::{Artist, Item};
use crate::itunes::Hit;
use crate::latest::Candidate;
use crate::list::is_marked;
use crate::lists::Ranked;
use crate::memory::Facts;
use crate::quality::{is_complete, Quality};
use crate::release::{distinct, Release, Track};
use crate::side::Side;
use crate::spotify::Info;
use crate::stores::{combine, Sources};
use crate::titles::*;
use crate::web::Web;
use crate::youtube::Catalog;

/// Guest records looked for on the page. The rest wait for "See all".
pub const GUESTS: usize = 12;
const PARALLEL: usize = 3;
/// In a row; past it the network is down and every further search is one more wait.
const MAX_FAILURES: usize = 3;
const PLAYLIST_CANDIDATES: usize = 2;
/// Namesakes' Apple pages opened looking for this artist's.
const NAMESAKE_PAGES: usize = 2;
const EDITION_READS: usize = 4;
const EDITION_SEARCHES: usize = 2;

/// What the completion found for one artist.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Extras {
    pub albums: Vec<Item>,
    pub singles: Vec<Item>,
    pub live: Vec<Item>,
    pub compilations: Vec<Item>,
    pub appears_on: Vec<Item>,
    /// Guest records not searched yet.
    pub guests_left: Vec<Release>,
    /// Where Apple places each album and single, by id.
    pub album_order: HashMap<String, usize>,
    pub single_order: HashMap<String, usize>,
    /// A failing edition on the page and the whole one that takes its place.
    pub editions: HashMap<String, Item>,
    /// What the stores made of the artist, as cards ([`crate::lists`]).
    pub playlists: Vec<Item>,
    /// The artist's most played songs, in order.
    pub ranked: Vec<Ranked>,
    /// Which card is which of Apple's releases, by its id there.
    pub stands: HashMap<String, String>,
    pub side: Side,
    /// Every store and every search answered.
    pub complete: bool,
}

impl Extras {
    pub fn for_list(&self, singles: bool) -> &[Item] {
        if singles {
            &self.singles
        } else {
            &self.albums
        }
    }

    pub fn order(&self, singles: bool) -> &HashMap<String, usize> {
        if singles {
            &self.single_order
        } else {
            &self.album_order
        }
    }

    /// This run with whatever an earlier one had and it lost to a bad network.
    pub fn over(mut self, earlier: Extras) -> Self {
        fn join(mine: &mut Vec<Item>, theirs: Vec<Item>) {
            mine.extend(theirs);
            let mut titles = HashSet::new();
            let all = distinct(std::mem::take(mine), |i| i.id.clone());
            *mine = all.into_iter().filter(|i| titles.insert(i.release_key())).collect();
        }
        join(&mut self.albums, earlier.albums);
        join(&mut self.singles, earlier.singles);
        join(&mut self.live, earlier.live);
        join(&mut self.compilations, earlier.compilations);
        join(&mut self.appears_on, earlier.appears_on);
        join(&mut self.playlists, earlier.playlists);
        if self.ranked.is_empty() {
            self.ranked = earlier.ranked;
        }
        for (id, card) in earlier.stands {
            self.stands.entry(id).or_insert(card);
        }
        self.side = self.side.over(earlier.side);
        for (id, item) in earlier.editions {
            self.editions.entry(id).or_insert(item);
        }
        self
    }
}

// --- the page's shelves ----------------------------------------------------------------------

/// A shelf of records the artist is only a guest on.
pub fn is_guest_title(title: &str) -> bool {
    let t = title.to_lowercase();
    ["aparece", "appear", "featuring", "featured", "colabor"].iter().any(|w| t.contains(w))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shelf {
    Albums,
    Singles,
    Live,
    Compilations,
    Other,
}

fn shelf_of(title: &str) -> Shelf {
    let t = title.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if is_guest_title(title) || has(&["playlist", "lista", "video", "vídeo"]) {
        Shelf::Other
    } else if has(&["compilation", "recopil"]) {
        Shelf::Compilations
    } else if has(&["live", "en vivo"]) {
        Shelf::Live
    } else if has(&["album", "álbum"]) {
        Shelf::Albums
    } else if crate::list::is_singles_title(title) {
        Shelf::Singles
    } else {
        Shelf::Other
    }
}

fn all_albums(s: &ArtistCarousel) -> bool {
    !s.items.is_empty() && s.items.iter().all(|i| i.kind == "album")
}

/// Which shelf is which. In a language whose titles aren't known, YouTube Music's own order says:
/// the first shelf of albums is the albums, the second the singles.
fn shelves_of(sections: &[ArtistCarousel]) -> Vec<Shelf> {
    // "Live performances" is a shelf of videos, not of live albums.
    let mut kinds: Vec<Shelf> = sections
        .iter()
        .map(|s| {
            if s.items.iter().any(|i| i.kind == "song") {
                Shelf::Other
            } else {
                shelf_of(&s.title)
            }
        })
        .collect();
    if !kinds.iter().any(|k| matches!(k, Shelf::Albums | Shelf::Singles)) {
        let unknown: Vec<usize> = (0..sections.len())
            .filter(|n| all_albums(&sections[*n]) && !is_guest_title(&sections[*n].title))
            .collect();
        for (n, kind) in unknown.into_iter().zip([Shelf::Albums, Shelf::Singles]) {
            kinds[n] = kind;
        }
    }
    kinds
}

/// Whether the shelf at `n` is the one of singles and EPs.
pub fn is_singles_shelf(sections: &[ArtistCarousel], title: &str) -> bool {
    let kinds = shelves_of(sections);
    sections
        .iter()
        .zip(kinds)
        .find(|(s, _)| s.title == title)
        .map_or_else(|| crate::list::is_singles_title(title), |(_, k)| k == Shelf::Singles)
}

/// What the page itself says, before anything is added to it.
pub fn facts(page: &ArtistPage) -> Facts {
    let name = page.name.clone().unwrap_or_default();
    let mut out = Facts { name: name.clone(), others: vec![name], ..Facts::default() };
    out.others.extend(page.top_songs.iter().map(|s| s.title.clone()));
    out.singles_shelf = shelves_of(&page.sections).contains(&Shelf::Singles);
    for s in page.sections.iter().filter(|s| !is_guest_title(&s.title)) {
        for i in &s.items {
            match i.kind {
                "album" => out.releases.push(Item::card(i)),
                "song" => out.others.push(i.title.clone()),
                _ => {}
            }
        }
    }
    out.releases = distinct(std::mem::take(&mut out.releases), |i| i.id.clone());
    out
}

// --- finding the releases ----------------------------------------------------------------------

pub(crate) struct Run<'a> {
    pub artist: &'a Artist,
    pub cut: AtomicBool,
    failures: AtomicUsize,
}

impl<'a> Run<'a> {
    pub fn new(artist: &'a Artist) -> Self {
        Self { artist, cut: AtomicBool::new(false), failures: AtomicUsize::new(0) }
    }

    /// `v` counted: past [`MAX_FAILURES`] in a row nothing more is asked.
    pub fn note<T>(&self, v: Option<T>) -> Option<T> {
        match v {
            Some(_) => self.failures.store(0, Ordering::Relaxed),
            None => {
                self.failures.fetch_add(1, Ordering::Relaxed);
                self.cut.store(true, Ordering::Relaxed);
            }
        }
        v
    }

    pub fn down(&self) -> bool {
        let down = self.failures.load(Ordering::Relaxed) >= MAX_FAILURES;
        if down {
            self.cut.store(true, Ordering::Relaxed);
        }
        down
    }
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    /// The albums behind the page's "See all"s: YouTube Music's whole list of the artist.
    pub async fn own_catalog(&self, page: &ArtistPage) -> Vec<Item> {
        let mut out = Vec::new();
        for s in page.sections.iter().filter(|s| all_albums(s) && !is_guest_title(&s.title)) {
            let Some(id) = &s.more_browse_id else { continue };
            let found = self.yt.grid(id, s.more_params.as_deref()).await.unwrap_or_default();
            out.extend(found.into_iter().filter(Item::is_album));
        }
        out
    }

    /// The pages of the artists called `name` in Apple's `store`. `None` when Apple did not answer.
    async fn apple_pages(&self, name: &str, store: &str) -> Option<Vec<String>> {
        let answer = self.memory.itunes(self.web, artist_search(name, store)).await;
        // iTunes has no store in some countries: a 400, and the US one still answers.
        if answer.as_ref().is_some_and(|a| a.status == 400) && store != "us" {
            return Some(Vec::new());
        }
        if let Some(body) = answer.and_then(|a| a.ok()) {
            return Some(artist_pages(&body, name));
        }
        let html = self.web.send(crate::apple::site_search(name, store)).await?.ok()?;
        crate::apple::searched_artists(&html, name)
    }

    /// The artist's page on Apple Music, when its titles prove it is theirs.
    pub(crate) async fn apple(&self, artist: &Artist, own: &[String], cut: &AtomicBool) -> Page {
        let key = format!("{}|{}", artist.id, self.language);
        if let Some(known) = self.memory.apple.get(&key) {
            return known;
        }
        let fail = || cut.store(true, Ordering::Relaxed);
        let mut stores = self.stores();
        stores.reverse();
        let mut pages = Vec::new();
        for store in stores {
            let Some(found) = self.apple_pages(&artist.name, &store).await else {
                fail();
                return Page::default();
            };
            pages = found;
            if !pages.is_empty() {
                break;
            }
        }
        let mut answered = true;
        for url in pages.iter().take(1 + NAMESAKE_PAGES) {
            let lookup =
                |r| async move { self.memory.itunes(self.web, r).await.and_then(|a| a.ok()) };
            let Some(page) =
                crate::apple::page(self.web, url, &artist.name, self.language, lookup).await
            else {
                answered = false;
                break;
            };
            answered &= page.complete;
            let his = proven_same_artist(
                page.shelves.own().map(|r| r.title.as_str()),
                own.iter().map(String::as_str),
                &artist.name,
            );
            if his {
                if page.complete {
                    self.memory.apple.put(&key, page.clone());
                } else {
                    fail();
                }
                return page;
            }
        }
        if answered {
            self.memory.apple.put(&key, Page { complete: true, ..Page::default() });
        } else {
            fail();
        }
        Page::default()
    }

    /// Complete `page`. `guests` are the titles its "Appears on" shelf already shows, and
    /// `progress` hears of each step as it is found.
    pub async fn extras(
        &self,
        artist: &Artist,
        page: &ArtistPage,
        guests: &[Item],
        progress: &(dyn Fn(&Extras) + Send + Sync),
    ) -> Extras {
        let run = Run::new(artist);
        let mut known = facts(page);
        let on_page = known.releases.clone();
        let catalog = self.own_catalog(page).await;
        known.releases.extend(catalog.iter().cloned());
        known.releases = distinct(std::mem::take(&mut known.releases), |i| i.id.clone());
        self.memory.facts.put(&artist.id, known.clone());
        let own = known.titles();

        let (apple, spotify, deezer) = tokio::join!(
            self.apple(artist, &own, &run.cut),
            within(STORE_WAIT, &run.cut, self.spotify(artist)),
            within(STORE_WAIT, &run.cut, self.deezer(artist)),
        );
        if spotify.as_ref().is_none_or(|s| !s.complete) || deezer.is_none() {
            run.cut.store(true, Ordering::Relaxed);
        }
        let mut spotify = spotify.unwrap_or_default();
        let theirs = Self::proven(std::mem::take(&mut spotify.releases), &own, &artist.name);
        let mut lists: Vec<Release> = Vec::new();
        if !theirs.is_empty() {
            lists.extend(spotify.this_is.clone());
        }
        lists.extend(apple.playlists.iter().cloned());
        if !theirs.is_empty() {
            lists.extend(spotify.included_in.iter().cloned());
        }
        let playlists: Vec<Item> = lists.iter().map(crate::lists::card).collect();
        let popular = if theirs.is_empty() || spotify.top_tracks.is_empty() {
            let by = |title| Track { title, artists: vec![artist.name.clone()], ms: None };
            apple.top_songs.iter().cloned().map(by).collect()
        } else {
            spotify.top_tracks.clone()
        };
        let ranked = self.ranking(page, popular).await;
        let side = Mutex::new(Side::default());
        let main = Mutex::new(Extras::default());
        let all = || Extras {
            playlists: playlists.clone(),
            ranked: ranked.clone(),
            side: side.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            ..main.lock().unwrap_or_else(|e| e.into_inner()).clone()
        };
        let found = |e: &Extras| {
            main.lock().unwrap_or_else(|e| e.into_inner()).clone_from(e);
            progress(&all());
        };
        let note = |change: &dyn Fn(&mut Side)| {
            change(&mut side.lock().unwrap_or_else(|e| e.into_inner()));
            progress(&all());
        };
        let stores = combine(
            Sources {
                apple: apple.shelves.clone(),
                spotify_guests: if theirs.is_empty() {
                    Vec::new()
                } else {
                    std::mem::take(&mut spotify.appears_on)
                },
                spotify: theirs.clone(),
                deezer: Self::proven(deezer.unwrap_or_default(), &own, &artist.name),
            },
            &artist.name,
        );
        // A namesake's words and friends are not the artist's.
        let spotify = if theirs.is_empty() { Info::default() } else { spotify };
        let spotify = Info { releases: theirs, ..spotify };
        let (releases, ()) = tokio::join!(
            self.resolve(&run, &stores, &on_page, &catalog, page, guests, &found),
            self.side(&run, page, &apple, &spotify, &note),
        );
        // What only a search finds is looked for again once YouTube takes them.
        let complete = !run.cut.load(Ordering::Relaxed) && !self.memory.searches.refused();
        let side = std::mem::take(&mut *side.lock().unwrap_or_else(|e| e.into_inner()));
        tracing::info!(
            videos = side.videos.len(),
            similar = side.similar.len(),
            essentials = side.essentials.len(),
            bio = side.bio.is_some(),
            complete,
            "completed the rest of an artist page"
        );
        Extras { playlists, ranked, side, complete, ..releases }
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve(
        &self,
        run: &Run<'_>,
        stores: &Shelves,
        on_page: &[Item],
        catalog: &[Item],
        page: &ArtistPage,
        guests: &[Item],
        progress: &(dyn Fn(&Extras) + Send + Sync),
    ) -> Extras {
        let artist = run.artist;
        let compilations = own_compilations(stores);
        let shown = |r: &Release| on_page.iter().find(|i| same_release(r, i));
        let studio: HashSet<String> = stores.albums.iter().map(|r| album_key(&r.title)).collect();
        // A title released once can match a copy YouTube dates by its upload.
        let title_of = |r: &Release| (album_key(&display_title(&r.title)), r.is_live());
        let mut times: HashMap<(String, bool), HashSet<&str>> = HashMap::new();
        for r in stores.own() {
            times.entry(title_of(r)).or_default().insert(&r.id);
        }
        let shown_guests: HashSet<String> = guests.iter().map(|g| album_key(&g.title)).collect();
        let records: Vec<&Release> = stores
            .appears_on
            .iter()
            .filter(|r| !shown_guests.contains(&album_key(&r.title)))
            .collect();

        let found: Mutex<HashMap<String, Item>> = Mutex::new(HashMap::new());
        let put = |r: &Release, i: Item| {
            found.lock().unwrap_or_else(|e| e.into_inner()).insert(r.id.clone(), i);
        };
        let editions: Mutex<HashMap<String, Item>> = Mutex::new(HashMap::new());
        let snapshot = || {
            let found = found.lock().unwrap_or_else(|e| e.into_inner());
            let pick = |list: &[Release], also_shown: bool| -> Vec<Item> {
                let items = list.iter().filter_map(|r| {
                    if let Some(i) = shown(r) {
                        return also_shown.then(|| i.clone());
                    }
                    found.get(&r.id).cloned()
                });
                distinct(items.collect(), |i| i.id.clone())
            };
            let order = |list: &[Release]| {
                let mut out = HashMap::new();
                for (n, r) in list.iter().filter(|r| r.store() == "ap").enumerate() {
                    if let Some(i) = shown(r).or_else(|| found.get(&r.id)) {
                        out.entry(i.id.clone()).or_insert(n);
                    }
                }
                out
            };
            let live: Vec<Item> =
                stores.live.iter().filter_map(|r| found.get(&r.id).cloned()).collect();
            let appears_on =
                records.iter().filter_map(|r| found.get(&r.id).cloned()).collect::<Vec<_>>();
            Extras {
                albums: pick(&stores.albums, false),
                singles: pick(&stores.singles, false),
                live: distinct(live, |i| i.id.clone()),
                compilations: pick(&compilations, true),
                appears_on: guests_only(appears_on, on_page, catalog, stores, &found),
                guests_left: Vec::new(),
                stands: stores
                    .own()
                    .filter(|r| r.store() == "ap")
                    .filter_map(|r| {
                        let card = shown(r).or_else(|| found.get(&r.id))?;
                        Some((r.id.clone(), card.id.clone()))
                    })
                    .collect(),
                album_order: order(&stores.albums),
                single_order: order(&stores.singles),
                editions: editions.lock().unwrap_or_else(|e| e.into_inner()).clone(),
                ..Extras::default()
            }
        };

        // --- what YouTube Music lists behind its "See all"s: no search needed ------------------
        let own_albums: Vec<Item> = on_page.iter().chain(catalog).cloned().collect();
        let wanted: Vec<&Release> = stores
            .singles
            .iter()
            .chain(&stores.albums)
            .chain(&compilations)
            .filter(|r| shown(r).is_none())
            .collect();
        let mut left: Vec<(&Release, bool)> = Vec::new();
        for r in distinct(wanted, |r| r.id.clone()) {
            match catalog.iter().find(|i| same_release(r, i)) {
                Some(i) => put(r, i.clone()),
                None => left.push((r, false)),
            }
        }
        for r in &stores.live {
            match pick_live(r, &own_albums, None, &studio) {
                Some(i) => put(r, i.clone()),
                None => left.push((r, true)),
            }
        }
        progress(&snapshot());

        let choose = |r: &Release, live: bool, hits: &[Item]| {
            if live {
                return pick_live(r, hits, Some(artist), &studio).cloned();
            }
            let unique = times.get(&title_of(r)).is_some_and(|t| t.len() == 1);
            pick_release(r, hits, artist, unique).cloned()
        };

        // --- the rest, by search ----------------------------------------------------------------
        let unanswered: Mutex<Vec<(&Release, bool)>> = Mutex::new(Vec::new());
        futures_util::stream::iter(left)
            .map(|(r, live)| {
                let (put, choose, unanswered) = (&put, &choose, &unanswered);
                async move {
                    let query = if live {
                        format!("{} {}", artist.name, r.title)
                    } else {
                        format!("{} {}", artist.name, display_title(&r.title))
                    };
                    let pick = |hits: &[Item]| choose(r, live, hits);
                    match self.matched(run, &r.id, &query, pick).await {
                        Some(Some(i)) => put(r, i),
                        Some(None) => {
                            unanswered.lock().unwrap_or_else(|e| e.into_inner()).push((r, live))
                        }
                        None => {}
                    }
                }
            })
            .buffer_unordered(PARALLEL)
            .collect::<Vec<()>>()
            .await;
        progress(&snapshot());

        // --- the albums of clips on the page ------------------------------------------------------
        let better = self.editions(run, page, stores).await;
        editions.lock().unwrap_or_else(|e| e.into_inner()).extend(better);

        // --- the guest records --------------------------------------------------------------------
        if self.memory.searches.refused() {
            self.read_tracks(records.iter().take(GUESTS).copied()).await;
        }
        futures_util::stream::iter(records.iter().take(GUESTS).copied())
            .map(|r| {
                let put = &put;
                async move {
                    if let Some(Some(i)) = self.guest(run, r).await {
                        put(r, i);
                    }
                }
            })
            .buffer_unordered(PARALLEL)
            .collect::<Vec<()>>()
            .await;
        progress(&snapshot());

        // --- no album of that name: its first volume, its songs, a playlist of it ------------------
        let compilation_ids: HashSet<&str> = compilations.iter().map(|r| r.id.as_str()).collect();
        let album_ids: HashSet<&str> = stores.albums.iter().map(|r| r.id.as_str()).collect();
        // An album already there under another year is not built a second time.
        let twice = |r: &Release| {
            album_ids.contains(r.id.as_str())
                && own_albums.iter().any(|i| {
                    same_title(&r.title, &i.title)
                        && r.is_live() == is_live(&i.title)
                        && store_version(&r.title) == store_version(&i.title)
                })
        };
        let mut lacking = unanswered.into_inner().unwrap_or_else(|e| e.into_inner());
        lacking.retain(|(r, _)| !twice(r));
        self.read_tracks(lacking.iter().map(|(r, _)| *r)).await;
        futures_util::stream::iter(lacking)
            .map(|(r, live)| {
                let (put, own_albums, compilation_ids) = (&put, &own_albums, &compilation_ids);
                let choose = &choose;
                async move {
                    let volume = match live {
                        true => None,
                        false => self.first_volume(r, own_albums).await,
                    };
                    let found = match volume {
                        Some(i) => Some(i),
                        None => self.by_its_songs(r, artist, |hits| choose(r, live, hits)).await,
                    };
                    let item = match found {
                        Some(i) => Some(i),
                        None => {
                            self.fallback(run, r, !compilation_ids.contains(r.id.as_str())).await
                        }
                    };
                    if let Some(i) = item {
                        put(r, i);
                        return true;
                    }
                    false
                }
            })
            .buffer_unordered(PARALLEL)
            .for_each(|new| {
                if new {
                    progress(&snapshot());
                }
                std::future::ready(())
            })
            .await;

        let mut out = snapshot();
        out.guests_left = records.iter().skip(GUESTS).map(|r| (*r).clone()).collect();
        out.complete = !run.cut.load(Ordering::Relaxed);
        tracing::info!(
            albums = out.albums.len(),
            singles = out.singles.len(),
            live = out.live.len(),
            compilations = out.compilations.len(),
            appears_on = out.appears_on.len(),
            complete = out.complete,
            "completed an artist page"
        );
        out
    }

    /// The album `pick` chooses among what `query` finds, asked once per release. The outer `None`:
    /// not answered.
    pub(crate) async fn matched(
        &self,
        run: &Run<'_>,
        key: &str,
        query: &str,
        pick: impl Fn(&[Item]) -> Option<Item>,
    ) -> Option<Option<Item>> {
        let key = format!("{}|{key}", run.artist.id);
        if let Some(known) = self.memory.matches.get(&key) {
            return Some(known);
        }
        if run.down() {
            return None;
        }
        let hit = pick(&run.note(self.find_albums(query).await)?);
        self.settle(run, &key, &hit);
        Some(hit)
    }

    /// Remember what `key` is. Not found while searches are refused is not the same as missing: it is
    /// looked for again another day.
    fn settle(&self, run: &Run<'_>, key: &str, found: &Option<Item>) {
        if found.is_none() && self.memory.searches.refused() {
            run.cut.store(true, Ordering::Relaxed);
        } else {
            self.memory.matches.put(key, found.clone());
        }
    }

    async fn guest(&self, run: &Run<'_>, r: &Release) -> Option<Option<Item>> {
        let name = &run.artist.name;
        let pick = |hits: &[Item]| pick_guest(r, hits, name).cloned();
        let key = format!("guest|{}", r.id);
        match self.matched(run, &key, &guest_query(r, name), pick).await? {
            Some(i) => Some(Some(i)),
            None => Some(self.by_its_songs(r, run.artist, pick).await),
        }
    }

    /// The guest records left for "See all", `progress` hearing of each batch.
    pub async fn more_guests(
        &self,
        artist: &Artist,
        left: Vec<Release>,
        progress: &(dyn Fn(Vec<Item>) + Send + Sync),
    ) -> bool {
        let run = Run::new(artist);
        let run = &run;
        if self.memory.searches.refused() {
            self.read_tracks(left.iter()).await;
        }
        futures_util::stream::iter(left)
            .map(|r| async move { self.guest(run, &r).await.flatten() })
            .buffered(PARALLEL)
            .chunks(GUESTS)
            .for_each(|found| {
                let found: Vec<Item> = found.into_iter().flatten().collect();
                if !found.is_empty() {
                    progress(found);
                }
                std::future::ready(())
            })
            .await;
        !run.cut.load(Ordering::Relaxed)
    }

    async fn first_volume(&self, r: &Release, own: &[Item]) -> Option<Item> {
        let candidate = own.iter().find(|i| first_volume_of(r, i))?;
        let key = format!("volume|{}", r.id);
        if let Some(known) = self.memory.matches.get(&key) {
            return known;
        }
        let tracks = self.tracks(&r.id).await?;
        let songs = self.yt.album(&candidate.id).await?.songs;
        let same = same_first_volume(r, candidate, &tracks, &songs).then(|| candidate.clone());
        self.memory.matches.put(&key, same.clone());
        same
    }

    /// A release with no album: built from its official songs, else a playlist that holds it, else
    /// built from uploads.
    pub(crate) async fn fallback(
        &self,
        run: &Run<'_>,
        r: &Release,
        playlists: bool,
    ) -> Option<Item> {
        let key = format!("{}|fallback|{}", run.artist.id, r.id);
        if let Some(known) = self.memory.matches.get(&key) {
            return known;
        }
        if run.down() {
            return None;
        }
        let tracks = run.note(self.tracks(&r.id).await)?;
        let mut found = run.note(self.built(r, run.artist, false).await)?;
        if found.is_none() && playlists && !self.memory.searches.refused() {
            found = self.playlist_of(run, r, &tracks).await?;
        }
        if found.is_none() {
            found = run.note(self.built(r, run.artist, true).await)?;
        }
        self.settle(run, &key, &found);
        found
    }

    /// The outer `None`: not answered.
    async fn playlist_of(
        &self,
        run: &Run<'_>,
        r: &Release,
        tracks: &[Track],
    ) -> Option<Option<Item>> {
        if tracks.len() < PLAYLIST_MIN_TRACKS {
            return Some(None);
        }
        let title = display_title(&r.title);
        let mut tried = HashSet::new();
        for query in [title.clone(), format!("{title} {}", run.artist.name)] {
            let lists = run.note(self.yt.playlists(&query).await)?;
            let worth = lists.into_iter().filter(|p| playlist_may_be(&r.title, p));
            for list in worth.filter(|p| tried.insert(p.id.clone())).take(PLAYLIST_CANDIDATES) {
                let songs = run.note(self.yt.playlist(&list.id).await)?;
                if accept_playlist(&r.title, tracks, run.artist, &list, &songs) {
                    return Some(Some(Item {
                        title,
                        year: r.year,
                        subtitle: r.year.map(|y| y.to_string()),
                        thumbnail: r.artwork.clone().or(list.thumbnail),
                        credits: vec![ArtistRun { text: run.artist.name.clone(), id: None }],
                        ..list
                    }));
                }
            }
        }
        Some(None)
    }

    /// The page's albums that turn out to be bundles of clips, each with the whole edition of it.
    async fn editions(
        &self,
        run: &Run<'_>,
        page: &ArtistPage,
        stores: &Shelves,
    ) -> HashMap<String, Item> {
        let kinds = shelves_of(&page.sections);
        let albums: Vec<Item> = distinct(
            page.sections
                .iter()
                .zip(&kinds)
                .filter(|(s, k)| !is_guest_title(&s.title) && **k != Shelf::Singles)
                .flat_map(|(s, _)| s.items.iter())
                .filter(|i| i.kind == "album" && !is_ep_or_single(&i.title))
                .map(Item::card)
                .collect(),
            |i| i.id.clone(),
        );
        let counts = self.counts(run.artist, &run.cut).await;
        let floor = |i: &Item| counts.floor.get(plain_key(&recon_key(&i.title))).copied();
        let mut repeats: HashMap<String, usize> = HashMap::new();
        for a in &albums {
            *repeats.entry(a.release_key()).or_default() += 1;
        }
        let repeated = |i: &Item| repeats.get(&i.release_key()).is_some_and(|n| *n > 1);
        let mut order: Vec<&Item> =
            albums.iter().filter(|a| repeated(a) || floor(a).is_some()).collect();
        order.sort_by_key(|a| std::cmp::Reverse((repeated(a), floor(a).unwrap_or(0))));
        let mut out = HashMap::new();
        let (mut reads, mut searches) = (0, 0);
        for album in order {
            let known = self.memory.quality.get(&album.id);
            if known.is_none() {
                if reads == EDITION_READS {
                    continue;
                }
                reads += 1;
            }
            let Some(q) = self.quality(&album.id).await else { continue };
            let Some(floor) = floor(album).filter(|_| q.clips) else { continue };
            if searches == EDITION_SEARCHES {
                break;
            }
            searches += 1;
            if let Some(better) = self.better(run, album, q, floor, stores).await {
                out.insert(album.id.clone(), better);
            }
        }
        out
    }

    async fn better(
        &self,
        run: &Run<'_>,
        album: &Item,
        failing: Quality,
        floor: u32,
        stores: &Shelves,
    ) -> Option<Item> {
        let hits = self.find_albums(&format!("{} {}", run.artist.name, album.title)).await?;
        let same = hits.into_iter().filter(|h| {
            replaces(album, h)
                && is_instrumental(&h.title) == is_instrumental(&album.title)
                && run.artist.owns_album(h)
        });
        let mut best: Option<(bool, u32, Item)> = None;
        for hit in same.take(3) {
            let Some(q) = self.quality(&hit.id).await else { continue };
            if !is_complete(Some(q), Some(floor)) || !q.better_than(failing) {
                continue;
            }
            let score = (hit.explicit, q.songs);
            if best.as_ref().is_none_or(|b| score > (b.0, b.1)) {
                best = Some((score.0, score.1, hit));
            }
        }
        let mut found = best?.2;
        let store = stores.albums.iter().find(|r| same_title(&r.title, &album.title));
        found.year = found.year.or(album.year).or(store.and_then(|r| r.year));
        Some(found)
    }

    /// How long the artist's releases are.
    async fn counts(&self, artist: &Artist, cut: &AtomicBool) -> TrackCounts {
        let hits = self.hits(artist, cut).await;
        TrackCounts::of(hits.iter().map(|h| (h.title.as_str(), h.tracks)))
    }

    /// The iTunes catalogues proven the artist's.
    pub(crate) async fn hits(&self, artist: &Artist, cut: &AtomicBool) -> Vec<Hit> {
        let own = self.memory.facts.get(&artist.id).unwrap_or_default().titles();
        let mut hits = Vec::new();
        for store in self.stores() {
            let read = within(STORE_WAIT, cut, self.catalogue(&artist.name, &store)).await;
            hits.extend(read.unwrap_or_default());
        }
        crate::itunes::proven(hits, &own, &artist.name)
    }

    // --- drawing it ----------------------------------------------------------------------------

    /// The page with `extras` in it, its shelves in the order of Apple Music's page.
    pub fn merge(
        &self,
        artist: &str,
        page: &ArtistPage,
        extras: &Extras,
        labels: &Labels,
    ) -> Layout {
        let mut sections = page.sections.clone();
        crate::videos::official_only(&mut sections, &page.user_videos);
        let kinds = shelves_of(&sections);
        let hidden = self
            .memory
            .facts
            .get(artist)
            .map_or_else(HashSet::new, |facts| self.namesakes(&[], &facts));
        let marks = self.namesake_marks(&hidden, artist);
        let strangers = |i: &Item| hidden.contains(&i.id) || is_marked(&i.title, &marks);
        let live_ids: HashSet<&str> =
            extras.live.iter().chain(&extras.compilations).map(|i| i.id.as_str()).collect();
        let live_keys: HashSet<String> = extras
            .live
            .iter()
            .chain(&extras.compilations)
            .filter(|i| i.is_album())
            .map(Item::release_key)
            .collect();
        let mut out: Vec<(Shelf, ArtistCarousel)> = Vec::new();
        for (section, kind) in sections.into_iter().zip(kinds) {
            let mut s = section;
            if !is_guest_title(&s.title) {
                let moves = matches!(kind, Shelf::Albums | Shelf::Singles | Shelf::Other);
                s.items.retain(|i| {
                    i.kind != "album"
                        || (!strangers(&Item::card(i))
                            && !(moves
                                && (live_ids.contains(i.id.as_str())
                                    || live_keys.contains(&Item::card(i).release_key()))))
                });
                for i in &mut s.items {
                    if let Some(better) = extras.editions.get(&i.id) {
                        *i = better.to_browse();
                    }
                }
            }
            let mut ids = HashSet::new();
            s.items.retain(|i| ids.insert(i.id.clone()));
            if !s.items.is_empty() {
                out.push((kind, s));
            }
        }
        let mut shown: HashSet<String> =
            out.iter().flat_map(|(_, s)| s.items.iter().map(|i| i.id.clone())).collect();
        let shelves = [
            (Shelf::Albums, &labels.albums, &extras.albums, Some(&extras.album_order)),
            (Shelf::Singles, &labels.singles, &extras.singles, Some(&extras.single_order)),
            (Shelf::Live, &labels.live, &extras.live, None),
            (Shelf::Compilations, &labels.compilations, &extras.compilations, None),
        ];
        // Where a shelf the page lacks goes: after the last of these it has.
        let mut after = 0;
        for (kind, title, items, order) in shelves {
            let new: Vec<Item> = items
                .iter()
                .filter(|i| !strangers(i) && shown.insert(i.id.clone()))
                .cloned()
                .collect();
            let at = out.iter().position(|(k, _)| *k == kind);
            if at.is_none() && new.is_empty() {
                continue;
            }
            let at = at.unwrap_or_else(|| {
                let title = title.clone();
                out.insert(
                    after,
                    (
                        kind,
                        ArtistCarousel {
                            title,
                            items: Vec::new(),
                            more_browse_id: None,
                            more_params: None,
                        },
                    ),
                );
                after
            });
            after = at + 1;
            let section = &mut out[at].1;
            let have: Vec<Item> = section.items.iter().map(Item::card).collect();
            let mut all = insert_by_year(have, new);
            if let Some(order) = order {
                all = order_by_apple(all, order);
            }
            section.items = all.iter().map(Item::to_browse).collect();
        }
        once_as_album(&mut out);
        let own: Vec<(Shelf, Vec<Item>)> = out
            .iter()
            .filter(|(k, _)| *k != Shelf::Other)
            .map(|(k, s)| (*k, s.items.iter().map(Item::card).collect()))
            .collect();
        let ranks: HashMap<String, usize> =
            out.iter().map(|(k, s)| (s.title.clone(), rank(*k, s))).collect();
        let mut out: Vec<ArtistCarousel> = out.into_iter().map(|(_, s)| s).collect();
        let name = page.name.as_deref();
        gather_playlists(&mut out, &labels.playlists);
        crate::lists::place(&mut out, &extras.playlists, name, &labels.playlists);
        let artist = name.unwrap_or_default();
        crate::videos::place(&mut out, &extras.side.videos, artist, &labels.videos);
        crate::side::place_similar(&mut out, &extras.side.similar, &labels.similar);
        let rank_of = |s: &ArtistCarousel| {
            ranks.get(&s.title).copied().unwrap_or_else(|| rank(Shelf::Other, s))
        };
        out.sort_by_key(rank_of);

        let candidates: Vec<Candidate> = own
            .iter()
            .flat_map(|(k, items)| {
                items.iter().enumerate().map(|(at, i)| Candidate {
                    item: i.clone(),
                    singles_shelf: *k == Shelf::Singles,
                    at,
                })
            })
            // One built from its songs is there because a store lists it: the store says when.
            .filter(|c| c.item.is_album() && !c.item.id.starts_with("AURA-"))
            .collect();
        let side = &extras.side;
        let latest = crate::latest::pick(
            &candidates,
            &side.dates,
            [side.apple_latest.as_ref(), side.spotify_latest.as_ref()],
        );
        let all: Vec<Item> = own.iter().flat_map(|(_, items)| items).cloned().collect();
        let albums = own.iter().find(|(k, _)| *k == Shelf::Albums).map_or(&[][..], |(_, l)| l);
        let essentials = crate::latest::essentials(&side.essentials, &extras.stands, &all, albums);
        for s in out.iter_mut().filter(|s| rank_of(s) == ALBUM_RANK) {
            without_essentials(s, &essentials);
        }
        out.retain(|s| !s.items.is_empty());
        let after = |last| out.iter().position(|s| rank_of(s) > last).unwrap_or(out.len());
        let (library, tail) = (after(VIDEO_RANK), after(GUEST_RANK));
        Layout { sections: out, library, tail, latest, essentials }
    }
}

/// An artist's page as it is drawn.
pub struct Layout {
    pub sections: Vec<ArtistCarousel>,
    /// Where among `sections` the user's own songs of the artist go: after the records and videos.
    pub library: usize,
    /// Where among `sections` the "Appears on" shelf goes.
    pub tail: usize,
    pub latest: Option<Item>,
    /// Apple's essential albums and its line about each.
    pub essentials: Vec<(Item, Option<String>)>,
}

const ALBUM_RANK: usize = 3;
const VIDEO_RANK: usize = 5;
const GUEST_RANK: usize = 9;

/// A shelf's place on the page (`appleArtistSectionRank`), after the songs, the latest release and
/// the essential albums.
fn rank(kind: Shelf, s: &ArtistCarousel) -> usize {
    let all = |kind| s.items.iter().all(|i| i.kind == kind);
    match kind {
        Shelf::Albums => ALBUM_RANK,
        Shelf::Singles => 4,
        Shelf::Live => 7,
        Shelf::Compilations => 8,
        Shelf::Other if crate::videos::is_live_videos(s) => 7,
        Shelf::Other if crate::videos::is_music_videos(s) => VIDEO_RANK,
        Shelf::Other if is_guest_title(&s.title) => GUEST_RANK,
        Shelf::Other if all("playlist") => 6,
        Shelf::Other if all("artist") => 10,
        Shelf::Other => 50,
    }
}

/// The shelves of a page nobody completed yet in the order of the completed one.
pub fn in_order(sections: &mut Vec<ArtistCarousel>) {
    let mut ranked: Vec<(usize, ArtistCarousel)> = shelves_of(sections)
        .into_iter()
        .zip(std::mem::take(sections))
        .map(|(kind, s)| (rank(kind, &s), s))
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    sections.extend(ranked.into_iter().map(|(_, s)| s));
}

/// An EP or single named as one of the artist's albums, of its time (a year apart at most, or a year
/// unknown), shows once: as the album (`withoutSinglesNamedAsAlbums`). A shelf left with nothing goes,
/// unless its "See all" lists more: then it stays as it was.
fn once_as_album(shelves: &mut Vec<(Shelf, ArtistCarousel)>) {
    let mut albums: HashMap<String, Vec<Option<i32>>> = HashMap::new();
    for (_, s) in shelves.iter().filter(|(k, _)| *k == Shelf::Albums) {
        for i in s.items.iter().map(Item::card).filter(|i| i.is_album()) {
            let name = release_name(&i.title);
            if !is_ep_or_single(&i.title) && !name.is_empty() {
                albums.entry(name).or_default().push(i.year);
            }
        }
    }
    let is_one = |i: &Item| {
        let years = albums.get(&release_name(&i.title));
        i.is_album()
            && years.is_some_and(|years| {
                years.iter().any(|y| y.zip(i.year).is_none_or(|(a, b)| a.abs_diff(b) <= 1))
            })
    };
    shelves.retain_mut(|(kind, s)| {
        *kind != Shelf::Singles || leave_out(s, |i| is_one(&Item::card(i)))
    });
}

/// The essential albums have a place of their own above the shelf of albums, so they leave it
/// (`withoutEssentials`).
fn without_essentials(shelf: &mut ArtistCarousel, essentials: &[(Item, Option<String>)]) {
    leave_out(shelf, |i| {
        essentials.iter().any(|(e, _)| {
            let card = Item::card(i);
            e.id == card.id || (card.is_album() && e.release_key() == card.release_key())
        })
    });
}

/// Take the cards `gone` picks out of `shelf`, unless they are all it has and its "See all" lists
/// more. Whether anything is left.
fn leave_out(shelf: &mut ArtistCarousel, gone: impl Fn(&innertube::BrowseItem) -> bool) -> bool {
    let left = shelf.items.iter().any(|i| !gone(i));
    if left || shelf.more_browse_id.is_none() {
        shelf.items.retain(|i| !gone(i));
    }
    !shelf.items.is_empty()
}

/// Every playlist on one shelf, those of the guest shelves ("Featured on") too
/// (`coalesceArtistPlaylistsAndAppearsOn`).
fn gather_playlists(sections: &mut Vec<ArtistCarousel>, title: &str) {
    let is_list = |i: &innertube::BrowseItem| i.kind == "playlist" && !i.id.starts_with("MPSP");
    let named = |s: &ArtistCarousel| {
        let t = s.title.to_lowercase();
        t.contains("playlist") || t.contains("lista")
    };
    let of_lists = |s: &ArtistCarousel| {
        !s.items.is_empty() && !is_guest_title(&s.title) && s.items.iter().all(is_list)
    };
    // The shelf called after them, else one that has nothing else ("Destacado en").
    let mine = sections
        .iter()
        .position(|s| of_lists(s) && named(s))
        .or_else(|| sections.iter().position(of_lists));
    let mut lists = Vec::new();
    let mut more = None;
    for (n, s) in sections.iter_mut().enumerate() {
        if Some(n) == mine || !(is_guest_title(&s.title) || of_lists(s)) {
            continue;
        }
        let (moved, kept) = std::mem::take(&mut s.items).into_iter().partition(is_list);
        s.items = kept;
        if s.items.is_empty() && more.is_none() {
            more = s.more_browse_id.take().map(|id| (id, s.more_params.take()));
        }
        lists.extend::<Vec<_>>(moved);
    }
    if lists.is_empty() {
        return;
    }
    let at = mine.unwrap_or_else(|| {
        sections.push(ArtistCarousel {
            title: title.to_owned(),
            items: Vec::new(),
            more_browse_id: None,
            more_params: None,
        });
        sections.len() - 1
    });
    let shelf = &mut sections[at];
    let mut have: HashSet<String> = shelf.items.iter().map(|i| i.id.clone()).collect();
    lists.retain(|l| have.insert(l.id.clone()));
    shelf.items.extend(lists);
    if let (None, Some((id, params))) = (&shelf.more_browse_id, more) {
        shelf.more_browse_id = Some(id);
        shelf.more_params = params;
    }
    sections.retain(|s| !s.items.is_empty());
}

/// The titles of the shelves the completion may add, in the user's language.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Labels {
    pub albums: String,
    pub singles: String,
    pub live: String,
    pub compilations: String,
    pub playlists: String,
    pub videos: String,
    pub similar: String,
}

/// Guest records without the artist's own releases among them.
fn guests_only(
    items: Vec<Item>,
    on_page: &[Item],
    catalog: &[Item],
    stores: &Shelves,
    found: &HashMap<String, Item>,
) -> Vec<Item> {
    let own: HashSet<&str> = on_page
        .iter()
        .chain(catalog)
        .chain(stores.own().filter_map(|r| found.get(&r.id)))
        .map(|i| i.id.as_str())
        .collect();
    distinct(items.into_iter().filter(|i| !own.contains(i.id.as_str())).collect(), |i| i.id.clone())
}

/// `added` each before the first older release.
fn insert_by_year(mut items: Vec<Item>, added: Vec<Item>) -> Vec<Item> {
    for item in added {
        let at = item
            .year
            .and_then(|y| items.iter().position(|o| o.year.is_some_and(|other| other < y)));
        items.insert(at.unwrap_or(items.len()), item);
    }
    items
}

/// The releases Apple places in its order; each of the others by its year, or after its neighbour.
pub fn order_by_apple(items: Vec<Item>, order: &HashMap<String, usize>) -> Vec<Item> {
    if items.iter().filter(|i| order.contains_key(&i.id)).count() < 2 {
        return items;
    }
    let mut out: Vec<Item> = items.iter().filter(|i| order.contains_key(&i.id)).cloned().collect();
    out.sort_by_key(|i| order[&i.id]);
    let mut before = HashSet::new();
    for item in items {
        let id = item.id.clone();
        if !order.contains_key(&id) {
            let at = match item.year {
                Some(y) => out.iter().position(|o| o.year.is_some_and(|other| other < y)),
                None => Some(out.iter().rposition(|o| before.contains(&o.id)).map_or(0, |n| n + 1)),
            };
            out.insert(at.unwrap_or(out.len()), item);
        }
        before.insert(id);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Kind;

    fn ids(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn an_added_release_takes_its_year_and_apple_has_the_last_word() {
        let have = vec![album("a", "A", Some(2020)), album("c", "C", Some(2010))];
        let new = vec![album("b", "B", Some(2015)), album("z", "Z", None)];
        let all = insert_by_year(have, new);
        assert_eq!(ids(&all), ["a", "b", "c", "z"]);
        let order = HashMap::from([("c".to_owned(), 0), ("a".to_owned(), 1)]);
        assert_eq!(ids(&order_by_apple(all, &order)), ["b", "c", "a", "z"]);
    }

    #[test]
    fn shelves_are_told_by_title_in_both_languages() {
        assert_eq!(shelf_of("Álbumes"), Shelf::Albums);
        assert_eq!(shelf_of("Singles & EPs"), Shelf::Singles);
        assert_eq!(shelf_of("Sencillos y EPs"), Shelf::Singles);
        assert_eq!(shelf_of("Live albums"), Shelf::Live);
        assert_eq!(shelf_of("Álbumes en vivo"), Shelf::Live);
        assert_eq!(shelf_of("Listas de reproducción"), Shelf::Other);
        assert!(is_guest_title("Aparece en"));
    }

    /// A record as the page shows it, its year under the title.
    fn album(id: &str, title: &str, year: Option<i32>) -> Item {
        Item {
            subtitle: year.map(|y| y.to_string()),
            ..crate::dedupe::tests::album(id, title, year)
        }
    }

    fn albums(title: &str, items: &[Item], more: bool) -> ArtistCarousel {
        ArtistCarousel {
            title: title.into(),
            items: items.iter().map(Item::to_browse).collect(),
            more_browse_id: more.then(|| "MPAD".to_owned()),
            more_params: None,
        }
    }

    fn shown(s: &ArtistCarousel) -> Vec<&str> {
        s.items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn a_single_named_as_an_album_of_its_time_shows_once() {
        let on = |more| {
            let mut out = vec![
                (Shelf::Albums, albums("Albums", &[album("a", "Bad", Some(1987))], true)),
                (
                    Shelf::Singles,
                    albums("Singles", &[album("s", "Bad - Single", Some(1987))], more),
                ),
            ];
            once_as_album(&mut out);
            out
        };
        // All the shelf has: it goes, unless its "See all" is the way to the rest.
        assert_eq!(on(false).len(), 1);
        assert_eq!(shown(&on(true)[1].1), ["s"]);

        let singles = [
            album("s1", "Bad - Single", Some(1988)),
            album("s2", "Bad", Some(2012)),
            album("s3", "Bad (Remix)", Some(1987)),
        ];
        let mut out = vec![
            (Shelf::Albums, albums("Albums", &[album("a", "Bad", Some(1987))], false)),
            (Shelf::Singles, albums("Singles", &singles, true)),
        ];
        once_as_album(&mut out);
        assert_eq!(shown(&out[1].1), ["s2", "s3"]);
    }

    #[test]
    fn an_essential_album_leaves_the_shelf_of_albums() {
        let bad = album("a", "Bad", Some(1987));
        // Another edition's id for the same release goes too.
        let list = [bad.clone(), album("b", "Bad", Some(1987)), album("c", "Xscape", Some(2014))];
        let essentials = [(bad.clone(), None)];
        let mut shelf = albums("Albums", &list, true);
        without_essentials(&mut shelf, &essentials);
        assert_eq!(shown(&shelf), ["c"]);

        let mut all = albums("Albums", &[bad], true);
        without_essentials(&mut all, &essentials);
        assert_eq!(shown(&all), ["a"]);
    }

    #[test]
    fn a_page_is_in_order_before_it_is_completed() {
        let artist = Item { kind: Kind::Artist, ..Item::album("UC1", "Prince") };
        let list = Item { kind: Kind::Playlist, ..Item::album("VL1", "Pop") };
        let one = [album("a", "Bad", Some(1987))];
        let mut page = vec![
            albums("También te gustará", &[artist], false),
            albums("Aparece en", &one, false),
            albums("Listas de reproducción", &[list], false),
            albums("Sencillos y EP", &one, false),
            albums("Álbumes", &one, false),
        ];
        in_order(&mut page);
        let titles: Vec<&str> = page.iter().map(|s| s.title.as_str()).collect();
        let want = [
            "Álbumes",
            "Sencillos y EP",
            "Listas de reproducción",
            "Aparece en",
            "También te gustará",
        ];
        assert_eq!(titles, want);
    }

    #[test]
    fn every_playlist_is_on_the_shelf_called_after_them() {
        let list = |id: &str| Item { kind: Kind::Playlist, ..Item::album(id, id) };
        let mut page = vec![
            albums("Destacado en", &[list("VL1"), list("VL2")], false),
            albums("Listas de reproducción de Prince", &[list("VL3"), list("VL1")], false),
            albums("Aparece en", &[list("VL4"), album("a", "Bad", None)], false),
        ];
        gather_playlists(&mut page, "Playlists");
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].title, "Listas de reproducción de Prince");
        assert_eq!(shown(&page[0]), ["VL3", "VL1", "VL2", "VL4"]);
        assert_eq!(shown(&page[1]), ["a"]);
    }
}
