//! Animated covers: the short silent loop Apple Music shows on some albums, in place of the still
//! cover in the player view.
//!
//! The same lookup as Aura on Android. The answer belongs to the album, not to the song: the first
//! song of an album asks, the rest reuse it, and so does the next session. The video is kept on
//! disk, so a loop is downloaded once.
//!
//! A song's own loop goes before any still cover. The artist's moving picture comes last: only for a
//! song whose cover nobody has in high quality, where `covers.rs` shows the artist's photo.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use base64::Engine;
use futures_util::StreamExt;
use md5::{Digest, Md5};
use regex::Regex;
use serde_json::Value;
use tauri::{Manager, State};

use crate::covers;
use crate::db::now_secs;
use crate::http;
use crate::state::AppState;

const AMP: &str = "https://amp-api.music.apple.com/v1/catalog";
const APPLE: &str = "https://music.apple.com";
/// What every Aura already found, by the same key. Read only from here.
const EDGE: &str = "https://aura-edge.toberto4000.workers.dev/v1/canvas";
const TIMEOUT: Duration = Duration::from_secs(12);

const HIT_TTL: i64 = 7 * 24 * 60 * 60;
/// "This album has none", when Apple answered.
const NONE_TTL: i64 = 24 * 60 * 60;
/// The lookup failed: soon enough to try again, late enough not to on every song of the album.
const FAILED_TTL: i64 = 20 * 60;

/// Side to cover, in pixels. The picture is at most 704 CSS pixels; Apple's next size up from
/// here is 768, about 8 MB a loop, and the one after it weighs twice as much for a moving
/// background.
const SIDE: u32 = 700;
/// The same across the top of Home, which is wider than any cover: Apple's largest in H.264.
const WIDE_SIDE: u32 = 1080;
const MAX_VIDEO: usize = 40 * 1024 * 1024;
const CACHE_BYTES: u64 = 256 * 1024 * 1024;

/// A provider that did not answer, as opposed to one that has nothing.
#[derive(Debug)]
pub(crate) struct Unavailable;

// --- Names ------------------------------------------------------------------------------------

fn rx(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern")
}

/// Lower-case letters and digits only.
fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The first credited artist: the album's cover is filed under it whoever guests on the song.
fn first_artist(credits: &str) -> &str {
    static SEP: LazyLock<Regex> =
        LazyLock::new(|| rx(r"(?i)\s*(?:,|&|;|/|•|\bfeat\.?\s|\bft\.?\s|\bfeaturing\b)\s*"));
    SEP.splitn(credits, 2).next().unwrap_or(credits).trim()
}

/// The title without what YouTube adds to it: "[Official Video]", "(feat. …)", "- Remastered 2011".
pub(crate) fn plain_title(raw: &str) -> String {
    static NOISE: LazyLock<[Regex; 4]> = LazyLock::new(|| {
        let kinds = r"(?:official\s*)?(?:music\s*)?(?:video|mv|lyrics?|audio|visualizer|live|remaster(?:ed)?|version|edit|mix|remix)";
        [
            rx(r"\s*\[[^\]]*\]"),
            rx(r"(?i)\s*\((?:feat\.?|ft\.?|featuring|with)\b[^)]*\)"),
            rx(&format!(r"(?i)\s*\({kinds}[^)]*\)")),
            rx(&format!(r"(?i)\s+-\s*{kinds}\b.*$")),
        ]
    });
    let mut s = raw.to_owned();
    for noise in NOISE.iter() {
        s = noise.replace_all(&s, "").into_owned();
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether two names are the same album, whatever the edition: "Super Trouper" is "Super Trouper
/// (Bonus Track Version)", and is not "ABBA Gold", which has the song too.
pub(crate) fn same_album(a: &str, b: &str) -> bool {
    static EDITION: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        [
            rx(r"\s*(?:\([^)]*\)|\[[^\]]*\])"),
            rx(
                r"(?i)\s*[-–:]\s*(?:single|ep|(?:\S+\s+){0,3}(?:edition|version|remaster(?:ed)?|deluxe)(?:\s+\d{4})?)\s*$",
            ),
        ]
    });
    let plain = |s: &str| {
        let mut out = s.to_owned();
        for edition in EDITION.iter() {
            out = edition.replace_all(&out, "").into_owned();
        }
        // A name that is all brackets is its own name.
        Some(norm(&out)).filter(|n| !n.is_empty()).unwrap_or_else(|| norm(s))
    };
    plain(a) == plain(b)
}

/// What the answer is filed under, shared with Android and the edge cache. `None` with nothing to
/// go by.
fn album_key(artist: &str, album: Option<&str>, title: &str) -> Option<String> {
    let artist = norm(artist);
    let (kind, name) = match album.map(norm).filter(|a| !a.is_empty()) {
        Some(album) => ("al", album),
        None => ("so", norm(title)),
    };
    (!artist.is_empty() && !name.is_empty()).then(|| format!("{kind}|{artist}|{name}"))
}

