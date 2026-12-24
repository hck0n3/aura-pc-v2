//! "Edit this playlist by asking": the AI reads the numbered songs and answers with which to take
//! out and which to add. What it says is only a proposal, the page shows it before anything
//! changes. When it fails nothing happens: a wrong edit is worse than none.
//!
//! Most wishes never reach the AI: this computer reads them itself (`local_edit`).

use std::collections::HashSet;
use std::time::Duration;

use innertube::SongItem;
use serde::Serialize;
use serde_json::{json, Value};

use super::local_edit::{self, Add};
use super::recognize::find;
use crate::state::AppState;

const URL: &str = "https://round-math-d64e.toberto4000.workers.dev/ai";
const MODEL: &str = "@cf/openai/gpt-oss-120b";
/// How long the AI may take, and then as long again for finding its songs.
const BUDGET: Duration = Duration::from_secs(60);
const TRIES: usize = 2;
/// The AI only reads this many songs.
const MAX_READ: usize = 200;
const MAX_ADDED: usize = 25;

const SYSTEM: &str = r#"Eres un editor EXACTO de playlists. NO improvises.
Devuelve SOLO JSON válido, sin markdown:
{"remove": [number], "additions": [{"title": string, "artist": string}]}
Reglas:
- "remove" = números de posición (desde 1) EXACTOS de la lista. Nada inventado.
- "additions" = SOLO canciones REALES pedidas por la instrucción. If unsure a song
  exists, SKIP it — NEVER invent or approximate titles. No añadas extras "porque
  quedan bien" ni rellenes con material dudoso.
- Cambio MÍNIMO: solo lo que la instrucción pide. Cero improvisación.
- Si solo pide quitar → "additions": []. Si solo pide añadir → "remove": [].
- Error prohibido: ante "quita las lentas", borrar media playlist o canciones que no lo son."#;

#[derive(Debug, Default, Serialize)]
pub struct Plan {
    /// Places in the list that was sent.
    pub remove: Vec<usize>,
    pub add: Vec<SongItem>,
    /// Songs the AI named that are already there, or that nobody has.
    pub skipped: usize,
}

#[derive(Debug, PartialEq)]
struct Edit {
    remove: Vec<usize>,
    add: Vec<(String, String)>,
}

/// `Err` is `"busy"` when the AI can't be asked now, or `"unclear"` when it proposed nothing.
pub async fn plan(state: &AppState, songs: &[SongItem], wish: &str) -> Result<Plan, &'static str> {
    let read = songs.len().min(MAX_READ);
    if wish.trim().is_empty() || read == 0 {
        return Err("unclear");
    }
    if let Some(edit) = local_edit::read(wish, songs, MAX_ADDED) {
        if let Some(plan) = here(state, songs, edit).await {
            return Ok(plan);
        }
    }
    let answer = tokio::time::timeout(BUDGET, ask(&songs[..read], wish)).await;
    let edit = answer.map_err(|_| "busy")?.ok_or("busy")?;
    let edit = parse(&edit, read).ok_or("unclear")?;

    let proposed = edit.add.len().min(MAX_ADDED);
    let mut plan = Plan { remove: edit.remove, ..Plan::default() };
    let mut there: HashSet<String> = songs.iter().map(|s| s.video_id.clone()).collect();
    // Whatever was found in time is still a proposal worth showing.
    let _ = tokio::time::timeout(BUDGET, async {
        for (title, artist) in &edit.add[..proposed] {
            if let Ok(Some(song)) = find(state, title, artist).await {
                if there.insert(song.video_id.clone()) {
                    plan.add.push(song);
                }
            }
        }
    })
    .await;
    plan.skipped = proposed - plan.add.len();
    if plan.remove.is_empty() && plan.add.is_empty() {
        return Err("unclear");
    }
    Ok(plan)
}

/// The plan for a wish read here. `None` when a song it asks for can't be found.
async fn here(state: &AppState, songs: &[SongItem], edit: local_edit::Edit) -> Option<Plan> {
    let mut plan = Plan { remove: edit.remove, ..Plan::default() };
    let mut there: HashSet<String> = songs.iter().map(|s| s.video_id.clone()).collect();
    for add in &edit.add {
        let (wanted, found) = match add {
            Add::Song(title, artist) => {
                (1, find(state, title, artist).await.ok()?.into_iter().collect())
            }
            Add::Of(artist, count) => (*count, songs_of(state, artist).await?),
            Add::Alike(count) => (*count, state.songs_that_fit(songs, songs, "", *count).await),
        };
        if found.is_empty() {
            return None;
        }
        let new = found.into_iter().filter(|s| there.insert(s.video_id.clone())).take(wanted);
        let before = plan.add.len();
        plan.add.extend(new.map(|s| SongItem { suggested: None, ..s }));
        plan.skipped += wanted - (plan.add.len() - before);
    }
    (!plan.remove.is_empty() || !plan.add.is_empty()).then_some(plan)
}

