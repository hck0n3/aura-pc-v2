//! What the suggestions of each playlist already did, kept between runs. The rules are in
//! `aura_reco::suggestion_memory`.

use std::collections::HashSet;
use std::sync::Arc;

use aura_reco::suggestion_memory::{self as rules, Entry, Kind};
use innertube::SongItem;
use tauri::State;

use crate::db::Db;
use crate::state::AppState;
use crate::taste;

const STORE: &str = "suggestion_memory";
const WHOLE: &str = "all";

type St<'a> = State<'a, Arc<AppState>>;

/// A playlist goes by two ids, with and without `VL`.
fn list(id: &str) -> &str {
    id.strip_prefix("VL").unwrap_or(id)
}

fn today(db: &Db) -> i64 {
    let clock = taste::clock(db);
    clock.day_of(clock.now_ms)
}

fn read(db: &Db) -> Vec<Entry> {
    rules::decode(&db.reco_get(STORE, WHOLE).unwrap_or_default())
}

fn edit(db: &Db, change: impl FnOnce(Vec<Entry>) -> Vec<Entry>) {
    db.reco_edit(STORE, |rows| {
        let text = rows.entry(WHOLE.into()).or_default();
        *text = rules::encode(&change(rules::decode(text)));
    });
}

pub fn rejected(db: &Db, playlist: &str) -> HashSet<String> {
    rules::rejected(&read(db), list(playlist))
}

/// Without what was turned down for the list or is not to be recommended at all, and what was seen
/// under it on earlier days last.
pub fn sorted(db: &Db, playlist: &str, mut songs: Vec<SongItem>) -> Vec<SongItem> {
    let entries = read(db);
    let rejected = rules::rejected(&entries, list(playlist));
    let disliked = taste::dislikes(db);
    songs.retain(|s| !rejected.contains(&s.video_id) && !disliked.hides(&taste::song_of(s), None));
    let seen = rules::shown_before(&entries, list(playlist), today(db));
    songs.sort_by_key(|s| seen.contains(&s.video_id));
    songs
}

#[tauri::command]
pub fn suggestion_rejected(state: St<'_>, playlist_id: String, video_id: String) {
    let day = today(&state.db);
    edit(&state.db, |all| rules::added(all, list(&playlist_id), Kind::Rejected, &[video_id], day));
}

#[tauri::command]
pub fn suggestion_forgiven(state: St<'_>, playlist_id: String, video_id: String) {
    edit(&state.db, |all| rules::forgiven(all, list(&playlist_id), &video_id));
}

#[tauri::command]
pub fn suggestions_seen(state: St<'_>, playlist_id: String, video_ids: Vec<String>) {
    let day = today(&state.db);
    edit(&state.db, |all| rules::added(all, list(&playlist_id), Kind::Shown, &video_ids, day));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_does_not_offer_again_what_was_turned_down() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let song = |id: &str| SongItem { video_id: id.into(), ..Default::default() };
        let day = today(&db);
        edit(&db, |all| rules::added(all, "PL1", Kind::Rejected, &["a".into()], day));
        edit(&db, |all| rules::added(all, "PL1", Kind::Shown, &["b".into()], day - 1));
        let of = |id: &str| -> Vec<String> {
            let songs = sorted(&db, id, ["a", "b", "c"].map(song).to_vec());
            songs.into_iter().map(|s| s.video_id).collect()
        };
        assert_eq!(of("VLPL1"), ["c", "b"]);
        assert_eq!(of("PL2"), ["a", "b", "c"]);
        edit(&db, |all| rules::forgiven(all, "PL1", "a"));
        assert_eq!(of("PL1"), ["a", "c", "b"]);
    }
}
