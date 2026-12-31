//! A large cover for a song when YouTube only has a small picture of it: the one playing, and the ones
//! on cards.
//!
//! A song somebody uploaded as a video carries a 400x225 frame, which the player view stretches over
//! half the screen. The record's own cover is looked for instead, in this order: YouTube's own audio
//! twin, the store's covers (Apple) and YouTube Music's own song. A song with none of them shows its
//! artist's photo, as in Aura on Android (`VideoSongCover.kt`), and only without one its own frame at
//! 1280x720.
//!
//! A cover of another record is worse than a small one. A store's cover is taken when it is the same
//! picture as the small one, whatever the names say, or when title, version, artist and length are
//! the song's and the record is not a compilation. A picture that is already a cover, only small, is
//! never swapped for another record's, and the user's own file keeps the cover it has.
//!
//! What was found is only shown: the queue, the history and the playlists keep the row they had.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use ::discography::item::seconds;
use image::imageops::{self, FilterType};
use image::RgbImage;
use innertube::models::metadata::split_artists;
use innertube::SongItem;
use regex::Regex;
use serde_json::Value;
use tauri::State;
use tokio::sync::Semaphore;

use crate::db::{now_secs, Db};
use crate::local_web;
use crate::state::AppState;

const DAY: i64 = 24 * 60 * 60;
const FOUND_TTL: i64 = 90 * DAY;
/// A frame, a photo or nothing: the record may be in the store by then.
const STAND_IN_TTL: i64 = 7 * DAY;
/// The artist's page did not answer.
const FOR_NOW_TTL: i64 = 60 * 60;
/// The stores' cuts of a recording differ by a few seconds of silence.
const LENGTH_SLACK: u32 = 6;
/// How alike two pictures must be to be the same one, from -1 to 1. The same cover recompressed and
/// resized scores above 0.95; two different ones of an artist stay under 0.7.
const SAME: f32 = 0.9;
const COMPARED: usize = 8;
const TRIES: usize = 3;
/// A shelf asks for all of its cards at once.
static CARDS: Semaphore = Semaphore::const_new(3);
/// Under this, a picture is not a high quality cover. The window's `SMALL_COVER`.
const SMALL: u32 = 500;
const RETRY: Duration = Duration::from_secs(20);

/// A source did not answer, or may not be asked right now.
#[derive(Debug)]
struct NoAnswer;

struct Found {
    url: String,
    /// How long it is good for: the record's cover, or what stands in for it.
    ttl: i64,
    /// The channel of the artist whose photo it is.
    of: Option<String>,
}

fn key(video_id: &str) -> String {
    format!("cover|{video_id}")
}

/// The picture to show for `item`: the larger one, once found, or its own.
pub fn shown(db: &Db, item: &SongItem) -> Option<String> {
    let better = db.get_canvas(&key(&item.video_id), now_secs()).flatten();
    better.or_else(|| item.thumbnail.clone())
}

fn host(url: &str) -> Option<String> {
    tauri::Url::parse(url).ok()?.host_str().map(str::to_owned)
}

fn is_frame(url: &str) -> bool {
    host(url).is_some_and(|h| h.ends_with("ytimg.com"))
}

fn is_google_art(url: &str) -> bool {
    host(url).is_some_and(|h| h.ends_with("googleusercontent.com") || h.ends_with("ggpht.com"))
}

fn stand_in_key(video_id: &str) -> String {
    format!("cover-of|{video_id}")
}

/// The channel of the artist whose photo stands in for the cover of `video_id`. `None` for a song with
/// a cover, and until the search is over.
pub fn stood_in_by(db: &Db, video_id: &str) -> Option<String> {
    db.get_canvas(&stand_in_key(video_id), now_secs()).flatten()
}

/// The record of a song that came as a video's frame, which its row does not name: its artist and
/// album.
pub async fn record_of(item: &SongItem) -> Result<Option<(String, String)>, ()> {
    if !item.thumbnail.as_deref().is_none_or(is_frame) {
        return Ok(None);
    }
    // Without its length no record can be told to be the song's.
    let Some(secs) = seconds(item.duration.as_deref()) else { return Err(()) };
    let names = names(item);
    let rows = store(&names).await.map_err(|_| ())?;
    let row = best(&rows, &names, item.album.as_deref(), Some(secs));
    Ok(row.map(|r| (r.artist.clone(), r.album.clone())))
}

