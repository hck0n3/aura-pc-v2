//! Discovering music: the shuffle that doesn't repeat, the smart mix, the release radar, live
//! radio, naming the song that is playing in the room, editing a playlist by asking for it, and
//! what Aura learned the user likes. Each lives in its own module; these are their commands.

pub mod radar;

use std::sync::Arc;

use innertube::SongItem;
use tauri::{Emitter, State};

use crate::state::{AppState, SmartMix};

type St<'a> = State<'a, Arc<AppState>>;

/// The songs of a list already heard in the current lap of its shuffle. `items` is what the page
/// has loaded of it.
#[tauri::command]
pub fn shuffle_heard(state: St<'_>, source_id: String, items: Vec<SongItem>) -> Vec<String> {
    state.shuffle_heard(&source_id, &items)
}

/// "Start over": forget what the list's shuffle already played.
#[tauri::command]
pub fn restart_shuffle(state: St<'_>, source_id: String, items: Vec<SongItem>) {
    state.restart_shuffle(&source_id, &items);
}

/// Play the list with new songs that fit it woven in. `items` is the whole list.
#[tauri::command]
pub async fn play_smart_mix(
    state: St<'_>,
    items: Vec<SongItem>,
    source_id: String,
    source_name: Option<String>,
) -> Result<SmartMix, String> {
    let state = state.inner().clone();
    Ok(state.play_smart_mix(items, source_id, source_name).await)
}

#[tauri::command]
pub async fn remove_suggestions(state: St<'_>) -> Result<(), String> {
    state.inner().clone().remove_suggestions().await;
    Ok(())
}

#[tauri::command]
pub async fn keep_suggestion(state: St<'_>, video_id: String) -> Result<(), String> {
    state.keep_suggestion(&video_id).await;
    Ok(())
}

// --- release radar -------------------------------------------------------------------------------

#[tauri::command]
pub fn get_radar(state: St<'_>) -> radar::Radar {
    radar::read(&state.db)
}

/// Look for new releases now.
#[tauri::command]
pub async fn refresh_radar(state: St<'_>) -> Result<radar::Radar, String> {
    let state = state.inner().clone();
    radar::refresh(&state).await;
    Ok(radar::read(&state.db))
}

/// Who the radar looks at: the artists saved on this computer, which only the page knows, and the
/// ones the account subscribes to.
#[tauri::command]
pub async fn follow_in_radar(
    state: St<'_>,
    saved: Vec<radar::Followed>,
) -> Result<radar::Radar, String> {
    let state = state.inner().clone();
    let mut artists = saved;
    if state.it.is_logged_in() {
        let client = state.clients.get(innertube::METADATA_CLIENT).ok_or("no metadata client")?;
        let subscribed = state.it.library_subscriptions(client).await.map_err(|e| e.to_string())?;
        artists.extend(subscribed.into_iter().map(|a| radar::Followed { id: a.id, name: a.title }));
    }
    let mut seen = std::collections::HashSet::new();
    artists.retain(|a| a.id.starts_with("UC") && seen.insert(a.id.clone()));
    if radar::follow(&state.db, &artists) {
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            radar::refresh(&state).await;
            let _ = state.app.emit("radar-changed", ());
        });
    }
    Ok(radar::read(&state.db))
}