/// How well a search result is the thing asked for. `None` for one that never is: another artist,
/// or a playlist, whose animation says nothing about the album.
fn score(term: &str, artist: &str, album: Option<&str>, attributes: &Value) -> Option<i32> {
    let text =
        |k: &str| attributes.get(k).and_then(Value::as_str).unwrap_or_default().to_lowercase();
    let (name, by, on) = (text("name"), text("artistName"), text("albumName"));
    let (term, artist) = (term.to_lowercase(), artist.to_lowercase());
    let has = |s: &str, words: &[&str]| words.iter().any(|w| s.contains(w));
    if has(&name, &["playlist", "set list", "essentials", "session"])
        || has(
            &on,
            &[
                "playlist",
                "set list",
                "essentials",
                "dj mix",
                "mixed",
                "apple music",
                "today's hits",
                "session",
            ],
        )
    {
        return None;
    }
    if name.is_empty() || by.is_empty() || !(by.contains(&artist) || artist.contains(&by)) {
        return None;
    }
    let mut score = if by == artist { 10 } else { 5 };
    score += if name == term {
        15
    } else if name.contains(&term) || term.contains(&name) {
        7
    } else {
        -10
    };
    for word in ["deluxe", "expanded", "remastered", "remix", "version", "edit", "mix", "bonus"] {
        score += match (term.contains(word), name.contains(word)) {
            (true, true) => 5,
            (false, true) => -3,
            _ => 0,
        };
    }
    if let Some(album) = album.map(str::to_lowercase).filter(|a| !a.is_empty() && !on.is_empty()) {
        if on == album {
            score += 20;
        } else if on.contains(&album) || album.contains(&on) {
            score += 10;
        }
    }
    Some(score)
}

const MIN_SCORE: i32 = 12;

// --- Apple ------------------------------------------------------------------------------------

/// Apple serves the pictures from these, and nothing else is ever fetched or played.
fn trusted(url: &str) -> bool {
    let Ok(url) = tauri::Url::parse(url) else { return false };
    let host = url.host_str().unwrap_or_default();
    url.scheme() == "https" && (host.ends_with(".apple.com") || host.ends_with(".mzstatic.com"))
}

/// The moving picture of an artist: any of the shapes Apple made it in, the widest first.
fn artist_motion(attributes: &Value) -> Option<String> {
    let video = attributes.get("editorialVideo")?.as_object()?;
    let url = |v: &Value| v.get("video")?.as_str().filter(|u| trusted(u)).map(str::to_owned);
    ["motionArtistWide16x9", "motionArtistFullscreen16x9", "motionDetailRaw", "motionDetailSquare"]
        .iter()
        .find_map(|k| url(video.get(*k)?))
        .or_else(|| video.values().find_map(url))
}

fn motion_url(attributes: &Value) -> Option<String> {
    let video = attributes.get("editorialVideo")?;
    ["motionDetailRaw", "motionDetailSquare", "motionDetailTall", "motionDetailStatic"]
        .iter()
        .find_map(|k| video.get(k)?.get("video")?.as_str())
        .filter(|u| trusted(u))
        .map(str::to_owned)
}

