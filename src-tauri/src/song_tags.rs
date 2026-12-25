//! What goes in the tag of a downloaded song. YouTube says most of it: the album's page, and the
//! credits the record company sends with each recording. iTunes gives the genre, and Deezer the ISRC
//! and the disc when it has the very same album. What nobody answers for stays out of the file, and
//! none of it can fail a download.

use std::sync::Arc;
use std::time::Duration;

use export::id3::Tags;
use innertube::{AlbumPage, SongItem};
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::db::now_secs;
use crate::song_facts::plain;
use crate::state::AppState;

const LIMIT: Duration = Duration::from_secs(25);
/// Two answers this close, in seconds, are about the same recording.
const SAME_LENGTH: i64 = 3;

pub async fn of(state: &Arc<AppState>, song: &SongItem) -> Tags {
    // A music video's credits and cover are its song's.
    let recording = song.counterpart.as_deref().filter(|_| song.is_video);
    let recording = recording.unwrap_or(&song.video_id);
    let (record, words, notes) =
        tokio::join!(record(state, song), lyrics(state, song), notes(state, recording));

    let some = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    let mut tags = Tags {
        title: song.title.clone(),
        artist: some(&song.artists),
        album: song.album.as_deref().and_then(some),
        explicit: song.explicit,
        source_url: Some(format!("https://music.youtube.com/watch?v={}", song.video_id)),
        source_id: Some(song.video_id.clone()),
        downloaded: Some(date(now_secs())),
        ..Default::default()
    };
    let ms = crate::state::parse_duration_ms(song.duration.as_deref());
    tags.duration_ms = u64::try_from(ms).ok().filter(|d| *d > 0);
    let mut cover = None;
    if let Some(r) = &record {
        let a = &r.page;
        tags.album_artist = a.artist.as_deref().and_then(some);
        tags.album = tags.album.or_else(|| a.title.as_deref().and_then(some));
        tags.year = a.subtitle.as_deref().and_then(year_in);
        let at = a.items.iter().position(|i| {
            i.video_id == song.video_id || i.counterpart.as_deref() == Some(&song.video_id)
        });
        let of = a.continuation.is_none().then_some(a.items.len() as u32);
        tags.track = at.map(|i| (i as u32 + 1, of));
        tags.genre.clone_from(&r.genre);
        tags.released.clone_from(&r.released);
        if let Some(d) = &r.deezer {
            d.fill(&mut tags, ms / 1000);
        }
        cover = a.thumbnail.as_deref();
    }
    if let Some(n) = notes {
        n.fill(&mut tags);
    }
    if tags.genre.is_none() {
        tags.genre = artist_genre(state, &song.artists).await;
    }
    if let Some(l) = words {
        let text: Vec<&str> = l.lines.iter().map(|l| l.text.as_str()).collect();
        tags.lyrics = Some(text.join("\n"));
        if l.synced {
            let lines = l.lines.iter().filter_map(|w| {
                let at = i64::try_from(w.time_ms?).ok()? + l.offset_ms;
                Some((u32::try_from(at.max(0)).ok()?, w.text.clone()))
            });
            tags.synced_lyrics = lines.collect();
        }
    }

    // The album's cover is square; a video's thumbnail is a frame of it.
    let own = song.thumbnail.as_deref();
    let art = if song.is_video {
        [cover, song.counterpart_thumbnail.as_deref(), own]
    } else {
        [own, cover, None]
    };
    for url in art.into_iter().flatten().flat_map(cover_urls) {
        tags.cover = fetch_cover(&url).await;
        if tags.cover.is_some() {
            break;
        }
    }
    tags
}

async fn lyrics(state: &Arc<AppState>, song: &SongItem) -> Option<crate::lyrics::Lyrics> {
    if song.is_episode {
        return None;
    }
    let secs = crate::state::parse_duration_ms(song.duration.as_deref()) as f64 / 1000.0;
    let req = crate::lyrics::LyricsRequest {
        video_id: song.video_id.clone(),
        title: song.title.clone(),
        artists: song.artists.clone(),
        album: song.album.clone(),
        duration: (secs > 0.0).then_some(secs),
        searched: false,
    };
    let found = tokio::time::timeout(LIMIT, crate::lyrics::get_lyrics(state, req, None)).await;
    found.ok()?.ok()?.filter(|l| !l.instrumental && !l.lines.is_empty())
}