/// Look for a larger picture of `item` if it needs one, and show it if `item` is playing by then.
/// `small`: the window drew the picture and it was small, which its address does not tell.
pub fn seek(state: &Arc<AppState>, item: &SongItem, small: bool) {
    static SEEKING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    let frame = item.thumbnail.as_deref().is_none_or(is_frame);
    if item.is_episode || !(small || frame) {
        return;
    }
    // The second is missing from what was found before it was kept.
    let known = |key: String| state.db.get_canvas(&key, now_secs()).is_some();
    if known(key(&item.video_id)) && known(stand_in_key(&item.video_id)) {
        return;
    }
    if !SEEKING.lock().unwrap().insert(item.video_id.clone()) {
        return;
    }
    let (state, item) = (state.clone(), item.clone());
    tauri::async_runtime::spawn(async move {
        for attempt in 0..TRIES {
            if attempt > 0 {
                tokio::time::sleep(RETRY).await;
                let playing = state.current_item().await;
                if playing.is_none_or(|p| p.video_id != item.video_id) {
                    break;
                }
            }
            let found = find(&state, &item).await;
            let ttl = found.as_ref().ok().map(|f| f.as_ref().map(|f| f.ttl));
            tracing::debug!(video_id = %item.video_id, ?ttl, "looked for a larger cover");
            if let Ok(found) = found {
                if keep(&state.db, &item.video_id, found).is_some() {
                    state.cover_found(&item.video_id).await;
                }
                break;
            }
        }
        SEEKING.lock().unwrap().remove(&item.video_id);
    });
}

fn keep(db: &Db, video_id: &str, found: Option<Found>) -> Option<String> {
    let ttl = found.as_ref().map_or(STAND_IN_TTL, |f| f.ttl);
    let (url, of) = found.map(|f| (f.url, f.of)).unzip();
    db.put_canvas(&stand_in_key(video_id), of.flatten().as_deref(), now_secs() + ttl);
    db.put_canvas(&key(video_id), url.as_deref(), now_secs() + ttl);
    url
}

/// The picture for a card of `song`, which came with a video's frame. `None`: there is no better one.
#[tauri::command]
pub async fn song_cover(
    state: State<'_, Arc<AppState>>,
    song: SongItem,
) -> Result<Option<String>, String> {
    let state = state.inner();
    let known = || state.db.get_canvas(&key(&song.video_id), now_secs());
    if let Some(known) = known() {
        return Ok(known);
    }
    if song.is_episode || !song.thumbnail.as_deref().is_none_or(is_frame) {
        return Ok(None);
    }
    let _turn = CARDS.acquire().await.map_err(|e| e.to_string())?;
    if let Some(known) = known() {
        return Ok(known);
    }
    let song = whole(state, song).await?;
    if song.is_episode {
        return Ok(keep(&state.db, &song.video_id, None));
    }
    let found = find(state, &song).await.map_err(|_| "no answer".to_owned())?;
    // Its record was not really looked for, which it will be when it plays.
    if song.duration.is_none() {
        return Ok(found.map(|f| f.url));
    }
    Ok(keep(&state.db, &song.video_id, found))
}

/// A card says little of its song: without its length no record can be told to be the song's, and one
/// of a podcast's episode looks the same.
async fn whole(state: &Arc<AppState>, card: SongItem) -> Result<SongItem, String> {
    let artist = card.artist_id.as_deref().is_some_and(|id| id.starts_with("UC"));
    if card.duration.is_some() && artist {
        return Ok(card);
    }
    let client = crate::commands::metadata_client(state)?;
    let next =
        state.it.next(client, Some(&card.video_id), None).await.map_err(|e| e.to_string())?;
    let row = next.items.into_iter().find(|i| i.video_id == card.video_id);
    Ok(row.map(|row| SongItem { thumbnail: card.thumbnail.clone(), ..row }).unwrap_or(card))
}

