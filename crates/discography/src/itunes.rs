//! iTunes' search and lookup: which releases exist and how many tracks each has.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::memory::Memory;
use crate::release::{distinct, number, rows, text, year, Release, Track, APPLE};
use crate::titles::{credited_to, fold, proven_same_artist};
use crate::web::{Request, Web};

/// The most rows either endpoint gives.
pub const CAP: usize = 200;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    pub title: String,
    pub tracks: u32,
    pub artist: Option<String>,
    pub date: Option<String>,
    pub collection: Option<String>,
    pub artwork: Option<String>,
    pub store: String,
}

impl Hit {
    pub fn release(&self) -> Option<Release> {
        let mut r = Release::new(
            format!("{APPLE}{}:{}", self.store, self.collection.as_ref()?),
            &self.title,
            self.date.as_deref().and_then(year),
        );
        r.date.clone_from(&self.date);
        r.artwork.clone_from(&self.artwork);
        Some(r)
    }
}

pub(crate) fn parse(body: &str) -> Option<Value> {
    serde_json::from_str(body.trim()).ok()
}

pub(crate) fn artwork(row: &Value) -> Option<String> {
    text(row, "/artworkUrl100").map(|u| u.replace("100x100bb", "600x600bb"))
}

/// `artist`'s albums, singles and EPs in one store; `None` when it did not answer.
pub async fn catalogue(web: &impl Web, artist: &str, store: &str) -> Option<Vec<Hit>> {
    let url = format!(
        "https://itunes.apple.com/search?term={}&entity=album&attribute=artistTerm&limit={CAP}&country={store}",
        urlencoding::encode(artist)
    );
    let body = parse(&web.send(Request::get(url)).await?.ok()?)?;
    body.get("results")?.as_array()?;
    Some(without_homonyms(
        rows(&body, "/results")
            .iter()
            .filter(|r| credited_to(&text(r, "/artistName").unwrap_or_default(), artist))
            .filter_map(|r| {
                Some(Hit {
                    title: text(r, "/collectionName")?,
                    tracks: number(r, "/trackCount").unwrap_or(0) as u32,
                    artist: text(r, "/artistId"),
                    date: text(r, "/releaseDate"),
                    collection: text(r, "/collectionId"),
                    artwork: artwork(r),
                    store: store.to_owned(),
                })
            })
            .collect(),
    ))
}

/// Only the artist most of the hits belong to. A tie says nothing, so it keeps them all.
fn without_homonyms(hits: Vec<Hit>) -> Vec<Hit> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for id in hits.iter().filter_map(|h| h.artist.as_deref()) {
        *counts.entry(id).or_default() += 1;
    }
    let Some(top) = counts.values().max().copied() else { return hits };
    let mut leaders = counts.iter().filter(|(_, n)| **n == top).map(|(id, _)| (*id).to_owned());
    let (Some(leader), None) = (leaders.next(), leaders.next()) else { return hits };
    hits.into_iter().filter(|h| h.artist.as_ref().is_none_or(|a| *a == leader)).collect()
}

/// The hits of the iTunes artists proven to be this one. A hit naming no artist proves nothing.
pub fn proven(hits: Vec<Hit>, own: &[String], artist: &str) -> Vec<Hit> {
    let mut by: HashMap<&str, Vec<&str>> = HashMap::new();
    for h in &hits {
        if let Some(id) = &h.artist {
            by.entry(id).or_default().push(&h.title);
        }
    }
    let his: Vec<String> = by
        .into_iter()
        .filter(|(_, titles)| {
            proven_same_artist(titles.iter().copied(), own.iter().map(String::as_str), artist)
        })
        .map(|(id, _)| id.to_owned())
        .collect();
    hits.into_iter().filter(|h| h.artist.as_ref().is_some_and(|a| his.contains(a))).collect()
}

/// Releases one lookup is asked for: with every track of theirs in it, the answer still fits
/// [`CAP`] for all but the longest.
const BATCH: usize = 10;

