//! An artist's own page on music.apple.com: albums, singles, live albums, compilations, and the
//! records of others they appear on, each shelf read whole.

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::itunes::{parse, CAP};
use crate::release::{distinct, rows, text, year, Release, APPLE};
use crate::titles::{
    album_key, credit_head, credit_names, display_title, fold, has_words, is_compilation_title,
    is_ep_or_single, is_live, looks_like_compilation, LIVE_MARKER,
};
use crate::web::{Request, Web};

const SITE: &str = "https://music.apple.com/";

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
    pub shelves: Shelves,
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
pub async fn page<W, F, Fut>(web: &W, url: &str, name: &str, lookup_body: F) -> Option<Page>
where
    W: Web,
    F: Fn(Request) -> Fut,
    Fut: std::future::Future<Output = Option<String>>,
{
    let (store, artist_id) = ids(url);
    let answer = web.send(Request::get(url)).await?;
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
    Some(Page { shelves, complete })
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
    fn a_page_address_gives_its_store_and_artist() {
        assert_eq!(ids("https://music.apple.com/hn/artist/x/123"), ("hn", "123"));
    }
}