/// The window drew the playing song's cover and it came out small.
#[tauri::command]
pub async fn cover_is_small(
    state: State<'_, Arc<AppState>>,
    video_id: String,
) -> Result<(), String> {
    if let Some(item) = state.current_item().await.filter(|i| i.video_id == video_id) {
        seek(state.inner(), &item, true);
    }
    Ok(())
}

async fn find(state: &Arc<AppState>, item: &SongItem) -> Result<Option<Found>, NoAnswer> {
    let own = item.thumbnail.as_deref();
    let frame = own.is_none_or(is_frame);
    if let Some(twin) = item.counterpart_thumbnail.as_deref().filter(|u| frame && is_google_art(u))
    {
        return Ok(Some(Found { url: twin.to_owned(), ttl: FOUND_TTL, of: None }));
    }
    let picture = async {
        match own {
            Some(url) => picture(url).await,
            None => None,
        }
    };
    let names = names(item);
    let (picture, rows) = tokio::join!(picture, store(&names));
    let rows = rows?;
    if let Some(picture) = picture {
        if let Some(url) = same_cover(picture, &rows).await {
            return Ok(Some(Found { url, ttl: FOUND_TTL, of: None }));
        }
    }
    if !frame {
        // The user's own cover stays, and so does the record's when Google does have it large.
        let Some(url) = own.filter(|u| is_google_art(u)) else { return Ok(None) };
        let Some(whole) = self::picture(&google_large(url)).await else { return Err(NoAnswer) };
        if whole.width().min(whole.height()) >= SMALL {
            return Ok(None);
        }
        return Ok(artist_photo(state, item, &rows, &names).await?.map(|(url, of)| Found {
            url,
            ttl: STAND_IN_TTL,
            of: Some(of),
        }));
    }
    let secs = seconds(item.duration.as_deref());
    if let Some(row) = best(&rows, &names, item.album.as_deref(), secs) {
        return Ok(Some(Found { url: large(&row.art), ttl: FOUND_TTL, of: None }));
    }
    for (title, artist) in &names {
        let song = local_web::find_song(state, title, artist, secs.unwrap_or(0)).await;
        if let Some(url) = song.and_then(|s| s.thumbnail).filter(|u| is_google_art(u)) {
            return Ok(Some(Found { url, ttl: FOUND_TTL, of: None }));
        }
    }
    let photo = artist_photo(state, item, &rows, &names).await;
    let ttl = if photo.is_ok() { STAND_IN_TTL } else { FOR_NOW_TTL };
    if let Ok(Some((url, of))) = photo {
        return Ok(Some(Found { url, ttl, of: Some(of) }));
    }
    match wide_frame(&item.video_id).await {
        Some(url) => Ok(Some(Found { url, ttl, of: None })),
        None => photo.map(|_| None),
    }
}

/// Who and what to look for, the row's own names first. An upload by anyone else writes both in the
/// title: "Ricardo Montaner - Tan Enamorados".
fn names(item: &SongItem) -> Vec<(String, String)> {
    let artists = item.artist_names();
    let artist = artists.first().copied().unwrap_or_default().trim().to_owned();
    let title = crate::canvas::plain_title(&item.title);
    let mut all = Vec::new();
    if let Some((left, right)) = title.split_once(" - ") {
        let (left, right) = (left.trim().to_owned(), right.trim().to_owned());
        if !left.is_empty() && !right.is_empty() {
            all.push((right, left));
        }
    }
    if !artist.is_empty() && !title.is_empty() {
        all.insert(0, (title, artist));
    }
    all
}

// --- the store --------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct Row {
    title: String,
    artist: String,
    album: String,
    secs: u32,
    art: String,
}

