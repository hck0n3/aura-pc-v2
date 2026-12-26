//! The shelves Aura makes for Home by itself, as on Android: from what is played on this computer
//! and what YouTube relates to it, never from Aura's server. The rules are in `aura-reco`; this
//! brings them the songs.

pub mod lists;
mod local;
mod online;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::Arc;

use aura_reco::day_mix::Label;
use aura_reco::suggestion_fit::{self, Profile};
use aura_reco::types::{Song, DAY_MS};
use aura_reco::{home_impressions, on_repeat, time_capsule};
use innertube::{BrowseItem, Clients, InnerTube, YouTubeClient};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::Db;
use crate::smart_queue::home::{about, Listener};
use crate::state::AppState;
use crate::taste;

const IMPRESSIONS: &str = "home_impressions";
/// Shelves that cost requests, kept until they are stale.
const KEPT: &str = "home_shelves";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shelf {
    /// Which one it is. The page has the words for it.
    pub id: String,
    /// The part of its title that is not the same every time: a year, a style, a season, a song.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What kind of music a mix of the day holds, when it is of one kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    pub items: Vec<BrowseItem>,
}

/// The groups the page asks for, each on its own so that one that is slow doesn't hold the rest.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// From this computer's history alone.
    Local,
    Mixes,
    Similar,
    Seasonal,
    Weekly,
    Daily,
}

#[tauri::command]
pub async fn home_shelves(
    state: State<'_, Arc<AppState>>,
    group: Group,
    spanish: bool,
    country: Option<String>,
) -> Result<Vec<Shelf>, String> {
    let me = state.smart.listener().await;
    let southern =
        country.is_some_and(|c| aura_reco::seasonal_shelf::is_southern(&c.to_uppercase()));
    Ok(shelves(&Reach::of(&state), Arc::new(me), group, spanish, southern).await)
}

async fn shelves(
    from: &Reach,
    me: Arc<Listener>,
    group: Group,
    spanish: bool,
    southern: bool,
) -> Vec<Shelf> {
    let mut shelves = match group {
        Group::Local => {
            let (db, me) = (from.db.clone(), me.clone());
            let make = move || local::shelves(&db, &me);
            tokio::task::spawn_blocking(make).await.unwrap_or_default()
        }
        Group::Mixes => online::daily_mixes(from, &me).await,
        Group::Similar => online::similar(from, &me).await,
        Group::Seasonal => online::seasonal(from, &me, spanish, southern).await,
        Group::Weekly => lists::weekly(from, &me).await,
        Group::Daily => lists::daily(from, &me).await,
    };
    // A shelf kept from before can hold what was hidden since.
    for shelf in &mut shelves {
        shelf.items.retain(|c| !me.hides(c) && from.it.may_show(c));
    }
    shelves.retain(|s| !s.items.is_empty());
    shelves
}

/// A shelf of songs by YouTube in the listener's order: the played too much rest, and what was
/// shown for days and never chosen goes last.
#[tauri::command]
pub async fn home_ranked(
    state: State<'_, Arc<AppState>>,
    items: Vec<BrowseItem>,
) -> Result<Vec<BrowseItem>, String> {
    let me = state.smart.listener().await;
    let wanted = items.into_iter().filter(|c| !me.hides(c)).collect();
    let ranked = me.rank(on_repeat::rest(wanted, &me.tired, |c| &c.id));
    let sunk = home_impressions::sunk(&state.db.reco(IMPRESSIONS));
    Ok(home_impressions::sink_last(ranked, &sunk, |c| &c.id))
}

/// These songs were on screen in this visit to Home.
#[tauri::command]
pub fn home_shown(state: State<'_, Arc<AppState>>, ids: Vec<String>) {
    let day = today(&state.db);
    state.db.reco_edit(IMPRESSIONS, |rows| {
        home_impressions::shown(rows, ids.iter().map(String::as_str), day);
    });
}

/// The listener played it: it was worth showing.
#[tauri::command]
pub fn home_tapped(state: State<'_, Arc<AppState>>, id: String) {
    state.db.reco_edit(IMPRESSIONS, |rows| home_impressions::tapped(rows, &id));
}

fn today(db: &Db) -> i64 {
    let clock = taste::clock(db);
    clock.day_of(clock.now_ms)
}

/// Where the songs come from: this computer's store and YouTube.
pub struct Reach {
    db: Arc<Db>,
    it: InnerTube,
    clients: Clients,
}

impl Reach {
    fn of(state: &AppState) -> Self {
        let (db, it, clients) = (state.db.clone(), state.it.clone(), state.clients.clone());
        Self { db, it, clients }
    }

    fn client(&self) -> Option<&YouTubeClient> {
        self.clients.get(innertube::METADATA_CLIENT)
    }
}

fn is_youtube_song(id: &str) -> bool {
    id.len() == 11 && !crate::local::off_youtube(id)
}

/// What the listener's most played songs have in common, that a suggestion has to respect.
fn taste_fit(me: &Listener) -> Profile {
    const SONGS: usize = 40;
    let since = me.clock.now_ms - 30 * DAY_MS;
    let mut songs = time_capsule::most_played(me.plays(), since..i64::MAX, SONGS);
    songs.extend(time_capsule::most_played(me.plays(), 0..i64::MAX, SONGS));
    let mut seen = HashSet::new();
    songs.retain(|s| seen.insert(s.id.clone()));
    suggestion_fit::of_taste(&me.facts, &songs)
}

fn seed_fit(me: &Listener, seed: &Song, taste: &Profile) -> Profile {
    suggestion_fit::of_seed(&me.facts, seed).or_taste(taste)
}

fn fits(me: &Listener, fit: &Profile, card: &BrowseItem) -> bool {
    // A playlist says nothing certain about its music.
    card.kind == "playlist" || suggestion_fit::fits(fit, &me.facts, &about(card))
}

/// What is kept of a group, with the moment it was made.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    /// What it was made for: a day, a language, an account. Another one makes it stale.
    stamp: String,
    at_ms: i64,
    /// The last time it was tried, whether or not anything came of it.
    tried_ms: i64,
    shelves: Vec<Shelf>,
}

fn kept(db: &Db, group: &str) -> Kept {
    db.reco_get(KEPT, group).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

fn keep(db: &Db, group: &str, kept: &Kept) {
    if let Ok(json) = serde_json::to_string(kept) {
        db.reco_put(KEPT, &[(group.to_owned(), json)]);
    }
}
