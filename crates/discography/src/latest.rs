//! The release an artist's page pins as the latest (`ArtistLatestRelease`): the newest of YouTube
//! Music's, Apple Music's and Spotify's. And the albums Apple calls essential, found on the page.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::item::Item;
use crate::itunes::Hit;
use crate::release::{is_out, year};
use crate::titles::{fold, is_ep_or_single, recon_key};

/// A store's latest release as YouTube Music has it, dated by the store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Latest {
    pub item: Item,
    /// ISO day, or only the year.
    pub date: Option<String>,
}

impl Latest {
    fn when(&self) -> When<'_> {
        When::new(self.date.as_deref(), self.item.year)
    }
}

/// When something came out, as far as is known.
#[derive(Clone, Copy, Debug, Default)]
pub struct When<'a> {
    year: Option<i32>,
    day: Option<&'a str>,
}

impl<'a> When<'a> {
    pub fn new(date: Option<&'a str>, known: Option<i32>) -> Self {
        let dated = date.and_then(year);
        let day = date.and_then(|d| d.get(..10)).filter(|_| dated.is_some());
        Self { year: dated.or(known), day }
    }

    /// Known to be newer: a later year; in the same one a day against none, or a later day.
    pub fn newer_than(self, other: Self) -> bool {
        let Some(mine) = self.year else { return false };
        let Some(theirs) = other.year else { return true };
        if mine != theirs {
            return mine > theirs;
        }
        match (self.day, other.day) {
            (Some(a), Some(b)) => a > b,
            (Some(_), None) => true,
            _ => false,
        }
    }
}

/// iTunes' release dates of one artist, by title, of what is out. "X - Single" never dates the album "X".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Dates {
    albums: HashMap<String, String>,
    singles: HashMap<String, String>,
}

impl Dates {
    /// The earliest date of each title: a store that listed a release late doesn't make it new.
    pub fn of(hits: &[Hit]) -> Self {
        let mut out = Self::default();
        for h in hits {
            let (key, Some(date)) = (recon_key(&h.title), &h.date) else { continue };
            if key.is_empty() || !is_out(Some(date)) {
                continue;
            }
            let singles = is_ep_or_single(&h.title);
            let by_title = if singles { &mut out.singles } else { &mut out.albums };
            let known = by_title.entry(key).or_insert_with(|| date.clone());
            if date < known {
                known.clone_from(date);
            }
        }
        out
    }

    fn newest(&self) -> Option<&str> {
        self.albums.values().chain(self.singles.values()).map(String::as_str).max()
    }

    fn get(&self, title: &str, single: bool) -> Option<&str> {
        let key = recon_key(title);
        let (first, then) =
            if single { (&self.singles, &self.albums) } else { (&self.albums, &self.singles) };
        first.get(&key).or_else(|| then.get(&key)).map(String::as_str)
    }
}

/// An album on one of the artist's own shelves.
pub struct Candidate {
    pub item: Item,
    pub singles_shelf: bool,
    /// Its place on the shelf, whose newest is first.
    pub at: usize,
}

/// The latest of the page's own releases. Of the newest year: the latest dated one, unless iTunes
/// knows of a newer one the page may be showing first on a shelf under a title that didn't match.
fn on_page<'a>(own: &'a [Candidate], dates: &'a Dates) -> Option<(&'a Item, When<'a>)> {
    let newest = own.iter().filter_map(|c| c.item.year).max();
    let pool: Vec<_> = own
        .iter()
        .filter(|c| newest.is_none() || c.item.year == newest)
        .map(|c| (c, dates.get(&c.item.title, c.singles_shelf)))
        .collect();
    let first = |undated: bool| {
        pool.iter().filter(|(_, d)| !undated || d.is_none()).min_by_key(|(c, _)| c.at)
    };
    let dated = pool.iter().filter(|(_, d)| d.is_some()).max_by(|a, b| {
        a.1.cmp(&b.1).then_with(|| b.0.at.cmp(&a.0.at)) // the same day: the first on its shelf
    });
    let pick = match dated {
        None => first(false),
        Some(best) if dates.newest() > best.1 => {
            first(true).filter(|(c, _)| c.at == 0).or(Some(best))
        }
        best => best,
    }?;
    Some((&pick.0.item, When::new(pick.1, pick.0.item.year)))
}