/// The rows of the catalogue Apple's web player reads, the one the animated covers come from.
fn catalogue_rows(found: &Value) -> Vec<Row> {
    let data = found.pointer("/results/songs/data").and_then(Value::as_array);
    let row = |song: &Value| {
        let song = song.get("attributes")?;
        let text = |k: &str| song.get(k).and_then(Value::as_str).map(str::to_owned);
        // `…/{w}x{h}bb.jpg`
        let art = song.pointer("/artwork/url").and_then(Value::as_str)?;
        let secs = song.get("durationInMillis").and_then(Value::as_u64).unwrap_or(0) / 1000;
        Some(Row {
            title: text("name")?,
            artist: text("artistName")?,
            album: text("albumName")?,
            secs: u32::try_from(secs).ok()?,
            art: from_store(art)?,
        })
    };
    data.into_iter().flatten().filter_map(row).collect()
}

/// The rows of iTunes' public search, which answers without a token but only so often.
fn itunes_rows(body: &str) -> Option<Vec<Row>> {
    let body: Value = serde_json::from_str(body).ok()?;
    let row = |song: &Value| {
        let text = |k: &str| song.get(k).and_then(Value::as_str).map(str::to_owned);
        let secs = song.get("trackTimeMillis").and_then(Value::as_u64).unwrap_or(0) / 1000;
        Some(Row {
            title: text("trackName")?,
            artist: text("artistName")?,
            album: text("collectionName")?,
            secs: u32::try_from(secs).ok()?,
            art: from_store(&text("artworkUrl100")?)?,
        })
    };
    Some(body.get("results")?.as_array()?.iter().filter_map(row).collect())
}

/// Apple's picture host and no other, as its 100px file.
fn from_store(art: &str) -> Option<String> {
    let art = sized(art, 100);
    let ours = art.starts_with("https://") && host(&art)?.ends_with(".mzstatic.com");
    ours.then_some(art)
}

async fn search(term: &str, country: &str) -> Result<Vec<Row>, NoAnswer> {
    let path = format!("{country}/search?term={}&types=songs&limit=25", urlencoding::encode(term));
    if let Ok(found) = crate::canvas::catalog(&path).await {
        return Ok(catalogue_rows(&found));
    }
    if !crate::music_facts::may_ask_itunes() {
        return Err(NoAnswer);
    }
    let params = [("term", term), ("entity", "song"), ("limit", "25"), ("country", country)];
    let body = crate::music_facts::get("https://itunes.apple.com/search", &params).await;
    body.as_deref().and_then(itunes_rows).ok_or(NoAnswer)
}

/// What Apple sells of these names, by that singer only: a short answer is filled with others.
async fn store(names: &[(String, String)]) -> Result<Vec<Row>, NoAnswer> {
    let one = |(title, artist): &(String, String)| {
        let (term, artist) = (format!("{artist} {title}"), artist.clone());
        async move {
            let theirs = |r: &Row| {
                let mut by = split_artists(&r.artist);
                by.push(&r.artist);
                by.iter().any(|n| local_web::credits(&artist, n, &[]))
            };
            // Some records are sold in Latin America only.
            for country in ["us", "mx"] {
                let mut found = search(&term, country).await?;
                found.retain(theirs);
                if !found.is_empty() {
                    return Ok(found);
                }
            }
            Ok(Vec::new())
        }
    };
    let found = futures_util::future::try_join_all(names.iter().map(one)).await?;
    Ok(found.into_iter().flatten().collect())
}

/// The store's address for the picture `px` wide. It never makes one larger than it was given.
fn sized(art: &str, px: u32) -> String {
    match art.rsplit_once('/') {
        Some((base, _)) => format!("{base}/{px}x{px}bb.jpg"),
        None => art.to_owned(),
    }
}

fn large(art: &str) -> String {
    sized(art, 1200)
}

fn is_compilation(album: &str) -> bool {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(mejor(es)?|grandes|[ée]xitos|best of|greatest|hits|essentials?|collection|colecci[óo]n|antolog[íi]a|anthology|top \d+|karaoke|tribut[eo]|various|varios|playlist)\b",
        )
        .expect("a constant pattern")
    });
    WORDS.is_match(album)
}

