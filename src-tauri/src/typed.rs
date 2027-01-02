//! What stands behind the search field when YouTube Music does not answer it, and the picture each
//! suggestion wears.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use innertube::models::browse::{QuerySuggestion, SearchSuggestions};
use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::Semaphore;
use tokio::time::Duration;

use crate::state::AppState;
use crate::{lookup, search_memory};

type St<'a> = State<'a, std::sync::Arc<AppState>>;

const WAIT: Duration = Duration::from_secs(4);
/// Pictures kept for this run.
const KEPT: usize = 400;
/// Lookups at a time.
const AT_ONCE: usize = 4;

/// What a suggestion names, as a picture.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Picture {
    url: String,
    /// An artist's photo and not a cover.
    artist: bool,
}

async fn get(url: &str, params: &[(&str, &str)]) -> Option<String> {
    let request = crate::http::client().get(url).query(params).timeout(WAIT);
    request.send().await.ok()?.error_for_status().ok()?.text().await.ok()
}

/// Completions out of YouTube's own search box: only words, and it answers with no account on
/// networks where YouTube Music refuses.
#[tauri::command]
pub async fn search_completions(state: St<'_>, query: String) -> Result<SearchSuggestions, String> {
    let locale = lookup::locale(&state.db);
    let params = [
        ("client", "firefox"),
        ("ds", "yt"),
        ("hl", &locale.hl),
        ("gl", &locale.gl),
        ("q", &query),
    ];
    let answer = get("https://suggestqueries.google.com/complete/search", &params).await;
    let Some(texts) = answer.as_deref().and_then(completions) else {
        tracing::warn!("no search completions either");
        return Err("no answer".into());
    };
    let queries = texts.into_iter().map(|text| QuerySuggestion { text, history: false }).collect();
    let found = SearchSuggestions { queries, ..SearchSuggestions::default() };
    Ok(search_memory::suggestions(&state.db, &query, found))
}

/// `["typed", ["one", "two"], …]`
fn completions(body: &str) -> Option<Vec<String>> {
    let answer: serde_json::Value = serde_json::from_str(body).ok()?;
    let texts = answer.get(1)?.as_array()?.iter().filter_map(|t| t.as_str());
    Some(texts.map(str::to_owned).collect())
}

static PICTURES: LazyLock<Mutex<HashMap<String, Option<Picture>>>> = LazyLock::new(Mutex::default);

/// The picture of what `text` names. `None`: it names nothing with one, or nobody answered.
#[tauri::command]
pub async fn suggestion_picture(state: St<'_>, text: String) -> Result<Option<Picture>, String> {
    static TURNS: Semaphore = Semaphore::const_new(AT_ONCE);
    let known = || PICTURES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(picture) = known().get(&text) {
        return Ok(picture.clone());
    }
    let _turn = TURNS.acquire().await.map_err(|e| e.to_string())?;
    let mut picture = None;
    // As on Android: the first thing the search itself offers for those words. Signed out, YouTube
    // counts every question against the network, so it is left for what is being typed.
    if state.it.is_logged_in() {
        let client = crate::commands::metadata_client(&state)?;
        let found = lookup::while_typing(&state.it, client, &state.db, &text).await;
        let found = found.map(|f| search_memory::suggestions(&state.db, &text, f));
        picture = found.ok().and_then(|f| {
            f.items.into_iter().find_map(|card| {
                Some(Picture { artist: card.kind == "artist", url: card.thumbnail? })
            })
        });
    }
    if picture.is_none() {
        let Some(body) =
            get("https://api.deezer.com/search", &[("q", &text), ("limit", "5")]).await
        else {
            return Ok(None);
        };
        picture = deezer(&body, &text);
    }
    let mut known = known();
    if known.len() >= KEPT {
        known.clear();
    }
    known.insert(text, picture.clone());
    Ok(picture)
}

/// The artist's photo when `text` is their name, else the cover of the first song it could mean.
fn deezer(body: &str, text: &str) -> Option<Picture> {
    #[derive(Deserialize)]
    struct Answer {
        data: Vec<Track>,
    }
    #[derive(Deserialize)]
    struct Track {
        title: String,
        artist: Artist,
        album: Album,
    }
    #[derive(Deserialize)]
    struct Artist {
        name: String,
        #[serde(default)]
        picture_medium: String,
    }
    #[derive(Deserialize)]
    struct Album {
        #[serde(default)]
        cover_medium: String,
    }
    let key = aura_reco::search_memory::key;
    let tracks = serde_json::from_str::<Answer>(body).ok()?.data;
    let asked = key(text);
    let by_name = tracks.iter().find(|t| key(&t.artist.name) == asked);
    let (url, artist) = match by_name {
        Some(t) => (&t.artist.picture_medium, true),
        None => {
            let asked: HashSet<&str> = asked.split(' ').collect();
            let track = tracks.iter().find(|t| {
                let about = key(&format!("{} {}", t.title, t.artist.name));
                about.split(' ').any(|word| word.chars().count() > 2 && asked.contains(word))
            })?;
            (&track.album.cover_medium, false)
        }
    };
    (!url.is_empty()).then(|| Picture { url: url.clone(), artist })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_completions() {
        let body = r#"["redimi",["redimi2","redimi2 mix"],[],{"google:x":[[512]]}]"#;
        assert_eq!(completions(body).unwrap(), ["redimi2", "redimi2 mix"]);
        assert!(completions("<html>").is_none());
    }

    #[test]
    fn an_artist_wears_their_photo_and_a_song_its_cover() {
        let body = r#"{"data":[{"title":"Trapstorno","artist":{"name":"Redimi2","picture_medium":"p"},
            "album":{"cover_medium":"c"}}],"total":1}"#;
        let of = |text| deezer(body, text).map(|p| (p.url, p.artist));
        assert_eq!(of("REDIMI2"), Some(("p".into(), true)));
        assert_eq!(of("redimi2 trapstorno"), Some(("c".into(), false)));
        assert_eq!(of("barak"), None);
        assert_eq!(deezer(r#"{"error":{"code":4}}"#, "x"), None);
    }
}
