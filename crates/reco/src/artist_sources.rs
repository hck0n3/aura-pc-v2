//! Reads what iTunes, Deezer, MusicBrainz and ListenBrainz answer about an artist or a song. Port of the
//! parsing in `reco/GenreCache.kt`, `utils/iTunesDiscography.kt`, `reco/DeezerRelated.kt`,
//! `reco/ListenBrainzSimilar.kt` and `reco/ListenBrainzTracks.kt`. The requests are the caller's.

use std::collections::HashSet;

use serde_json::Value;

use crate::artist_style_memory::Memory;
use crate::genre_lane::is_christian_genre;
use crate::music_style;
use crate::rx;
use crate::text::{fold, has, padded};
use crate::types::{counts, key, largest};

const RELATED_LIMIT: usize = 25;

fn text<'a>(v: &'a Value, field: &str) -> Option<&'a str> {
    v[field].as_str()
}

fn id_text(v: &Value, field: &str) -> Option<String> {
    match &v[field] {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
    .filter(|s| !s.trim().is_empty())
}

// --- iTunes --------------------------------------------------------------------------------

fn credit_split() -> &'static fancy_regex::Regex {
    rx!(r"(?i)\s*(?:[,&]|\b(?:y|and|x|with|con|feat|ft|featuring)\b\.?)\s*")
}

/// The words of a name, without the numbers behind it ("Juan Luis Guerra 4.40").
fn name_words(name: &str) -> Vec<String> {
    let all: Vec<String> =
        fold(name).split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect();
    let numbers = all.iter().rev().take_while(|w| w.chars().all(char::is_numeric)).count();
    if numbers == all.len() {
        all
    } else {
        all[..all.len() - numbers].to_vec()
    }
}

/// Whether a release credited like this is the artist's own.
pub fn credited_to(credit: &str, artist: &str) -> bool {
    let credited = name_words(credit);
    let wanted = name_words(artist);
    let lead = |name: &str| name_words(credit_split().split(name).flatten().next().unwrap_or(""));
    credited.is_empty() || credited == wanted || lead(credit) == wanted || credited == lead(artist)
}

pub fn co_credited(credit: &str, artist: &str) -> bool {
    let wanted = name_words(artist);
    !wanted.is_empty()
        && credit_split().split(credit).flatten().any(|part| name_words(part) == wanted)
}

