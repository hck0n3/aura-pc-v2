//! Deezer, through its public API: no key and no account. A playlist link brings that playlist; a
//! profile link brings the whole library (favourite songs, saved albums and every playlist), as
//! long as the profile is public.

use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde_json::Value;
use tauri::AppHandle;

use super::{array, id, library, list, progress, text, TIMEOUT};
use crate::http;
use crate::spotify::{Library, ListKind, SourceTrack};

const API: &str = "https://api.deezer.com";
const PAGE: usize = 100;
/// Deezer allows 50 requests in 5 seconds; this stays under it.
const GAP: Duration = Duration::from_millis(130);
const RATE_WINDOW: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Playlist(String),
    Profile(String),
    /// What the app's Share button copies. Says nothing until it is followed.
    Short(String),
}

pub fn parse_link(input: &str) -> Option<Link> {
    static FULL: OnceLock<Regex> = OnceLock::new();
    static SHORT: OnceLock<Regex> = OnceLock::new();
    let full = FULL.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:https?://)?(?:www\.)?deezer\.com/(?:[a-z]{2}(?:[-_][a-z]{2})?/)?(playlist|profile)/(\d+)",
        )
        .unwrap()
    });
    let short = SHORT.get_or_init(|| {
        Regex::new(r"(?i)^(?:https?://)?((?:link\.deezer\.com|deezer\.page\.link)/[\w/-]+)")
            .unwrap()
    });
    let input = input.trim();
    if let Some(c) = full.captures(input) {
        let id = c[2].to_owned();
        return Some(if c[1].eq_ignore_ascii_case("playlist") {
            Link::Playlist(id)
        } else {
            Link::Profile(id)
        });
    }
    short.captures(input).map(|c| Link::Short(format!("https://{}", &c[1])))
}

pub async fn read(app: Option<&AppHandle>, link: Link) -> Result<Library, String> {
    let link = match link {
        Link::Short(url) => {
            let res =
                http::client().get(url).timeout(TIMEOUT).send().await.map_err(|_| "offline")?;
            match parse_link(res.url().as_str()) {
                Some(Link::Short(_)) | None => return Err("not_a_list".into()),
                Some(link) => link,
            }
        }
        link => link,
    };
    match link {
        Link::Playlist(id) => {
            let meta = get(&format!("{API}/playlist/{id}")).await?;
            let tracks = pages(&format!("{API}/playlist/{id}/tracks")).await?;
            let mut l = list(
                ListKind::Playlist,
                text(&meta, "title").unwrap_or("Deezer").to_owned(),
                text(&meta, "picture_medium").map(str::to_owned),
                tracks.iter().map(|t| track(t, None)).collect(),
            );
            l.owner = meta.get("creator").and_then(|c| text(c, "name")).map(str::to_owned);
            library(vec![l])
        }
        Link::Profile(user) => read_profile(app, &user).await,
        Link::Short(_) => Err("not_a_list".into()),
    }
}

/// A private or missing part of a profile doesn't take the rest down with it.
fn readable(rows: Result<Vec<Value>, String>) -> Result<Vec<Value>, String> {
    match rows {
        Err(e) if e == "private" => Ok(Vec::new()),
        other => other,
    }
}

async fn read_profile(app: Option<&AppHandle>, user: &str) -> Result<Library, String> {
    let base = format!("{API}/user/{user}");
    let liked = readable(pages(&format!("{base}/tracks")).await)?;
    let albums = readable(pages(&format!("{base}/albums")).await)?;
    let mut playlists = readable(pages(&format!("{base}/playlists")).await)?;
    // Deezer lists the favourites as a playlist too.
    playlists.retain(|p| p.get("is_loved_track").and_then(Value::as_bool) != Some(true));
    if liked.is_empty() && albums.is_empty() && playlists.is_empty() {
        return Err("private".into());
    }
    let total = 1 + albums.len() + playlists.len();
    let mut done = 1;
    let mut lists = vec![list(
        ListKind::Liked,
        String::new(),
        None,
        liked.iter().map(|t| track(t, None)).collect(),
    )];
    let mut saved = Vec::new();
    for album in &albums {
        progress(app, done, total);
        done += 1;
        let Some(id) = id(album) else { continue };
        let rows = readable(pages(&format!("{API}/album/{id}/tracks")).await)?;
        saved.extend(rows.iter().map(|t| track(t, text(album, "title"))));
    }
    lists.push(list(ListKind::Albums, String::new(), None, saved));
    for p in &playlists {
        progress(app, done, total);
        done += 1;
        let Some(id) = id(p) else { continue };
        let rows = readable(pages(&format!("{API}/playlist/{id}/tracks")).await)?;
        lists.push(list(
            ListKind::Playlist,
            text(p, "title").unwrap_or("Deezer").to_owned(),
            text(p, "picture_medium").map(str::to_owned),
            rows.iter().map(|t| track(t, None)).collect(),
        ));
    }
    library(lists)
}

