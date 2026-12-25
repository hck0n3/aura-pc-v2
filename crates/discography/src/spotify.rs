//! Spotify's discography of an artist and the records of others they appear on, read with the
//! anonymous token its own embed player uses.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::itunes::{parse, CAP};
use crate::release::{distinct, number, rows, text, Release, Track, SPOTIFY};
use crate::titles::{fold, ReleaseKind};
use crate::web::{Request, Web};

const PATHFINDER: &str = "https://api-partner.spotify.com/pathfinder/v2/query";
const EMBED: &str = "https://open.spotify.com/embed/";
/// Any page of theirs carries a token; an artist's is small and does not go away.
const TOKEN_PAGE: &str = "artist/4q3ewBCX7sLwd24euuV69X";
const PAGE: usize = 50;
const LIST_PAGE: usize = 100;
/// ponytail: a playlist is read this far; no artist list comes near it.
const MAX_LIST: usize = 1_000;
const INCLUDED_IN: usize = 10;

const SEARCH: (&str, &str) =
    ("searchDesktop", "4801118d4a100f756e833d33984436a3899cff359c532f8fd3aaf174b60b3b49");
const OVERVIEW: (&str, &str) =
    ("queryArtistOverview", "5b9e64f43843fa3a9b6a98543600299b0a2cbbbccfdcdcef2402eb9c1017ca4c");
const APPEARS_ON: (&str, &str) =
    ("queryArtistAppearsOn", "9a4bb7a20d6720fe52d7b47bc001cfa91940ddf5e7113761460b4a288d18a4c1");
const PLAYLIST: (&str, &str) =
    ("fetchPlaylist", "346811f856fb0b7e4f6c59f8ebea78dd081c6e2fb01b77c954b26259d5fc6763");
const DISCOGRAPHY: (&str, &str) = (
    "queryArtistDiscographyAll",
    "5e07d323febb57b4a56a42abbf781490e58764aa45feb6e3dc0591564fc56599",
);

static NEXT_DATA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<script[^>]*id="__NEXT_DATA__"[^>]*>(.*?)</script>"#).expect("a constant")
});

/// What Spotify has of an artist. `complete` is false when a page of it did not come.
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub releases: Vec<Release>,
    pub appears_on: Vec<Release>,
    pub top_tracks: Vec<Track>,
    /// "This Is …", which Spotify makes of an artist.
    pub this_is: Option<Release>,
    /// Playlists that include the artist.
    pub included_in: Vec<Release>,
    /// What it says of the artist, as HTML.
    pub biography: Option<String>,
    /// The names of the artists it calls similar.
    pub similar: Vec<String>,
    pub monthly_listeners: Option<u64>,
    pub complete: bool,
}

/// The anonymous token, read once and again when Spotify stops taking it.
#[derive(Default)]
pub struct Token(Mutex<Option<String>>);

impl Token {
    async fn get(&self, web: &impl Web, stale: Option<&str>) -> Option<String> {
        let mut held = self.0.lock().await;
        if held.is_none() || held.as_deref() == stale {
            *held = text(&embed(web, TOKEN_PAGE).await?, "/settings/session/accessToken");
        }
        held.clone()
    }
}

/// The state an embed page boots from.
async fn embed(web: &impl Web, path: &str) -> Option<Value> {
    let html = web.send(Request::get(format!("{EMBED}{path}"))).await?.ok()?;
    parse(NEXT_DATA.captures(&html)?.get(1)?.as_str())?.pointer("/props/pageProps/state").cloned()
}

/// `Err(status)` when it is refused, 0 when nothing answered.
async fn query(
    web: &impl Web,
    token: &Token,
    (name, hash): (&str, &str),
    variables: Value,
) -> Result<Value, u16> {
    let body = json!({
        "operationName": name,
        "variables": variables,
        "extensions": { "persistedQuery": { "version": 1, "sha256Hash": hash } },
    })
    .to_string();
    let mut stale: Option<String> = None;
    loop {
        let bearer = token.get(web, stale.as_deref()).await.ok_or(0u16)?;
        let answer = web
            .send(Request {
                url: PATHFINDER.to_owned(),
                headers: vec![
                    ("Authorization", format!("Bearer {bearer}")),
                    ("app-platform", "WebPlayer".to_owned()),
                ],
                body: Some(body.clone()),
            })
            .await
            .ok_or(0u16)?;
        if answer.status == 401 && stale.is_none() {
            stale = Some(bearer);
            continue;
        }
        let status = answer.status;
        return answer.ok().as_deref().and_then(parse).ok_or(status);
    }
}

