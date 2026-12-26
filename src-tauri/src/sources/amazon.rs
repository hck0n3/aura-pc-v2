//! Amazon Music, through the web player's own private endpoints: there is no public API to ask.
//!
//! Adapted from ahnafnafee/songmirror@e5bad7a (MIT), by way of Aura for Android: the read side of
//! `songmirror/amazon_music_web.py` and `songmirror/engine/targets/amazon_music.py`. Nothing that
//! creates or changes anything on Amazon was ported.
//!
//! Copyright (c) 2026 Ahnaf An Nafee
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this software
//! and associated documentation files (the "Software"), to deal in the Software without
//! restriction, including without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all copies or
//! substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
//! BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
//! NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
//! DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//!
//! How it goes: the user signs in at `music.amazon.<their store>` in a private window. Of its
//! cookies only the ones that renew the session are read, and they only ever go back to that same
//! host, which answers with a short-lived token. The lists are asked for with the token alone. It
//! is all forgotten when the read ends.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use tauri::webview::cookie::Cookie;
use tauri::{AppHandle, Manager, Url};

use super::{array, id, library, list, progress, retry_after, text, Seen, TIMEOUT};
use crate::db::now_secs;
use crate::spotify::{Library, ListKind, SourceTrack};

const LABEL: &str = "import-amazon";
const GRAPHQL: &str = "https://gql.music.amazon.dev";
/// Names the web player, the same for everyone who opens it. The user's part is the token.
const WEB_API_KEY: &str = "amzn1.application.e1dc16675f9f4c78b31927d5bfd5c229";
pub const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
const PAGE: usize = 100;
/// Renew a token with less than this left on it.
const MARGIN: i64 = 90;

/// The only hosts that may ever be sent the user's cookies.
pub const STORES: [&str; 15] = [
    "music.amazon.com",
    "music.amazon.co.uk",
    "music.amazon.de",
    "music.amazon.fr",
    "music.amazon.it",
    "music.amazon.es",
    "music.amazon.co.jp",
    "music.amazon.ca",
    "music.amazon.com.au",
    "music.amazon.com.br",
    "music.amazon.com.mx",
    "music.amazon.in",
    "music.amazon.ae",
    "music.amazon.sa",
    "music.amazon.eg",
];

fn store_of(url: &Url) -> Option<&'static str> {
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() {
        return None;
    }
    STORES.into_iter().find(|s| url.host_str() == Some(s))
}

// --- cookies -------------------------------------------------------------------------------------

const COMMON: [&str; 6] =
    ["am-token", "at-main-music", "sid", "session-id", "session-id-time", "session-token"];
const RETAIL: [&str; 6] = ["at-", "sess-at-", "sso-state-", "sst-", "ubid-", "x-"];

type Jar = BTreeMap<String, String>;

/// The account and session cookies the player renews its token with. Everything else Amazon sets
/// (cart, analytics, AWS) stays in the window.
fn renews(name: &str) -> bool {
    COMMON.contains(&name)
        || RETAIL.iter().any(|p| {
            name.strip_prefix(p).is_some_and(|rest| {
                rest.split('-').all(|part| {
                    !part.is_empty()
                        && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                })
            })
        })
}

/// The one domain a cookie may come from: the music host for its own, the store's for the rest.
fn cookie_domain<'a>(name: &str, store: &'a str) -> &'a str {
    if name == "at-main-music" {
        store
    } else {
        store.trim_start_matches("music.")
    }
}

/// Put one cookie in the jar if it belongs there; an expired or emptied one leaves it.
fn keep(jar: &mut Jar, cookie: &Cookie<'_>, store: &str) {
    let name = cookie.name().to_ascii_lowercase();
    let domain = cookie.domain().unwrap_or(store).trim_start_matches('.').to_ascii_lowercase();
    if !renews(&name) || domain != cookie_domain(&name, store) {
        return;
    }
    let value = cookie.value().trim().trim_matches('"');
    let expired = cookie.max_age().is_some_and(|a| a.whole_seconds() <= 0)
        || cookie.expires_datetime().is_some_and(|at| at.unix_timestamp() < now_secs());
    if expired || value.is_empty() || value.contains(['\r', '\n', ';']) {
        jar.remove(&name);
    } else {
        jar.insert(name, value.to_owned());
    }
}

fn signed_in(jar: &Jar) -> bool {
    jar.keys().any(|k| k.starts_with("at-"))
}

