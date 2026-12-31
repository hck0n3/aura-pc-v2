//! An artist's own page on music.apple.com: albums, singles, live albums, compilations, and the
//! records of others they appear on, each shelf read whole.

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::itunes::{parse, CAP};
use crate::latest::Essential;
use crate::release::{distinct, rows, text, year, Release, Track, APPLE};
use crate::titles::{
    album_key, credit_head, credit_names, display_title, fold, has_words, is_compilation_title,
    is_ep_or_single, is_live, looks_like_compilation, LIVE_MARKER,
};
use crate::web::{Request, Web};

const SITE: &str = "https://music.apple.com/";

static HTML_LANG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<html[^>]*\slang="([^"]+)"#).expect("a constant"));
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:19|20)\d{2}\b").expect("a constant"));

static SERVER_DATA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<script[^>]*id="serialized-server-data"[^>]*>(.*?)</script>"#)
        .expect("a constant")
});

/// What the stores together say an artist released, by shelf.
#[derive(Clone, Debug, Default)]
pub struct Shelves {
    pub albums: Vec<Release>,
    pub singles: Vec<Release>,
    pub live: Vec<Release>,
    pub compilations: Vec<Release>,
    pub appears_on: Vec<Release>,
}

impl Shelves {
    pub fn own(&self) -> impl Iterator<Item = &Release> {
        self.albums.iter().chain(&self.singles).chain(&self.live).chain(&self.compilations)
    }