/// The song's own record among `rows`, by its names and length.
fn best<'a>(
    rows: &'a [Row],
    names: &[(String, String)],
    album: Option<&str>,
    secs: Option<u32>,
) -> Option<&'a Row> {
    let secs = secs?;
    let is_it = |r: &&Row| {
        r.secs.abs_diff(secs) <= LENGTH_SLACK
            && names.iter().any(|(title, artist)| {
                local_web::title_key(title, artist) == local_web::title_key(&r.title, artist)
            })
    };
    let mut same = rows.iter().filter(is_it);
    match album.filter(|a| !a.trim().is_empty()) {
        Some(album) => same.find(|r| crate::canvas::same_album(album, &r.album)),
        None => same.find(|r| !is_compilation(&r.album)),
    }
}

// --- pictures ---------------------------------------------------------------------------------------

async fn picture(url: &str) -> Option<RgbImage> {
    let bytes = if url.contains("://") {
        let get = async {
            let r = crate::http::client().get(url).send().await.ok()?.error_for_status().ok()?;
            r.bytes().await.ok()
        };
        tokio::time::timeout(Duration::from_secs(10), get).await.ok()??.to_vec()
    } else {
        tokio::fs::read(url).await.ok()?
    };
    let decode = move || Some(image::load_from_memory(&bytes).ok()?.to_rgb8());
    tauri::async_runtime::spawn_blocking(decode).await.ok()?
}

/// The store's cover that is the same picture as `small`, large.
async fn same_cover(small: RgbImage, rows: &[Row]) -> Option<String> {
    let mut seen = HashSet::new();
    let arts: Vec<&str> =
        rows.iter().map(|r| r.art.as_str()).filter(|a| seen.insert(*a)).take(COMPARED).collect();
    let covers = futures_util::future::join_all(arts.iter().map(|a| picture(a))).await;
    let likeness = covers.iter().map(|c| c.as_ref().map_or(0.0, |c| alike(&small, c)));
    let (at, score) = likeness.enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
    (score >= SAME).then(|| large(arts[at]))
}

/// How alike a small picture and a square cover are. A video of a cover shows it whole in the
/// middle, or grown to the frame's width with its top and bottom cut.
fn alike(small: &RgbImage, cover: &RgbImage) -> f32 {
    let (w, h) = small.dimensions();
    let (cw, ch) = cover.dimensions();
    if w == 0 || h == 0 || cw == 0 || ch == 0 {
        return 0.0;
    }
    // A 4:3 YouTube picture is the 16:9 frame between two black bars.
    let (top, h) = if w * 3 == h * 4 { ((h - w * 9 / 16) / 2, w * 9 / 16) } else { (0, h) };
    let side = w.min(h);
    let middle =
        imageops::crop_imm(small, (w - side) / 2, top + (h - side) / 2, side, side).to_image();
    let whole = likeness(&middle, cover);
    if w <= h {
        return whole;
    }
    let strip = (ch * h / w).max(1);
    let frame = imageops::crop_imm(small, 0, top, w, h).to_image();
    let band = imageops::crop_imm(cover, 0, (ch - strip) / 2, cw, strip).to_image();
    whole.max(likeness(&frame, &band))
}

/// The correlation of two pictures' light, at a size where compression no longer counts.
fn likeness(a: &RgbImage, b: &RgbImage) -> f32 {
    const N: u32 = 24;
    let light = |img: &RgbImage| -> Vec<f32> {
        let img = imageops::grayscale(&imageops::resize(img, N, N, FilterType::Triangle));
        let light: Vec<f32> = img.pixels().map(|p| f32::from(p.0[0])).collect();
        let mean = light.iter().sum::<f32>() / light.len() as f32;
        light.into_iter().map(|l| l - mean).collect()
    };
    let (a, b) = (light(a), light(b));
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(x, y)| x * y).sum::<f32>();
    let size = (dot(&a, &a) * dot(&b, &b)).sqrt();
    // A plain picture is like any other plain one.
    if size < 24.0 * 24.0 * 16.0 {
        return 0.0;
    }
    dot(&a, &b) / size
}

/// The video's 1280x720 frame, when YouTube made one.
async fn wide_frame(video_id: &str) -> Option<String> {
    if video_id.len() != 11 {
        return None;
    }
    let url = format!("https://i.ytimg.com/vi/{video_id}/maxresdefault.jpg");
    let get = crate::http::client().head(&url).timeout(Duration::from_secs(10)).send();
    get.await.ok()?.status().is_success().then_some(url)
}