async fn window_cookies(app: &AppHandle, store: &'static str) -> Jar {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app2 = app.clone();
    // Both WebKit backends run the platform's loop while they wait for the store: main thread.
    let asked = app.run_on_main_thread(move || {
        let mut jar = Jar::new();
        let cookies = app2.get_webview_window(LABEL).and_then(|w| w.cookies().ok());
        for c in cookies.into_iter().flatten() {
            keep(&mut jar, &c, store);
        }
        let _ = tx.send(jar);
    });
    if asked.is_err() {
        return Jar::new();
    }
    rx.await.unwrap_or_default()
}

// --- the session ---------------------------------------------------------------------------------

struct Session {
    http: reqwest::Client,
    store: &'static str,
    jar: Jar,
    headers: BTreeMap<&'static str, String>,
    /// Unix seconds; 0 when Amazon didn't say.
    expires_at: i64,
}

/// A value from config.json, a string or a number alike.
fn value(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

/// What the lists are asked for with, and all that is sent there: never a cookie.
fn headers_from(config: &Value, access: &str) -> Result<BTreeMap<&'static str, String>, String> {
    let (Some(device), Some(kind)) = (value(config, "deviceId"), value(config, "deviceType"))
    else {
        return Err("service_changed".into());
    };
    let auth = json!({ "deviceId": device, "deviceType": kind, "access_token": access });
    let mut h = BTreeMap::from([
        ("authorization", format!("AmznMusic {}", STANDARD.encode(auth.to_string()))),
        ("x-api-key", WEB_API_KEY.to_owned()),
        ("device-id", device),
        ("device-type", kind),
    ]);
    for (header, keys) in [
        ("music-territory", &["musicTerritory"][..]),
        ("x-amzn-session-id", &["sessionId"]),
        ("x-amzn-client-app-version", &["version"]),
        ("accept-language", &["locale", "language"]),
    ] {
        if let Some(v) = keys.iter().find_map(|k| value(config, k)) {
            h.insert(header, v);
        }
    }
    if h.values().any(|v| v.contains(['\r', '\n'])) {
        return Err("service_changed".into());
    }
    Ok(h)
}

impl Session {
    fn new(store: &'static str, jar: Jar) -> Result<Self, String> {
        // Redirects off: following one would carry the cookies to a host nobody chose.
        let http = crate::http::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(DESKTOP_UA)
            .timeout(TIMEOUT)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { http, store, jar, headers: BTreeMap::new(), expires_at: 0 })
    }

    /// One call to the music host's own routes, taking in the cookies it rotates.
    async fn renewal(&mut self, method: reqwest::Method, path: &str) -> Result<Value, String> {
        let origin = format!("https://{}", self.store);
        let cookies: Vec<_> = self.jar.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let mut req = self
            .http
            .request(method.clone(), format!("{origin}{path}"))
            .header("accept", "*/*")
            .header("origin", &origin)
            .header("referer", format!("{origin}/"))
            .header("cookie", cookies.join("; "));
        if method == reqwest::Method::POST {
            req = req.header("content-length", "0");
        }
        let res = req.send().await.map_err(|_| "offline")?;
        for c in res.headers().get_all("set-cookie") {
            if let Some(c) = c.to_str().ok().and_then(|c| Cookie::parse(c.to_owned()).ok()) {
                keep(&mut self.jar, &c, self.store);
            }
        }
        match res.status().as_u16() {
            200..=299 => res.json().await.map_err(|_| "service_changed".into()),
            300..=399 | 400 | 401 | 403 => Err("signin".into()),
            _ => Err("offline".into()),
        }
    }

    /// Mint the token: config.json says which device this is, pandaToken hands out the access.
    async fn renew(&mut self) -> Result<(), String> {
        let config = self.renewal(reqwest::Method::POST, "/config.json?skipToken=false").await?;
        if value(&config, "deviceId").is_none() && value(&config, "redirectUrl").is_some() {
            return Err("signin".into());
        }
        let token = self.renewal(reqwest::Method::GET, "/pandaToken").await?;
        let either = |a: &str, b: &str| value(&token, a).or_else(|| value(&token, b));
        let access = either("accessToken", "access_token").ok_or("signin")?;
        self.headers = headers_from(&config, &access)?;
        let lasts = either("expiresIn", "expires_in").and_then(|s| s.parse::<f64>().ok());
        self.expires_at = lasts.filter(|s| *s > 0.0).map_or(0, |s| now_secs() + s as i64);
        Ok(())
    }

    async fn query(&mut self, name: &str, query: &str, vars: Value) -> Result<Value, String> {
        let mut renewed = false;
        if self.headers.is_empty()
            || (self.expires_at != 0 && self.expires_at <= now_secs() + MARGIN)
        {
            self.renew().await?;
            renewed = true;
        }
        let body = json!({ "operationName": name, "query": query, "variables": vars }).to_string();
        for attempt in 0..5u32 {
            let origin = format!("https://{}", self.store);
            let mut req = self
                .http
                .post(GRAPHQL)
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("origin", &origin)
                .header("referer", format!("{origin}/"))
                .body(body.clone());
            for (k, v) in &self.headers {
                req = req.header(*k, v);
            }
            let backoff = Duration::from_millis((1000 << attempt) + rand::random::<u64>() % 1500);
            let rejected = match req.send().await {
                Err(_) if attempt < 4 => {
                    tokio::time::sleep(backoff).await;
                    continue;
                }
                Err(_) => return Err("offline".into()),
                Ok(res) => match res.status().as_u16() {
                    200..=299 => {
                        let v: Value = res.json().await.map_err(|_| "service_changed")?;
                        match errors_of(&v) {
                            None => return Ok(v.get("data").cloned().unwrap_or_default()),
                            Some(auth) => auth,
                        }
                    }
                    401 | 403 => true,
                    429 => {
                        tokio::time::sleep(retry_after(&res).unwrap_or(backoff)).await;
                        continue;
                    }
                    500.. => {
                        tokio::time::sleep(backoff).await;
                        continue;
                    }
                    _ => return Err("service_changed".into()),
                },
            };
            if !rejected {
                return Err("service_changed".into());
            }
            if renewed {
                return Err("signin".into());
            }
            self.renew().await?;
            renewed = true;
        }
        Err("slow_down".into())
    }
}

