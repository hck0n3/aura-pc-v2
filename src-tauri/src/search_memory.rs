//! What the searches made here teach: what is looked for again and which artists are opened from a
//! search. The rules are in `aura-reco`; this keeps the memory and puts the answers in order by it.

use std::collections::HashSet;

use aura_reco::search_memory::{self as rules, Found, Learned};
use innertube::models::browse::{QuerySuggestion, SearchResults, SearchSuggestions};
use innertube::{BrowseItem, SongItem};
use tauri::State;

use crate::db::Db;
use crate::music_facts::now_ms;
use crate::smart_queue::home::about;
use crate::{blocked, taste};

pub const STORE: &str = "search_memory";
/// The user asked for their searches not to be remembered.
pub const PAUSED: &str = "pause_search_history";
/// Set once the searches made before this memory existed are in it.
const SEEDED: &str = "search_memory_seeded";

type St<'a> = State<'a, std::sync::Arc<crate::state::AppState>>;

fn paused(db: &Db) -> bool {
    db.get_setting(PAUSED).as_deref() == Some("true")
}

fn hidden_names(db: &Db) -> HashSet<String> {
    blocked::list(db).iter().map(|b| aura_reco::types::key(&b.name)).collect()
}

pub fn learned(db: &Db) -> Learned {
    Learned::read(&db.reco(STORE), &taste::dislikes(db), &hidden_names(db), now_ms())
}

fn found(card: &BrowseItem) -> Found {
    let artists = about(card).artists.into_iter().map(|a| (a.name, a.id)).collect();
    Found { title: card.title.clone(), artists }
}

fn lifted<T: Clone>(
    learned: &Learned,
    query: &str,
    rows: Vec<T>,
    card: impl Fn(&T) -> Found,
) -> Vec<T> {
    let looked: Vec<Found> = rows.iter().map(card).collect();
    learned.lift(query, &looked).into_iter().map(|i| rows[i].clone()).collect()
}

/// The songs a search found, those by the listener's artists first.
pub fn songs(db: &Db, query: &str, songs: Vec<SongItem>) -> Vec<SongItem> {
    lifted(&learned(db), query, songs, |s| found(&s.clone().into()))
}

/// The artist this search is probably about goes to the front of `artists`.
fn promoted(learned: &Learned, query: &str, looked: &[BrowseItem], artists: &mut [BrowseItem]) {
    let looked: Vec<Found> = looked.iter().map(found).collect();
    let Some(likely) = learned.likely_artist(query, &looked) else { return };
    if let Some(at) = artists.iter().position(|a| Some(&a.id) == likely.id.as_ref()) {
        artists[..=at].rotate_right(1);
    }
}

pub fn results(db: &Db, query: &str, mut r: SearchResults) -> SearchResults {
    let learned = learned(db);
    r.songs = lifted(&learned, query, r.songs, found);
    r.albums = lifted(&learned, query, r.albums, found);
    promoted(&learned, query, &r.top, &mut r.artists);
    r
}

pub fn suggestions(db: &Db, query: &str, mut r: SearchSuggestions) -> SearchSuggestions {
    let learned = learned(db);
    let own: HashSet<String> = learned.predictions(query).into_iter().map(|e| e.text).collect();
    let past: HashSet<String> =
        r.queries.iter().filter(|q| q.history).map(|q| q.text.clone()).collect();
    let texts = r.queries.into_iter().map(|q| q.text).collect();
    r.queries = learned
        .suggestions(query, texts)
        .into_iter()
        .map(|text| QuerySuggestion { history: own.contains(&text) || past.contains(&text), text })
        .collect();
    // A search made on purpose shows everyone; what is offered while typing leaves out the artists
    // the listener asked not to hear.
    let (disliked, hidden) = (taste::dislikes(db), hidden_names(db));
    r.items.retain(|card| {
        let by = about(card).artists;
        !by.iter().any(|a| disliked.hides_artist(&hidden, a.id.as_deref(), Some(&a.name)))
    });
    r.items = lifted(&learned, query, r.items, found);
    let looked = r.items.clone();
    promoted(&learned, query, &looked, &mut r.items);
    r
}