/// The genre iTunes files the artist under, as the album page falls back to.
async fn artist_genre(state: &Arc<AppState>, artists: &str) -> Option<String> {
    use crate::music_facts::{enrich_genres, genres};
    let name = crate::local::primary_artist(artists).to_owned();
    let known = || genres(&state.db).get(&aura_reco::types::key(&name)).cloned();
    if known().is_none() {
        enrich_genres(&state.db, std::slice::from_ref(&name)).await;
    }
    known().map(|g| g.trim().to_owned()).filter(|g| !g.is_empty())
}

// --- the album ----------------------------------------------------------------------------------

/// What all the songs of an album share.
struct Record {
    page: AlbumPage,
    genre: Option<String>,
    released: Option<String>,
    deezer: Option<Deezer>,
}

/// The album of a song. Its songs come one after another, so the last few albums are kept.
async fn record(state: &Arc<AppState>, song: &SongItem) -> Option<Arc<Record>> {
    type Kept = Vec<(String, Arc<OnceCell<Arc<Record>>>)>;
    static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new(Vec::new());
    const KEEP: usize = 12;
    let id = song.album_id.as_deref()?;
    let cell = {
        let mut kept = KEPT.lock().unwrap();
        match kept.iter().find(|(k, _)| k == id) {
            Some((_, cell)) => cell.clone(),
            None => {
                if kept.len() >= KEEP {
                    kept.remove(0);
                }
                kept.push((id.to_owned(), Arc::default()));
                kept.last()?.1.clone()
            }
        }
    };
    let ask = async { read_record(state, id).await.map(Arc::new).ok_or(()) };
    cell.get_or_try_init(|| ask).await.ok().cloned()
}

async fn read_record(state: &Arc<AppState>, id: &str) -> Option<Record> {
    let client = state.clients.get(innertube::METADATA_CLIENT)?;
    let page = tokio::time::timeout(LIMIT, state.it.album(client, id)).await.ok()?.ok()?;
    let (mut genre, mut released, mut deezer) = (None, None, None);
    if let (Some(artist), Some(title)) = (page.artist.as_deref(), page.title.as_deref()) {
        let year = page.subtitle.as_deref().and_then(year_in).map(|y| y.to_string());
        let ask = crate::music_facts::may_ask_itunes;
        let itunes = crate::song_facts::facts(&state.db, artist, title, year.as_deref(), ask);
        // A song page past the first would make the count wrong, and with it the match.
        let whole = page.continuation.is_none().then_some(page.items.len());
        let (itunes, found) =
            tokio::join!(itunes, tokio::time::timeout(LIMIT, Deezer::find(artist, title, whole)));
        deezer = found.ok().flatten();
        genre = itunes.genre.or_else(|| deezer.as_ref()?.genre.clone());
        released = itunes.released;
    }
    Some(Record { page, genre, released, deezer })
}

/// The same album on Deezer: same artist, same title and as many songs.
#[derive(Debug, Default, PartialEq)]
struct Deezer {
    genre: Option<String>,
    upc: Option<String>,
    label: Option<String>,
    tracks: Vec<DeezerTrack>,
}

#[derive(Debug, Default, PartialEq)]
struct DeezerTrack {
    title: String,
    secs: i64,
    isrc: Option<String>,
    disc: u32,
    place: u32,
}

impl Deezer {
    async fn find(artist: &str, title: &str, songs: Option<usize>) -> Option<Self> {
        let songs = songs?;
        let clean = |s: &str| s.replace('"', " ");
        let q = format!("artist:\"{}\" album:\"{}\"", clean(artist), clean(title));
        let hits =
            ask("https://api.deezer.com/search/album", &[("q", &q), ("limit", "25")]).await?;
        let id = Self::pick(&hits, artist, title, songs)?;
        let base = format!("https://api.deezer.com/album/{id}");
        let list = format!("{base}/tracks");
        let (album, tracks) = tokio::join!(ask(&base, &[]), ask(&list, &[("limit", "500")]));
        Some(Self::read(&album?, &tracks?))
    }

