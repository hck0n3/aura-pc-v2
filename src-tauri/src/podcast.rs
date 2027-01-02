//! Podcasts, the same ones as Aura on Android (`podcast/` there): shows come from Apple's free
//! podcast directory (no key), episodes from each show's public RSS feed. No YouTube involved.
//!
//! An episode is a `SongItem` with `is_episode` whose `video_id` is its direct audio URL, exactly
//! the id Android gives it, so a queue or a saved position means the same thing on both. Its
//! `artist_id` is `PODCAST:<feed url>`: the show it belongs to, which the UI opens as a page.
//!
//! What the user keeps (saved shows, positions, speeds, region) is stored under Android's own
//! preference names and in its JSON shapes, so it can be handed from one app to the other as is.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use innertube::models::metadata::ArtistRun;
use innertube::SongItem;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::db::Db;

/// A show's synthetic artist id: this prefix + its feed URL.
pub const SHOW_PREFIX: &str = "PODCAST:";

const PINNED: &str = "pinnedPodcasts";
const PROGRESS: &str = "podcastProgress";
const SPEEDS: &str = "podcastSpeeds";
const REGION: &str = "podcastRegion";
/// Audio URL -> video URL of the video podcasts played lately. Ours alone: Android carries it on
/// the queue item, and a `SongItem` has no field for it.
const VIDEOS: &str = "podcastVideos";

const USER_AGENT: &str = "AuraHiRes/1.0 (podcast)";
/// Newest episodes read from one feed.
const MAX_EPISODES: usize = 300;
/// Episodes whose position is remembered, latest first.
const MAX_PROGRESS: usize = 200;
/// A feed past this is not a podcast. The largest real ones run to some 20 MB.
const MAX_BODY: usize = 64 * 1024 * 1024;
/// Stopping this close to the end counts as having heard it all.
const FINISHED_MARGIN_MS: i64 = 30_000;

/// Every write below is a read, a change and a write of one JSON setting. Playback saves positions
/// from its own task while the user pins shows from another.
static WRITE: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Show {
    /// The feed URL, as on Android.
    pub id: String,
    pub title: String,
    pub author: String,
    /// Empty, never null: Android reads a JSON null here as the text "null".
    pub artwork_url: String,
    pub feed_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Episode {
    /// The audio URL.
    pub id: String,
    pub title: String,
    /// The direct video stream of a video podcast.
    pub video_url: Option<String>,
    pub artwork_url: String,
    pub duration_sec: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
}

/// How far one episode was heard, with enough to draw its card without the feed.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub audio_url: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub finished: bool,
    pub updated_at: i64,
    pub title: String,
    pub show_title: String,
    pub artwork_url: String,
    pub feed_url: String,
}

/// A stream URL standing in for a videoId. YouTube has never heard of it: no radio, no rating, no
/// comments, no watch history.
pub fn is_url_id(video_id: &str) -> bool {
    is_http(video_id)
}

/// An episode of ours, as opposed to one YouTube hosts (`is_episode` with a real videoId).
pub fn is_episode(item: &SongItem) -> bool {
    item.is_episode && is_url_id(&item.video_id)
}

fn is_http(url: &str) -> bool {
    let has =
        |scheme: &str| url.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme));
    has("https://") || has("http://")
}

// --- directory -----------------------------------------------------------------------------------

/// GET a body, decoded to text. The cap is on what is read, not on what the server announces.
async fn fetch(url: &str) -> Result<String, String> {
    if !is_http(url) {
        return Err("not a web address".into());
    }
    let get = async {
        let mut resp = crate::http::client()
            .get(url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            // Without the URL: a private feed's address carries its token, and this gets logged.
            .map_err(|e| e.without_url().to_string())?;
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.without_url().to_string())? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_BODY {
                return Err("the answer is too large".to_owned());
            }
        }
        Ok(decode(&body))
    };
    tokio::time::timeout(Duration::from_secs(45), get).await.map_err(|_| "timed out".to_owned())?
}

/// The largest picture worth holding. Feeds carry 3000 px covers of a few megabytes.
const MAX_COVER: usize = 15 << 20;