/// The newest of the three. A tie goes to YouTube Music, then to Apple.
pub fn pick(own: &[Candidate], dates: &Dates, stores: [Option<&Latest>; 2]) -> Option<Item> {
    let mut best = on_page(own, dates);
    for store in stores.into_iter().flatten() {
        if best.is_none_or(|(_, when)| store.when().newer_than(when)) {
            best = Some((&store.item, store.when()));
        }
    }
    best.map(|(item, _)| item.clone())
}

// --- the essential albums ------------------------------------------------------------------------

/// One of Apple's "Essential Albums".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Essential {
    /// Apple's, as a release's.
    pub id: String,
    pub title: String,
    /// Apple's line about it.
    pub note: Option<String>,
    pub year: Option<i32>,
}

/// Words that name only an edition of an album, and those that do beside one of [`ANCHORS`].
const EDITION: [&str; 21] = [
    "deluxe",
    "expanded",
    "edition",
    "edicion",
    "remaster",
    "remastered",
    "remasterizado",
    "remasterizada",
    "remasterised",
    "anniversary",
    "aniversario",
    "legacy",
    "collector",
    "collectors",
    "special",
    "especial",
    "bonus",
    "track",
    "tracks",
    "reissue",
    "reedicion",
];
const ANCHORS: [&str; 9] = [
    "deluxe",
    "expanded",
    "anniversary",
    "aniversario",
    "legacy",
    "collector",
    "collectors",
    "special",
    "especial",
];
const ANCHORED: [&str; 3] = ["version", "super", "s"];

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d+(?:st|nd|rd|th|º|ª)?$").expect("a constant"));
static BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[(\[]([^)\]]*)[)\]]").expect("a constant"));
static DASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+[-–—]\s+([^-–—]*)$").expect("a constant"));

fn only_an_edition(part: &str) -> bool {
    let folded = fold(part);
    let words: Vec<&str> = folded.split(' ').filter(|w| !w.is_empty()).collect();
    let anchored = words.iter().any(|w| ANCHORS.contains(w));
    words.iter().any(|w| EDITION.contains(w))
        && words.iter().all(|w| {
            EDITION.contains(w) || NUMBER.is_match(w) || (anchored && ANCHORED.contains(w))
        })
}

/// The whole title but for what names only its edition: "Red (Taylor's Version)" stays another
/// record than "Red", "Red (Deluxe Edition)" doesn't.
fn edition_key(title: &str) -> String {
    let mut rest =
        BRACKETS
            .replace_all(title, |c: &regex::Captures| {
                if only_an_edition(&c[1]) {
                    " ".to_owned()
                } else {
                    c[0].to_owned()
                }
            })
            .into_owned();
    while let Some(at) = DASH
        .captures(&rest)
        .filter(|c| only_an_edition(&c[1]))
        .map(|c| c.get(0).expect("the whole match").start())
    {
        rest.truncate(at);
    }
    fold(&rest)
}