/// `None` when Spotify did not answer; empty when it has no artist of exactly this name.
pub async fn info(web: &impl Web, token: &Token, artist: &str) -> Option<Info> {
    let vars = json!({
        "searchTerm": artist, "offset": 0, "limit": 5, "numberOfTopResults": 5,
        "includeAudiobooks": false, "includeArtistHasConcertsField": false,
        "includePreReleases": false, "includeLocalConcertsField": false, "includeAuthors": false,
    });
    let found = query(web, token, SEARCH, vars).await.ok()?;
    let wanted = fold(artist);
    let uri = rows(&found, "/data/searchV2/artists/items").iter().find_map(|r| {
        let name = text(r, "/data/profile/name")?;
        (!wanted.is_empty() && fold(&name) == wanted).then(|| text(r, "/data/uri")).flatten()
    });
    let Some(uri) = uri else { return Some(Info { complete: true, ..Info::default() }) };
    let overview = query(web, token, OVERVIEW, json!({ "uri": &uri, "locale": "" })).await.ok()?;
    let union = overview.pointer("/data/artistUnion")?;
    let (releases, whole) = pages(
        web,
        token,
        DISCOGRAPHY,
        json!({ "uri": &uri, "order": "DATE_DESC" }),
        "/data/artistUnion/discography/all",
        |item| rows(item, "/releases/items").first().and_then(release),
        preview(union),
    )
    .await;
    let (appears_on, whole_guests) = pages(
        web,
        token,
        APPEARS_ON,
        json!({ "uri": &uri }),
        "/data/artistUnion/relatedContent/appearsOn",
        guest,
        rows(union, "/relatedContent/appearsOn/items").iter().filter_map(guest).collect(),
    )
    .await;
    let (this_is, included_in) = playlists(union, artist);
    let top_tracks = rows(union, "/discography/topTracks/items")
        .iter()
        .filter_map(|i| track(i.get("track")?))
        .collect();
    Some(Info {
        releases,
        appears_on,
        top_tracks,
        this_is,
        included_in,
        biography: text(union, "/profile/biography/text"),
        similar: rows(union, "/relatedContent/relatedArtists/items")
            .iter()
            .filter_map(|a| text(a, "/profile/name"))
            .collect(),
        monthly_listeners: number(union, "/stats/monthlyListeners").filter(|n| *n > 0),
        complete: whole && whole_guests,
    })
}

fn track(node: &Value) -> Option<Track> {
    Some(Track {
        title: text(node, "/name")?,
        artists: rows(node, "/artists/items")
            .iter()
            .filter_map(|a| text(a, "/profile/name"))
            .collect(),
        ms: number(node, "/duration/totalMilliseconds")
            .or_else(|| number(node, "/trackDuration/totalMilliseconds"))
            .filter(|ms| *ms > 0),
    })
}

/// Spotify's own "This Is <artist>" (never a user's copy of it), and the other playlists.
fn playlists(union: &Value, artist: &str) -> (Option<Release>, Vec<Release>) {
    let related = |k: &str| rows(union, &format!("/relatedContent/{k}/items"));
    let all = related("featuringV2").iter().chain(related("discoveredOnV2")).filter_map(|i| {
        let node =
            i.get("data").filter(|d| text(d, "/__typename").as_deref() == Some("Playlist"))?;
        let uri = text(node, "/uri")?;
        let id = uri.rsplit(':').next()?;
        let mut r = Release::new(format!("{SPOTIFY}{id}"), &text(node, "/name")?, None);
        r.credit = text(node, "/ownerV2/data/name");
        r.artwork = rows(node, "/images/items/0/sources")
            .iter()
            .max_by_key(|s| number(s, "/width").unwrap_or(0))
            .and_then(|s| text(s, "/url"));
        Some(r)
    });
    let mut all = distinct(all.collect(), |r: &Release| r.id.clone());
    let wanted = fold(&format!("This Is {artist}"));
    let at = all.iter().position(|r| {
        fold(&r.title) == wanted
            && r.credit.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("spotify"))
    });
    let this_is = at.map(|n| all.remove(n));
    all.truncate(INCLUDED_IN);
    (this_is, all)
}

/// Every track of a playlist; off its embed page, which has the first hundred, when Spotify
/// refuses the query.
pub async fn playlist_tracks(web: &impl Web, token: &Token, id: &str) -> Option<Vec<Track>> {
    let mut out = Vec::new();
    for offset in (0..MAX_LIST).step_by(LIST_PAGE) {
        let vars = json!({
            "uri": format!("spotify:playlist:{id}"), "offset": offset, "limit": LIST_PAGE,
            "enableWatchFeedEntrypoint": false,
        });
        let Ok(page) = query(web, token, PLAYLIST, vars).await else { break };
        let content = "/data/playlistV2/content";
        let items = rows(&page, &format!("{content}/items"));
        out.extend(items.iter().filter_map(|i| track(i.pointer("/itemV2/data")?)));
        let total = number(&page, &format!("{content}/totalCount")).unwrap_or(0);
        if items.is_empty() || (offset + LIST_PAGE) as u64 >= total {
            break;
        }
    }
    if out.is_empty() {
        return embed_tracks(web, "playlist", id).await;
    }
    Some(out)
}