/// The only largest group; a tie decides nothing.
fn majority(ids: impl Iterator<Item = String>) -> Option<String> {
    let groups = counts(ids);
    let (top, n) = largest(&groups)?;
    (groups.iter().filter(|(_, m)| *m == n).count() == 1).then_some(top)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ItunesArtist {
    /// Empty when iTunes has nothing by them.
    pub genre: String,
    pub id: Option<String>,
}

/// The answer to `search?entity=album&attribute=artistTerm`. `None` when it cannot be read.
pub fn itunes_artist(body: &str, artist: &str) -> Option<ItunesArtist> {
    let json: Value = serde_json::from_str(body).ok()?;
    let results = json["results"].as_array()?;
    let credit = |r: &Value| text(r, "artistName").unwrap_or("").to_string();
    let genre = |r: &Value| {
        text(r, "primaryGenreName").map(str::trim).filter(|g| !g.is_empty()).map(str::to_owned)
    };
    let mut own: Vec<&Value> = results.iter().filter(|r| credited_to(&credit(r), artist)).collect();
    let id = majority(own.iter().filter_map(|r| id_text(r, "artistId")));
    if let Some(id) = &id {
        // Someone else of the same name.
        own.retain(|r| id_text(r, "artistId").is_none_or(|x| x == *id));
    }
    let featured = results
        .iter()
        .filter(|r| !credited_to(&credit(r), artist) && co_credited(&credit(r), artist))
        .filter_map(genre);
    let genres: Vec<String> = own.iter().copied().filter_map(genre).collect();
    let christian: Vec<String> =
        genres.iter().cloned().chain(featured).filter(|g| is_christian_genre(g)).collect();
    let genre = if christian.len() >= 2 {
        largest(&counts(christian)).map(|(g, _)| g)
    } else {
        let groups = counts(genres);
        largest(&groups).map(|(first, top)| {
            let mut tied = groups.iter().filter(|(_, n)| *n == top).map(|(g, _)| g);
            tied.find(|g| !is_christian_genre(g)).cloned().unwrap_or(first)
        })
    };
    Some(ItunesArtist { genre: genre.unwrap_or_default(), id })
}

/// The answer to `lookup?id=`: the genre of the artist's own record, empty when it has none.
pub fn itunes_record_genre(body: &str, artist_id: &str) -> Option<String> {
    let json: Value = serde_json::from_str(body).ok()?;
    let record = json["results"].as_array()?.iter().find(|r| {
        text(r, "wrapperType") == Some("artist")
            && id_text(r, "artistId").as_deref() == Some(artist_id)
    });
    Some(record.and_then(|r| text(r, "primaryGenreName")).unwrap_or("").trim().to_string())
}

/// The artist's own albums, from the same search with a larger limit.
pub fn itunes_albums(body: &str, artist: &str) -> Option<Vec<crate::seed_song_faith::Album>> {
    let json: Value = serde_json::from_str(body).ok()?;
    let mut own: Vec<&Value> = json["results"]
        .as_array()?
        .iter()
        .filter(|r| credited_to(text(r, "artistName").unwrap_or(""), artist))
        .collect();
    if let Some(id) = majority(own.iter().filter_map(|r| id_text(r, "artistId"))) {
        own.retain(|r| id_text(r, "artistId").is_none_or(|x| x == id));
    }
    let album = |r: &&Value| {
        Some(crate::seed_song_faith::Album {
            title: text(r, "collectionName")?.to_string(),
            genre: text(r, "primaryGenreName").map(str::to_owned),
            released: text(r, "releaseDate").map(str::to_owned),
        })
    };
    Some(own.iter().filter_map(album).collect())
}

// --- Deezer --------------------------------------------------------------------------------

/// The id of the artist of exactly this name. `Some(None)`: Deezer does not have them.
pub fn deezer_artist(body: &str, artist: &str) -> Option<Option<i64>> {
    let json: Value = serde_json::from_str(body).ok()?;
    let hits = json["data"].as_array()?;
    Some(
        hits.iter()
            .find(|h| text(h, "name").is_some_and(|n| key(n) == key(artist)))
            .and_then(|h| h["id"].as_i64()),
    )
}

pub fn deezer_related(body: &str) -> Option<Vec<String>> {
    let json: Value = serde_json::from_str(body).ok()?;
    Some(names(json["data"].as_array()?))
}

fn names(list: &[Value]) -> Vec<String> {
    list.iter()
        .filter_map(|a| text(a, "name"))
        .map(key)
        .filter(|n| !n.is_empty())
        .take(RELATED_LIMIT)
        .collect()
}

// --- MusicBrainz ---------------------------------------------------------------------------

const FAITH_TAGS: &[&str] = &[
    "christian",
    "gospel",
    "worship",
    "ccm",
    "contemporary christian",
    "christian rock",
    "christian rap",
    "christian hip hop",
    "christian pop",
    "christian metal",
    "christian music",
    "praise worship",
    "praise and worship",
    "alabanza",
    "cristiana",
    "cristiano",
    "adoracion",
    "musica cristiana",
];

pub struct MbArtist {
    pub id: String,
    /// Folded name and votes, those with none left out.
    tags: Option<Vec<(String, i64)>>,
}

/// Listeners tag nearly everyone "rock" or "pop" too. A tag that broad says nothing against the
/// genre iTunes files the artist under: Shakira, tagged rock, is no start for a queue of rock.
pub fn too_broad_a_tag(style: &str, itunes_genre: Option<&str>) -> bool {
    let genre = padded(itunes_genre.unwrap_or_default());
    match style {
        "rock" => has(&genre, "pop") && !has(&genre, "rock"),
        "pop" => has(&genre, "rock") && !has(&genre, "pop"),
        _ => false,
    }
}

/// The artist of exactly this name. `Some(None)`: MusicBrainz does not have them.
pub fn musicbrainz_artist(body: &str, artist: &str) -> Option<Option<MbArtist>> {
    let json: Value = serde_json::from_str(body).ok()?;
    let hit = json["artists"].as_array()?.iter().find(|h| {
        text(h, "name").is_some_and(|n| key(n) == key(artist))
            && text(h, "id").is_some_and(|i| !i.trim().is_empty())
    });
    Some(hit.map(|h| MbArtist {
        id: text(h, "id").unwrap_or_default().to_string(),
        tags: h["tags"].as_array().map(|tags| {
            let tag =
                |t: &Value| Some((fold(text(t, "name")?), t["count"].as_i64().filter(|n| *n > 0)?));
            tags.iter().filter_map(tag).filter(|(n, _)| !n.is_empty()).collect()
        }),
    }))
}

impl MbArtist {
    fn tags(&self) -> &[(String, i64)] {
        self.tags.as_deref().unwrap_or(&[])
    }

    fn style(&self) -> Option<&'static str> {
        let mut votes: Vec<(&'static str, i64)> = Vec::new();
        for (name, n) in self.tags() {
            let Some(style) = music_style::from_text(name).filter(|s| !music_style::is_yielding(s))
            else {
                continue;
            };
            match votes.iter_mut().find(|(s, _)| *s == style) {
                Some((_, have)) => *have += n,
                None => votes.push((style, *n)),
            }
        }
        let best = votes.iter().map(|(_, n)| *n).max()?;
        let mut top = votes.iter().filter(|(_, n)| *n == best);
        let style = top.next()?.0;
        top.next().is_none().then_some(style)
    }

    /// The style, to store: empty when unknown, "?" in front when the tags barely say it.
    pub fn stored_style(&self) -> String {
        const WEAK_RATIO: i64 = 3;
        let Some(style) = self.style() else { return String::new() };
        let mut votes = 0;
        let mut top_other = 0;
        for (name, n) in self.tags() {
            let named = music_style::from_text(name);
            let faith = FAITH_TAGS.contains(&name.as_str());
            if named == Some(style) && faith {
                return style.to_string();
            } else if named == Some(style) {
                votes += n;
            } else if faith || named.is_some_and(music_style::is_yielding) {
                top_other = top_other.max(*n);
            }
        }
        let weak = top_other >= votes * WEAK_RATIO || (votes < 2 && self.faith() == Some(true));
        if weak {
            format!("?{style}")
        } else {
            style.to_string()
        }
    }

    pub fn faith(&self) -> Option<bool> {
        const SHARE: f64 = 0.4;
        let tags = self.tags.as_ref()?;
        let is_faith = |t: &&(String, i64)| FAITH_TAGS.contains(&t.0.as_str());
        let total: i64 = tags.iter().map(|t| t.1).sum();
        let faith: Vec<i64> = tags.iter().filter(is_faith).map(|t| t.1).collect();
        let others = tags.iter().filter(|t| !is_faith(t));
        let top_other = others.clone().map(|t| t.1).max().unwrap_or(0);
        let styles: HashSet<_> = others.filter_map(|t| music_style::from_text(&t.0)).collect();
        match faith.iter().max() {
            Some(top) => {
                let share = faith.iter().sum::<i64>() as f64 >= SHARE * total as f64;
                (*top > top_other || share).then_some(true)
            }
            None => (styles.len() >= 2).then_some(false),
        }
    }
}

/// A weak style counts once the artist's own titles have said it too.
pub fn trusted_style<'a>(artist_key: &str, stored: &'a str, memory: &Memory) -> Option<&'a str> {
    match stored.strip_prefix('?') {
        None => Some(stored),
        Some(weak) => {
            Some(weak).filter(|s| memory.get(artist_key).is_some_and(|m| m.contains_key(*s)))
        }
    }
    .filter(|s| !s.is_empty())
}