/// `Some(true)` when the errors say the token is no good, `Some(false)` for any other complaint.
fn errors_of(v: &Value) -> Option<bool> {
    let errors = array(v, "errors");
    if errors.is_empty() {
        return None;
    }
    let said = Value::from(errors).to_string().to_lowercase();
    Some(
        [
            "access denied",
            "auth_",
            "authorization",
            "forbidden",
            "invalid access token",
            "not authenticated",
            "not authorized",
            "session expired",
            "token expired",
            "token_expired",
            "unauthenticated",
            "unauthorized",
        ]
        .iter()
        .any(|m| said.contains(m)),
    )
}

// --- reading -------------------------------------------------------------------------------------

const WHO: &str = "query AuraAmazonSession { user { id } }";

const PLAYLISTS: &str = r#"
query AuraAmazonPlaylists($cursor: String, $limit: Float!) {
  user {
    playlists(roleFilter: OWNER, sortBy: "RECENTLY_UPDATED", cursor: $cursor, limit: $limit) {
      edges { node { id title trackCount images { url } } }
      pageInfo { hasNextPage token }
    }
  }
}"#;

const PLAYLIST_TRACKS: &str = r#"
query AuraAmazonPlaylistTracks($id: String!, $cursor: String, $limit: Float!) {
  playlist(id: $id) {
    id
    tracks(limit: $limit, cursor: $cursor) {
      edges {
        node {
          id title duration
          album { id title }
          contributingArtists { edges { role node { id name } } }
        }
      }
      pageInfo { hasNextPage token }
    }
  }
}"#;

const LIKED_TRACKS: &str = r#"
query AuraAmazonLikedTracks($cursor: String, $limit: Float!) {
  user {
    tracks(limit: $limit, cursor: $cursor) {
      edges {
        likeState
        node {
          id title duration
          album { id title }
          contributingArtists { edges { role node { id name } } }
        }
      }
      pageInfo { hasNextPage token }
    }
  }
}"#;

/// Where the next page starts. "There is more" without saying where, or a page that starts where
/// this one did, is an error: carrying on would bring over a list cut short without a word.
fn next_cursor(connection: &Value, current: Option<&str>) -> Result<Option<String>, String> {
    let info = connection.get("pageInfo");
    if info.and_then(|i| i.get("hasNextPage")).and_then(Value::as_bool) != Some(true) {
        return Ok(None);
    }
    match info.and_then(|i| text(i, "token")) {
        Some(token) if Some(token) != current => Ok(Some(token.to_owned())),
        _ => Err("incomplete".into()),
    }
}