/// A picture the webview could not load by itself, fetched on the app's own connection. The two
/// differ: another DNS and certificate path, and on Windows whatever filters the browser engine.
pub async fn cover(url: &str) -> Result<Vec<u8>, String> {
    if !is_http(url) {
        return Err("not a web address".into());
    }
    let get = async {
        let mut resp = crate::http::client()
            .get(url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.without_url().to_string())?;
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.without_url().to_string())? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_COVER {
                return Err("the picture is too large".to_owned());
            }
        }
        Ok(body)
    };
    let got = tokio::time::timeout(Duration::from_secs(30), get)
        .await
        .unwrap_or_else(|_| Err("timed out".into()));
    // The host alone: enough to tell a blocked picture server from a dead link.
    let host = tauri::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned));
    match &got {
        Ok(_) => tracing::info!(?host, "cover the webview could not load, fetched by the app"),
        Err(error) => tracing::warn!(?host, %error, "cover unavailable to the webview and the app"),
    }
    got
}

/// UTF-8, or Latin-1 when the XML declaration names it. Old feeds still do.
fn decode(body: &[u8]) -> String {
    let head = String::from_utf8_lossy(&body[..body.len().min(200)]).to_ascii_lowercase();
    let declaration = head.split("?>").next().unwrap_or_default();
    if declaration.contains("iso-8859-1") || declaration.contains("windows-1252") {
        return body.iter().map(|b| *b as char).collect();
    }
    String::from_utf8_lossy(body).into_owned()
}

/// Shows matching `query`.
pub async fn search(query: &str) -> Result<Vec<Show>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let url = format!(
        "https://itunes.apple.com/search?media=podcast&entity=podcast&limit=25&term={}",
        urlencoding::encode(query)
    );
    Ok(shows_from_results(&fetch(&url).await?))
}

/// The most played shows of a category in a country: Apple's chart, then a lookup of those ids,
/// because the chart itself names no feed.
///
/// Asked twice at most: the page wants ten of these at once, and Apple drops one now and then.
pub async fn top(genre: u32, country: &str) -> Result<Vec<Show>, String> {
    let country = region_code(country).ok_or("not a country code")?;
    if let Ok(shows) = chart(genre, &country).await {
        return Ok(shows);
    }
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    chart(genre, &country).await.inspect_err(|error| {
        tracing::warn!(%error, genre, "podcast chart unavailable");
    })
}

async fn chart(genre: u32, country: &str) -> Result<Vec<Show>, String> {
    let chart = fetch(&format!(
        "https://itunes.apple.com/{country}/rss/toppodcasts/limit=12/genre={genre}/json"
    ))
    .await?;
    let ids = chart_ids(&chart);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let url = format!("https://itunes.apple.com/lookup?id={}", ids.join(","));
    let shows = shows_from_results(&fetch(&url).await?);
    if shows.is_empty() {
        return Err("the directory answered without the shows of its own chart".into());
    }
    Ok(shows)
}

fn chart_ids(chart: &str) -> Vec<String> {
    let chart: Value = serde_json::from_str(chart).unwrap_or_default();
    let entry = &chart["feed"]["entry"];
    // One entry alone comes as an object, not as a list of one.
    let entries = entry.as_array().map_or(std::slice::from_ref(entry), Vec::as_slice);
    entries
        .iter()
        .filter_map(|e| e["id"]["attributes"]["im:id"].as_str())
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_owned)
        .collect()
}

fn shows_from_results(body: &str) -> Vec<Show> {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    let mut seen = HashSet::new();
    body["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            let text = |key: &str| {
                o[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
            };
            let feed = text("feedUrl").filter(|u| is_http(u))?;
            Some(Show {
                id: feed.clone(),
                title: text("collectionName").or_else(|| text("trackName")).unwrap_or_default(),
                author: text("artistName").unwrap_or_default(),
                artwork_url: text("artworkUrl600")
                    .or_else(|| text("artworkUrl100"))
                    .unwrap_or_default(),
                feed_url: feed,
            })
        })
        .filter(|s| seen.insert(s.id.clone()))
        .collect()
}

// --- feed ----------------------------------------------------------------------------------------

/// A show as its feed describes it, and its episodes in listening order.
#[derive(Debug, Serialize)]
pub struct Feed {
    pub show: Show,
    pub episodes: Vec<Episode>,
}

/// Read `show`'s feed. What the caller didn't know (a show opened by its address alone has no
/// name and no cover) is filled in from the feed.
pub async fn episodes(show: Show) -> Result<Feed, String> {
    let xml = fetch(&show.feed_url).await?;
    // Megabytes of XML: off the async workers, which also carry playback.
    tokio::task::spawn_blocking(move || parse_feed(&xml, show)).await.map_err(|e| e.to_string())
}

