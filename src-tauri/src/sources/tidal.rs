//! Tidal, through its Open API v2 with the user's own sign-in (OAuth with PKCE, no client secret).
//! Read-only scopes. The token is held for one read and never written down.
//!
//! The API speaks JSON:API: a page's `data` is the ordered list of ids, and the songs, artists and
//! albums themselves come in `included`, only when the `include` names them all the way down.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Url};

use super::{array, library, list, progress, retry_after, text, Seen, TIMEOUT};
use crate::http;
use crate::spotify::{Library, ListKind, SourceTrack};

const LABEL: &str = "import-tidal";
const API: &str = "https://openapi.tidal.com/v2";
const AUTHORIZE: &str = "https://login.tidal.com/authorize";
const TOKEN: &str = "https://auth.tidal.com/v1/oauth2/token";
const SCOPES: &str = "user.read collection.read playlists.read";
/// Registered with the client id, shared with Aura for Android. The window catches it before
/// anything tries to open it, so no program has to answer to the scheme here.
const REDIRECT: &str = "echomusic://tidal-callback";
const REDIRECT_SCHEME: &str = "echomusic";
/// Public by design: PKCE exists so that an app has no secret to ship.
const CLIENT_ID: &str = match option_env!("AURA_TIDAL_CLIENT_ID") {
    Some(id) => id,
    None => "nNgez049R98ji742",
};
const PAGE: usize = 100;

fn random_url_safe(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

fn authorize_url(verifier: &str, state: &str) -> Url {
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    Url::parse_with_params(
        AUTHORIZE,
        [
            ("response_type", "code"),
            ("client_id", CLIENT_ID),
            ("redirect_uri", REDIRECT),
            ("scope", SCOPES),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
            ("state", state),
        ],
    )
    .expect("a constant URL")
}

/// The code Tidal sent back, if this is the answer to our own request.
fn code_from(url: &Url, state: &str) -> Result<String, String> {
    let get = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    if get("state").as_deref() != Some(state) {
        return Err("signin".into());
    }
    match get("code").filter(|c| !c.is_empty()) {
        Some(code) => Ok(code),
        None if get("error").as_deref() == Some("access_denied") => Err("cancelled".into()),
        None => Err("signin".into()),
    }
}

struct Session {
    token: String,
    /// For the deployments that answer `me` with a 404.
    user: Option<String>,
    country: String,
}

pub async fn read(app: &AppHandle, title: String) -> Result<Library, String> {
    let (verifier, state) = (random_url_safe(64), random_url_safe(16));
    let url = authorize_url(&verifier, &state);
    let mut events = super::open_window(app, LABEL, title, url, REDIRECT_SCHEME).await?;
    let code = loop {
        match events.recv().await {
            Some(Seen::Callback(url)) => break code_from(&url, &state),
            Some(Seen::Loaded(_)) => {}
            Some(Seen::Closed) | None => break Err("cancelled".into()),
        }
    };
    super::close_window(app, LABEL);
    let session = exchange(&code?, &verifier).await?;
    read_library(app, &session).await
}

async fn exchange(code: &str, verifier: &str) -> Result<Session, String> {
    let body = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("client_id", CLIENT_ID),
        ("redirect_uri", REDIRECT),
        ("code_verifier", verifier),
    ]
    .map(|(k, v)| format!("{k}={}", urlencoding::encode(v)))
    .join("&");
    let res = http::client()
        .post(TOKEN)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|_| "offline")?;
    if !res.status().is_success() {
        tracing::warn!(status = res.status().as_u16(), "import: Tidal refused the sign-in");
        return Err("signin".into());
    }
    let v: Value = res.json().await.map_err(|_| "service_changed")?;
    let token = text(&v, "access_token").ok_or("service_changed")?.to_owned();
    let user = v
        .get("user_id")
        .map(|u| u.as_str().map_or_else(|| u.to_string(), str::to_owned))
        .filter(|u| !u.is_empty() && u.bytes().all(|b| b.is_ascii_digit()));
    let mut session = Session { token, user, country: "US".into() };
    // The catalogue differs by country, and the account knows its own.
    if let Ok(me) = get(&session, &format!("{API}/users/me")).await {
        if let Some(c) = me.pointer("/data/attributes/country").and_then(Value::as_str) {
            if c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphabetic()) {
                session.country = c.to_uppercase();
            }
        }
        if session.user.is_none() {
            session.user = me.pointer("/data/id").and_then(Value::as_str).map(str::to_owned);
        }
    }
    Ok(session)
}