/// Every page of a list, and whether they all came. A list Spotify refuses to page at all (412) is
/// as whole as the overview's preview of it.
async fn pages(
    web: &impl Web,
    token: &Token,
    op: (&str, &str),
    mut vars: Value,
    list: &str,
    read: impl Fn(&Value) -> Option<Release>,
    preview: Vec<Release>,
) -> (Vec<Release>, bool) {
    let mut out = Vec::new();
    let mut complete = true;
    for offset in (0..CAP).step_by(PAGE) {
        vars["offset"] = json!(offset);
        vars["limit"] = json!(PAGE);
        let page = match query(web, token, op, vars.clone()).await {
            Ok(page) => page,
            Err(status) => {
                complete = offset == 0 && status == 412;
                break;
            }
        };
        let items = rows(&page, &format!("{list}/items"));
        if items.is_empty() {
            break;
        }
        out.extend(items.iter().filter_map(&read));
        let total = number(&page, &format!("{list}/totalCount")).unwrap_or(u64::MAX);
        if (offset + PAGE) as u64 >= total {
            break;
        }
    }
    out.extend(preview);
    let mut out = distinct(out, |r: &Release| r.id.clone());
    out.truncate(CAP);
    (out, complete)
}

fn preview(union: &Value) -> Vec<Release> {
    let groups = [
        ("albums", Some(ReleaseKind::Album)),
        ("singles", Some(ReleaseKind::Single)),
        ("compilations", Some(ReleaseKind::Compilation)),
        ("popularReleasesAlbums", None),
    ];
    let mut out = Vec::new();
    for (group, kind) in groups {
        for item in rows(union, &format!("/discography/{group}/items")) {
            let nested = rows(item, "/releases/items");
            let nodes = if nested.is_empty() { std::slice::from_ref(item) } else { nested };
            out.extend(nodes.iter().filter_map(release).map(|mut r| {
                r.kind = r.kind.or(kind);
                r
            }));
        }
    }
    out
}

fn release(node: &Value) -> Option<Release> {
    let id = text(node, "/uri")
        .and_then(|u| u.rsplit(':').next().map(str::to_owned))
        .or_else(|| text(node, "/id"))?;
    let year = number(node, "/date/year").map(|y| y as i32);
    let mut r = Release::new(format!("{SPOTIFY}{id}"), &text(node, "/name")?, year);
    if text(node, "/date/precision").as_deref() == Some("DAY") {
        r.date = text(node, "/date/isoString")
            .and_then(|d| d.get(..10).map(str::to_owned))
            .or_else(|| {
                let part = |p| number(node, p);
                Some(format!("{:04}-{:02}-{:02}", year?, part("/date/month")?, part("/date/day")?))
            });
    }
    r.artwork = rows(node, "/coverArt/sources")
        .iter()
        .max_by_key(|s| number(s, "/width").unwrap_or(0))
        .and_then(|s| text(s, "/url"));
    r.kind = match text(node, "/type").as_deref() {
        Some("ALBUM") => Some(ReleaseKind::Album),
        Some("EP") => Some(ReleaseKind::Ep),
        Some("SINGLE") => Some(ReleaseKind::Single),
        Some("COMPILATION") => Some(ReleaseKind::Compilation),
        _ => None,
    };
    Some(r)
}

fn guest(item: &Value) -> Option<Release> {
    let node = rows(item, "/releases/items").first()?;
    let mut r = release(node)?;
    let artists: Vec<String> =
        rows(node, "/artists/items").iter().filter_map(|a| text(a, "/profile/name")).collect();
    r.credit = Some(artists.join(", ")).filter(|c| !c.is_empty());
    r.lead = Some(artists);
    Some(r)
}

/// A release's tracks, off its embed page.
pub async fn tracks(web: &impl Web, id: &str) -> Option<Vec<Track>> {
    embed_tracks(web, "album", id).await
}

async fn embed_tracks(web: &impl Web, kind: &str, id: &str) -> Option<Vec<Track>> {
    let state = embed(web, &format!("{kind}/{}", urlencoding::encode(id))).await?;
    Some(
        rows(&state, "/data/entity/trackList")
            .iter()
            .filter_map(|r| {
                Some(Track {
                    title: text(r, "/title")?,
                    artists: text(r, "/subtitle").into_iter().collect(),
                    ms: number(r, "/duration").filter(|ms| *ms > 0),
                })
            })
            .collect(),
    )
}