/// The same picture of Google's as large as a big player draws it.
fn google_large(url: &str) -> String {
    static SIZE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"=(w\d+-h\d+|s\d+)").expect("a constant pattern"));
    let large = |c: &regex::Captures| if c[1].starts_with('w') { "=w1200-h1200" } else { "=s1200" };
    SIZE.replace(url, large).into_owned()
}

/// The photo of the song's artist, and their channel. A channel that is not an artist's has an avatar
/// instead, and whoever uploaded a song is not who sings it: then the singer is the one its title names, if a song
/// of that title is theirs ("Hello - Adele" is not by anyone called Hello).
async fn artist_photo(
    state: &Arc<AppState>,
    item: &SongItem,
    rows: &[Row],
    names: &[(String, String)],
) -> Result<Option<(String, String)>, NoAnswer> {
    let client = crate::commands::metadata_client(state).map_err(|_| NoAnswer)?;
    let page = |id: String| async move {
        let page = state.it.artist(client, &id).await.map_err(|_| NoAnswer)?;
        let photo = page.thumbnail.filter(|u| page.avatar.is_none() && is_google_art(u));
        Ok::<_, NoAnswer>((photo, page.top_songs))
    };
    if let Some(id) = item.artist_id.clone().filter(|id| id.starts_with("UC")) {
        if let (Some(url), _) = page(id.clone()).await? {
            return Ok(Some((url, id)));
        }
    }
    for (title, artist) in names {
        let channel = local_web::artist_channel(state, artist).await.map_err(|_| NoAnswer)?;
        // The row's own channel was asked above.
        let Some(id) = channel.filter(|id| item.artist_id.as_ref() != Some(id)) else { continue };
        let (photo, songs) = page(id.clone()).await?;
        let sold = rows.iter().filter(|r| local_web::credits(artist, &r.artist, &[]));
        let mut theirs = sold.map(|r| &r.title).chain(songs.iter().map(|s| &s.title));
        if let Some(url) = photo.filter(|_| theirs.any(|t| same_title(t, title, artist))) {
            return Ok(Some((url, id)));
        }
    }
    Ok(None)
}

