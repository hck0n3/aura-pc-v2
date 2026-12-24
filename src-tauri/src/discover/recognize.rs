//! Naming the song that is playing in the room. The page records it and sends what it has at 3, 5,
//! 8 and 12 seconds; here it becomes a fingerprint (never the sound itself) that Shazam answers.

use std::time::Duration;

use innertube::SongItem;
use rand::seq::SliceRandom;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::fingerprint;
use crate::state::AppState;

/// Shazam itself, twice, and then Aura's relay, which asks from another address.
const HOSTS: [&str; 2] = ["amp.shazam.com", "cdn.shazam.com"];
const RELAY: &str = "https://round-math-d64e.toberto4000.workers.dev/recognize";
const USER_AGENT: &str = "Dalvik/2.1.0 (Linux; U; Android 13; Pixel 6 Build/TQ3A.230805.001)";
const TIMEZONES: [&str; 6] = [
    "Europe/Paris",
    "Europe/London",
    "America/New_York",
    "America/Los_Angeles",
    "Asia/Tokyo",
    "Asia/Dubai",
];
const TIMEOUT: Duration = Duration::from_secs(12);
/// Less than this has nothing to go by: a quarter of a second.
const MIN_SAMPLES: usize = fingerprint::RATE / 4;
/// Three steps of sixteen bits: what a muted microphone gives, and no room does.
const SILENCE: u16 = 3;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Recognized {
    pub id: i64,
    /// When, in seconds.
    pub at: i64,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub cover: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", content = "song", rename_all = "lowercase")]
pub enum Answer {
    Found(Recognized),
    /// Heard, and not known.
    Unknown,
    /// The microphone gives nothing.
    Silent,
    /// Nobody answered.
    Offline,
}

/// `pcm` is 16-bit mono at 16 kHz.
pub async fn listen(pcm: Vec<i16>) -> Answer {
    if pcm.iter().all(|s| s.unsigned_abs() <= SILENCE) {
        return Answer::Silent;
    }
    if pcm.len() < MIN_SAMPLES {
        return Answer::Unknown;
    }
    let millis = pcm.len() * 1000 / fingerprint::RATE;
    let print = tauri::async_runtime::spawn_blocking(move || fingerprint::of(&pcm)).await;
    let Ok(Some(print)) = print else { return Answer::Unknown };

    let mut throttled = false;
    let direct = HOSTS.map(|host| {
        let mut rng = rand::thread_rng();
        let (one, two) = (uuid(&mut rng).to_uppercase(), uuid(&mut rng));
        format!(
            "https://{host}/discovery/v5/en/US/android/-/tag/{one}/{two}?sync=true&webv3=true\
             &sampling=true&connected=&shazamapiversion=v3&sharehub=true&video=v3"
        )
    });
    for (route, url) in
        ["direct", "cdn", "relay"].iter().zip(direct.iter().map(String::as_str).chain([RELAY]))
    {
        if throttled && url != RELAY {
            continue;
        }
        match ask(url, &print, millis).await {
            Ok(answer) => {
                // Both name the song or say there is no match. Anything else is not an answer.
                if let Some(song) = song(&answer) {
                    tracing::info!(route, millis, "recognition: found");
                    return Answer::Found(song);
                }
                if answer["matches"].is_array() {
                    tracing::info!(route, millis, "recognition: no match");
                    return Answer::Unknown;
                }
                tracing::warn!(route, "recognition: unreadable answer");
            }
            Err(error) => {
                throttled |= error.status().is_some_and(|s| s.as_u16() == 429);
                tracing::warn!(route, error = %error.without_url(), "recognition: no answer");
            }
        }
    }
    Answer::Offline
}

async fn ask(url: &str, print: &str, millis: usize) -> Result<Value, reqwest::Error> {
    let body = {
        let mut rng = rand::thread_rng();
        let now = crate::db::now_secs();
        // Shazam wants a place. It gets a made-up one, never the listener's.
        json!({
            "geolocation": {
                "altitude": rng.gen_range(100.0..500.0),
                "latitude": rng.gen_range(-90.0..90.0),
                "longitude": rng.gen_range(-180.0..180.0),
            },
            "signature": { "samplems": millis, "timestamp": now, "uri": print },
            "timestamp": now,
            "timezone": TIMEZONES.choose(&mut rng),
        })
    };
    let request = crate::http::client()
        .post(url)
        .header("User-Agent", USER_AGENT)
        .header("Content-Language", "en_US")
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .timeout(TIMEOUT);
    let text = request.send().await?.error_for_status()?.text().await?;
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn uuid(rng: &mut impl Rng) -> String {
    let n: u128 = rng.gen();
    let hex = format!("{n:032x}");
    format!("{}-{}-4{}-a{}-{}", &hex[..8], &hex[8..12], &hex[13..16], &hex[17..20], &hex[20..])
}

fn song(answer: &Value) -> Option<Recognized> {
    let track = &answer["track"];
    let text = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let section = track["sections"].as_array().into_iter().flatten().find(|s| s["type"] == "SONG");
    let about = section.and_then(|s| s["metadata"].as_array()).into_iter().flatten();
    Some(Recognized {
        title: text(&track["title"])?,
        artist: text(&track["subtitle"]).unwrap_or_default(),
        album: about.clone().find(|m| m["title"] == "Album").and_then(|m| text(&m["text"])),
        cover: ["coverarthq", "coverart"].iter().find_map(|k| text(&track["images"][*k])),
        ..Default::default()
    })
}

/// The song on YouTube Music with this title by this artist, or `None` when none is.
/// A wrong song is worse than none.
pub async fn find(state: &AppState, title: &str, artist: &str) -> Result<Option<SongItem>, String> {
    let client = state.clients.get(innertube::METADATA_CLIENT).ok_or("no metadata client")?;
    let bare = without_credits(title);
    let mut queries = vec![format!("{title} {artist}"), format!("{bare} {artist}"), bare];
    queries.dedup();
    let mut failure = None;
    for (i, query) in queries.iter().enumerate() {
        // The last look is among the videos, where songs that were never released are.
        let found = if i == 2 {
            state.it.search_videos(client, query).await
        } else {
            state.it.search_songs(client, query, false).await
        };
        match found {
            Ok(page) => {
                let songs: Vec<_> = page.items.iter().map(candidate).collect();
                let hit = aura_reco::request::titles::pick_search_hit(&songs, title, artist)
                    .or_else(|| {
                        let bare = without_credits(title);
                        aura_reco::request::titles::pick_search_hit(&songs, &bare, artist)
                    });
                if let Some(i) = hit {
                    return Ok(page.items.into_iter().nth(i));
                }
            }
            Err(error) => failure = Some(error.to_string()),
        }
    }
    failure.map_or(Ok(None), Err)
}

fn candidate(item: &SongItem) -> aura_reco::request::song::Song {
    let song = crate::taste::song_of(item);
    let artists = song.artists.into_iter();
    aura_reco::request::song::Song {
        id: song.id,
        title: song.title,
        artists: artists
            .map(|a| aura_reco::request::song::Artist { name: a.name, id: a.id })
            .collect(),
        album: song.album_title,
        album_id: song.album_id,
    }
}

/// The title without what is in brackets and without its guests.
fn without_credits(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1i32).max(0),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let words: Vec<&str> = out.split_whitespace().collect();
    let guests = ["feat", "feat.", "ft", "ft.", "featuring"];
    let end = words.iter().skip(1).position(|w| guests.contains(&w.to_lowercase().as_str()));
    let bare = words[..end.map_or(words.len(), |i| i + 1)].join(" ");
    if bare.is_empty() {
        title.trim().to_owned()
    } else {
        bare
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_who_and_what() {
        let answer = json!({ "matches": [{}], "track": {
            "title": "Hello", "subtitle": "Adele",
            "images": { "coverart": "https://a/b.jpg" },
            "sections": [{ "type": "VIDEO" }, { "type": "SONG", "metadata": [
                { "title": "Album", "text": "25" }, { "title": "Released", "text": "2015" }
            ]}]
        }});
        let found = song(&answer).unwrap();
        assert_eq!((found.title.as_str(), found.artist.as_str()), ("Hello", "Adele"));
        assert_eq!(found.album.as_deref(), Some("25"));
        assert!(song(&json!({ "matches": [] })).is_none());
    }

    #[test]
    fn a_title_loses_its_guests() {
        assert_eq!(without_credits("Despacito (feat. Justin Bieber) [Remix]"), "Despacito");
        assert_eq!(without_credits("Mi Gente feat. Beyoncé"), "Mi Gente");
        assert_eq!(without_credits("(I Can't Get No)"), "(I Can't Get No)");
        assert_eq!(uuid(&mut rand::thread_rng()).len(), 36);
    }

    #[tokio::test]
    async fn a_muted_microphone_is_not_a_song_nobody_knows() {
        assert_eq!(listen(vec![1, -2, 0, 3]).await, Answer::Silent);
    }

    /// `AURA_PCM` is a file of 16-bit mono samples at 16 kHz with a well-known song.
    #[tokio::test]
    #[ignore = "asks Shazam"]
    async fn recognizes_live() {
        let bytes = std::fs::read(std::env::var("AURA_PCM").unwrap()).unwrap();
        let pcm = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let answer = listen(pcm).await;
        assert!(matches!(answer, Answer::Found(_)), "{answer:?}");
    }
}