#[derive(Default)]
struct RawItem {
    title: Option<String>,
    audio: Option<String>,
    video: Option<String>,
    image: Option<String>,
    duration: Option<i64>,
    season: Option<i64>,
    episode: Option<i64>,
}

fn parse_feed(xml: &str, mut show: Show) -> Feed {
    use quick_xml::events::Event;

    let mut reader = quick_xml::Reader::from_str(xml);
    // Feeds are written by hand and by a hundred generators. One stray tag must not cost the show.
    reader.config_mut().check_end_names = false;
    reader.config_mut().allow_unmatched_ends = true;

    let mut items: Vec<RawItem> = Vec::new();
    let mut item: Option<RawItem> = None;
    let (mut cover, mut channel_title, mut channel_author) = (None, None, None);
    let mut in_image = false;
    let mut text = String::new();
    while items.len() < MAX_EPISODES {
        let event = match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(error = %e, read = items.len(), "podcast feed is broken, keeping what was read");
                break;
            }
        };
        let closes_itself = matches!(event, Event::Empty(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                text.clear();
                let attr = |key: &str| {
                    let a = tag.try_get_attribute(key).ok().flatten()?;
                    let raw = String::from_utf8_lossy(&a.value).into_owned();
                    let value = quick_xml::escape::unescape(&raw)
                        .map(|v| v.into_owned())
                        .unwrap_or(raw.clone());
                    Some(value.trim().to_owned())
                };
                let name = tag.name().as_ref().to_ascii_lowercase();
                match (name.as_slice(), item.as_mut()) {
                    (b"item", None) if !closes_itself => item = Some(RawItem::default()),
                    // The audio is what plays; a video beside it is what the video switch shows.
                    // Anything else (a transcript, a poster) only stands in when nothing better
                    // has come up.
                    (b"enclosure", Some(it)) => {
                        let Some(url) = attr("url").filter(|u| is_http(u)) else { continue };
                        let kind = attr("type").unwrap_or_default().to_ascii_lowercase();
                        if kind.starts_with("video") {
                            it.video.get_or_insert(url);
                        } else if kind.starts_with("audio")
                            || (it.audio.is_none() && it.video.is_none())
                        {
                            it.audio = Some(url);
                        }
                    }
                    (b"itunes:image" | b"image", Some(it)) => {
                        if let Some(url) = attr("href").filter(|u| is_http(u)) {
                            it.image = Some(url);
                        }
                    }
                    (b"itunes:image", None) => {
                        if let Some(url) = attr("href").filter(|u| is_http(u)) {
                            cover.get_or_insert(url);
                        }
                    }
                    (b"image", None) => in_image = !closes_itself,
                    _ => {}
                }
            }
            Event::Text(t) => text.push_str(&t.decode().unwrap_or_default()),
            Event::CData(t) => text.push_str(&t.decode().unwrap_or_default()),
            Event::GeneralRef(r) => match r.resolve_char_ref() {
                Ok(Some(c)) => text.push(c),
                _ => {
                    let name = r.decode().unwrap_or_default();
                    // HTML's own entities are not XML's, and feeds use them anyway.
                    text.push_str(match name.as_ref() {
                        "nbsp" => " ",
                        n => quick_xml::escape::resolve_predefined_entity(n).unwrap_or_default(),
                    });
                }
            },
            Event::End(tag) => {
                let name = tag.name().as_ref().to_ascii_lowercase();
                let value = std::mem::take(&mut text);
                let value = value.trim();
                let filled = || (!value.is_empty()).then(|| value.to_owned());
                match (name.as_slice(), item.as_mut()) {
                    (b"title", Some(it)) if it.title.is_none() => it.title = filled(),
                    (b"itunes:duration", Some(it)) => it.duration = parse_duration(value),
                    (b"itunes:season", Some(it)) => it.season = value.parse().ok(),
                    (b"itunes:episode", Some(it)) => it.episode = value.parse().ok(),
                    (b"item", Some(_)) => items.extend(item.take()),
                    (b"image", None) => in_image = false,
                    (b"url", None) if in_image => {
                        if let Some(url) = filled().filter(|u| is_http(u)) {
                            cover.get_or_insert(url);
                        }
                    }
                    (b"title", None) if !in_image && channel_title.is_none() => {
                        channel_title = filled()
                    }
                    (b"itunes:author", None) if channel_author.is_none() => {
                        channel_author = filled()
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    if show.title.is_empty() {
        show.title = channel_title.unwrap_or_default();
    }
    if show.author.is_empty() {
        show.author = channel_author.unwrap_or_default();
    }
    if show.artwork_url.is_empty() {
        show.artwork_url = cover.unwrap_or_default();
    }

    let mut seen = HashSet::new();
    let mut episodes: Vec<Episode> = items
        .into_iter()
        // A video-only show still plays: its video is the primary stream too.
        .filter_map(|it| Some((it.audio.clone().or_else(|| it.video.clone())?, it)))
        .map(|(id, it)| Episode {
            id,
            title: it.title.unwrap_or_else(|| show.title.clone()),
            video_url: it.video,
            artwork_url: it.image.unwrap_or_else(|| show.artwork_url.clone()),
            duration_sec: it.duration,
            season: it.season,
            episode: it.episode,
        })
        .collect();
    // Feeds are newest first. Oldest first here, by season and number where the feed gives them;
    // the sort is stable, so the rest keep the order they were published in.
    episodes.reverse();
    episodes.sort_by_key(|e| (e.season.unwrap_or(i64::MAX), e.episode.unwrap_or(i64::MAX)));
    episodes.retain(|e| seen.insert(e.id.clone()));
    Feed { show, episodes }
}

/// "3723", "62:03" or "1:02:03" in seconds.
fn parse_duration(raw: &str) -> Option<i64> {
    if !raw.contains(':') {
        return raw.parse().ok();
    }
    let parts: Vec<i64> = raw.split(':').filter_map(|p| p.trim().parse().ok()).collect();
    (!parts.is_empty()).then(|| parts.iter().fold(0, |acc, p| acc * 60 + p))
}

// --- what the user keeps -------------------------------------------------------------------------

pub fn pinned(db: &Db) -> Vec<Show> {
    db.get_setting(PINNED).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Save a show, or take it out if it was saved. Returns the new list.
pub fn toggle_pin(db: &Db, show: Show) -> Vec<Show> {
    let _write = WRITE.lock().unwrap();
    let mut shows = pinned(db);
    let before = shows.len();
    shows.retain(|s| s.id != show.id);
    if shows.len() == before {
        shows.push(show);
    }
    db.set_setting(PINNED, &serde_json::to_string(&shows).unwrap_or_else(|_| "[]".into()));
    shows
}

/// A two-letter country, lowercase as Apple's chart addresses take it.
fn region_code(code: &str) -> Option<String> {
    (code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()))
        .then(|| code.to_ascii_lowercase())
}

/// The country picked for the charts, or `None` until the user picks one.
pub fn region(db: &Db) -> Option<String> {
    db.get_setting(REGION).as_deref().and_then(region_code)
}

pub fn set_region(db: &Db, code: &str) {
    if let Some(code) = region_code(code) {
        db.set_setting(REGION, &code);
    }
}

type ProgressMap = HashMap<String, Progress>;

fn progress_map(db: &Db) -> ProgressMap {
    let stored: Value =
        db.get_setting(PROGRESS).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let Value::Object(stored) = stored else { return HashMap::new() };
    stored
        .into_iter()
        .map(|(url, o)| {
            let int = |key: &str| o[key].as_i64().unwrap_or(0);
            let text = |key: &str| o[key].as_str().unwrap_or_default().to_owned();
            let p = Progress {
                audio_url: url.clone(),
                position_ms: int("pos"),
                duration_ms: int("dur"),
                finished: o["fin"].as_bool().unwrap_or(false),
                updated_at: int("at"),
                title: text("t"),
                show_title: text("s"),
                artwork_url: text("a"),
                feed_url: text("f"),
            };
            (url, p)
        })
        .collect()
}

fn put_progress(db: &Db, map: ProgressMap) {
    let mut all: Vec<Progress> = map.into_values().collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
    let stored: serde_json::Map<String, Value> = all
        .into_iter()
        .take(MAX_PROGRESS)
        .map(|p| {
            let o = json!({
                "pos": p.position_ms, "dur": p.duration_ms, "fin": p.finished, "at": p.updated_at,
                "t": p.title, "s": p.show_title, "a": p.artwork_url, "f": p.feed_url,
            });
            (p.audio_url, o)
        })
        .collect();
    db.set_setting(PROGRESS, &Value::Object(stored).to_string());
}

/// Every remembered episode, the latest heard first.
pub fn progress(db: &Db) -> Vec<Progress> {
    let mut all: Vec<Progress> = progress_map(db).into_values().collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
    all
}

/// Where to pick an episode up again, in seconds: nowhere once it was heard to the end.
pub fn resume_at(db: &Db, url: &str) -> Option<f64> {
    let p = progress_map(db).remove(url)?;
    (!p.finished && p.position_ms > 0).then_some(p.position_ms as f64 / 1000.0)
}

/// Whether this address is an episode heard before. A card that kept only the id (a shortcut)
/// comes back without the flag that says so.
pub fn is_known(db: &Db, url: &str) -> bool {
    progress_map(db).contains_key(url)
}

/// Note where `item` is. `None` is an episode that has only just started: it takes its place in
/// the history and keeps whatever position it had.
pub fn save_progress(db: &Db, item: &SongItem, at: Option<(f64, f64)>, now_ms: i64) {
    let _write = WRITE.lock().unwrap();
    let mut map = progress_map(db);
    let p = map.entry(item.video_id.clone()).or_default();
    p.audio_url.clone_from(&item.video_id);
    match at {
        Some((position, duration)) => {
            p.position_ms = (position * 1000.0) as i64;
            p.duration_ms = (duration * 1000.0) as i64;
            p.finished = p.duration_ms > 0 && p.position_ms >= p.duration_ms - FINISHED_MARGIN_MS;
        }
        None if p.duration_ms == 0 => {
            p.duration_ms = crate::state::parse_duration_ms(item.duration.as_deref());
        }
        None => {}
    }
    p.updated_at = now_ms;
    let keep = |old: &mut String, new: Option<&str>| {
        if let Some(new) = new.filter(|n| !n.is_empty()) {
            new.clone_into(old);
        }
    };
    keep(&mut p.title, Some(&item.title));
    keep(&mut p.show_title, Some(&item.artists));
    keep(&mut p.artwork_url, item.thumbnail.as_deref());
    keep(&mut p.feed_url, item.artist_id.as_deref().and_then(|id| id.strip_prefix(SHOW_PREFIX)));
    put_progress(db, map);
}

// --- playing -------------------------------------------------------------------------------------

/// The queue rows for a show's episodes. Remembers which of them have a picture to show.
pub fn to_songs(db: &Db, show: &Show, episodes: &[Episode]) -> Vec<SongItem> {
    remember_videos(db, episodes);
    let show_id = format!("{SHOW_PREFIX}{}", show.feed_url);
    episodes
        .iter()
        .filter(|e| is_http(&e.id))
        .map(|e| SongItem {
            video_id: e.id.clone(),
            title: e.title.clone(),
            artists: show.title.clone(),
            artist_id: Some(show_id.clone()),
            artist_runs: vec![ArtistRun { text: show.title.clone(), id: Some(show_id.clone()) }],
            duration: e
                .duration_sec
                .filter(|s| *s > 0)
                .map(|s| crate::state::format_duration(s * 1000)),
            thumbnail: [&e.artwork_url, &show.artwork_url]
                .into_iter()
                .find(|u| !u.is_empty())
                .cloned(),
            is_video: e.video_url.is_some(),
            is_episode: true,
            ..Default::default()
        })
        .collect()
}

/// The queue row for an episode in the history.
pub fn to_song(db: &Db, url: &str) -> Option<SongItem> {
    let p = progress_map(db).remove(url)?;
    let show_id = (!p.feed_url.is_empty()).then(|| format!("{SHOW_PREFIX}{}", p.feed_url));
    Some(SongItem {
        artist_runs: vec![ArtistRun { text: p.show_title.clone(), id: show_id.clone() }],
        title: p.title,
        artists: p.show_title,
        artist_id: show_id,
        duration: (p.duration_ms > 0).then(|| crate::state::format_duration(p.duration_ms)),
        thumbnail: Some(p.artwork_url).filter(|u| !u.is_empty()),
        is_video: video_of(db, url).is_some(),
        is_episode: true,
        video_id: p.audio_url,
        ..Default::default()
    })
}

/// Only the queue being started: its rows are the ones whose picture can be asked for.
fn remember_videos(db: &Db, episodes: &[Episode]) {
    let videos: HashMap<&str, &str> = episodes
        .iter()
        .filter_map(|e| Some((e.id.as_str(), e.video_url.as_deref().filter(|u| is_http(u))?)))
        .collect();
    if !videos.is_empty() {
        db.set_setting(VIDEOS, &json!(videos).to_string());
    }
}

/// The video stream of an episode, when it has one.
pub fn video_of(db: &Db, url: &str) -> Option<String> {
    let mut videos: HashMap<String, String> =
        serde_json::from_str(&db.get_setting(VIDEOS)?).ok()?;
    videos.remove(url)
}

/// What the player needs for an episode: its address is the stream.
pub fn playback_data(db: &Db, video_id: &str) -> crate::orchestrator::PlaybackData {
    crate::orchestrator::PlaybackData {
        video_id: video_id.to_owned(),
        stream_url: video_id.to_owned(),
        itag: 0,
        headers: HashMap::from([("User-Agent".to_owned(), USER_AGENT.to_owned())]),
        // The feed's address does not expire, and never enters the URL cache.
        expires_in_seconds: i64::MAX / 2,
        loudness_db: None,
        playback_ping: None,
        title: None,
        artists: None,
        duration: None,
        thumbnail: None,
        is_video: None,
        is_episode: is_known(db, video_id).then_some(true),
        live: false,
        stream_client: "podcast".to_owned(),
    }
}

// --- speed per show ------------------------------------------------------------------------------

/// The key a show's speed is kept under: its name, trimmed and lowercased.
fn speed_key(show: &str) -> Option<String> {
    let key = show.trim().to_lowercase();
    (!key.is_empty()).then_some(key)
}

/// As stored: one entry this build can't read must not cost the others.
fn speeds(db: &Db) -> HashMap<String, Value> {
    db.get_setting(SPEEDS).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn speed_of(db: &Db, show: &str) -> Option<f64> {
    // Outside what the tempo control can set, it is a broken entry.
    speeds(db).remove(&speed_key(show)?)?.as_f64().filter(|s| (0.25..=2.0).contains(s))
}

/// 1.0 is kept too, so a show put back to normal doesn't take the music's speed.
pub fn remember_speed(db: &Db, show: &str, speed: f64) {
    let Some(key) = speed_key(show) else { return };
    let _write = WRITE.lock().unwrap();
    let mut all = speeds(db);
    all.insert(key, json!(speed));
    db.set_setting(SPEEDS, &json!(all).to_string());
}

/// What a track change does to the speed: the one to set (`None` leaves it alone), and the music's
/// own speed to hold on to while episodes play. `saved` is `Some` for an episode, with its show's
/// speed if it has one.
pub fn decide_speed(
    saved: Option<Option<f64>>,
    now: f64,
    music: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    let (target, keep) = match saved {
        Some(show) => {
            let music = music.unwrap_or(now);
            (show.unwrap_or(music), Some(music))
        }
        None => (music.unwrap_or(now), None),
    };
    ((target != now).then_some(target), keep)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        Db::open(std::path::Path::new(":memory:")).unwrap()
    }

    fn show() -> Show {
        Show {
            id: "https://feeds.example.com/a".into(),
            title: "Mi Podcast".into(),
            author: "Ana".into(),
            artwork_url: "https://img.example.com/show.jpg".into(),
            feed_url: "https://feeds.example.com/a".into(),
        }
    }

    fn song(url: &str) -> SongItem {
        let ep = Episode { id: url.into(), title: "Uno".into(), ..Default::default() };
        to_songs(&db(), &show(), &[ep]).remove(0)
    }

    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel>
<title>Canal &amp; amigos</title>
<itunes:author>Luis</itunes:author>
<image><url>https://img.example.com/channel.jpg</url><title>Otra cosa</title></image>
<item><title>Tráiler</title><enclosure url="https://cdn.example.com/t.mp3" type="audio/mpeg"/></item>
<item><title><![CDATA[Dos & medio]]></title><itunes:season>1</itunes:season><itunes:episode>2</itunes:episode>
<itunes:duration>1:02:03</itunes:duration><itunes:image href="https://img.example.com/2.jpg"/>
<enclosure url="https://cdn.example.com/2.txt" type="text/plain"></enclosure>
<enclosure url="https://cdn.example.com/2.mp3?a=1&amp;b=2" type="audio/mpeg"/>
<enclosure url="https://cdn.example.com/2.mp4" type="video/mp4"/></item>
<item><title>Uno&#241;</title><itunes:season>1</itunes:season><itunes:episode>1</itunes:episode>
<itunes:duration>95</itunes:duration><enclosure url="https://cdn.example.com/1.mp4" type="video/mp4"/></item>
<item><title>Sin audio</title></item>
<item><title>Trampa</title><enclosure url="file:///etc/passwd" type="audio/mpeg"/></item>
<item><title>Repetido</title><itunes:season>1</itunes:season><itunes:episode>1</itunes:episode><enclosure url="https://cdn.example.com/1.mp4" type="video/mp4"/></item>
</channel></rss>"#;

    #[test]
    fn a_feed_reads_in_listening_order() {
        let feed = parse_feed(FEED, show());
        let got: Vec<_> = feed.episodes.iter().map(|e| (e.title.as_str(), e.id.as_str())).collect();
        assert_eq!(
            got,
            [
                ("Repetido", "https://cdn.example.com/1.mp4"),
                ("Dos & medio", "https://cdn.example.com/2.mp3?a=1&b=2"),
                ("Tráiler", "https://cdn.example.com/t.mp3"),
            ],
            "by season and number, unnumbered last, one row per stream, nothing that isn't http"
        );
        let two = &feed.episodes[1];
        assert_eq!(two.duration_sec, Some(3723));
        assert_eq!(two.video_url.as_deref(), Some("https://cdn.example.com/2.mp4"));
        assert_eq!(two.artwork_url, "https://img.example.com/2.jpg");
        assert_eq!(feed.episodes[2].artwork_url, "https://img.example.com/show.jpg");
        assert_eq!(feed.show, show(), "what was known stays");
    }

    #[test]
    fn a_show_opened_by_address_is_named_by_its_feed() {
        let bare = Show { id: "https://f.example.com".into(), ..Default::default() };
        let got = parse_feed(FEED, bare).show;
        assert_eq!((got.title.as_str(), got.author.as_str()), ("Canal & amigos", "Luis"));
        assert_eq!(got.artwork_url, "https://img.example.com/channel.jpg");
    }

    #[test]
    fn a_broken_feed_keeps_what_was_read() {
        let cut = FEED.split("<item><title>Uno").next().unwrap();
        assert_eq!(parse_feed(&format!("{cut}<item><tit"), show()).episodes.len(), 2);
        assert!(parse_feed("not a feed", show()).episodes.is_empty());
        let stray = FEED.replace("<title>Tráiler</title>", "</b><title>A&nbsp;B</title>");
        assert_eq!(parse_feed(&stray, show()).episodes[2].title, "A B");
    }

    #[test]
    fn latin_1_feeds_keep_their_accents() {
        let xml = b"<?xml version='1.0' encoding='ISO-8859-1'?><a>Espa\xf1a</a>";
        assert!(decode(xml).contains("España"));
        assert!(decode("<?xml version='1.0'?><a>España</a>".as_bytes()).contains("España"));
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("62:03"), Some(3723));
        assert_eq!(parse_duration("90"), Some(90));
        assert_eq!(parse_duration(""), None);
    }

    #[test]
    fn apple_answers() {
        let one = r#"{"feed":{"entry":{"id":{"attributes":{"im:id":"12"}}}}}"#;
        assert_eq!(chart_ids(one), ["12"]);
        let two = r#"{"feed":{"entry":[{"id":{"attributes":{"im:id":"1"}}},{"id":{"attributes":{"im:id":"x&y"}}}]}}"#;
        assert_eq!(chart_ids(two), ["1"]);
        assert!(chart_ids("{}").is_empty());
        let found = r#"{"results":[
            {"collectionName":"A","artistName":"B","feedUrl":"https://f/a","artworkUrl100":"https://i/a"},
            {"collectionName":"A again","feedUrl":"https://f/a"},
            {"collectionName":"No feed"}]}"#;
        let shows = shows_from_results(found);
        assert_eq!(shows.len(), 1);
        assert_eq!(
            (shows[0].id.as_str(), shows[0].artwork_url.as_str()),
            ("https://f/a", "https://i/a")
        );
    }

    #[test]
    fn a_show_is_saved_in_androids_shape_and_taken_out_again() {
        let d = db();
        assert_eq!(toggle_pin(&d, show()).len(), 1);
        let stored: Value = serde_json::from_str(&d.get_setting(PINNED).unwrap()).unwrap();
        assert_eq!(stored[0]["feedUrl"], "https://feeds.example.com/a");
        assert_eq!(stored[0]["artworkUrl"], "https://img.example.com/show.jpg");
        assert!(toggle_pin(&d, show()).is_empty());
    }

    #[test]
    fn an_episode_resumes_until_it_is_finished() {
        let d = db();
        let item = song("https://cdn.example.com/1.mp3");
        save_progress(&d, &item, None, 1);
        assert!(is_known(&d, &item.video_id));
        assert_eq!(resume_at(&d, &item.video_id), None, "nothing heard yet");
        save_progress(&d, &item, Some((600.0, 1800.0)), 2);
        save_progress(&d, &item, None, 3);
        assert_eq!(resume_at(&d, &item.video_id), Some(600.0), "starting it keeps its place");
        let stored: Value = serde_json::from_str(&d.get_setting(PROGRESS).unwrap()).unwrap();
        assert_eq!(
            stored[&item.video_id],
            json!({"pos":600000,"dur":1800000,"fin":false,"at":3,"t":"Uno","s":"Mi Podcast",
                "a":"https://img.example.com/show.jpg","f":"https://feeds.example.com/a"})
        );
        let back = to_song(&d, &item.video_id).unwrap();
        assert_eq!(back.duration.as_deref(), Some("30:00"));
        assert_eq!(back.artist_id, item.artist_id);
        save_progress(&d, &item, Some((1775.0, 1800.0)), 4);
        assert_eq!(resume_at(&d, &item.video_id), None);
        assert!(progress(&d)[0].finished);
    }

    #[test]
    fn only_the_latest_episodes_are_remembered() {
        let d = db();
        for i in 0..(MAX_PROGRESS as i64 + 5) {
            save_progress(&d, &song(&format!("https://c/{i}")), Some((1.0, 100.0)), i);
        }
        let all = progress(&d);
        assert_eq!(all.len(), MAX_PROGRESS);
        assert_eq!(all[0].audio_url, format!("https://c/{}", MAX_PROGRESS + 4));
    }

    #[test]
    fn video_episodes_keep_their_picture() {
        let d = db();
        let ep = |id: &str, video: Option<&str>| Episode {
            id: id.into(),
            video_url: video.map(str::to_owned),
            ..Default::default()
        };
        let songs = to_songs(
            &d,
            &show(),
            &[ep("https://c/1", Some("https://c/1.mp4")), ep("https://c/2", None)],
        );
        assert!(songs[0].is_video && !songs[1].is_video);
        assert_eq!(video_of(&d, "https://c/1").as_deref(), Some("https://c/1.mp4"));
        assert_eq!(video_of(&d, "https://c/2"), None);
    }

    /// Android's PodcastSpeedMemoryTest, case by case.
    #[test]
    fn each_show_keeps_its_speed_and_music_gets_its_own_back() {
        assert_eq!(decide_speed(Some(Some(1.5)), 1.1, None), (Some(1.5), Some(1.1)));
        assert_eq!(decide_speed(None, 1.5, Some(1.1)), (Some(1.1), None));
        assert_eq!(decide_speed(Some(None), 1.5, Some(1.0)), (Some(1.0), Some(1.0)));
        assert_eq!(decide_speed(None, 1.2, None), (None, None));
        assert_eq!(decide_speed(Some(Some(1.5)), 1.5, Some(1.0)), (None, Some(1.0)));

        let d = db();
        d.set_setting(SPEEDS, r#"{"a":1.25,"b":9,"c":"x"}"#);
        remember_speed(&d, "  Mi Podcast ", 1.0);
        remember_speed(&d, "   ", 2.0);
        assert_eq!(speed_of(&d, "mi podcast"), Some(1.0));
        assert_eq!(speed_of(&d, "a"), Some(1.25));
        assert_eq!((speed_of(&d, "b"), speed_of(&d, "c"), speed_of(&d, "")), (None, None, None));
    }

    #[test]
    fn only_our_own_episodes_are_podcasts() {
        assert!(is_episode(&song("https://c/1.mp3")));
        assert!(is_url_id("HTTP://c/1.mp3"));
        assert!(!is_url_id("dQw4w9WgXcQ") && !is_url_id("LOCAL:/http://x"));
        let youtube =
            SongItem { video_id: "dQw4w9WgXcQ".into(), is_episode: true, ..Default::default() };
        assert!(!is_episode(&youtube));
    }

    /// The real directory and a real feed. Needs the network: `cargo test podcast -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn live_directory_and_feed() {
        assert!(!search("radio ambulante").await.unwrap().is_empty());
        let top = top(1303, "mx").await.unwrap();
        assert!(top.len() > 3);
        let mut read = 0;
        for show in top.into_iter().take(5) {
            let title = show.title.clone();
            match episodes(show).await {
                Ok(f) => {
                    println!(
                        "{title}: {} episodes, first {:?}",
                        f.episodes.len(),
                        f.episodes.first()
                    );
                    read += usize::from(!f.episodes.is_empty());
                }
                Err(e) => println!("{title}: {e}"),
            }
        }
        assert!(read >= 3);
    }
}
