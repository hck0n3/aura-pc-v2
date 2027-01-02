//! What "Tu sonido de hoy" and "Destacados para ti" on Home are built from: the artists played most
//! in the last four weeks, each with the songs of theirs played most. Same window and limits as Aura
//! on Android (`AuraHomeHero.kt`, `AuraTopPicksSource.kt`), read from this computer's own plays.

use std::collections::HashSet;
use std::sync::Arc;

use innertube::models::browse::ArtistPage;
use innertube::{Section, SongItem};
use rand::seq::SliceRandom;
use serde::Serialize;
use tauri::State;

use crate::blocked::BlockedArtist;
use crate::db::now_secs;
use crate::state::AppState;
use crate::stats;

const WINDOW_SECS: i64 = 28 * 24 * 60 * 60;
/// How far down the chart the day's artist and the cards are drawn from.
const ARTISTS: usize = 10;
/// The artist's songs that open the day's queue when none of theirs is in Quick picks.
const SONGS: usize = 5;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TasteArtist {
    /// Their channel (`UC…`): both sections need the artist's page.
    pub id: String,
    pub name: String,
    pub plays: i64,
    /// Most played first.
    pub songs: Vec<SongItem>,
}

/// `rows` as [`crate::db::Db::listened_songs`] answers them.
fn shape(rows: Vec<(String, i64, i64, i64)>, blocked: &[BlockedArtist]) -> Vec<TasteArtist> {
    let is_blocked = |id: &str, name: &str| {
        blocked.iter().any(|b| match b.id.as_deref() {
            Some(b) => b == id,
            None => b.name.trim().to_lowercase() == name.trim().to_lowercase(),
        })
    };
    let mut songs: Vec<(SongItem, i64)> = rows
        .iter()
        .filter_map(|(json, plays, ..)| Some((serde_json::from_str(json).ok()?, *plays)))
        .collect();
    songs.sort_by_key(|(_, plays)| std::cmp::Reverse(*plays));
    // Every artist, cut after the filter: a chart full of local files must not empty the sections.
    stats::top_artists(rows, usize::MAX)
        .into_iter()
        .filter_map(|a| {
            let id = a.id.filter(|id| id.starts_with("UC"))?;
            if is_blocked(&id, &a.name) || a.name.eq_ignore_ascii_case("Various Artists") {
                return None;
            }
            let own = songs
                .iter()
                .filter(|(s, _)| {
                    s.artist_id.as_deref() == Some(&id)
                        || s.artist_runs.iter().any(|r| r.id.as_deref() == Some(&id))
                })
                .take(SONGS)
                .map(|(s, _)| crate::commands::shed_queue_context(s.clone()))
                .collect();
            Some(TasteArtist { id, name: a.name, plays: a.plays, songs: own })
        })
        .take(ARTISTS)
        .collect()
}

#[tauri::command]
pub async fn home_taste(state: State<'_, Arc<AppState>>) -> Result<Vec<TasteArtist>, String> {
    crate::commands::from_db(&state, |db| {
        let now = now_secs();
        shape(db.listened_songs(now - WINDOW_SECS, now), &crate::blocked::list(db))
    })
    .await
}

/// A Moods & Genres category with its shelves kept apart: a mood card picks one shelf by its title,
/// where `get_browse_grid` flattens them all into one grid.
#[tauri::command]
pub async fn get_mood_shelves(
    state: State<'_, Arc<AppState>>,
    params: String,
) -> Result<Vec<Section>, String> {
    let client = state.clients.get(innertube::METADATA_CLIENT).ok_or("no metadata client")?;
    state.it.mood_shelves(client, &params).await.map_err(|e| e.to_string())
}

/// Fewer unheard songs than this and the station plays the radio as it came.
const MIN_STATION: usize = 12;

/// `radio` without what was already heard and without the artist it was seeded on.
fn discover(radio: Vec<SongItem>, heard: &HashSet<String>, artist_id: &str) -> Vec<SongItem> {
    let by_seed = |s: &SongItem| {
        s.artist_id.as_deref() == Some(artist_id)
            || s.artist_runs.iter().any(|r| r.id.as_deref() == Some(artist_id))
    };
    let kept: Vec<SongItem> =
        radio.iter().filter(|s| !heard.contains(&s.video_id) && !by_seed(s)).cloned().collect();
    if kept.len() >= MIN_STATION {
        kept
    } else {
        radio
    }
}

