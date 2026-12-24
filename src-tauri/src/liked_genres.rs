//! "What music do you like?": the genres someone picks and, from them, artists to follow. It gives
//! the taste engine a start when there is no history yet. The rules are in
//! `aura_reco::onboarding_genres`.

use std::sync::Arc;

use aura_reco::onboarding_genres as rules;
use futures_util::future::join_all;
use innertube::BrowseItem;
use tauri::State;

use crate::blocked;
use crate::db::Db;
use crate::state::AppState;

pub const SETTING: &str = "onboarding_genres";

type St<'a> = State<'a, Arc<AppState>>;

pub fn picked(db: &Db) -> Vec<String> {
    let stored = db.get_setting(SETTING).unwrap_or_default();
    stored.split(',').filter(|id| !id.is_empty()).map(str::to_owned).collect()
}

/// As the taste engine knows them.
pub fn for_taste(db: &Db) -> Vec<String> {
    rules::itunes_genres(&picked(db))
}

#[derive(serde::Serialize)]
pub struct LikedGenres {
    offered: Vec<&'static str>,
    picked: Vec<String>,
}

#[tauri::command]
pub fn liked_genres(state: St<'_>) -> LikedGenres {
    LikedGenres { offered: rules::offered(), picked: picked(&state.db) }
}

#[tauri::command]
pub fn set_liked_genres(state: St<'_>, genres: Vec<String>) {
    let offered = rules::offered();
    let known: Vec<String> =
        genres.into_iter().filter(|id| offered.contains(&id.as_str())).collect();
    state.db.set_setting(SETTING, &known.join(","));
    state.taste_changed_here();
}

/// Artists of the genres picked, for the listener to follow.
#[tauri::command]
pub async fn artists_of_genres(
    state: St<'_>,
    genres: Vec<String>,
) -> Result<Vec<BrowseItem>, String> {
    let client = state.clients.get(innertube::METADATA_CLIENT).ok_or("metadata client missing")?;
    let searches = rules::artist_searches(&genres);
    let found =
        join_all(searches.iter().map(|s| state.it.search_cards(client, s, "artists"))).await;
    if !found.is_empty() && found.iter().all(Result::is_err) {
        return Err("no artists".into());
    }
    let lists: Vec<Vec<BrowseItem>> = found.into_iter().map(Result::unwrap_or_default).collect();
    let mut artists = rules::interleave(&lists, |a| &a.id);
    let hidden = blocked::list(&state.db);
    artists.retain(|a| !hidden.iter().any(|b| b.name.eq_ignore_ascii_case(&a.title)));
    Ok(artists)
}

/// Picked there. The account, when there is one, is told by the page's own way of saving.
#[tauri::command]
pub fn follow_for_taste(state: St<'_>, artists: Vec<(String, String)>) {
    for (id, name) in &artists {
        crate::taste::set_followed_one(&state.db, id, Some(name));
    }
    state.taste_changed_here();
}