    fn pick(hits: &Value, artist: &str, title: &str, songs: usize) -> Option<u64> {
        let said = |v: &Value, at: &str| v.pointer(at).and_then(Value::as_str).map(plain);
        let same = |v: &&Value| {
            said(v, "/title") == Some(plain(title))
                && said(v, "/artist/name") == Some(plain(artist))
                && v["nb_tracks"].as_u64() == Some(songs as u64)
        };
        hits["data"].as_array()?.iter().find(same)?["id"].as_u64()
    }

    fn read(album: &Value, tracks: &Value) -> Self {
        let text =
            |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let number = |v: &Value| v.as_u64().unwrap_or(0) as u32;
        let track = |t: &Value| DeezerTrack {
            title: plain(t["title"].as_str().unwrap_or_default()),
            secs: t["duration"].as_i64().unwrap_or(0),
            isrc: text(&t["isrc"]),
            disc: number(&t["disk_number"]),
            place: number(&t["track_position"]),
        };
        Self {
            genre: text(&album["genres"]["data"][0]["name"]),
            upc: text(&album["upc"]),
            label: text(&album["label"]),
            tracks: tracks["data"].as_array().into_iter().flatten().map(track).collect(),
        }
    }

    fn fill(&self, tags: &mut Tags, secs: i64) {
        tags.upc.clone_from(&self.upc);
        tags.label.clone_from(&self.label);
        let title = plain(&tags.title);
        let same = |t: &&DeezerTrack| t.title == title && (t.secs - secs).abs() <= SAME_LENGTH;
        let Some(t) = self.tracks.iter().find(same) else { return };
        tags.isrc.clone_from(&t.isrc);
        let discs = self.tracks.iter().map(|t| t.disc).max().unwrap_or(0);
        if t.disc > 0 {
            tags.disc = Some((t.disc, Some(discs)));
        }
        // YouTube counts straight through a double album.
        if discs > 1 && t.place > 0 {
            let on_it = self.tracks.iter().filter(|o| o.disc == t.disc).count();
            tags.track = Some((t.place, Some(on_it as u32)));
        }
    }
}

async fn ask(url: &str, params: &[(&str, &str)]) -> Option<Value> {
    let answer = serde_json::from_str(&crate::music_facts::get(url, params).await?).ok()?;
    // Deezer says it is busy with a 200.
    Some(answer).filter(|v: &Value| v.get("error").is_none())
}

// --- the record company's credits ---------------------------------------------------------------

#[derive(Debug, Default, PartialEq)]
struct Notes {
    album: Option<String>,
    copyright: Option<String>,
    released: Option<String>,
    /// Role and name, in the order given.
    credits: Vec<(String, String)>,
}

async fn notes(state: &Arc<AppState>, video_id: &str) -> Option<Notes> {
    let client = state.clients.get("WEB")?;
    let text = tokio::time::timeout(LIMIT, state.it.release_notes(client, video_id)).await;
    Notes::parse(&text.ok()?.ok()??)
}

impl Notes {
    /// "Provided to YouTube by X", "Song · Artist", "Album", "℗ 1988 Y", "Released on: 1988-11-26",
    /// then a line for each credit, "Composer, Producer: Someone".
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        lines.next().filter(|l| l.starts_with("Provided to YouTube by "))?;
        lines.next().filter(|l| l.contains(" · "))?;
        let mut notes = Self::default();
        let mut head = true;
        for line in lines {
            if line.starts_with("Auto-generated by YouTube") {
                break;
            }
            if let Some(c) = line.strip_prefix('℗') {
                notes.copyright = Some(c.trim().to_owned()).filter(|c| !c.is_empty());
            } else if let Some(d) = line.strip_prefix("Released on:") {
                notes.released = Some(d.trim().to_owned()).filter(|d| d.len() == 10);
            } else if head {
                notes.album = Some(line.to_owned());
            } else if let Some((roles, name)) = line.split_once(": ") {
                for role in roles.split(',') {
                    let role = role.split_whitespace().collect::<Vec<_>>().join(" ");
                    let credit = (role, name.trim().to_owned());
                    if !credit.0.is_empty() && !notes.credits.contains(&credit) {
                        notes.credits.push(credit);
                    }
                }
            }
            head = false;
        }
        Some(notes)
    }

    fn fill(self, tags: &mut Tags) {
        tags.album = tags.album.take().or(self.album);
        // iTunes may be talking about a reissue; this is about the recording itself.
        tags.released = self.released.or(tags.released.take());
        tags.year = tags.year.or_else(|| tags.released.as_deref()?.get(..4)?.parse().ok());
        // "1988 BMG Rights Management": whoever owns the recording is the label.
        let owner = self
            .copyright
            .as_deref()
            .and_then(|c| c.split_once(' '))
            .filter(|(y, _)| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()));
        tags.label = tags.label.take().or(owner.map(|(_, o)| o.trim().to_owned()));
        tags.copyright = self.copyright;
        let names = |roles: &[&str]| {
            let mut found: Vec<&str> = Vec::new();
            for (role, name) in &self.credits {
                if roles.iter().any(|r| r.eq_ignore_ascii_case(role)) && !found.contains(&&**name) {
                    found.push(name);
                }
            }
            (!found.is_empty()).then(|| found.join(" / "))
        };
        const BOTH: [&str; 5] =
            ["Composer Lyricist", "Songwriter", "Writer", "Writer Lyricist", "Author Composer"];
        tags.composer = names(&[&["Composer"], &BOTH[..]].concat());
        tags.lyricist = names(&[&["Lyricist", "Author"], &BOTH[..]].concat());
        tags.credits = self.credits;
    }
}