/// Every edge of the connection at `at`, all its pages.
async fn edges(
    s: &mut Session,
    (name, query): (&str, &str),
    playlist: Option<&str>,
    at: &str,
) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut vars = json!({ "cursor": cursor, "limit": PAGE });
        if let Some(id) = playlist {
            vars["id"] = id.into();
        }
        let data = s.query(name, query, vars).await?;
        let connection = data.pointer(at).filter(|c| c.is_object()).ok_or("service_changed")?;
        let rows = array(connection, "edges");
        let next = next_cursor(connection, cursor.as_deref())?;
        if next.is_some() && rows.is_empty() {
            return Err("incomplete".into());
        }
        out.extend_from_slice(rows);
        match next {
            None => return Ok(out),
            Some(n) if !seen.insert(n.clone()) => return Err("incomplete".into()),
            next => cursor = next,
        }
    }
}

fn track(edge: &Value) -> Option<SourceTrack> {
    let node = edge.get("node")?;
    let artists = node
        .get("contributingArtists")
        .map_or(&[][..], |c| array(c, "edges"))
        .iter()
        .filter_map(|e| e.get("node").and_then(|n| text(n, "name")))
        .map(str::to_owned)
        .collect();
    Some(SourceTrack {
        id: id(node).map(|id| format!("amazon:{id}")),
        title: text(node, "title").unwrap_or_default().to_owned(),
        artists,
        album: node.get("album").and_then(|a| text(a, "title")).map(str::to_owned),
        duration_ms: node
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|s| *s > 0.0)
            .map(|s| (s * 1000.0) as u64),
        explicit: None,
    })
}

fn liked(edge: &Value) -> bool {
    text(edge, "likeState").is_none_or(|s| s.eq_ignore_ascii_case("like"))
}

/// Sign in on `store` and read the user's own playlists and liked songs.
pub async fn read(app: &AppHandle, title: String, store: &str) -> Result<Library, String> {
    let store = STORES.into_iter().find(|s| *s == store).ok_or("service_changed")?;
    let url = Url::parse(&format!("https://{store}/")).map_err(|e| e.to_string())?;
    let mut events = super::open_window(app, LABEL, title, url, "aura-none").await?;
    let signed = sign_in(app, &mut events).await;
    super::close_window(app, LABEL);
    read_library(app, &mut signed?).await
}

/// The store's front page loads long before anyone has signed in, so every arrival on it is only a
/// reason to look; the sign-in counts once Amazon itself says who the user is.
async fn sign_in(app: &AppHandle, events: &mut super::Events) -> Result<Session, String> {
    let mut tried = Jar::new();
    loop {
        // Looked at between loads too: the player can finish a sign-in without loading a page.
        let store = match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Some(Seen::Closed) | None) => return Err("cancelled".into()),
            Ok(Some(Seen::Callback(_))) => continue,
            Ok(Some(Seen::Loaded(url))) => store_of(&url),
            Err(_) => app
                .get_webview_window(LABEL)
                .and_then(|w| w.url().ok())
                .and_then(|url| store_of(&url)),
        };
        let Some(store) = store else { continue };
        let jar = window_cookies(app, store).await;
        if !signed_in(&jar) || jar == tried {
            continue;
        }
        tried = jar.clone();
        let mut session = Session::new(store, jar)?;
        match session.query("AuraAmazonSession", WHO, json!({})).await {
            Ok(v) if v.pointer("/user/id").is_some_and(|id| !id.is_null()) => return Ok(session),
            // Not signed in all the way yet.
            Ok(_) => {}
            Err(e) if e == "signin" => {}
            Err(e) => return Err(e),
        }
    }
}