/// How a half-written search probably ends, from what was searched here: nothing to wait for.
#[tauri::command]
pub async fn search_predictions(state: St<'_>, query: String) -> Result<SearchSuggestions, String> {
    crate::commands::from_db(&state, move |db| {
        suggestions(db, &query, SearchSuggestions::default())
    })
    .await
}

#[tauri::command]
pub fn search_made(state: St<'_>, query: String) {
    if paused(&state.db) {
        return;
    }
    state.db.reco_edit(STORE, |rows| rules::searched(rows, &query, now_ms()));
}

/// Something was opened or played from a search: its artist is one the listener looks for.
#[tauri::command]
pub fn search_opened(state: St<'_>, item: BrowseItem) {
    if paused(&state.db) {
        return;
    }
    let Some(artist) = about(&item).artists.into_iter().next() else { return };
    let face = item.thumbnail.as_deref().filter(|_| item.kind == "artist");
    state.db.reco_edit(STORE, |rows| {
        rules::opened(rows, &artist.name, artist.id.as_deref(), face, now_ms());
    });
}

/// `None`: every one of them.
#[tauri::command]
pub fn search_forgotten(state: St<'_>, query: Option<String>) {
    state.db.reco_edit(STORE, |rows| match query {
        Some(query) => rules::forget_search(rows, &query),
        None => rows.clear(),
    });
}

/// The searches the page remembers from before this memory, each with its moment, once.
#[tauri::command]
pub fn search_seed(state: St<'_>, searches: Vec<(String, i64)>) {
    if state.db.get_setting(SEEDED).is_some() {
        return;
    }
    state.db.set_setting(SEEDED, "1");
    state.db.reco_edit(STORE, |rows| {
        for (query, at) in searches.iter().rev() {
            rules::searched(rows, query, (*at).min(now_ms()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, title: &str, artist: &str) -> BrowseItem {
        let song: SongItem = serde_json::from_value(serde_json::json!({
            "video_id": id, "title": title, "artists": artist,
            "artist_runs": [{"text": artist, "id": format!("UC{artist}")}],
        }))
        .unwrap();
        song.into()
    }

    #[test]
    fn an_artist_opened_often_comes_first() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        db.reco_edit(STORE, |rows| {
            for _ in 0..4 {
                rules::opened(rows, "Marcos Witt", Some("UCMarcos Witt"), None, now_ms());
            }
            rules::searched(rows, "gracias a la vida", now_ms());
            rules::searched(rows, "gracias a la vida", now_ms());
        });
        let rows = vec![song("a", "Gracias", "Otro"), song("b", "Gracias", "Marcos Witt")];
        let asked = SearchResults { songs: rows, ..SearchResults::default() };
        let ids: Vec<String> =
            results(&db, "graci", asked).songs.into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["b", "a"]);

        let asked = SearchSuggestions {
            queries: vec![QuerySuggestion { text: "gracias amor".into(), history: false }],
            ..SearchSuggestions::default()
        };
        let texts = suggestions(&db, "graci", asked).queries;
        assert!(texts[0].history && texts[0].text == "gracias a la vida");
        assert_eq!(texts.len(), 2);

        let before_youtube = suggestions(&db, "graci", SearchSuggestions::default()).queries;
        assert_eq!(before_youtube.len(), 1);
    }

    #[test]
    fn a_hidden_artist_is_not_suggested() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        blocked::block(&db, blocked::BlockedArtist { id: None, name: "Otro".into() });
        let mut unlinked = song("a", "Gracias", "Otro");
        unlinked.artist_runs = Vec::new();
        let items = vec![unlinked, song("b", "Gracias", "Marcos Witt")];
        let asked = SearchSuggestions { items, ..SearchSuggestions::default() };
        let left = suggestions(&db, "graci", asked).items;
        assert_eq!(left.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["b"]);
    }
}