async fn read_library(app: &AppHandle, s: &Session) -> Result<Library, String> {
    let playlists = collection(s, "playlists", "playlists").await?;
    let liked =
        missing_is_empty(collection(s, "tracks", "tracks,tracks.artists,tracks.albums").await)?;
    let albums = missing_is_empty(collection(s, "albums", "albums").await)?;
    let mut lists = vec![list(ListKind::Liked, String::new(), None, songs(&liked, None))];
    let playlists: Vec<&Value> = playlists.iter().flat_map(|p| resources(p, "playlists")).collect();
    let albums: Vec<&Value> = albums.iter().flat_map(|p| resources(p, "albums")).collect();
    let total = 1 + albums.len() + playlists.len();
    let mut done = 1;

    let mut saved = Vec::new();
    for album in &albums {
        progress(Some(app), done, total);
        done += 1;
        let Some(id) = text(album, "id") else { continue };
        let url = format!("{API}/albums/{}/relationships/items", urlencoding::encode(id));
        // One album gone from the catalogue doesn't sink the other two hundred.
        let rows = missing_is_empty(pages(s, &url, "items,items.artists").await)?;
        saved.extend(songs(&rows, attribute(album, "title")));
    }
    lists.push(list(ListKind::Albums, String::new(), None, saved));

    for p in &playlists {
        progress(Some(app), done, total);
        done += 1;
        let Some(id) = text(p, "id") else { continue };
        let url = format!("{API}/playlists/{}/relationships/items", urlencoding::encode(id));
        let rows = missing_is_empty(pages(s, &url, "items,items.artists,items.albums").await)?;
        let name = attribute(p, "name").unwrap_or("Tidal").to_owned();
        lists.push(list(ListKind::Playlist, name, None, songs(&rows, None)));
    }
    library(lists)
}

fn missing_is_empty(pages: Result<Vec<Value>, String>) -> Result<Vec<Value>, String> {
    match pages {
        Err(e) if e == "private" => Ok(Vec::new()),
        other => other,
    }
}

async fn collection(s: &Session, what: &str, include: &str) -> Result<Vec<Value>, String> {
    let url = |who: &str| format!("{API}/userCollections/{who}/relationships/{what}");
    match (pages(s, &url("me"), include).await, &s.user) {
        (Err(e), Some(user)) if e == "private" => pages(s, &url(user), include).await,
        (other, _) => other,
    }
}

async fn pages(s: &Session, url: &str, include: &str) -> Result<Vec<Value>, String> {
    let mut next =
        Some(format!("{url}?countryCode={}&include={include}&page%5Blimit%5D={PAGE}", s.country));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    while let Some(url) = next {
        // A cursor that comes round again would never end.
        if !seen.insert(url.clone()) {
            break;
        }
        let page = get(s, &url).await?;
        next = next_page(&page, &url, include);
        out.push(page);
    }
    Ok(out)
}