/// The artist's songs, the most played first.
async fn songs_of(state: &AppState, artist: &str) -> Option<Vec<SongItem>> {
    let client = state.clients.get(innertube::METADATA_CLIENT)?;
    let page = state.it.search_songs(client, artist, false).await.ok()?;
    let theirs = |s: &SongItem| {
        s.artists.split([',', '&']).any(|a| aura_reco::request::artist::same_name(a.trim(), artist))
    };
    Some(page.items.into_iter().filter(theirs).collect())
}

async fn ask(songs: &[SongItem], wish: &str) -> Option<String> {
    let list: Vec<String> = songs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let artist = if s.artists.is_empty() { "?" } else { &s.artists };
            format!("{}. \"{}\" — {artist}", i + 1, s.title)
        })
        .collect();
    let user = format!(
        "Playlist actual ({} canciones):\n{}\n\nInstrucción EXACTA (cero improvisación): \"{}\"",
        songs.len(),
        list.join("\n"),
        wish.trim()
    );
    let body = json!({
        "model": MODEL,
        "messages": [
            { "role": "system", "content": SYSTEM },
            { "role": "user", "content": user },
        ],
        "temperature": 0,
        "max_tokens": (songs.len() * 8 + 1024).clamp(1024, 8192),
        "reasoning_effort": "low",
    })
    .to_string();
    for _ in 0..TRIES {
        let request = crate::http::client()
            .post(URL)
            .header("Content-Type", "application/json")
            .body(body.clone())
            .timeout(BUDGET);
        let answer = match request.send().await {
            Ok(answer) => answer,
            Err(error) => {
                tracing::warn!(error = %error.without_url(), "ai edit: no answer");
                continue;
            }
        };
        let status = answer.status();
        if !status.is_success() {
            tracing::warn!(status = status.as_u16(), "ai edit: refused");
            if status.is_server_error() {
                continue;
            }
            return None;
        }
        let answer: Value = serde_json::from_str(&answer.text().await.ok()?).ok()?;
        return answer["choices"][0]["message"]["content"].as_str().map(str::to_owned);
    }
    None
}

/// Reads the answer, dropping whatever doesn't point at one of the `count` songs it was shown.
fn parse(answer: &str, count: usize) -> Option<Edit> {
    let json = answer.get(answer.find('{')?..=answer.rfind('}')?)?;
    let v: Value = serde_json::from_str(json).ok()?;
    let mut remove: Vec<usize> = v["remove"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| match n {
            Value::String(s) => s.trim().parse().ok(),
            n => n.as_u64().map(|n| n as usize),
        })
        .filter(|n| (1..=count).contains(n))
        .map(|n| n - 1)
        .collect();
    remove.sort_unstable();
    remove.dedup();
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_owned();
    let mut seen = HashSet::new();
    let add: Vec<(String, String)> = v["additions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| (text(&a["title"]), text(&a["artist"])))
        .filter(|(title, artist)| {
            !title.is_empty() && seen.insert((title.to_lowercase(), artist.to_lowercase()))
        })
        .collect();
    (!remove.is_empty() || !add.is_empty()).then_some(Edit { remove, add })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_places_on_the_list_are_taken_out() {
        let answer = "Claro:\n```json\n{\"remove\":[3,\"1\",0,99,3],\"additions\":[]}\n```";
        assert_eq!(parse(answer, 5), Some(Edit { remove: vec![0, 2], add: vec![] }));
    }

    #[test]
    fn the_same_song_is_added_once() {
        let answer = r#"{"additions":[{"title":"Hello","artist":"Adele"},
            {"title":"hello ","artist":"ADELE"},{"title":"","artist":"Nadie"}]}"#;
        let edit = parse(answer, 5).unwrap();
        assert_eq!(edit.add, [("Hello".to_owned(), "Adele".to_owned())]);
    }

    #[test]
    fn an_answer_that_changes_nothing_is_no_answer() {
        for answer in ["No puedo", r#"{"remove":[],"additions":[]}"#, r#"{"remove":[9]}"#, "}{"] {
            assert_eq!(parse(answer, 5), None, "{answer}");
        }
    }
}