fn jwt_payload(jwt: &str) -> Option<Value> {
    let body = jwt.split('.').nth(1)?.trim_end_matches('=');
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The web player's own token in one of its scripts, with when it expires. The script holds others.
fn find_token(script: &str, now: i64) -> Option<(String, i64)> {
    static JWT: LazyLock<Regex> = LazyLock::new(|| {
        rx(r"eyJ[A-Za-z0-9\-_=]{10,}\.[A-Za-z0-9\-_=]{10,}\.[A-Za-z0-9\-_=]{10,}")
    });
    JWT.find_iter(script).find_map(|m| {
        let payload = jwt_payload(m.as_str())?;
        let exp = payload.get("exp")?.as_i64()?;
        (payload.get("iss")?.as_str()? == "AMPWebPlay" && exp > now + 300)
            .then(|| (m.as_str().to_owned(), exp - 300))
    })
}

#[derive(Default)]
struct Token {
    value: Option<(String, i64)>,
    /// Not before this: a page that changed shape is not read again on every song.
    retry_at: i64,
}

static TOKEN: LazyLock<tokio::sync::Mutex<Token>> = LazyLock::new(Default::default);

async fn page(url: &str) -> Option<String> {
    let res = http::client()
        .get(url)
        .header("User-Agent", http::WEB_UA)
        .timeout(TIMEOUT)
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    res.text().await.ok()
}

/// The token Apple's web player reads the public catalogue with.
async fn token() -> Result<String, Unavailable> {
    let mut held = TOKEN.lock().await;
    let now = now_secs();
    if let Some((token, _)) = held.value.as_ref().filter(|(_, until)| now < *until) {
        return Ok(token.clone());
    }
    if now < held.retry_at {
        return Err(Unavailable);
    }
    static SCRIPT: LazyLock<Regex> = LazyLock::new(|| rx(r#"src="(/[^"/][^"]*\.js)""#));
    let html = page(APPLE).await.unwrap_or_default();
    let mut scripts: Vec<&str> =
        SCRIPT.captures_iter(&html).filter_map(|c| c.get(1)).map(|m| m.as_str()).collect();
    scripts.sort_by_key(|s| !s.contains("index"));
    scripts.dedup();
    for script in scripts.into_iter().take(4) {
        let Some(js) = page(&format!("{APPLE}{script}")).await else { continue };
        if let Some(found) = find_token(&js, now) {
            held.value = Some(found.clone());
            return Ok(found.0);
        }
    }
    tracing::warn!("animated covers: no catalogue token on Apple's page");
    held.retry_at = now + 600;
    Err(Unavailable)
}

pub(crate) async fn catalog(path_and_query: &str) -> Result<Value, Unavailable> {
    let token = token().await?;
    let res = http::client()
        .get(format!("{AMP}/{path_and_query}"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Origin", APPLE)
        .header("Referer", format!("{APPLE}/"))
        .header("User-Agent", http::WEB_UA)
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|_| Unavailable)?;
    let status = res.status();
    if status == 401 || status == 403 {
        // Read a new one next time, but not at once.
        let mut held = TOKEN.lock().await;
        held.value = None;
        held.retry_at = now_secs() + 600;
    }
    if !status.is_success() {
        return Err(Unavailable);
    }
    let body = res.text().await.map_err(|_| Unavailable)?;
    serde_json::from_str(&body).map_err(|_| Unavailable)
}

/// The album a search result belongs to. A song names it in its address only
/// (`…/us/album/<name>/<album id>?i=<song id>`). Never a playlist (`pl.…`).
fn album_id(item: &Value) -> Option<&str> {
    let id =
        item.pointer("/relationships/albums/data/0/id").and_then(Value::as_str).or_else(|| {
            let (_, album) = item.pointer("/attributes/url")?.as_str()?.split_once("/album/")?;
            album.split('?').next()?.rsplit('/').next()
        })?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// The results worth asking about, best first. With the album known, only results of that album: a
/// hit is on its own album and on every compilation, and a compilation's loop is another cover.
fn candidates<'a>(
    kind: &str,
    term: &str,
    artist: &str,
    album: Option<&str>,
    rows: &'a [Value],
) -> Vec<&'a Value> {
    let (wanted, field) =
        if kind == "albums" { (Some(term), "name") } else { (album, "albumName") };
    let mut rows: Vec<(i32, &Value)> = rows
        .iter()
        .filter_map(|row| {
            let attributes = row.get("attributes")?;
            let on = attributes.get(field).and_then(Value::as_str).unwrap_or_default();
            if wanted.is_some_and(|wanted| !same_album(wanted, on)) {
                return None;
            }
            Some((score(term, artist, album, attributes)?, row))
        })
        .filter(|(score, _)| *score >= MIN_SCORE)
        .collect();
    rows.sort_by_key(|(score, _)| -score);
    // The best few are editions of one album, asked for one by one. With no album to check them
    // against they are different albums, so only the best one counts.
    rows.truncate(if wanted.is_some() { 4 } else { 1 });
    rows.into_iter().map(|(_, row)| row).collect()
}

async fn search(
    kind: &str,
    term: &str,
    artist: &str,
    album: Option<&str>,
) -> Result<Option<String>, Unavailable> {
    let mut query = format!("{artist} {term}");
    if let Some(album) = album.filter(|a| !norm(&query).contains(&norm(a))) {
        query = format!("{query} {album}");
    }
    let found = catalog(&format!(
        "us/search?term={}&types={kind}&limit=10&extend=editorialVideo&include=albums",
        urlencoding::encode(&query)
    ))
    .await?;
    let empty = Vec::new();
    let rows =
        found.pointer(&format!("/results/{kind}/data")).and_then(Value::as_array).unwrap_or(&empty);
    let mut asked = Vec::new();
    for row in candidates(kind, term, artist, album, rows) {
        if let Some(url) = row.get("attributes").and_then(motion_url) {
            return Ok(Some(url));
        }
        // An album row carries its own answer; a song's is on its album.
        let Some(id) = album_id(row).filter(|_| kind == "songs") else { continue };
        if asked.contains(&id) {
            continue;
        }
        asked.push(id);
        let album = catalog(&format!("us/albums/{id}?extend=editorialVideo")).await?;
        if let Some(url) = album.pointer("/data/0/attributes").and_then(motion_url) {
            return Ok(Some(url));
        }
    }
    Ok(None)
}

async fn edge(key: &str, album: Option<&str>) -> Option<String> {
    let res = http::client()
        .get(format!("{EDGE}?k={}", urlencoding::encode(key)))
        .timeout(Duration::from_millis(1500))
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let v: Value = serde_json::from_str(&res.text().await.ok()?).ok()?;
    let artwork = v.get("artwork")?;
    let on = artwork.get("albumName").and_then(Value::as_str).filter(|on| !on.is_empty());
    if album.zip(on).is_some_and(|(album, on)| !same_album(album, on)) {
        return None;
    }
    ["animated", "videoUrl"]
        .iter()
        .find_map(|k| artwork.get(k)?.as_str().filter(|u| u.contains(".m3u8") && trusted(u)))
        .map(str::to_owned)
}

/// The album's loop, as the address of its HLS playlist.
async fn find(
    key: &str,
    title: &str,
    artist: &str,
    album: Option<&str>,
) -> Result<Option<String>, Unavailable> {
    if let Some(url) = edge(key, album).await {
        return Ok(Some(url));
    }
    if let Some(album) = album {
        if let Some(url) = search("albums", album, artist, None).await? {
            return Ok(Some(url));
        }
    }
    search("songs", &plain_title(title), artist, album).await
}

// --- The video --------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct Rendition {
    uri: String,
    width: u32,
    height: u32,
    bandwidth: u32,
    h264: bool,
}

fn renditions(master: &str) -> Vec<Rendition> {
    static LINE: LazyLock<Regex> =
        LazyLock::new(|| rx(r"#EXT-X-STREAM-INF:([^\r\n]*)\r?\n([^\s#]\S*)"));
    static SIZE: LazyLock<Regex> = LazyLock::new(|| rx(r"RESOLUTION=(\d+)x(\d+)"));
    static RATE: LazyLock<Regex> = LazyLock::new(|| rx(r"(?:^|,)(?:AVERAGE-)?BANDWIDTH=(\d+)"));
    LINE.captures_iter(master)
        .filter_map(|c| {
            let attributes = c.get(1)?.as_str();
            let size = SIZE.captures(attributes)?;
            Some(Rendition {
                uri: c.get(2)?.as_str().to_owned(),
                width: size[1].parse().ok()?,
                height: size[2].parse().ok()?,
                bandwidth: RATE.captures(attributes)?[1].parse().ok()?,
                h264: attributes.contains("CODECS=\"avc1"),
            })
        })
        .collect()
}

/// H.264 only: Apple's others are 10-bit HEVC, which most webviews cannot play. The narrowest that
/// covers `side`, else the largest, and the lightest of those.
fn pick(all: Vec<Rendition>, side: u32) -> Option<Rendition> {
    let pool: Vec<Rendition> = all.into_iter().filter(|r| r.h264).collect();
    let covers = |r: &&Rendition| r.width >= side && r.height >= side;
    let width = pool
        .iter()
        .filter(covers)
        .map(|r| r.width)
        .min()
        .or_else(|| pool.iter().map(|r| r.width).max())?;
    pool.into_iter().filter(|r| r.width == width).min_by_key(|r| r.bandwidth)
}

/// The one mp4 a rendition's playlist cuts into byte ranges, whole and playable as it is. `None`
/// for a playlist of separate files.
fn single_file(playlist: &str) -> Option<&str> {
    static MAP: LazyLock<Regex> = LazyLock::new(|| rx(r#"#EXT-X-MAP:[^\r\n]*URI="([^"]+)""#));
    let file = MAP.captures(playlist)?.get(1)?.as_str();
    let mut parts =
        playlist.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    parts.all(|p| p == file).then_some(file)
}

fn join(base: &str, uri: &str) -> Option<String> {
    let url = tauri::Url::parse(base).ok()?.join(uri).ok()?.to_string();
    trusted(&url).then_some(url)
}

async fn download(playlist_url: &str, side: u32) -> Option<Vec<u8>> {
    let master = page(playlist_url).await?;
    let media = match pick(renditions(&master), side) {
        Some(r) => join(playlist_url, &r.uri)?,
        None => return None,
    };
    let playlist = page(&media).await?;
    let file = join(&media, single_file(&playlist)?)?;
    let res = http::client()
        .get(file)
        .header("User-Agent", http::WEB_UA)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let mut bytes = Vec::new();
    let mut body = res.bytes_stream();
    while let Some(chunk) = body.next().await {
        bytes.extend_from_slice(&chunk.ok()?);
        if bytes.len() > MAX_VIDEO {
            return None;
        }
    }
    (!bytes.is_empty()).then_some(bytes)
}

/// Delete the loops not seen for longest until the folder fits in `limit`.
fn trim_cache(dir: &Path, limit: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    for (_, len, path) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= len;
        }
    }
}

fn read_cached(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok().filter(|b| !b.is_empty())?;
    // Reading is what keeps it: `trim_cache` goes by this date.
    if let Ok(file) = std::fs::File::options().append(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
    Some(bytes)
}

fn write_cached(path: &Path, bytes: &[u8]) {
    let Some(dir) = path.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    // Written aside and renamed, so a crash never leaves half a video under the real name.
    let part = path.with_extension("part");
    if std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path)).is_ok() {
        trim_cache(dir, CACHE_BYTES);
    }
}

pub fn cache_dir(app: &tauri::AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir()).join("canvas-cache")
}