    fn shelf(&mut self, s: Shelf) -> &mut Vec<Release> {
        match s {
            Shelf::Albums => &mut self.albums,
            Shelf::Singles => &mut self.singles,
            Shelf::Live => &mut self.live,
            Shelf::Compilations => &mut self.compilations,
            Shelf::AppearsOn => &mut self.appears_on,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Shelf {
    Albums,
    Singles,
    Live,
    Compilations,
    AppearsOn,
}

const SHELVES: [(Shelf, &str, &str); 5] = [
    (Shelf::Albums, "Albums", "full-albums"),
    (Shelf::Singles, "ArtistSingles", "singles"),
    (Shelf::Live, "LiveAlbums", "live-albums"),
    (Shelf::Compilations, "CompilationAlbums", "compilation-albums"),
    (Shelf::AppearsOn, "AppearsOn", "appears-on-albums"),
];

#[derive(Clone, Debug, Default)]
pub struct Page {
    /// Where the artist is in Apple's catalogue: `us/471744`.
    pub artist: Option<String>,
    pub shelves: Shelves,
    /// Apple's editorial playlists of the artist, by whom in `credit`.
    pub playlists: Vec<Release>,
    pub top_songs: Vec<String>,
    pub bio: crate::about::AppleBio,
    /// What Apple pins as the latest release. Its date is the page's words, so only the year.
    pub latest: Option<Release>,
    pub essentials: Vec<Essential>,
    /// The titles of the music videos, and the names of the similar artists.
    pub videos: Vec<String>,
    pub similar: Vec<String>,
    /// Every shelf was read to its end.
    pub complete: bool,
}

/// The pages of the artists of exactly this name, best first, from the first store that has one.
/// `None` when iTunes did not answer.
pub fn artist_pages(body: &str, name: &str) -> Vec<String> {
    let wanted = fold(name);
    let Some(v) = parse(body).filter(|_| !wanted.is_empty()) else { return Vec::new() };
    distinct(
        rows(&v, "/results")
            .iter()
            .filter(|r| text(r, "/wrapperType").as_deref() == Some("artist"))
            .filter(|r| fold(&text(r, "/artistName").unwrap_or_default()) == wanted)
            .filter_map(|r| text(r, "/artistLinkUrl"))
            .map(|u| u.split('?').next().unwrap_or_default().to_owned())
            .filter(|u| u.starts_with(SITE))
            .collect(),
        String::clone,
    )
}

/// The page Apple Music's own site searches with. iTunes refuses whoever asks a lot; this one answers.
pub fn site_search(name: &str, store: &str) -> Request {
    Request::get(format!("{SITE}{store}/search?term={}", urlencoding::encode(name)))
}

/// [`artist_pages`], from what [`site_search`] answers. `None` when it is no such page.
pub fn searched_artists(html: &str, name: &str) -> Option<Vec<String>> {
    let wanted = fold(name);
    let data = server_data(html)?;
    let pages = rows(&data, "/sections")
        .iter()
        .flat_map(|s| rows(s, "/items"))
        .filter(|i| text(i, "/contentDescriptor/kind").as_deref() == Some("artist"))
        .filter(|i| fold(&text(i, "/title").unwrap_or_default()) == wanted)
        .filter_map(|i| text(i, "/contentDescriptor/url"))
        .filter(|u| !wanted.is_empty() && u.starts_with(SITE))
        .collect();
    Some(distinct(pages, String::clone))
}

pub fn artist_search(name: &str, store: &str) -> Request {
    Request::get(format!(
        "https://itunes.apple.com/search?term={}&entity=musicArtist&country={store}&limit=5",
        urlencoding::encode(name)
    ))
}

pub fn lookup(url: &str, recent: bool) -> Request {
    let (store, id) = ids(url);
    let sort = if recent { "&sort=recent" } else { "" };
    Request::get(format!(
        "https://itunes.apple.com/lookup?id={id}&entity=album&limit={CAP}&country={store}{sort}"
    ))
}

/// The storefront and the artist id of a page's address.
fn ids(url: &str) -> (&str, &str) {
    let path = url.strip_prefix(SITE).unwrap_or_default();
    let store = path.split('/').next().filter(|s| s.len() == 2).unwrap_or("us");
    (store, url.trim_end_matches('/').rsplit('/').next().unwrap_or_default())
}

fn server_data(html: &str) -> Option<Value> {
    parse(SERVER_DATA.captures(html)?.get(1)?.as_str())?.pointer("/data/0/data").cloned()
}

fn album(item: &Value, store: &str, guest: bool) -> Option<Release> {
    if text(item, "/contentDescriptor/kind").as_deref() != Some("album") {
        return None;
    }
    let id =
        text(item, "/contentDescriptor/identifiers/storeAdamID").or_else(|| text(item, "/id"))?;
    let title = text(item, "/titleLinks/0/title").or_else(|| text(item, "/title"))?;
    let subtitle =
        rows(item, "/subtitleLinks").iter().filter_map(|l| text(l, "/title")).collect::<Vec<_>>();
    let subtitle = Some(subtitle.join(", ")).filter(|s| !s.is_empty());
    let mut r = Release::new(format!("{APPLE}{store}:{id}"), &title, None);
    if guest {
        r.credit = subtitle;
    } else {
        r.year = subtitle.filter(|s| s.len() == 4).as_deref().and_then(year);
    }
    r.artwork = text(item, "/artwork/dictionary/url").as_deref().and_then(artwork);
    Some(r)
}

fn artwork(template: &str) -> Option<String> {
    (template.starts_with("https://") && template.contains("{w}")).then(|| {
        template
            .replace("{w}", "600")
            .replace("{h}", "600")
            .replace("{c}", "bb")
            .replace("{f}", "jpg")
    })
}

fn playlist(item: &Value, store: &str) -> Option<Release> {
    if text(item, "/contentDescriptor/kind").as_deref() != Some("playlist") {
        return None;
    }
    let id = text(item, "/contentDescriptor/identifiers/storeAdamID")?;
    let title = text(item, "/titleLinks/0/title").or_else(|| text(item, "/title"))?;
    let mut r = Release::new(format!("{APPLE}{store}:{id}"), &title, None);
    r.credit = text(item, "/subtitleLinks/0/title");
    r.artwork = text(item, "/artwork/dictionary/url").as_deref().and_then(artwork);
    Some(r)
}

/// `url` in the user's language.
fn localized(url: &str, language: &str) -> String {
    let language = match language {
        "en" => "en-US",
        other => other,
    };
    format!("{url}?l={language}")
}

/// The biography of a page and the language the page came in.
fn biography(html: &str, data: &Value) -> Option<(String, String)> {
    let header = rows(data, "/sections")
        .iter()
        .find(|s| text(s, "/id").is_some_and(|id| id.contains("ArtistDetailHeader")))?;
    let language = HTML_LANG.captures(html).map_or("en", |c| c.get(1).map_or("en", |m| m.as_str()));
    Some((text(header, "/items/0/bio")?, language.to_owned()))
}

/// The biography at `url` in `language`, if it has one, and the language it came in. The outer
/// `None`: Apple did not answer.
pub async fn bio_in(web: &impl Web, url: &str, language: &str) -> Option<Option<(String, String)>> {
    let answer = web.send(Request::get(localized(url, language))).await?;
    if answer.status == 404 {
        return Some(None);
    }
    let html = answer.ok()?;
    Some(server_data(&html).and_then(|data| biography(&html, &data)))
}

/// The card Apple pins as the latest release.
fn latest(item: &Value, store: &str) -> Option<Release> {
    let card = item.get("featuredContent")?;
    if text(card, "/contentDescriptor/kind").as_deref() != Some("album") {
        return None;
    }
    let id = text(card, "/contentDescriptor/identifiers/storeAdamID")?;
    let when = text(card, "/detailText/headline");
    let when = when.as_deref().and_then(|w| YEAR.find(w)).and_then(|y| year(y.as_str()));
    let mut r =
        Release::new(format!("{APPLE}{store}:{id}"), &text(card, "/detailText/title")?, when);
    r.artwork = text(card, "/artwork/dictionary/url").as_deref().and_then(artwork);
    Some(r)
}

/// What the page has besides its shelves of releases, and whether there are more playlists.
fn parse_extras(html: &str, store: &str) -> (Page, bool) {
    let Some(data) = server_data(html) else { return Default::default() };
    let mut page = Page::default();
    page.bio.bio = biography(html, &data);
    let (mut playlists, mut songs, mut more) = (Vec::new(), Vec::new(), false);
    for section in rows(&data, "/sections") {
        let id = text(section, "/id").unwrap_or_default();
        let items = rows(section, "/items");
        if id.contains(".marker.ArtistPlaylists") {
            more = text(section, "/header/item/titleLink/url").is_some();
            playlists.extend(items.iter().filter_map(|i| playlist(i, store)));
        } else if id.contains(".marker.shelfgroup.") {
            let tracks = items.iter().flat_map(|i| rows(i, "/tracks"));
            songs.extend(tracks.filter_map(|t| text(t, "/title")));
            page.latest = items
                .iter()
                .find(|i| text(i, "/id").is_some_and(|id| id.contains("LatestRelease")))
                .and_then(|i| latest(i, store));
        } else if id.contains(".marker.Essentials") {
            page.essentials.extend(items.iter().filter_map(|i| {
                let card = i.get("horizontalLockup")?;
                let r = album(card, store, false)?;
                let note = text(card, "/subtitle");
                Some(Essential { id: r.id, title: r.title, note, year: r.year })
            }));
        } else if id.contains(".marker.MusicVideos") {
            page.videos.extend(items.iter().filter_map(|i| text(i, "/titleLinks/0/title")));
        } else if id.contains(".marker.SimilarArtists") {
            page.similar.extend(items.iter().filter_map(|i| text(i, "/title")));
        }
    }
    page.playlists = distinct(playlists, |r| r.id.clone());
    page.top_songs = distinct(songs, String::clone);
    (page, more)
}

/// Every playlist of the artist: the page's, those behind its "See All", and when Apple cuts that
/// short, the ones its search page has.
async fn all_playlists(
    web: &impl Web,
    url: &str,
    name: &str,
    shown: Vec<Release>,
) -> (Vec<Release>, bool) {
    let (store, _) = ids(url);
    let Some(answer) = web.send(Request::get(format!("{url}/playlists"))).await else {
        return (shown, false);
    };
    let Some(data) = answer.ok().as_deref().and_then(server_data) else { return (shown, false) };
    // There, the line under the title is the playlist's description, not who made it.
    let by = |id: &str| shown.iter().find(|s| s.id == id).and_then(|s| s.credit.clone());
    let read = rows(&data, "/sections")
        .iter()
        .flat_map(|s| rows(s, "/items"))
        .filter_map(|i| playlist(i, store))
        .map(|r| Release { credit: by(&r.id).or(Some("Apple Music".to_owned())), ..r });
    let mut all: Vec<Release> = read.collect();
    all.extend(shown);
    let mut complete = true;
    if data.get("nextIntent").is_some_and(Value::is_object) {
        match web.send(site_search(name, store)).await.and_then(|a| a.ok()) {
            Some(html) => all.extend(searched_playlists(&html, store, name)),
            None => complete = false,
        }
    }
    (distinct(all, |r| r.id.clone()), complete)
}

/// The playlists of a search page that Apple made and named after this very artist.
fn searched_playlists(html: &str, store: &str, name: &str) -> Vec<Release> {
    let Some(data) = server_data(html) else { return Vec::new() };
    let wanted = fold(name);
    let shelf = |kind: &'static str| {
        rows(&data, "/sections")
            .iter()
            .filter(move |s| text(s, "/id").is_some_and(|id| id.contains(kind)))
            .flat_map(|s| rows(s, "/items"))
    };
    // "Prince" is not "Prince Royce".
    let longer: Vec<String> = shelf("artist")
        .filter_map(|i| text(i, "/title").or_else(|| text(i, "/titleLinks/0/title")))
        .map(|n| fold(&n))
        .filter(|n| *n != wanted && has_words(n, &wanted))
        .collect();
    shelf("playlist")
        .filter_map(|i| playlist(i, store))
        .filter(|r| r.credit.as_deref().is_some_and(|c| c.starts_with("Apple Music")))
        .filter(|r| leads_with(&r.title, &wanted))
        .filter(|r| !longer.iter().any(|l| has_words(&fold(&r.title), l)))
        .collect()
}

/// What may follow an artist's name in the title of one of Apple's playlists.
const AFTER_ARTIST: [&str; 19] = [
    "essentials",
    "essential",
    "esenciales",
    "esencial",
    "imprescindibles",
    "video",
    "videos",
    "radio",
    "live",
    "hits",
    "exitos",
    "love",
    "deep",
    "set",
    "setlist",
    "playlist",
    "mix",
    "en",
    "s",
];

/// "Selena Essentials" starts with Selena; "Selena Gomez Essentials" does not.
fn leads_with(title: &str, artist: &str) -> bool {
    if artist.is_empty() {
        return false;
    }
    let before_colon = title.split_once(':').is_some_and(|(head, _)| fold(head) == artist);
    let folded = fold(title);
    let Some(rest) = folded.strip_prefix(artist) else { return false };
    let next = rest.split_whitespace().next();
    before_colon
        || (rest.is_empty() || rest.starts_with(' '))
            && next.is_none_or(|w| AFTER_ARTIST.contains(&w))
}

/// The tracks of one of Apple's playlists.
pub async fn playlist_tracks(web: &impl Web, store: &str, id: &str) -> Option<Vec<Track>> {
    let url = format!("{SITE}{store}/playlist/{}", urlencoding::encode(id));
    let data = server_data(&web.send(Request::get(url)).await?.ok()?)?;
    let list = rows(&data, "/sections")
        .iter()
        .find(|s| text(s, "/itemKind").as_deref() == Some("trackLockup"))?;
    Some(
        rows(list, "/items")
            .iter()
            .filter_map(|i| {
                Some(Track {
                    title: text(i, "/title")?,
                    artists: rows(i, "/subtitleLinks")
                        .iter()
                        .filter_map(|a| text(a, "/title"))
                        .collect(),
                    ms: crate::release::number(i, "/duration").filter(|ms| *ms > 0),
                })
            })
            .collect(),
    )
}

/// The page's own shelves, and which of them say there is more behind a "See All".
fn parse_page(html: &str, store: &str) -> Option<(Shelves, BTreeSet<Shelf>)> {
    let data = server_data(html)?;
    let mut out = Shelves::default();
    let mut more = BTreeSet::new();
    for section in data.get("sections")?.as_array()? {
        let id = text(section, "/id").unwrap_or_default();
        let marker = id.split_once(".marker.").map_or("", |(_, m)| m);
        let marker = marker.split('-').next().unwrap_or_default();
        let Some((shelf, ..)) = SHELVES.iter().find(|s| s.1 == marker).copied() else { continue };
        if text(section, "/header/item/titleLink/url").is_some() {
            more.insert(shelf);
        }
        let guest = shelf == Shelf::AppearsOn;
        out.shelf(shelf)
            .extend(rows(section, "/items").iter().filter_map(|i| album(i, store, guest)));
    }
    for (shelf, ..) in SHELVES {
        let list = std::mem::take(out.shelf(shelf));
        *out.shelf(shelf) = distinct(list, |r| r.id.clone());
    }
    Some((out, more))
}

/// `read` first: it is the shelf in Apple's order. What only the page had goes after it.
fn whole(shown: &mut Vec<Release>, mut read: Vec<Release>) {
    if !read.is_empty() {
        read.append(shown);
        *shown = distinct(read, |r| r.id.clone());
    }
}

/// An artist's page with every shelf whole. `lookup` is the iTunes request that finishes a shelf
/// Apple cuts short, made by the caller, who paces iTunes. `None` when Apple did not answer.
pub async fn page<W, F, Fut>(
    web: &W,
    url: &str,
    name: &str,
    language: &str,
    lookup_body: F,
) -> Option<Page>
where
    W: Web,
    F: Fn(Request) -> Fut,
    Fut: std::future::Future<Output = Option<String>>,
{
    let (store, artist_id) = ids(url);
    let answer = web.send(Request::get(localized(url, language))).await?;
    // A page Apple no longer serves (404) still has a catalogue in the lookup.
    let gone = answer.status == 404;
    let html = if gone { String::new() } else { answer.ok()? };
    let parsed = parse_page(&html, store);
    let lookup_only = parsed.is_none();
    let (mut shelves, more) = parsed.unwrap_or_default();
    let mut short = BTreeSet::new();
    let mut complete = true;
    if lookup_only {
        short.insert(Shelf::AppearsOn);
    }
    for (shelf, _, view) in SHELVES {
        if !more.contains(&shelf) {
            continue;
        }
        let Some(answer) = web.send(Request::get(format!("{url}/{view}"))).await else {
            complete = false;
            continue;
        };
        if answer.status == 404 {
            continue;
        }
        let Some(html) = answer.ok() else {
            complete = false;
            continue;
        };
        let Some(data) = server_data(&html) else { continue };
        let read: Vec<Release> = rows(&data, "/sections")
            .iter()
            .flat_map(|s| rows(s, "/items"))
            .filter_map(|i| album(i, store, shelf == Shelf::AppearsOn))
            .collect();
        whole(shelves.shelf(shelf), distinct(read, |r| r.id.clone()));
        if data.get("nextIntent").is_some_and(Value::is_object) {
            short.insert(shelf);
        }
    }
    if !short.is_empty() && complete {
        let mut bodies = Vec::new();
        match lookup_body(lookup(url, false)).await {
            Some(first) => {
                let full = collections(&first) >= CAP;
                bodies.push(first);
                if full {
                    match lookup_body(lookup(url, true)).await {
                        Some(recent) => bodies.push(recent),
                        None => complete = false,
                    }
                }
            }
            None => complete = false,
        }
        from_lookup(&mut shelves, &short, artist_id, store, name, &bodies);
    }
    let (mut page, more) = parse_extras(&html, store);
    if more {
        let whole;
        (page.playlists, whole) = all_playlists(web, url, name, page.playlists).await;
        complete &= whole;
    }
    let dated = |id: &str| shelves.own().find(|r| r.id == id).cloned();
    for e in &mut page.essentials {
        e.year = e.year.or(dated(&e.id).and_then(|r| r.year));
    }
    if let Some(known) = page.latest.as_mut() {
        known.date = dated(&known.id).and_then(|r| r.date);
    }
    page.bio.url = Some(url.to_owned());
    page.artist = Some(format!("{store}/{artist_id}"));
    Some(Page { shelves, complete, ..page })
}

fn collections(body: &str) -> usize {
    parse(body).map_or(0, |v| rows(&v, "/results").iter().filter(|r| is_collection(r)).count())
}

fn is_collection(r: &Value) -> bool {
    text(r, "/wrapperType").as_deref() == Some("collection")
}

fn title_key(title: &str) -> String {
    let live = if is_live(title) { LIVE_MARKER } else { "" };
    album_key(&display_title(title)) + live
}

/// Fill the shelves Apple cut short (`short`) with what the lookup lists, each on its own shelf.
fn from_lookup(
    out: &mut Shelves,
    short: &BTreeSet<Shelf>,
    artist_id: &str,
    store: &str,
    name: &str,
    bodies: &[String],
) {
    let values: Vec<Value> = bodies.iter().filter_map(|b| parse(b)).collect();
    let results: Vec<&Value> = values.iter().flat_map(|v| rows(v, "/results")).collect();
    let name = results
        .iter()
        .find(|r| {
            text(r, "/wrapperType").as_deref() == Some("artist")
                && text(r, "/artistId").as_deref() == Some(artist_id)
        })
        .and_then(|r| text(r, "/artistName"))
        .unwrap_or_else(|| name.to_owned());
    let words = fold(&name);
    let mut ids: HashSet<String> = out.own().chain(&out.appears_on).map(|r| r.id.clone()).collect();
    let mut titles: HashSet<String> =
        out.own().chain(&out.appears_on).map(|r| title_key(&r.title)).collect();
    let mut added: Vec<(Shelf, Release)> = Vec::new();
    for r in results.into_iter().filter(|r| is_collection(r)) {
        let (Some(id), Some(title)) = (text(r, "/collectionId"), text(r, "/collectionName")) else {
            continue;
        };
        let id = format!("{APPLE}{store}:{id}");
        let key = title_key(&title);
        if ids.contains(&id) || plain_empty(&key) {
            continue;
        }
        let credit = text(r, "/artistName").unwrap_or_default();
        let own = text(r, "/artistId").as_deref() == Some(artist_id);
        let head = credit_head(&credit);
        let co_primary = !words.is_empty()
            && (credit_names(head).contains(&words) || has_words(&fold(head), &words));
        let sure = is_compilation_title(&title, &name);
        let shelf = if !own && !co_primary {
            Shelf::AppearsOn
        } else if is_ep_or_single(&title) {
            Shelf::Singles
        } else if is_live(&title) {
            Shelf::Live
        } else if sure || !short.contains(&Shelf::Albums) {
            Shelf::Compilations
        } else if short.contains(&Shelf::Compilations) && looks_like_compilation(&title) {
            Shelf::Compilations
        } else {
            Shelf::Albums
        };
        let fits = short.contains(&shelf) || (shelf == Shelf::Compilations && sure);
        if !fits || !titles.insert(key) {
            continue;
        }
        ids.insert(id.clone());
        let date = text(r, "/releaseDate");
        let mut release = Release::new(id, &title, date.as_deref().and_then(year));
        release.date = date;
        release.artwork = crate::itunes::artwork(r);
        if shelf == Shelf::AppearsOn {
            release.credit = Some(credit).filter(|c| !c.is_empty());
        }
        added.push((shelf, release));
    }
    added.sort_by(|a, b| b.1.date.cmp(&a.1.date));
    for (shelf, release) in added {
        out.shelf(shelf).push(release);
    }
}

fn plain_empty(key: &str) -> bool {
    key.is_empty() || key.starts_with('|')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shelf_apple_cuts_short_is_finished_from_the_lookup() {
        let mut out = Shelves::default();
        out.albums.push(Release::new("ap:us:1".into(), "Known", Some(2020)));
        let row = |id: u32, title: &str, artist: u32, credit: &str| {
            serde_json::json!({"wrapperType": "collection", "collectionId": id, "collectionName": title,
                "artistId": artist, "artistName": credit, "releaseDate": "2019-01-01T00:00:00Z"})
        };
        let body = serde_json::json!({"results": [
            {"wrapperType": "artist", "artistId": 7, "artistName": "Funky"},
            row(1, "Known", 7, "Funky"),
            row(2, "Old Album", 7, "Funky"),
            row(3, "A Song - Single", 7, "Funky"),
            row(4, "Grandes Éxitos", 7, "Funky"),
            row(5, "Theirs", 9, "Somebody feat. Funky"),
        ]})
        .to_string();
        let short = BTreeSet::from([Shelf::Albums]);
        from_lookup(&mut out, &short, "7", "us", "Funky", &[body]);
        let titles = |l: &[Release]| l.iter().map(|r| r.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&out.albums), ["Known", "Old Album"]);
        assert_eq!(titles(&out.compilations), ["Grandes Éxitos"]);
        assert!(out.singles.is_empty() && out.appears_on.is_empty());
    }

    #[test]
    fn a_playlist_is_the_artists_only_when_its_title_starts_with_their_name() {
        for yes in ["Selena Essentials", "Selena: Deep Cuts", "Selena’s Set List", "Selena"] {
            assert!(leads_with(yes, "selena"), "{yes}");
        }
        for no in ["Selena Gomez Essentials", "Selenas Essentials", "Para Selena"] {
            assert!(!leads_with(no, "selena"), "{no}");
        }
    }

    #[test]
    fn a_page_address_gives_its_store_and_artist() {
        assert_eq!(ids("https://music.apple.com/hn/artist/x/123"), ("hn", "123"));
    }

    #[test]
    fn the_rest_of_an_artists_page_is_read() {
        let album = |id: &str, title: &str| {
            serde_json::json!({ "contentDescriptor": { "kind": "album",
                "identifiers": { "storeAdamID": id } }, "titleLinks": [{ "title": title }] })
        };
        let mut essential = album("5", "Look Up Child");
        essential["subtitle"] = "Her best.".into();
        let mut pinned = album("9", "");
        pinned["detailText"] =
            serde_json::json!({ "headline": "30 oct 2026", "title": "Navidad - Single" });
        let section =
            |marker: &str, items: Value| serde_json::json!({ "id": marker, "items": items });
        let data = serde_json::json!({ "data": [{ "data": { "sections": [
            section("artist-ArtistDetailHeader-1", serde_json::json!([{ "bio": "Una cantante." }])),
            section("x.marker.shelfgroup.1", serde_json::json!([
                { "id": "y.marker.selective.LatestReleaseFallback", "featuredContent": pinned },
                { "tracks": [{ "title": "You Say" }] },
            ])),
            section("x.marker.Essentials-1", serde_json::json!([{ "horizontalLockup": essential }])),
            section("x.marker.MusicVideos-1", serde_json::json!([{ "titleLinks": [{ "title": "Rescue" }] }])),
            section("x.marker.SimilarArtists-1", serde_json::json!([{ "title": "Mandisa" }])),
        ] } }] });
        let html = format!(
            r#"<html dir="ltr" lang="es-MX"><script type="application/json" id="serialized-server-data">{data}</script>"#
        );
        let (page, more) = parse_extras(&html, "us");
        assert!(!more);
        assert_eq!(page.bio.bio, Some(("Una cantante.".into(), "es-MX".into())));
        let latest = page.latest.unwrap();
        assert_eq!((latest.id.as_str(), latest.year), ("ap:us:9", Some(2026)));
        assert_eq!(page.essentials[0].id, "ap:us:5");
        assert_eq!(page.essentials[0].note.as_deref(), Some("Her best."));
        assert_eq!((page.videos[0].as_str(), page.similar[0].as_str()), ("Rescue", "Mandisa"));
        assert_eq!(page.top_songs, ["You Say"]);
    }

    #[test]
    fn the_sites_search_names_the_artists_pages() {
        let artist = |name: &str, id: &str| {
            serde_json::json!({ "title": name, "contentDescriptor": {
                "kind": "artist", "url": format!("https://music.apple.com/us/artist/x/{id}")
            } })
        };
        let data = serde_json::json!({ "data": [{ "data": { "sections": [
            { "items": [artist("Prince", "1"), artist("Prince Royce", "2")] },
            { "items": [artist("PRINCE", "1"), artist("Prince", "3")] },
        ] } }] });
        let html = format!(r#"<script id="serialized-server-data">{data}</script>"#);
        let want = ["1", "3"].map(|id| format!("https://music.apple.com/us/artist/x/{id}"));
        assert_eq!(searched_artists(&html, "Prince").unwrap(), want);
        assert_eq!(searched_artists("<html>", "Prince"), None);
    }
}