fn same_title(one: &str, other: &str, artist: &str) -> bool {
    local_web::title_key(one, artist) == local_web::title_key(other, artist)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(title: &str, album: &str, secs: u32) -> Row {
        let art = format!("https://is1-ssl.mzstatic.com/{album}/100x100bb.jpg");
        Row {
            title: title.into(),
            artist: "Ricardo Montaner".into(),
            album: album.into(),
            secs,
            art,
        }
    }

    fn named(title: &str) -> Vec<(String, String)> {
        vec![(title.to_owned(), "Ricardo Montaner".to_owned())]
    }

    #[test]
    fn the_songs_own_record_and_no_other() {
        let rows = [
            row("Aunque Ahora Estés Con Él", "Grandes Éxitos", 214),
            row("Aunque Ahora Estés Con Él (En Vivo)", "En Vivo", 214),
            row("Aunque Ahora Estés Con Él", "Ida y Vuelta", 214),
        ];
        let names = named("Aunque Ahora Estés Con El");
        let album = |a, s| best(&rows, &names, a, s).map(|r| r.album.as_str());
        assert_eq!(album(None, Some(215)), Some("Ida y Vuelta"));
        assert_eq!(album(Some("Ida y Vuelta (Edición Especial)"), Some(215)), Some("Ida y Vuelta"));
        assert_eq!(album(Some("Otro Disco"), Some(215)), None);
        assert_eq!(album(None, Some(300)), None);
        assert_eq!(album(None, None), None);
        assert!(best(&rows, &named("La Cima del Cielo"), None, Some(215)).is_none());
    }

    #[test]
    fn an_upload_names_the_singer_in_its_title() {
        let item = SongItem {
            title: "Ricardo Montaner - Tan Enamorados [Official Video]".into(),
            artists: "Música del Recuerdo".into(),
            ..Default::default()
        };
        let names = names(&item);
        assert!(names.contains(&("Tan Enamorados".into(), "Ricardo Montaner".into())));
        assert_eq!(names.len(), 2);
    }

    #[test]
    fn a_title_is_the_artists_whatever_it_says_around_it() {
        assert!(same_title("Tan Enamorados", "tan enamorados", "Ricardo Montaner"));
        assert!(!same_title("Hello", "Adele", "Hello"));
    }

    /// No cover in high quality: the artist, and the video's frame only when there is no artist.
    #[test]
    fn the_artist_comes_before_the_frame() {
        let code = include_str!("covers.rs");
        let find = &code[code.find("async fn find(").unwrap()..code.find("fn names(").unwrap()];
        let at = |what: &str| find.rfind(what).unwrap();
        assert!(
            at("best(&rows") < at("artist_photo(state")
                && at("artist_photo(state") < at("wide_frame(")
        );
    }

    #[test]
    fn a_google_picture_is_measured_large() {
        let at = |tail: &str| google_large(&format!("https://lh3.googleusercontent.com/a{tail}"));
        assert!(at("=w60-h60-l90-rj").ends_with("/a=w1200-h1200-l90-rj"));
        assert!(at("=s88").ends_with("/a=s1200"));
    }

    #[test]
    fn a_small_copy_of_a_cover_is_told_from_another_cover() {
        let pic = |f: fn(f32, f32) -> f32| {
            RgbImage::from_fn(300, 300, |x, y| {
                let l = f(x as f32 / 300.0, y as f32 / 300.0).clamp(0.0, 1.0);
                image::Rgb([(l * 255.0) as u8; 3])
            })
        };
        let cover = pic(|x, y| (x * 9.0).sin() * (y * 7.0).cos() * 0.5 + 0.5);
        let other = pic(|x, y| (x * 4.0 + y * 11.0).sin() * 0.5 + 0.5);
        // Whole in the middle of a black frame.
        let mut boxed = RgbImage::new(400, 225);
        let small = imageops::resize(&cover, 225, 225, FilterType::Triangle);
        imageops::replace(&mut boxed, &small, 87, 0);
        // As wide as the frame, top and bottom cut.
        let band = imageops::crop_imm(&cover, 0, 66, 300, 168).to_image();
        let wide = imageops::resize(&band, 400, 225, FilterType::Triangle);
        for frame in [&boxed, &wide] {
            assert!(alike(frame, &cover) > SAME);
            assert!(alike(frame, &other) < SAME);
        }
        assert_eq!(alike(&RgbImage::new(400, 225), &RgbImage::new(100, 100)), 0.0);
    }

    #[test]
    fn the_catalogue_and_itunes_give_the_same_row() {
        let base = "https://is1-ssl.mzstatic.com/image/thumb/a/1.jpg";
        let art = format!("{base}/{{w}}x{{h}}bb.jpg");
        let song = serde_json::json!({ "attributes": {
            "name": "Volver", "artistName": "Ricardo Montaner", "albumName": "Volver",
            "durationInMillis": 214_720, "artwork": { "url": art } } });
        let found = serde_json::json!({ "results": { "songs": { "data": [song] } } });
        let one = |host: &str| {
            serde_json::json!({ "results": [{
                "trackName": "Volver", "artistName": "Ricardo Montaner", "collectionName": "Volver",
                "trackTimeMillis": 214_720, "artworkUrl100": format!("{host}/100x100bb.jpg") }] })
            .to_string()
        };
        assert_eq!(catalogue_rows(&found)[0].art, format!("{base}/100x100bb.jpg"));
        assert_eq!(Some(catalogue_rows(&found)), itunes_rows(&one(base)));
        assert_eq!(itunes_rows(&one("https://example.com/a")), Some(Vec::new()));
        assert!(itunes_rows("busy").is_none());
    }

    #[test]
    fn a_store_cover_is_asked_for_large() {
        let art = "https://is1-ssl.mzstatic.com/image/thumb/a/886446731995.jpg/100x100bb.jpg";
        assert_eq!(
            large(art),
            "https://is1-ssl.mzstatic.com/image/thumb/a/886446731995.jpg/1200x1200bb.jpg"
        );
    }
}