/// The tracks of `ids`, by id, as few requests as iTunes allows. One the store no longer has comes
/// back empty; one that did not come whole is left out, to be asked by itself.
pub async fn tracks(
    memory: &Memory,
    web: &impl Web,
    store: &str,
    ids: &[&str],
) -> Option<HashMap<String, Vec<Track>>> {
    let mut out = HashMap::new();
    for batch in ids.chunks(BATCH) {
        let url = format!(
            "https://itunes.apple.com/lookup?id={}&entity=song&limit={CAP}&country={store}",
            urlencoding::encode(&batch.join(",")).replace("%2C", ",")
        );
        let body = parse(&memory.itunes(web, Request::get(url)).await?.ok()?)?;
        out.extend(tracks_in(&body, batch));
    }
    Some(out)
}

fn tracks_in(body: &Value, ids: &[&str]) -> HashMap<String, Vec<Track>> {
    let found = rows(body, "/results");
    let is = |r: &Value, kind: &str, id: &str| {
        text(r, "/wrapperType").as_deref() == Some(kind)
            && text(r, "/collectionId").as_deref() == Some(id)
    };
    let mut out = HashMap::new();
    for id in ids {
        let album = found.iter().find(|r| is(r, "collection", id));
        let mut tracks: Vec<&Value> = found.iter().filter(|r| is(r, "track", id)).collect();
        let whole =
            album.and_then(|a| number(a, "/trackCount")).is_none_or(|n| tracks.len() as u64 >= n);
        if ids.len() > 1 && !whole {
            continue;
        }
        tracks.sort_by_key(|r| (number(r, "/discNumber").unwrap_or(1), number(r, "/trackNumber")));
        let tracks = tracks
            .into_iter()
            .filter_map(|r| {
                Some(Track {
                    title: text(r, "/trackName")?,
                    artists: text(r, "/artistName").into_iter().collect(),
                    ms: number(r, "/trackTimeMillis").filter(|ms| *ms > 0),
                })
            })
            .collect();
        out.insert((*id).to_owned(), distinct(tracks, |t: &Track| fold(&t.title)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(title: &str, artist: Option<&str>) -> Hit {
        Hit {
            title: title.into(),
            tracks: 10,
            artist: artist.map(str::to_owned),
            date: None,
            collection: None,
            artwork: None,
            store: "us".into(),
        }
    }

    #[test]
    fn the_minority_artist_is_dropped_and_a_tie_keeps_both() {
        let titles = |h: Vec<Hit>| h.into_iter().map(|h| h.title).collect::<Vec<_>>();
        let hits =
            vec![hit("A", Some("1")), hit("B", Some("1")), hit("C", Some("2")), hit("D", None)];
        assert_eq!(titles(without_homonyms(hits)), ["A", "B", "D"]);
        let tie = vec![hit("A", Some("1")), hit("C", Some("2"))];
        assert_eq!(titles(without_homonyms(tie)), ["A", "C"]);
    }

    #[test]
    fn a_batch_gives_each_release_its_tracks_and_leaves_out_a_cut_one() {
        let song = |id: u32, n: u32, title: &str| {
            serde_json::json!({"wrapperType": "track", "collectionId": id, "trackNumber": n,
                "trackName": title, "trackTimeMillis": 1000})
        };
        let album = |id: u32, n: u32| serde_json::json!({"wrapperType": "collection", "collectionId": id, "trackCount": n});
        let body = serde_json::json!({"results":
            [album(1, 2), song(1, 2, "B"), song(1, 1, "A"), album(2, 3), song(2, 1, "C")]});
        let found = tracks_in(&body, &["1", "2", "3"]);
        assert_eq!(found["1"].iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        assert!(!found.contains_key("2"));
        assert!(found["3"].is_empty());
        assert_eq!(tracks_in(&body, &["2"])["2"].len(), 1);
    }

    #[test]
    fn only_a_proven_artist_completes_anything() {
        let hits = vec![
            hit("Runaway", Some("1")),
            hit("Cure For Me", Some("1")),
            hit("Missing", Some("1")),
            hit("Runaway", Some("2")),
            hit("Stranger", Some("2")),
            hit("Unsigned", None),
        ];
        let own = ["Runaway".to_owned(), "Cure for Me".to_owned()];
        assert_eq!(
            proven(hits, &own, "Aurora").iter().map(|h| h.title.as_str()).collect::<Vec<_>>(),
            ["Runaway", "Cure For Me", "Missing"]
        );
    }
}