// --- small things -------------------------------------------------------------------------------

/// The year in "Album • 2026".
fn year_in(subtitle: &str) -> Option<u16> {
    let years = subtitle.split(|c: char| !c.is_ascii_digit()).filter(|w| w.len() == 4);
    years.filter_map(|w| w.parse().ok()).rfind(|y| (1900..=2100).contains(y))
}

/// `YYYY-MM-DD` in UTC (Howard Hinnant's civil-from-days).
fn date(secs: i64) -> String {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// The same picture at the largest size its host gives out, best first.
fn cover_urls(url: &str) -> Vec<String> {
    let host = tauri::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned));
    let Some(host) = host else { return Vec::new() };
    if host.ends_with("googleusercontent.com") || host.ends_with("ggpht.com") {
        // Sizes hang off the last `=`; `-rj` asks for a JPEG.
        let base = url.rsplit_once('=').map_or(url, |(b, _)| b);
        // Never more than the record company sent, which is 1400 to 4000 pixels.
        return vec![format!("{base}=w3000-h3000-l90-rj"), url.to_owned()];
    }
    if let Some(id) = host
        .ends_with("ytimg.com")
        .then(|| url.split("/vi/").nth(1).or_else(|| url.split("/vi_webp/").nth(1)))
        .flatten()
        .and_then(|r| r.split('/').next())
    {
        let at = |name| format!("https://i.ytimg.com/vi/{id}/{name}.jpg");
        return vec![at("maxresdefault"), at("hqdefault")];
    }
    vec![url.to_owned()]
}

pub(crate) async fn fetch_cover(url: &str) -> Option<Vec<u8>> {
    let get = async {
        let r = crate::http::client().get(url).send().await.ok()?.error_for_status().ok()?;
        r.bytes().await.ok()
    };
    let bytes = tokio::time::timeout(Duration::from_secs(15), get).await.ok()??;
    tauri::async_runtime::spawn_blocking(move || square_jpeg(&bytes)).await.ok()?
}

