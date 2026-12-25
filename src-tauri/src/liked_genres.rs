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
use crate::request::youtube::YouTube;
use crate::state::AppState;

/// How many artists of one genre are looked up.
const ARTISTS_EACH: usize = 10;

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
    let youtube = &YouTube::of(&state);
    let searches = rules::artist_searches(&genres);
    let lists = join_all(searches.iter().map(|s| artists_in(youtube, s))).await;
    let mut artists = rules::interleave(&lists, |a| &a.id);
    if artists.is_empty() && youtube.unreachable() {
        return Err("no artists".into());
    }
    let hidden = blocked::list(&state.db);
    artists.retain(|a| !hidden.iter().any(|b| b.name.eq_ignore_ascii_case(&a.title)));
    Ok(artists)
}

/// Who sings most in YouTube Music's own playlist of the genre; without one, who is called like it.
async fn artists_in(youtube: &YouTube, search: &str) -> Vec<BrowseItem> {
    let lists = youtube.featured(rules::playlist_search(search)).await;
    let holiday = |title: &str| {
        let title = title.to_lowercase();
        title.contains("navid") || title.contains("christmas")
    };
    let mut credits = Vec::new();
    if let Some(list) = lists.iter().find(|l| !holiday(&l.title)) {
        for song in youtube.playlist(&list.id).await.unwrap_or_default() {
            credits.extend(song.artists.into_iter().filter_map(|a| Some((a.id?, a.name))));
        }
    }
    let artists = rules::most_credited(credits).into_iter().take(ARTISTS_EACH);
    // A song links its artists without their picture, which a search has.
    let cards = artists.map(|(id, name)| async move {
        youtube.artists(&name).await.into_iter().find(|card| card.id == id)
    });
    let cards: Vec<BrowseItem> = join_all(cards).await.into_iter().flatten().collect();
    if cards.is_empty() {
        return youtube.artists(search).await;
    }
    cards
}

/// Picked there. The account, when there is one, is told by the page's own way of saving.
#[tauri::command]
pub fn follow_for_taste(state: St<'_>, artists: Vec<(String, String)>) {
    for (id, name) in &artists {
        crate::taste::set_followed_one(&state.db, id, Some(name));
    }
    state.taste_changed_here();
}