/// `links.next` as an address to fetch. It comes absolute, from the root or as a bare query, and it
/// may drop our `include`, without which every page after the first arrives with no songs in it.
/// The token goes with the request, so nothing but the API itself is followed.
fn next_page(page: &Value, current: &str, include: &str) -> Option<String> {
    let next = page.pointer("/links/next")?.as_str()?;
    let absolute = if next.starts_with('/') {
        // From the root of the host or of the API, both have been seen.
        format!("{API}{}", next.strip_prefix("/v2").unwrap_or(next))
    } else if next.starts_with('?') {
        format!("{}{next}", current.split('?').next()?)
    } else {
        next.to_owned()
    };
    let mut url = Url::parse(&absolute).ok()?;
    if !url.as_str().starts_with(&format!("{API}/")) {
        return None;
    }
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| k != "include")
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
    url.query_pairs_mut().clear().extend_pairs(kept).append_pair("include", include);
    Some(url.into())
}

async fn get(s: &Session, url: &str) -> Result<Value, String> {
    for attempt in 0..5u32 {
        let res = http::client()
            .get(url)
            .bearer_auth(&s.token)
            .header("accept", "application/vnd.api+json")
            .timeout(TIMEOUT)
            .send()
            .await;
        let wait = match res {
            Ok(res) => match res.status().as_u16() {
                200..=299 => return res.json().await.map_err(|_| "service_changed".into()),
                401 | 403 => return Err("signin".into()),
                404 => return Err("private".into()),
                429 => retry_after(&res).unwrap_or(Duration::from_secs(2 << attempt)),
                500.. => Duration::from_secs(1 << attempt),
                _ => return Err("service_changed".into()),
            },
            Err(_) if attempt < 2 => Duration::from_secs(1 << attempt),
            Err(_) => return Err("offline".into()),
        };
        tokio::time::sleep(wait).await;
    }
    Err("slow_down".into())
}

fn attribute<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node.get("attributes").and_then(|a| text(a, key))
}

/// The page's resources of one type in the order `data` lists them; `included` has none.
fn resources<'a>(page: &'a Value, kind: &str) -> Vec<&'a Value> {
    let is = |n: &&Value| text(n, "type") == Some(kind);
    let included: Vec<&Value> = array(page, "included").iter().filter(is).collect();
    let order: Vec<&Value> = array(page, "data").iter().filter(is).collect();
    if order.is_empty() {
        return included;
    }
    let by_id: HashMap<&str, &Value> =
        included.iter().filter_map(|n| Some((text(n, "id")?, *n))).collect();
    order
        .into_iter()
        .filter_map(|n| {
            by_id.get(text(n, "id")?).copied().or(n.get("attributes").is_some().then_some(n))
        })
        .collect()
}