async fn read_library(app: &AppHandle, s: &mut Session) -> Result<Library, String> {
    let playlists = edges(s, ("AuraAmazonPlaylists", PLAYLISTS), None, "/user/playlists").await?;
    let songs = edges(s, ("AuraAmazonLikedTracks", LIKED_TRACKS), None, "/user/tracks").await?;
    let songs = songs.iter().filter(|e| liked(e)).filter_map(track).collect();
    let mut lists = vec![list(ListKind::Liked, String::new(), None, songs)];
    let mut seen = HashSet::new();
    for (i, edge) in playlists.iter().enumerate() {
        progress(Some(app), i + 1, playlists.len() + 1);
        let Some(node) = edge.get("node") else { continue };
        let Some(id) = id(node).filter(|id| seen.insert(id.clone())) else { continue };
        let rows =
            edges(s, ("AuraAmazonPlaylistTracks", PLAYLIST_TRACKS), Some(&id), "/playlist/tracks")
                .await?;
        lists.push(list(
            ListKind::Playlist,
            text(node, "title").unwrap_or("Amazon Music").to_owned(),
            array(node, "images").iter().find_map(|i| text(i, "url")).map(str::to_owned),
            rows.iter().filter_map(track).collect(),
        ));
    }
    library(lists)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(s: &str) -> Cookie<'static> {
        Cookie::parse(s.to_owned()).unwrap()
    }

    #[test]
    fn only_renewal_cookies_of_the_right_domain_are_kept() {
        let store = "music.amazon.es";
        let mut jar = Jar::new();
        for c in [
            "at-acbes=\"tok\"; Domain=.amazon.es",
            "x-acbes=x; Domain=amazon.es",
            "session-id=1; Domain=.amazon.es",
            "at-main-music=m; Domain=music.amazon.es",
            "csm-hit=no; Domain=.amazon.es",
            "aws-session=no; Domain=.amazon.es",
            "at-main=no; Domain=.amazon.com",
            "ubid-acbes=no; Domain=evil.example",
        ] {
            keep(&mut jar, &cookie(c), store);
        }
        assert_eq!(
            jar.keys().map(String::as_str).collect::<Vec<_>>(),
            ["at-acbes", "at-main-music", "session-id", "x-acbes"]
        );
        assert_eq!(jar["at-acbes"], "tok");
        assert!(signed_in(&jar));
        keep(&mut jar, &cookie("at-acbes=gone; Domain=.amazon.es; Max-Age=0"), store);
        assert!(!jar.contains_key("at-acbes"));
    }

    #[test]
    fn only_amazons_own_stores() {
        let at = |s: &str| store_of(&Url::parse(s).unwrap());
        assert_eq!(at("https://music.amazon.com.mx/my/library"), Some("music.amazon.com.mx"));
        for s in [
            "http://music.amazon.com/",
            "https://www.amazon.com/ap/signin",
            "https://music.amazon.com.evil.example/",
            "https://music.amazon.com:8443/",
        ] {
            assert_eq!(at(s), None, "{s}");
        }
    }

    #[test]
    fn a_list_is_never_cut_short_in_silence() {
        let page =
            |more: bool, token: Value| json!({"pageInfo": {"hasNextPage": more, "token": token}});
        assert_eq!(next_cursor(&page(false, "x".into()), None), Ok(None));
        assert_eq!(next_cursor(&page(true, "b".into()), Some("a")), Ok(Some("b".into())));
        assert!(next_cursor(&page(true, Value::Null), None).is_err());
        assert!(next_cursor(&page(true, "a".into()), Some("a")).is_err());
    }

    #[test]
    fn headers_carry_the_token_and_no_line_breaks() {
        let config = json!({"deviceId": "d", "deviceType": "t", "locale": "es_ES", "sessionId": 5});
        let h = headers_from(&config, "secret").unwrap();
        let auth = h["authorization"].strip_prefix("AmznMusic ").unwrap();
        let auth: Value = serde_json::from_slice(&STANDARD.decode(auth).unwrap()).unwrap();
        assert_eq!(auth["access_token"], "secret");
        assert_eq!(
            (h["accept-language"].as_str(), h["x-amzn-session-id"].as_str()),
            ("es_ES", "5")
        );
        assert!(headers_from(&json!({"deviceId": "d"}), "x").is_err());
        assert!(headers_from(&json!({"deviceId": "d\nx", "deviceType": "t"}), "x").is_err());
    }

    #[test]
    fn songs_and_what_the_errors_mean() {
        let edge = json!({"likeState": "LIKE", "node": {
            "id": "B0", "title": "Song", "duration": 201, "album": {"title": "Album"},
            "contributingArtists": {"edges": [{"node": {"name": "A"}}, {"node": {"name": "B"}}]}
        }});
        let t = track(&edge).unwrap();
        assert_eq!((t.artists.join("+"), t.duration_ms), ("A+B".into(), Some(201_000)));
        assert!(liked(&edge) && !liked(&json!({"likeState": "DISLIKE"})));
        assert_eq!(errors_of(&json!({"data": {}})), None);
        assert_eq!(errors_of(&json!({"errors": [{"message": "Token expired"}]})), Some(true));
        assert_eq!(errors_of(&json!({"errors": [{"message": "Unknown field"}]})), Some(false));
    }
}