/// The full title rather than `title_short`, which drops the "(Live)" the matcher needs to not
/// answer with the studio cut.
fn track(t: &Value, album: Option<&str>) -> SourceTrack {
    let mut artists: Vec<String> = array(t, "contributors")
        .iter()
        .filter_map(|a| text(a, "name"))
        .map(str::to_owned)
        .collect();
    if artists.is_empty() {
        artists.extend(t.get("artist").and_then(|a| text(a, "name")).map(str::to_owned));
    }
    SourceTrack {
        id: id(t).map(|id| format!("deezer:{id}")),
        title: text(t, "title").or(text(t, "title_short")).unwrap_or_default().to_owned(),
        artists,
        album: t.get("album").and_then(|a| text(a, "title")).or(album).map(str::to_owned),
        duration_ms: t.get("duration").and_then(Value::as_u64).map(|s| s * 1000),
        explicit: t.get("explicit_lyrics").and_then(Value::as_bool),
    }
}

async fn pages(url: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    loop {
        let page = get(&format!("{url}?index={}&limit={PAGE}", out.len())).await?;
        let rows = array(&page, "data");
        out.extend_from_slice(rows);
        if rows.len() < PAGE {
            return Ok(out);
        }
    }
}

/// Deezer answers its errors with a 200.
fn error_of(v: &Value) -> Option<&'static str> {
    let e = v.get("error").filter(|e| !e.is_null())?;
    let quota = matches!(e.get("code").and_then(Value::as_i64), Some(4 | 700))
        || text(e, "message").is_some_and(|m| m.to_lowercase().contains("quota"));
    Some(if quota { "slow_down" } else { "private" })
}

async fn get(url: &str) -> Result<Value, String> {
    for attempt in 0..4 {
        tokio::time::sleep(GAP).await;
        let res = http::client().get(url).timeout(TIMEOUT).send().await;
        let v = match res {
            Ok(res) if res.status() == 404 => return Err("private".into()),
            Ok(res) if res.status() == 429 || res.status().is_server_error() => {
                tokio::time::sleep(RATE_WINDOW).await;
                continue;
            }
            Ok(res) => res.json::<Value>().await.map_err(|_| "service_changed")?,
            Err(_) if attempt < 2 => {
                tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                continue;
            }
            Err(_) => return Err("offline".into()),
        };
        match error_of(&v) {
            None => return Ok(v),
            Some("slow_down") => tokio::time::sleep(RATE_WINDOW).await,
            Some(e) => return Err(e.into()),
        }
    }
    Err("slow_down".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn links_people_paste() {
        let list = Some(Link::Playlist("908622995".into()));
        for s in [
            "https://www.deezer.com/playlist/908622995",
            "https://www.deezer.com/es/playlist/908622995?utm_source=x",
            " deezer.com/pt-br/playlist/908622995 ",
        ] {
            assert_eq!(parse_link(s), list, "{s}");
        }
        assert_eq!(
            parse_link("https://www.deezer.com/en/profile/12"),
            Some(Link::Profile("12".into()))
        );
        assert_eq!(
            parse_link("https://link.deezer.com/s/30AbCd"),
            Some(Link::Short("https://link.deezer.com/s/30AbCd".into()))
        );
        for s in [
            "https://www.deezer.com/track/3135556",
            "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
            "https://evil.example/?u=deezer.com/playlist/1",
        ] {
            assert_eq!(parse_link(s), None, "{s}");
        }
    }

    #[test]
    fn a_track_keeps_its_version_and_every_artist() {
        let t = track(
            &json!({
                "id": 7, "title": "One (Live)", "title_short": "One", "duration": 200,
                "explicit_lyrics": false,
                "artist": {"name": "A"}, "contributors": [{"name": "A"}, {"name": "B"}]
            }),
            Some("Saved album"),
        );
        assert_eq!(t.title, "One (Live)");
        assert_eq!(t.artists, ["A", "B"]);
        assert_eq!(t.album.as_deref(), Some("Saved album"));
        assert_eq!((t.duration_ms, t.id.as_deref()), (Some(200_000), Some("deezer:7")));
    }

    #[test]
    fn an_error_dressed_as_a_200() {
        assert_eq!(error_of(&json!({"data": []})), None);
        assert_eq!(error_of(&json!({"error": {"code": 4}})), Some("slow_down"));
        assert_eq!(error_of(&json!({"error": {"code": 200, "message": "no"}})), Some("private"));
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn live_playlist() {
        let lib = read(None, Link::Playlist("908622995".into())).await.unwrap();
        assert_eq!(lib.lists.len(), 1);
        assert!(lib.lists[0].tracks.len() > 40);
        assert!(lib.lists[0].tracks.iter().all(|t| !t.artists.is_empty()));
    }
}