/// A square JPEG. One that already is goes through untouched.
fn square_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let is_jpeg = bytes.starts_with(&[0xFF, 0xD8]);
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    if is_jpeg && reader.into_dimensions().is_ok_and(|(w, h)| w == h) {
        return Some(bytes.to_vec());
    }
    let img = image::load_from_memory(bytes).ok()?;
    let (w, mut h) = (img.width(), img.height());
    let mut top = 0;
    if w * 3 == h * 4 {
        // A 4:3 YouTube thumbnail is the 16:9 frame between two black bars.
        let inner = w * 9 / 16;
        top = (h - inner) / 2;
        h = inner;
    }
    let side = w.min(h);
    let img = img.crop_imm((w - side) / 2, top + (h - side) / 2, side, side).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode_image(&img).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_years() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_709_164_800), "2024-02-29");
        assert_eq!(date(1_798_070_400), "2026-12-24");
        assert_eq!(year_in("Album • 2026"), Some(2026));
        assert_eq!(year_in("EP • 12345"), None);
    }

    #[test]
    fn covers_are_asked_for_large_and_come_out_square() {
        let big = &cover_urls("https://lh3.googleusercontent.com/abc=w60-h60-l90-rj")[0];
        assert_eq!(big, "https://lh3.googleusercontent.com/abc=w3000-h3000-l90-rj");
        let frame = &cover_urls("https://i.ytimg.com/vi/xyz/hq720.jpg?sqp=1")[0];
        assert_eq!(frame, "https://i.ytimg.com/vi/xyz/maxresdefault.jpg");

        // 4:3 with black bars around a white 16:9 frame: no black may survive.
        let img = image::RgbImage::from_fn(480, 360, |_, y| {
            image::Rgb(if (45..315).contains(&y) { [255; 3] } else { [0; 3] })
        });
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let out = image::load_from_memory(&square_jpeg(png.get_ref()).unwrap()).unwrap().to_rgb8();
        assert_eq!(out.dimensions(), (270, 270));
        assert!(out.pixels().all(|p| p.0[0] > 200));
    }

    #[test]
    fn the_record_companys_credits_are_read_whole() {
        let text = "Provided to YouTube by BMG\n\nShe Wants to Dance with Me · Rick Astley\n\n\
            Hold Me in Your Arms\n\n℗ 1988 BMG Rights Management (UK) Limited\n\n\
            Released on: 1988-11-26\n\nProducer, Vocals: Rick Astley\n\
            Producer, Sound  Engineer: Phil Harding\nComposer  Lyricist: Rick Astley\n\
            Composer: Pete: Waterman\n\nAuto-generated by YouTube.";
        let mut tags = Tags::default();
        Notes::parse(text).unwrap().fill(&mut tags);
        assert_eq!(tags.album.as_deref(), Some("Hold Me in Your Arms"));
        assert_eq!((tags.year, tags.released.as_deref()), (Some(1988), Some("1988-11-26")));
        assert_eq!(tags.label.as_deref(), Some("BMG Rights Management (UK) Limited"));
        assert_eq!(tags.composer.as_deref(), Some("Rick Astley / Pete: Waterman"));
        assert_eq!(tags.lyricist.as_deref(), Some("Rick Astley"));
        assert!(tags.credits.contains(&("Sound Engineer".into(), "Phil Harding".into())));

        assert_eq!(Notes::parse("My new video!\n\nComposer: me"), None);
        // No album line: the ℗ comes straight after.
        let bare = Notes::parse("Provided to YouTube by X\n\nA · B\n\n℗ 2020 X").unwrap();
        assert_eq!((bare.album, bare.copyright.as_deref()), (None, Some("2020 X")));
    }

    #[test]
    fn deezer_counts_only_for_the_very_same_album() {
        let hits = serde_json::json!({ "data": [
            { "id": 1, "title": "Arms (Deluxe)", "nb_tracks": 28, "artist": { "name": "Rick" } },
            { "id": 2, "title": "Arms", "nb_tracks": 28, "artist": { "name": "Rick" } },
            { "id": 3, "title": "arms", "nb_tracks": 3, "artist": { "name": "RICK" } },
        ]});
        assert_eq!(Deezer::pick(&hits, "Rick", "Arms", 3), Some(3));
        assert_eq!(Deezer::pick(&hits, "Rick", "Arms", 10), None);
        assert_eq!(Deezer::pick(&hits, "Someone", "Arms", 3), None);

        let song = |title: &str, disc: u32, place: u32, isrc: &str| {
            serde_json::json!({ "title": title, "duration": 200, "disk_number": disc,
                "track_position": place, "isrc": isrc })
        };
        let tracks = serde_json::json!({ "data": [
            song("One", 1, 1, "I1"), song("Two", 1, 2, "I2"), song("Three", 2, 1, "I3") ]});
        let album = serde_json::json!({ "upc": "123", "label": "", "genres": { "data": [] } });
        let d = Deezer::read(&album, &tracks);
        assert_eq!((d.label.as_deref(), d.genre.as_deref()), (None, None));
        let of = |title: &str, secs| {
            let mut t =
                Tags { title: title.into(), track: Some((3, Some(3))), ..Default::default() };
            d.fill(&mut t, secs);
            (t.isrc, t.disc, t.track)
        };
        assert_eq!(of("three", 202), (Some("I3".into()), Some((2, Some(2))), Some((1, Some(1)))));
        assert_eq!(of("Three", 260), (None, None, Some((3, Some(3)))), "another version of it");
    }
}
