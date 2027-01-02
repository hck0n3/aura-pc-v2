//! Discovering music: the shuffle that doesn't repeat, the smart mix, the release radar, live
//! radio, naming the song that is playing in the room, editing a playlist by asking for it, and
//! what Aura learned the user likes. Each lives in its own module; these are their commands.

mod ai_edit;
mod fingerprint;
pub mod live_radio;
mod local_edit;
mod my_taste;
mod own_pages;
pub mod radar;
pub mod recognize;
mod taste_summary;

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
pub async fn get_radar(state: St<'_>) -> Result<radar::Radar, String> {
    crate::commands::from_db(&state, |db| {
        let radar = radar::read(db);
        db.mark_radar_seen(radar.out.iter().map(radar::seen_as));
        radar
    })
    .await
}

/// Look for new releases now.
#[tauri::command]
pub async fn refresh_radar(state: St<'_>) -> Result<radar::Radar, String> {
    let state = state.inner().clone();
    radar::refresh(&state, own_pages::PULL_AGE_SECS).await;
    let _ = state.app.emit("radar-changed", ());
    tauri::async_runtime::spawn({
        let state = state.clone();
        async move { radar::look_for_announced(&state).await }
    });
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
        artists.extend(radar::subscriptions(&state).await?);
    }
    let mut seen = std::collections::HashSet::new();
    artists.retain(|a| a.id.starts_with("UC") && seen.insert(a.id.clone()));
    if radar::follow(&state.db, &artists) {
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            radar::refresh(&state, own_pages::PASS_AGE_SECS).await;
            let _ = state.app.emit("radar-changed", ());
        });
    }
    Ok(radar::read(&state.db))
}

// --- live radio ----------------------------------------------------------------------------------

#[tauri::command]
pub fn kept_stations(state: St<'_>) -> live_radio::Kept {
    live_radio::kept(&state.db)
}

#[tauri::command]
pub async fn browse_stations(
    category: live_radio::Category,
    country: Option<String>,
    language: String,
    offset: usize,
) -> Result<live_radio::Page, String> {
    live_radio::browse(category, country.as_deref(), &language, offset).await
}

#[tauri::command]
pub async fn search_stations(
    state: St<'_>,
    query: String,
    offset: usize,
) -> Result<live_radio::Page, String> {
    live_radio::search(&state.db, &query, offset).await
}

#[tauri::command]
pub async fn station_countries() -> Result<Vec<String>, String> {
    live_radio::countries().await
}

/// Answers with the stations kept, the one just played first among the recent ones.
#[tauri::command]
pub async fn play_station(
    state: St<'_>,
    station: live_radio::Station,
) -> Result<live_radio::Kept, String> {
    if !live_radio::playable(&station) {
        return Err("This station can't be played.".into());
    }
    let state = state.inner().clone();
    live_radio::remember(&state.db, &station);
    let kept = live_radio::kept(&state.db);
    let id = station.id.clone();
    tauri::async_runtime::spawn(async move { live_radio::count_click(&id).await });
    let song = live_radio::song(&station);
    state.play_tracks(vec![song], Some(0), None, Some(station.name), false, None).await;
    Ok(kept)
}

#[tauri::command]
pub fn favorite_station(
    state: St<'_>,
    station: live_radio::Station,
    on: bool,
) -> Result<live_radio::Kept, String> {
    if on && !live_radio::playable(&station) {
        return Err("This station can't be played.".into());
    }
    state.db.set_station_favorite(&station, on.then(crate::db::now_secs));
    Ok(live_radio::kept(&state.db))
}

// --- naming a song -------------------------------------------------------------------------------

/// `sound` is base64 of 16-bit mono samples at 16 kHz. A song found is kept in the history.
#[tauri::command]
pub async fn recognize_song(state: St<'_>, sound: String) -> Result<recognize::Answer, String> {
    use base64::Engine;
    let bytes =
        base64::engine::general_purpose::STANDARD.decode(sound).map_err(|e| e.to_string())?;
    let pcm = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let mut answer = recognize::listen(pcm).await;
    if let recognize::Answer::Found(song) = &mut answer {
        song.at = crate::db::now_secs();
        song.id = state.db.add_recognized(song, song.at).unwrap_or_default();
    }
    Ok(answer)
}

/// The recognized song as something that plays, `None` when YouTube Music doesn't have it.
#[tauri::command]
pub async fn find_song(
    state: St<'_>,
    title: String,
    artist: String,
) -> Result<Option<SongItem>, String> {
    let state = state.inner().clone();
    recognize::find(&state, &title, &artist).await
}

#[tauri::command]
pub async fn recognized_songs(state: St<'_>) -> Result<Vec<recognize::Recognized>, String> {
    crate::commands::from_db(&state, |db| db.recognized()).await
}

/// Forget one, or all of them.
#[tauri::command]
pub fn forget_recognized(state: St<'_>, id: Option<i64>) -> Vec<recognize::Recognized> {
    state.db.forget_recognized(id);
    state.db.recognized()
}

// --- editing by asking ---------------------------------------------------------------------------

/// What the AI would change in a playlist. Changes nothing.
#[tauri::command]
pub async fn plan_playlist_edit(
    state: St<'_>,
    songs: Vec<SongItem>,
    wish: String,
) -> Result<ai_edit::Plan, String> {
    let state = state.inner().clone();
    ai_edit::plan(&state, &songs, &wish).await.map_err(str::to_owned)
}

// --- my taste ------------------------------------------------------------------------------------

#[tauri::command]
pub async fn my_taste(state: St<'_>) -> Result<my_taste::MyTaste, String> {
    let state = state.inner().clone();
    let read = move || my_taste::read(&state.db);
    tauri::async_runtime::spawn_blocking(read).await.map_err(|e| e.to_string())
}

/// `None` when no more artists can be pinned.
#[tauri::command]
pub async fn correct_taste(
    state: St<'_>,
    id: Option<String>,
    name: String,
    correction: my_taste::Correction,
) -> Result<Option<my_taste::MyTaste>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let done = my_taste::correct(&state.db, id.as_deref(), &name, correction);
        done.then(|| my_taste::read(&state.db))
    })
    .await
    .map_err(|e| e.to_string())
}