/// The animated cover of a song's album as an mp4, or nothing at all when it has none (most do
/// not), it could not be reached, or the setting is off. The still cover stays either way, so there
/// is no error to report.
#[tauri::command]
pub async fn animated_cover(
    state: State<'_, Arc<AppState>>,
    title: String,
    artists: String,
    album: Option<String>,
    video_id: String,
    sharp: bool,
) -> Result<tauri::ipc::Response, String> {
    let nothing = || Ok(tauri::ipc::Response::new(Vec::new()));
    if state.db.get_setting("animated_covers").as_deref() == Some("false") {
        return nothing();
    }
    let artist = first_artist(&artists);
    let album = album.as_deref().map(str::trim).filter(|a| !a.is_empty());
    let side = if sharp { WIDE_SIDE } else { SIDE };
    if let Some(key) = album_key(artist, album, &title) {
        // "2": the answers kept before `same_album` could be another album's cover.
        let kept = format!("2|{key}");
        if let Some(url) = address(&state, &kept, find(&key, &title, artist, album)).await {
            return video_at(&state, &url, side).await;
        }
    }
    let playing = state.current_item().await.filter(|i| i.video_id == video_id);
    let Some(item) = playing.filter(|_| album.is_none()) else { return nothing() };
    let of_record = async {
        let record = covers::record_of(&item).await.map_err(|()| Unavailable)?;
        let Some((artist, album)) = record else { return Ok(None) };
        let artist = first_artist(&artist);
        let Some(key) = album_key(artist, Some(&album), &title) else { return Ok(None) };
        find(&key, &title, artist, Some(&album)).await
    };
    match address(&state, &format!("record|{video_id}"), of_record).await {
        Some(url) if plays(&state, &video_id).await => video_at(&state, &url, side).await,
        _ => nothing(),
    }
}