// --- ListenBrainz --------------------------------------------------------------------------

pub const SIMILAR_ARTISTS_ALGORITHM: &str =
    "session_based_days_7500_session_300_contribution_5_threshold_10_limit_100_filter_True_skip_30";
pub const SIMILAR_TRACKS_ALGORITHM: &str =
    "session_based_days_7500_session_300_contribution_5_threshold_15_limit_50_skip_30";
const MAX_TRACKS: usize = 30;

pub fn listenbrainz_artists(body: &str) -> Option<Vec<String>> {
    let json: Value = serde_json::from_str(body).ok()?;
    Some(names(json.as_array()?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub artist: String,
    pub title: String,
}

/// Without what is in brackets, accents or punctuation.
pub fn norm(s: &str) -> String {
    fold(&rx!(r"[(\[][^)\]]*[)\]]").replace_all(s, " "))
}

impl Track {
    pub fn key(&self) -> String {
        format!("{}|{}", norm(&self.artist), norm(&self.title))
    }

    pub fn credits(&self, artist: &str) -> bool {
        credit_names(&self.artist, artist)
    }
}

pub fn credit_names(credit: &str, artist: &str) -> bool {
    let a = norm(artist);
    !a.is_empty() && format!(" {} ", norm(credit)).contains(&format!(" {a} "))
}

/// The recordings that are this very song.
pub fn recording_ids(body: &str, artist: &str, title: &str) -> Option<Vec<String>> {
    let json: Value = serde_json::from_str(body).ok()?;
    let wanted = norm(title);
    let hits = json.as_array()?.iter().filter(|h| {
        !wanted.is_empty()
            && text(h, "recording_name").is_some_and(|n| norm(n) == wanted)
            && text(h, "artist_credit_name").is_some_and(|c| credit_names(c, artist))
    });
    let mut ids =
        crate::text::distinct(hits.filter_map(|h| text(h, "recording_mbid").map(str::to_owned)));
    ids.truncate(3);
    Some(ids)
}

pub fn similar_tracks(body: &str) -> Option<Vec<Track>> {
    let json: Value = serde_json::from_str(body).ok()?;
    let mut seen = HashSet::new();
    let track = |h: &Value| {
        let field = |f| text(h, f).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        Some(Track { artist: field("artist_credit_name")?, title: field("recording_name")? })
    };
    Some(
        json.as_array()?
            .iter()
            .filter_map(track)
            .filter(|t| seen.insert(t.key()))
            .take(MAX_TRACKS)
            .collect(),
    )
}

/// The stored form: the date, then one "artist<tab>title" a line.
pub fn encode_tracks(at_ms: i64, tracks: &[Track]) -> String {
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    let rows = tracks.iter().map(|t| format!("\n{}\t{}", clean(&t.artist), clean(&t.title)));
    std::iter::once(at_ms.to_string()).chain(rows).collect()
}

pub fn decode_tracks(stored: &str) -> Option<(i64, Vec<Track>)> {
    let mut lines = stored.split('\n');
    let at = lines.next()?.parse().ok()?;
    let track = |l: &str| {
        let (artist, title) = l.split_once('\t')?;
        (!artist.is_empty() && !title.is_empty())
            .then(|| Track { artist: artist.into(), title: title.into() })
    };
    Some((at, lines.filter_map(track).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_longer_name_or_a_guest_spot_is_not_the_artist() {
        assert!(credited_to("Bob Marley & The Wailers", "Bob Marley"));
        assert!(credited_to("Juan Luis Guerra 4.40", "Juan Luis Guerra"));
        assert!(credited_to("Hector Lavoe", "Héctor Lavoe"));
        assert!(!credited_to("Selena Gomez", "Selena"));
        assert!(!credited_to("Romeo & Juan Luis Guerra", "Juan Luis Guerra"));
        assert!(co_credited("Romeo & Juan Luis Guerra", "Juan Luis Guerra"));
    }

    #[test]
    fn the_genre_is_the_majoritys_and_two_christian_albums_decide() {
        let album = |artist: &str, id: i64, genre: &str| json!({"artistName": artist, "artistId": id, "primaryGenreName": genre});
        let body = |r: Vec<Value>| json!({ "results": r }).to_string();
        let plain = body(vec![
            album("Ana", 1, "Salsa"),
            album("Ana", 1, "Salsa"),
            album("Ana", 2, "Metal"),
            album("Ana", 1, "Christian"),
        ]);
        assert_eq!(
            itunes_artist(&plain, "Ana").unwrap(),
            ItunesArtist { genre: "Salsa".into(), id: Some("1".into()) }
        );
        let faith = body(vec![
            album("Ana", 1, "Salsa"),
            album("Ana", 1, "Salsa"),
            album("Ana", 1, "Christian"),
            album("Beto & Ana", 3, "Christian"),
        ]);
        assert_eq!(itunes_artist(&faith, "Ana").unwrap().genre, "Christian");
        assert_eq!(itunes_artist("<html>", "Ana"), None);
    }

    #[test]
    fn musicbrainz_tags_say_style_and_faith() {
        let read = |tags: Value| {
            let body = json!({"artists": [{"name": "Ana", "id": "x", "tags": tags}]}).to_string();
            musicbrainz_artist(&body, "ana").unwrap().unwrap()
        };
        let salsa = read(json!([{"name": "salsa", "count": 4}, {"name": "bachata", "count": 1}]));
        assert_eq!((salsa.stored_style().as_str(), salsa.faith()), ("salsa", Some(false)));
        let weak = read(json!([{"name": "salsa", "count": 1}, {"name": "christian", "count": 5}]));
        assert_eq!((weak.stored_style().as_str(), weak.faith()), ("?salsa", Some(true)));
        assert!(musicbrainz_artist(r#"{"artists":[]}"#, "ana").unwrap().is_none());
    }

    #[test]
    fn a_broad_tag_does_not_beat_the_genre() {
        assert!(too_broad_a_tag("rock", Some("Pop Latino")));
        assert!(!too_broad_a_tag("rock", Some("Alternativa y rock en español")));
        assert!(!too_broad_a_tag("rock", None));
        assert!(!too_broad_a_tag("salsa", Some("Pop Latino")));
    }

    #[test]
    fn similar_tracks_survive_being_stored() {
        let t = vec![Track { artist: "Ana".into(), title: "Luz (En vivo)".into() }];
        assert_eq!(t[0].key(), "ana|luz");
        assert_eq!(decode_tracks(&encode_tracks(7, &t)), Some((7, t)));
    }
}