fn songs(pages: &[Value], album: Option<&str>) -> Vec<SourceTrack> {
    let mut out = Vec::new();
    for page in pages {
        // What a song links to: its artists' names and its album's title, by (type, id).
        let names: HashMap<(&str, &str), &str> = array(page, "included")
            .iter()
            .filter_map(|n| {
                let kind = text(n, "type")?;
                let key = if kind == "albums" { "title" } else { "name" };
                Some(((kind, text(n, "id")?), attribute(n, key)?))
            })
            .collect();
        for node in resources(page, "tracks") {
            let linked = |kind: &str| -> Vec<String> {
                node.pointer(&format!("/relationships/{kind}/data"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|l| names.get(&(kind, text(l, "id")?)).map(|n| (*n).to_owned()))
                    .collect()
            };
            // "Remix", "Live": Tidal keeps the version apart from the title.
            let title = attribute(node, "title").unwrap_or_default();
            let title = match attribute(node, "version") {
                Some(v) if !title.contains(v) => format!("{title} ({v})"),
                _ => title.to_owned(),
            };
            out.push(SourceTrack {
                id: text(node, "id").map(|id| format!("tidal:{id}")),
                title,
                artists: linked("artists"),
                album: album.map(str::to_owned).or_else(|| linked("albums").into_iter().next()),
                duration_ms: attribute(node, "duration").and_then(iso_duration),
                explicit: node.pointer("/attributes/explicit").and_then(Value::as_bool),
            });
        }
    }
    out
}

/// "PT1H3M21S" in milliseconds.
fn iso_duration(s: &str) -> Option<u64> {
    let (mut total, mut number) = (0.0, String::new());
    for c in s.strip_prefix("PT")?.chars() {
        let unit = match c {
            '0'..='9' | '.' => {
                number.push(c);
                continue;
            }
            'H' => 3600.0,
            'M' => 60.0,
            'S' => 1.0,
            _ => return None,
        };
        total += number.parse::<f64>().ok()? * unit;
        number.clear();
    }
    Some((total * 1000.0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_answer_to_our_own_request_counts() {
        let url = |q: &str| Url::parse(&format!("{REDIRECT}?{q}")).unwrap();
        assert_eq!(code_from(&url("code=abc&state=s1"), "s1").unwrap(), "abc");
        assert!(code_from(&url("code=abc&state=other"), "s1").is_err());
        assert!(code_from(&url("code=abc"), "s1").is_err());
        assert_eq!(code_from(&url("error=access_denied&state=s1"), "s1").unwrap_err(), "cancelled");
        let auth = authorize_url("verifier", "s1");
        assert!(auth.as_str().contains("code_challenge_method=S256"));
        assert!(!auth.as_str().contains("verifier"), "the verifier stays here");
    }

    #[test]
    fn songs_in_list_order_with_their_artists() {
        let page = json!({
            "data": [{"type": "tracks", "id": "2"}, {"type": "videos", "id": "9"}, {"type": "tracks", "id": "1"}],
            "included": [
                {"type": "tracks", "id": "1", "attributes": {"title": "One", "duration": "PT3M21S", "explicit": true},
                 "relationships": {"artists": {"data": [{"type": "artists", "id": "b"}, {"type": "artists", "id": "a"}]},
                                   "albums": {"data": [{"type": "albums", "id": "x"}]}}},
                {"type": "tracks", "id": "2", "attributes": {"title": "Two", "version": "Live"}},
                {"type": "artists", "id": "a", "attributes": {"name": "Ana"}},
                {"type": "artists", "id": "b", "attributes": {"name": "Beto"}},
                {"type": "albums", "id": "x", "attributes": {"title": "Album"}}
            ]
        });
        let s = songs(&[page], None);
        assert_eq!(s.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Two (Live)", "One"]);
        assert_eq!(s[1].artists, ["Beto", "Ana"]);
        assert_eq!(s[1].album.as_deref(), Some("Album"));
        assert_eq!((s[1].duration_ms, s[1].explicit), (Some(201_000), Some(true)));
    }

    #[test]
    fn the_next_page_keeps_the_include_and_stays_on_tidal() {
        let at = format!("{API}/playlists/x/relationships/items?include=items");
        let next = |n: &str| next_page(&json!({"links": {"next": n}}), &at, "items,items.artists");
        for n in [
            "/playlists/x/relationships/items?page%5Bcursor%5D=c&include=items",
            "/v2/playlists/x/relationships/items?page%5Bcursor%5D=c",
            "?page%5Bcursor%5D=c",
            "https://openapi.tidal.com/v2/playlists/x/relationships/items?page%5Bcursor%5D=c",
        ] {
            assert_eq!(
                next(n).as_deref(),
                Some("https://openapi.tidal.com/v2/playlists/x/relationships/items?page%5Bcursor%5D=c&include=items%2Citems.artists"),
                "{n}"
            );
        }
        assert_eq!(next("https://evil.example/v2/x"), None);
        assert_eq!(next("https://openapi.tidal.com.evil.example/v2/x"), None);
        assert_eq!(next_page(&json!({}), &at, "items"), None);
    }

    #[test]
    fn durations() {
        assert_eq!(iso_duration("PT1H3M21S"), Some(3_801_000));
        assert_eq!(iso_duration("PT45S"), Some(45_000));
        assert_eq!(iso_duration("3:21"), None);
    }
}