async fn plays(state: &AppState, video_id: &str) -> bool {
    state.current_item().await.is_some_and(|i| i.video_id == video_id)
}

/// The moving picture of the artist whose photo stands in for the playing song's cover, as
/// [`animated_cover`] answers. Nothing for a song with a cover.
#[tauri::command]
pub async fn animated_stand_in(
    state: State<'_, Arc<AppState>>,
    video_id: String,
    sharp: bool,
) -> Result<tauri::ipc::Response, String> {
    let nothing = || Ok(tauri::ipc::Response::new(Vec::new()));
    if state.db.get_setting("animated_covers").as_deref() == Some("false") {
        return nothing();
    }
    let Some(channel) = covers::stood_in_by(&state.db, &video_id) else { return nothing() };
    let of_artist = async {
        let client = crate::commands::metadata_client(&state).map_err(|_| Unavailable)?;
        let page = state.it.artist(client, &channel).await.map_err(|_| Unavailable)?;
        let records = page.sections.iter().flat_map(|s| &s.items);
        let records = records.filter(|i| i.kind == "song" || i.kind == "album").map(|i| &i.title);
        let titles: Vec<String> =
            page.top_songs.iter().map(|s| &s.title).chain(records).cloned().collect();
        artist_of(page.name.as_deref().unwrap_or_default(), &titles).await
    };
    // Kept as `animated_day` keeps it.
    match address(&state, &format!("day|{channel}"), of_artist).await {
        Some(url) if plays(&state, &video_id).await => {
            video_at(&state, &url, if sharp { WIDE_SIDE } else { SIDE }).await
        }
        _ => nothing(),
    }
}

/// The moving picture of the artist at `artist` in Apple's catalogue (`us/471744`), as
/// [`animated_cover`] answers.
#[tauri::command]
pub async fn animated_artist(
    state: State<'_, Arc<AppState>>,
    artist: String,
) -> Result<tauri::ipc::Response, String> {
    let known = artist.split_once('/').filter(|(store, id)| {
        store.len() == 2
            && store.bytes().all(|b| b.is_ascii_lowercase())
            && !id.is_empty()
            && id.bytes().all(|b| b.is_ascii_digit())
    });
    let on = state.db.get_setting("animated_covers").as_deref() != Some("false");
    let Some((store, id)) = known.filter(|_| on) else {
        return Ok(tauri::ipc::Response::new(Vec::new()));
    };
    let find = async {
        let path = format!("{store}/artists/{id}?extend=editorialVideo");
        let found = catalog(&path).await?;
        Ok(found.pointer("/data/0/attributes").and_then(artist_motion))
    };
    video_of(&state, &format!("artist|{artist}"), find, SIDE).await
}

/// The song that opens the day's mix, for its album's cover.
#[derive(serde::Deserialize)]
pub struct Lead {
    title: String,
    artists: String,
    album: Option<String>,
}

/// The moving picture behind "Tu sonido de hoy": the day's artist's own, else the cover of the album
/// the mix opens with, as [`animated_cover`] answers. `channel` is the artist's on YouTube Music and
/// `titles` what their page lists.
#[tauri::command]
pub async fn animated_day(
    state: State<'_, Arc<AppState>>,
    channel: Option<String>,
    artist: String,
    titles: Vec<String>,
    lead: Option<Lead>,
) -> Result<tauri::ipc::Response, String> {
    let nothing = || Ok(tauri::ipc::Response::new(Vec::new()));
    if state.db.get_setting("animated_covers").as_deref() == Some("false") {
        return nothing();
    }
    // Without titles there is nothing to know the artist by, and nothing to remember about them.
    if let Some(channel) = channel.filter(|_| !titles.is_empty()) {
        let key = format!("day|{channel}");
        if let Some(url) = address(&state, &key, artist_of(&artist, &titles)).await {
            return video_at(&state, &url, WIDE_SIDE).await;
        }
    }
    let Some(lead) = lead else { return nothing() };
    let artist = first_artist(&lead.artists);
    let album = lead.album.as_deref().map(str::trim).filter(|a| !a.is_empty());
    let Some(key) = album_key(artist, album, &lead.title) else { return nothing() };
    video_of(&state, &format!("2|{key}"), find(&key, &lead.title, artist, album), WIDE_SIDE).await
}

/// Whether two catalogues are one artist's: two titles in common, or one when either has three or
/// fewer. The rule of Aura on Android (`sameArtistCatalog`): a namesake's picture is worse than none.
fn same_catalogue(theirs: &[String], ours: &[String]) -> bool {
    let names = |list: &[String]| -> HashSet<String> {
        list.iter()
            .map(|t| norm(plain_title(t).trim_end_matches(" - Single").trim_end_matches(" - EP")))
            .filter(|t| !t.is_empty())
            .collect()
    };
    let (theirs, ours) = (names(theirs), names(ours));
    let shared = theirs.intersection(&ours).count();
    shared >= 2 || (shared == 1 && theirs.len().min(ours.len()) <= 3)
}