/// Each essential album with its card on the page, in Apple's order. `own` are the cards of the
/// artist's own shelves, `albums` those of the shelf of albums, and `stands` says which card is which
/// release of a store's. One that isn't there is left out.
pub fn essentials(
    list: &[Essential],
    stands: &HashMap<String, String>,
    own: &[Item],
    albums: &[Item],
) -> Vec<(Item, Option<String>)> {
    let mut seen = HashSet::new();
    let mut records = HashSet::new();
    let albums: Vec<&Item> = albums
        .iter()
        .filter(|a| a.is_album() && !is_ep_or_single(&a.title))
        .filter(|a| records.insert((a.release_key(), a.year)))
        .collect();
    let by_title = |e: &Essential| {
        let key = edition_key(&e.title);
        let mut same = albums.iter().filter(|a| !key.is_empty() && edition_key(&a.title) == key);
        let one = same.next().filter(|_| same.next().is_none())?;
        let near = e.year.zip(one.year).is_none_or(|(a, b)| a.abs_diff(b) <= 1);
        near.then_some(*one)
    };
    list.iter()
        .filter_map(|e| {
            let known = own.iter().find(|i| Some(&i.id) == stands.get(&e.id));
            Some((known.or_else(|| by_title(e))?.clone(), e.note.clone()))
        })
        .filter(|(i, _)| seen.insert(i.id.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dedupe::tests::album;

    fn on(shelf: bool, at: usize, id: &str, title: &str, year: i32) -> Candidate {
        Candidate { item: album(id, title, Some(year)), singles_shelf: shelf, at }
    }

    fn dates(rows: &[(&str, &str)]) -> Dates {
        let hit = |(title, date): &(&str, &str)| Hit {
            title: (*title).to_owned(),
            tracks: 1,
            artist: None,
            date: Some((*date).to_owned()),
            collection: None,
            artwork: None,
            store: "us".into(),
        };
        Dates::of(&rows.iter().map(hit).collect::<Vec<_>>())
    }

    #[test]
    fn the_newest_year_then_the_date_then_the_shelf_decide() {
        let own = [
            on(false, 0, "album", "Zeta", 2026),
            on(true, 0, "single", "Alfa", 2026),
            on(true, 1, "old", "Beta", 2025),
        ];
        let id = |d: &Dates| pick(&own, d, [None, None]).unwrap().id;
        assert_eq!(id(&Dates::default()), "album");
        assert_eq!(
            id(&dates(&[("Zeta", "2026-03-01"), ("Alfa - Single", "2026-05-01")])),
            "single"
        );
        // iTunes knows of something newer: the undated card at the top of its shelf is it.
        assert_eq!(id(&dates(&[("Zeta", "2026-03-01"), ("Otra", "2026-06-01")])), "single");
    }

    #[test]
    fn a_store_wins_only_when_known_to_be_newer() {
        let own = [on(false, 0, "yt", "Zeta", 2026)];
        let store = |id: &str, date: &str| Latest {
            item: album(id, id, None),
            date: Some(date.to_owned()),
        };
        let d = dates(&[("Zeta", "2026-03-01")]);
        let (same, later) = (store("apple", "2026-03-01"), store("spotify", "2026-04-01"));
        assert_eq!(pick(&own, &d, [Some(&same), None]).unwrap().id, "yt");
        assert_eq!(pick(&own, &d, [Some(&same), Some(&later)]).unwrap().id, "spotify");
        assert_eq!(pick(&own, &d, [Some(&store("a", "2025")), None]).unwrap().id, "yt");
        assert_eq!(pick(&[], &d, [Some(&same), None]).unwrap().id, "apple");
    }

    #[test]
    fn an_essential_album_is_the_same_record_or_nothing() {
        let e = |title: &str, year| Essential { title: title.into(), year, ..Essential::default() };
        let page = [
            album("red", "Red", Some(2012)),
            album("tv", "Red (Taylor's Version)", Some(2021)),
            album("seal", "Seal", Some(1994)),
        ];
        let stands = HashMap::from([("ap:us:1".to_owned(), "seal".to_owned())]);
        let ids = |e: Essential| {
            essentials(&[e], &stands, &page, &page)
                .into_iter()
                .map(|(i, _)| i.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(e("Red (Deluxe Edition)", None)), ["red"]);
        assert_eq!(ids(e("Red (Taylor's Version)", Some(2021))), ["tv"]);
        assert!(ids(e("Seal (Deluxe Edition)", Some(1991))).is_empty());
        assert!(ids(e("1989", None)).is_empty());
        let known = Essential { id: "ap:us:1".into(), ..e("Another", None) };
        assert_eq!(ids(known), ["seal"]);
    }
}