async fn radio(
    state: &Arc<AppState>,
    artist_id: &str,
) -> Result<(ArtistPage, Vec<SongItem>), String> {
    let client = state.clients.get(innertube::METADATA_CLIENT).ok_or("no metadata client")?;
    let page = state.it.artist(client, artist_id).await.map_err(|e| e.to_string())?;
    let radio = page.radio_playlist_id.clone().ok_or("This artist has no radio.")?;
    let songs = state.fetch_radio(None, &radio).await?.items;
    Ok((page, songs))
}

/// The songs of "X y artistas similares". Answered rather than played, like the station below, so
/// the page can drop a card whose songs arrive after something else was started.
#[tauri::command]
pub async fn artist_radio(
    state: State<'_, Arc<AppState>>,
    artist_id: String,
) -> Result<Vec<SongItem>, String> {
    let (page, songs) = radio(&state, &artist_id).await?;
    Ok(state.artist_mix(&page, songs).await)
}

/// The songs of "Estación de descubrimiento": a top artist's radio, new to this listener.
#[tauri::command]
pub async fn discovery_station(
    state: State<'_, Arc<AppState>>,
    artist_id: String,
) -> Result<Vec<SongItem>, String> {
    let (_, songs) = radio(&state, &artist_id).await?;
    let heard = state.db.last_played(0).into_iter().map(|(id, _)| id).collect();
    let mut songs = discover(songs, &heard, &artist_id);
    songs.shuffle(&mut rand::thread_rng());
    Ok(songs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, artist: Option<&str>, name: &str, plays: i64) -> (String, i64, i64, i64) {
        let json = serde_json::json!({
            "video_id": id, "title": id, "artists": name, "queued": true,
            "artist_runs": [{ "text": name, "id": artist }],
        });
        (json.to_string(), plays, plays * 200, 0)
    }

    #[test]
    fn ranks_channels_with_their_own_songs() {
        let rows = vec![
            row("a1", Some("UCa"), "A", 2),
            row("a2", Some("UCa"), "A", 4),
            row("b1", Some("UCb"), "B", 5),
            row("x", None, "No channel", 50),
        ];
        let out = shape(rows, &[]);
        let ids: Vec<_> = out.iter().map(|a| (a.id.as_str(), a.plays)).collect();
        assert_eq!(ids, [("UCa", 6), ("UCb", 5)], "an artist with no channel has no page to show");
        let songs: Vec<_> = out[0].songs.iter().map(|s| s.video_id.as_str()).collect();
        assert_eq!(songs, ["a2", "a1"], "most played first, and only theirs");
        assert!(!out[0].songs[0].queued, "queue context is shed");
    }

    #[test]
    fn blocked_artists_never_appear() {
        let rows = vec![row("a", Some("UCa"), "A", 9), row("b", Some("UCb"), "B", 5)];
        let by_id = BlockedArtist { id: Some("UCa".into()), name: "A".into() };
        assert_eq!(shape(rows.clone(), &[by_id])[0].id, "UCb");
        let by_name = BlockedArtist { id: None, name: " a ".into() };
        assert_eq!(shape(rows, &[by_name]).len(), 1);
    }

    #[test]
    fn caps_artists_and_songs() {
        let mut rows: Vec<_> = (0..14)
            .map(|i| row(&format!("s{i}"), Some(&format!("UC{i}")), &format!("N{i}"), 20 - i))
            .collect();
        rows.extend((0..8).map(|i| row(&format!("z{i}"), Some("UC0"), "N0", 1)));
        let out = shape(rows, &[]);
        assert_eq!(out.len(), ARTISTS);
        assert_eq!(out[0].songs.len(), SONGS);
    }

    #[test]
    fn discovery_leaves_out_the_heard_and_the_seed() {
        let song = |id: &str, artist: &str| -> SongItem {
            serde_json::from_str(&row(id, Some(artist), artist, 1).0).unwrap()
        };
        let mut radio: Vec<_> = (0..12).map(|i| song(&format!("n{i}"), "UCx")).collect();
        radio.push(song("heard", "UCx"));
        radio.push(song("own", "UCseed"));
        let heard = HashSet::from(["heard".to_owned()]);
        assert_eq!(discover(radio.clone(), &heard, "UCseed").len(), 12);
        radio.remove(0);
        assert_eq!(
            discover(radio, &heard, "UCseed").len(),
            13,
            "too few left: the radio as it came"
        );
    }
}
