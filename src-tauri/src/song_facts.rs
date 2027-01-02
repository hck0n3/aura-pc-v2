//! What a list or an album page says about a song that YouTube's rows leave out: the artist's genre,
//! the year of its album, and an album's own genre and release date. What nobody answers for stays
//! unsaid.

use std::collections::HashMap;
use std::sync::Arc;

use aura_reco::request::era::trustworthy_album_year;
use aura_reco::seed_song_faith::Album;
use aura_reco::types::key;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::Db;
use crate::music_facts;
use crate::state::AppState;

const YEARS: &str = "album_year";
const ALBUMS: &str = "album_facts";
/// Album pages read for one question, and at a time.
const MAX_ALBUMS: usize = 12;
const AT_ONCE: usize = 3;

type St<'a> = State<'a, Arc<AppState>>;

/// The genre of each artist, by the name asked for. A name is absent while its genre isn't known, and
/// empty when iTunes has none for it.
#[tauri::command]
pub async fn artist_genres(
    state: St<'_>,
    names: Vec<String>,
) -> Result<HashMap<String, String>, String> {
    let db = &state.db;
    if !music_facts::without_genre(db, &names).is_empty() {
        music_facts::enrich_genres(db, &names).await;
    }
    let known = db.reco("artist_genres");
    let genre = |n: &str| known.get(&key(n)).map(|g| g.trim().to_string());
    Ok(names.into_iter().filter_map(|n| genre(&n).map(|g| (n, g))).collect())
}

#[derive(Debug, Deserialize)]
pub struct AlbumRef {
    id: String,
    title: Option<String>,
}

/// The year of each album, by its id: absent when its page didn't load, empty when it says none or
/// is a compilation, whose year is not the songs'.
#[tauri::command]
pub async fn album_years(
    state: St<'_>,
    albums: Vec<AlbumRef>,
) -> Result<HashMap<String, String>, String> {
    let mut known = state.db.reco(YEARS);
    let client = crate::commands::metadata_client(&state)?;
    let mut asked: Vec<&AlbumRef> = albums.iter().collect();
    asked.retain(|a| a.id.starts_with("MPRE") && !known.contains_key(&a.id));
    asked.truncate(MAX_ALBUMS);
    let mut answers = Vec::new();
    for some in asked.chunks(AT_ONCE) {
        let pages = some.iter().map(|album| state.it.album(client, &album.id));
        let pages = futures_util::future::join_all(pages).await;
        for (album, page) in some.iter().zip(pages) {
            let Ok(page) = page else { continue };
            let title = page.title.as_deref().or(album.title.as_deref());
            let year = trustworthy_album_year(title, page.subtitle.as_deref().and_then(year_in));
            answers.push((album.id.clone(), year.map(|y| y.to_string()).unwrap_or_default()));
        }
    }
    state.db.reco_put(YEARS, &answers);
    known.extend(answers);
    Ok(albums.into_iter().filter_map(|a| known.remove_entry(&a.id)).collect())
}

fn year_in(subtitle: &str) -> Option<i32> {
    let parts = subtitle.rsplit(['•', '·']).map(str::trim).filter(|p| p.len() == 4);
    parts.filter_map(|p| p.parse().ok()).find(|y| (1900..2100).contains(y))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AlbumFacts {
    pub genre: Option<String>,
    /// `YYYY-MM-DD`.
    pub released: Option<String>,
}

/// What iTunes says about this very album. `year` is YouTube's: a record of the same name from
/// another year is another record.
#[tauri::command]
pub async fn album_facts(
    state: St<'_>,
    artist: String,
    title: String,
    year: Option<String>,
) -> Result<AlbumFacts, String> {
    Ok(facts(&state.db, &artist, &title, year.as_deref(), || true).await)
}

/// [`album_facts`] for a download. Asks iTunes only if `may_ask`: it takes few questions a minute.
pub async fn facts(
    db: &Db,
    artist: &str,
    title: &str,
    year: Option<&str>,
    may_ask: impl FnOnce() -> bool,
) -> AlbumFacts {
    let row = format!("{}|{}|{}", key(artist), key(title), year.unwrap_or(""));
    if let Some(known) = db.reco_get(ALBUMS, &row) {
        return serde_json::from_str(&known).unwrap_or_default();
    }
    if !may_ask() {
        return AlbumFacts::default();
    }
    let albums = music_facts::albums_of(artist).await;
    let facts = facts_of(&albums, title, year);
    // An empty list is also what no answer looks like: ask again another time.
    if !albums.is_empty() {
        if let Ok(json) = serde_json::to_string(&facts) {
            db.reco_put(ALBUMS, &[(row, json)]);
        }
    }
    facts
}

fn facts_of(albums: &[Album], title: &str, year: Option<&str>) -> AlbumFacts {
    let wanted = plain(title);
    let same = |a: &&Album| {
        let released = a.released.as_deref().and_then(|d| d.get(..4));
        plain(&a.title) == wanted && (year.is_none() || released == year)
    };
    let Some(album) = albums.iter().find(same) else { return AlbumFacts::default() };
    let said = |s: &Option<String>| {
        s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
    };
    AlbumFacts {
        genre: said(&album.genre),
        released: album.released.as_deref().and_then(|d| d.get(..10)).map(str::to_owned),
    }
}

/// A title without iTunes's " - Single" and " - EP", and however its case and spaces run.
pub fn plain(title: &str) -> String {
    let title = title.trim().to_lowercase().replace('’', "'");
    let title = title.strip_suffix(" - single").or(title.strip_suffix(" - ep")).unwrap_or(&title);
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(title: &str, genre: &str, released: &str) -> Album {
        let (genre, released) = (Some(genre.to_string()), Some(released.to_string()));
        Album { title: title.to_string(), genre, released }
    }

    #[test]
    fn the_album_itself_or_nothing() {
        let albums = [
            album("Find Strength", "Pop", "2019-05-01T07:00:00Z"),
            album("Find Strength - Single", "Christian", "2026-03-06T08:00:00Z"),
        ];
        let facts = facts_of(&albums, "Find  strength", Some("2026"));
        assert_eq!(facts.genre.as_deref(), Some("Christian"));
        assert_eq!(facts.released.as_deref(), Some("2026-03-06"));
        assert_eq!(facts_of(&albums, "Find Strength", Some("2001")), AlbumFacts::default());
        assert_eq!(facts_of(&albums, "Find Strength (Live)", None), AlbumFacts::default());
    }

    #[test]
    fn a_year_is_a_year() {
        assert_eq!(year_in("Álbum • 2026"), Some(2026));
        assert_eq!(year_in("Album • 1234 • Artist"), None);
        assert_eq!(year_in("Single"), None);
    }
}