/// The moving picture of the artist of this name who has made `titles`.
async fn artist_of(name: &str, titles: &[String]) -> Result<Option<String>, Unavailable> {
    let path = format!("us/search?term={}&types=artists&limit=5", urlencoding::encode(name));
    let found = catalog(&path).await?;
    let rows = found.pointer("/results/artists/data").and_then(Value::as_array);
    let named = rows.into_iter().flatten().filter(|r| {
        let theirs = r.pointer("/attributes/name").and_then(Value::as_str);
        theirs.is_some_and(|theirs| norm(theirs) == norm(name))
    });
    for id in named.filter_map(|r| r.get("id")?.as_str()).take(3) {
        let views = "top-songs,full-albums,singles";
        let path = format!("us/artists/{id}?extend=editorialVideo&views={views}");
        let found = catalog(&path).await?;
        let Some(artist) = found.pointer("/data/0") else { continue };
        let Some(url) = artist.get("attributes").and_then(artist_motion) else { continue };
        let theirs: Vec<String> = views
            .split(',')
            .filter_map(|v| artist.get("views")?.get(v)?.get("data")?.as_array())
            .flatten()
            .filter_map(|r| Some(r.pointer("/attributes/name")?.as_str()?.to_owned()))
            .collect();
        if same_catalogue(&theirs, titles) {
            return Ok(Some(url));
        }
    }
    Ok(None)
}

/// The video whose address is kept under `kept`, or that `find` finds, downloaded once.
async fn video_of(
    state: &AppState,
    kept: &str,
    find: impl std::future::Future<Output = Result<Option<String>, Unavailable>>,
    side: u32,
) -> Result<tauri::ipc::Response, String> {
    match address(state, kept, find).await {
        Some(url) => video_at(state, &url, side).await,
        None => Ok(tauri::ipc::Response::new(Vec::new())),
    }
}

/// The address kept under `kept`, or the one `find` finds, kept from then on.
async fn address(
    state: &AppState,
    kept: &str,
    find: impl std::future::Future<Output = Result<Option<String>, Unavailable>>,
) -> Option<String> {
    match state.db.get_canvas(kept, now_secs()) {
        Some(known) => known,
        None => {
            let (url, ttl) = match find.await {
                Ok(Some(url)) => (Some(url), HIT_TTL),
                Ok(None) => (None, NONE_TTL),
                Err(Unavailable) => (None, FAILED_TTL),
            };
            state.db.put_canvas(kept, url.as_deref(), now_secs() + ttl);
            url
        }
    }
}

/// The video at `url`, downloaded once for each `side`.
async fn video_at(state: &AppState, url: &str, side: u32) -> Result<tauri::ipc::Response, String> {
    let name = format!("{:x}", Md5::digest(url.as_bytes()));
    let name = if side == SIDE { name } else { format!("{name}-{side}") };
    let path = cache_dir(&state.app).join(format!("{name}.mp4"));
    let cached = path.clone();
    let read = tauri::async_runtime::spawn_blocking(move || read_cached(&cached)).await;
    if let Some(bytes) = read.ok().flatten() {
        return Ok(tauri::ipc::Response::new(bytes));
    }
    let Some(bytes) = download(url, side).await else {
        tracing::debug!("animated cover: the video did not download");
        return Ok(tauri::ipc::Response::new(Vec::new()));
    };
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        write_cached(&path, &bytes);
        bytes
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn songs_of_one_album_share_a_key() {
        let key = |artists: &str| album_key(first_artist(artists), Some("Un Verano Sin Ti"), "x");
        assert_eq!(key("Bad Bunny").as_deref(), Some("al|badbunny|unveranosinti"));
        assert_eq!(key("Bad Bunny & Jhayco"), key("Bad Bunny"));
        assert_eq!(key("Bad Bunny, Jhayco"), key("Bad Bunny"));
        assert_eq!(key("Bad Bunny feat. Jhayco"), key("Bad Bunny"));
        assert_eq!(album_key("Rosalía", None, "Saoko").as_deref(), Some("so|rosalía|saoko"));
        assert_eq!(album_key("Rosalía", Some(" "), "Saoko").as_deref(), Some("so|rosalía|saoko"));
        assert_eq!(album_key("", Some("a"), "b"), None);
        assert_eq!(first_artist("Daft Punk"), "Daft Punk");
    }

    #[test]
    fn titles_lose_what_youtube_adds() {
        assert_eq!(plain_title("Levitating (feat. DaBaby)"), "Levitating");
        assert_eq!(plain_title("Song [4K]  (Official Music Video)"), "Song");
        assert_eq!(plain_title("Heroes - Remastered 2011"), "Heroes");
        assert_eq!(plain_title("Twenty-one (Interlude)"), "Twenty-one (Interlude)");
    }

    #[test]
    fn the_right_result_wins() {
        let row = |name: &str, by: &str, on: &str| json!({ "name": name, "artistName": by, "albumName": on });
        let s = |r: Value| score("Hello", "Adele", Some("25"), &r);
        assert_eq!(s(row("Hello", "Adele", "25")), Some(45));
        assert!(
            s(row("Hello (Remix)", "Adele", "Hits")).unwrap()
                < s(row("Hello", "Adele", "Hits")).unwrap()
        );
        assert!(s(row("Skyfall", "Adele", "Skyfall")).unwrap() < MIN_SCORE);
        assert_eq!(s(row("Hello", "Lionel Richie", "25")), None);
        assert_eq!(s(row("Hello", "Adele", "Adele Essentials")), None);
    }

    #[test]
    fn an_edition_is_the_same_album_and_a_compilation_is_not() {
        assert!(same_album("Super Trouper", "Super Trouper (Bonus Track Version)"));
        assert!(same_album("Abbey Road", "Abbey Road - Remastered 2009"));
        assert!(same_album("Levitating", "Levitating - Single"));
        assert!(same_album("(What's the Story)", "(What's The Story)"));
        assert!(!same_album("Super Trouper", "ABBA Gold: Greatest Hits"));
        assert!(!same_album("ABBA", "ABBA Gold: Greatest Hits"));
        assert!(!same_album("25", "2525"));
    }

    #[test]
    fn a_song_never_takes_the_cover_of_a_compilation() {
        let row = |on: &str| json!({ "attributes": { "name": "Super Trouper", "artistName": "ABBA", "albumName": on } });
        let rows = [row("ABBA Gold: Greatest Hits"), row("Super Trouper (Bonus Track Version)")];
        let found = |album| candidates("songs", "Super Trouper", "ABBA", album, &rows);
        assert_eq!(found(Some("Super Trouper")), [&rows[1]]);
        assert!(found(Some("The Visitors")).is_empty());
        assert_eq!(found(None).len(), 1);
        let gold = [json!({ "attributes": { "name": "ABBA Gold", "artistName": "ABBA" } })];
        assert!(candidates("albums", "ABBA", "ABBA", None, &gold).is_empty());
    }

    #[test]
    fn reads_the_motion_video_and_nothing_foreign() {
        let ev = |k: &str, u: &str| json!({ "editorialVideo": { k: { "video": u } } });
        let ok = "https://mvod.itunes.apple.com/a/b.m3u8";
        assert_eq!(motion_url(&ev("motionDetailSquare", ok)).as_deref(), Some(ok));
        assert_eq!(motion_url(&ev("motionDetailTall", "https://apple.com.evil.test/a")), None);
        assert_eq!(motion_url(&json!({})), None);
        assert!(!trusted("http://a.apple.com/x"));
    }

    #[test]
    fn a_namesake_is_not_the_artist() {
        let list = |titles: &[&str]| titles.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        let ours = list(&["Pintándote", "MAYDAY", "Nadie Como Tú", "Hipotenusa"]);
        let theirs = list(&["Pintándote - Single", "Mayday", "ABCD (feat. Alex Zurdo)", "DUAL"]);
        assert!(same_catalogue(&theirs, &ours));
        let namesake = list(&["Mayday", "Runaway", "Home", "Storm"]);
        assert!(!same_catalogue(&namesake, &ours), "one title is chance");
        assert!(same_catalogue(&list(&["Mayday - EP"]), &ours), "unless it is all they have");
        assert!(!same_catalogue(&[], &ours));
    }

    #[test]
    fn a_song_leads_to_its_album() {
        let url = "https://music.apple.com/us/album/levitating/1538003494?i=1538003843";
        assert_eq!(album_id(&json!({ "attributes": { "url": url } })), Some("1538003494"));
        let listed = json!({ "relationships": { "albums": { "data": [{ "id": "12" }] } } });
        assert_eq!(album_id(&listed), Some("12"));
        let playlist = "https://music.apple.com/us/playlist/x/pl.123";
        assert_eq!(album_id(&json!({ "attributes": { "url": playlist } })), None);
    }

    #[test]
    fn finds_the_web_players_token_among_others() {
        let jwt = |payload: Value| {
            let b = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.to_string());
            format!("eyJhbGciOiJFUzI1NiJ9.{b}.c2lnbmF0dXJlLXNpZ25hdHVyZQ")
        };
        let other = jwt(json!({ "iss": "someone", "exp": 99_999 }));
        let old = jwt(json!({ "iss": "AMPWebPlay", "exp": 1_000 }));
        let good = jwt(json!({ "iss": "AMPWebPlay", "exp": 99_999 }));
        let script = format!(r#"a="{other}",b="{old}",c="{good}""#);
        assert_eq!(find_token(&script, 5_000), Some((good, 99_699)));
        assert_eq!(find_token("nothing", 5_000), None);
    }

    const MASTER: &str = "#EXTM3U\n\
        #EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=900,BANDWIDTH=1000,CODECS=\"avc1.64001f\",RESOLUTION=486x486\n\
        s.m3u8\n\
        #EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=3000,BANDWIDTH=4000,CODECS=\"avc1.64001f\",RESOLUTION=768x768\n\
        m-big.m3u8\n\
        #EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=2000,BANDWIDTH=2500,CODECS=\"avc1.64001f\",RESOLUTION=768x768\n\
        m.m3u8\n\
        #EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=1500,BANDWIDTH=1600,CODECS=\"hvc1.2.4\",RESOLUTION=768x768\n\
        hevc.m3u8\n\
        #EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1,CODECS=\"avc1\",RESOLUTION=768x768,URI=\"i.m3u8\"\n";

    #[test]
    fn an_artist_moves_in_the_widest_shape_there_is() {
        let video = |name: &str| serde_json::json!({ "video": format!("https://mvod.itunes.apple.com/{name}.m3u8") });
        let square =
            serde_json::json!({ "editorialVideo": { "motionArtistSquare1x1": video("square") } });
        assert!(artist_motion(&square).unwrap().ends_with("square.m3u8"));
        let both = serde_json::json!({ "editorialVideo": {
            "motionArtistSquare1x1": video("square"), "motionArtistWide16x9": video("wide") } });
        assert!(artist_motion(&both).unwrap().ends_with("wide.m3u8"));
        let foreign = serde_json::json!({ "editorialVideo": {
            "motionArtistWide16x9": { "video": "https://example.com/a.m3u8" } } });
        assert_eq!(artist_motion(&foreign), None);
        assert_eq!(artist_motion(&serde_json::json!({})), None);
    }

    #[test]
    fn picks_the_lightest_h264_that_covers_the_picture() {
        assert_eq!(renditions(MASTER).len(), 4);
        assert_eq!(pick(renditions(MASTER), 700).unwrap().uri, "m.m3u8");
        assert_eq!(pick(renditions(MASTER), 400).unwrap().uri, "s.m3u8");
        assert_eq!(pick(renditions(MASTER), 2000).unwrap().uri, "m.m3u8");
        assert_eq!(pick(Vec::new(), 700), None);
    }

    #[test]
    fn only_a_single_file_playlist_is_taken() {
        let one = "#EXTM3U\n#EXT-X-MAP:URI=\"v.mp4\",BYTERANGE=\"800@0\"\n#EXTINF:4,\n#EXT-X-BYTERANGE:9@800\nv.mp4\n";
        assert_eq!(single_file(one), Some("v.mp4"));
        assert_eq!(single_file("#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4,\n1.m4s\n"), None);
        assert_eq!(single_file("#EXTM3U\n"), None);
        assert_eq!(
            join("https://a.apple.com/x/y.m3u8", "v.mp4").as_deref(),
            Some("https://a.apple.com/x/v.mp4")
        );
        assert_eq!(join("https://a.apple.com/x/y.m3u8", "https://evil.test/v.mp4"), None);
    }

    #[test]
    fn the_cache_drops_the_least_recent() {
        let dir = std::env::temp_dir().join(format!("aura-canvas-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let day = |n: u64| std::time::UNIX_EPOCH + Duration::from_secs(n * 86_400);
        for (name, at) in [("old", 1), ("mid", 2), ("new", 3)] {
            let path = dir.join(name);
            std::fs::write(&path, [0; 10]).unwrap();
            std::fs::File::options()
                .append(true)
                .open(&path)
                .unwrap()
                .set_modified(day(at))
                .unwrap();
        }
        assert!(read_cached(&dir.join("old")).is_some(), "seen again, so it is the newest now");
        trim_cache(&dir, 20);
        assert!(dir.join("old").exists() && dir.join("new").exists() && !dir.join("mid").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Asks Apple: `cargo test -p aura-app --lib canvas::tests::live -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "network"]
    async fn live() {
        for (title, artist, album) in [
            ("Levitating", "Dua Lipa", Some("Future Nostalgia")),
            ("Tití Me Preguntó", "Bad Bunny", Some("Un Verano Sin Ti")),
            ("Levitating (feat. DaBaby)", "Dua Lipa", None),
        ] {
            let key = album_key(artist, album, title).unwrap();
            let url = find(&key, title, artist, album).await.unwrap().expect("this one has a loop");
            let bytes = download(&url, SIDE).await.expect("it downloads");
            println!("{key}: {} KB", bytes.len() / 1024);
            assert_eq!(&bytes[4..8], b"ftyp");
        }
        let titles = ["Pintándote", "MAYDAY", "Nadie Como Tú", "Hipotenusa"].map(str::to_owned);
        let url = artist_of("Alex Zurdo", &titles).await.unwrap().expect("their loop");
        println!("Alex Zurdo: {} KB", download(&url, WIDE_SIDE).await.unwrap().len() / 1024);
        let namesake = ["Nothing", "Of", "His"].map(str::to_owned);
        assert_eq!(artist_of("Alex Zurdo", &namesake).await.unwrap(), None);
        // Its own album has no loop; ABBA Gold, which has the song too, does.
        let (title, artist, album) = ("Super Trouper", "ABBA", Some("Super Trouper"));
        let key = album_key(artist, album, title).unwrap();
        assert_eq!(find(&key, title, artist, album).await.unwrap(), None);
        // Dua Lipa, Bad Bunny and ABBA.
        for id in ["1031397873", "1126808565", "372976"] {
            let v = catalog(&format!("us/artists/{id}?extend=editorialVideo")).await.unwrap();
            println!("{:?}", v.pointer("/data/0/attributes/editorialVideo"));
            let Some(url) = v.pointer("/data/0/attributes").and_then(artist_motion) else {
                continue;
            };
            println!("{id}: {url} {} KB", download(&url, SIDE).await.map_or(0, |b| b.len() / 1024));
        }
    }
}
