//! One release shown once (`ArtistDiscography.dedupeReleases`, `withNew`).

use std::collections::{HashMap, HashSet};

use crate::item::{Item, Kind};
use crate::titles::{fold, recon_key, store_version};

fn same_artist(a: &str, b: &str) -> bool {
    a.is_empty() || b.is_empty() || a == b
}

/// Title, artist and year; a playlist's author is whoever uploaded it, so it matches any artist.
fn key_of(item: &Item) -> Option<(String, String, Option<i32>)> {
    let title = fold(&item.title);
    if title.is_empty() {
        return None;
    }
    match item.kind {
        Kind::Album => Some((
            title,
            item.credits.first().map(|c| fold(&c.text)).unwrap_or_default(),
            item.year,
        )),
        Kind::Playlist => Some((title, String::new(), None)),
        _ => None,
    }
}

/// `items` with each release once, in the first one's place, showing the edition `rank` scores
/// highest (the explicit one on a tie). A yearless copy gives way to a dated one of its title.
pub fn dedupe_releases(items: Vec<Item>, rank: impl Fn(&Item) -> u32) -> Vec<Item> {
    struct Kept {
        artist: String,
        year: i32,
        at: usize,
        best: usize,
    }
    let mut dated: HashMap<String, Vec<Kept>> = HashMap::new();
    let mut ids = HashSet::new();
    for (i, item) in items.iter().enumerate() {
        let Some((title, artist, Some(year))) = key_of(item) else { continue };
        if !ids.insert(item.id.as_str()) {
            continue;
        }
        let kept = dated.entry(title).or_default();
        match kept.iter_mut().find(|k| k.year == year && same_artist(&k.artist, &artist)) {
            None => kept.push(Kept { artist, year, at: i, best: i }),
            Some(k) => {
                let score = |n: usize| (rank(&items[n]), items[n].explicit);
                if score(i) > score(k.best) {
                    k.best = i;
                }
            }
        }
    }
    let shown: HashMap<usize, usize> = dated.values().flatten().map(|k| (k.at, k.best)).collect();
    let mut ids = HashSet::new();
    let mut yearless: HashMap<String, Vec<String>> = HashMap::new();
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        if let Some((title, artist, year)) = key_of(item) {
            if year.is_some() {
                let Some(best) = shown.get(&i) else { continue };
                if ids.insert(items[*best].id.clone()) {
                    out.push(items[*best].clone());
                }
                continue;
            }
            if dated.get(&title).is_some_and(|k| k.iter().any(|k| same_artist(&k.artist, &artist)))
            {
                continue;
            }
            let kept = yearless.entry(title).or_default();
            if kept.iter().any(|a| same_artist(a, &artist)) {
                continue;
            }
            kept.push(artist);
        }
        if ids.insert(item.id.clone()) {
            out.push(item.clone());
        }
    }
    out
}

/// "Libre" and "Libre (Versión Español)" are two releases.
fn exact_key(title: &str) -> (String, std::collections::BTreeSet<String>) {
    (recon_key(title), store_version(title))
}

/// `kept` with what `fresh` has new, each beside its neighbour there. Nothing shown moves or goes,
/// except a partial playlist its real album replaces.
pub fn with_new(kept: &[Item], fresh: &[Item]) -> Vec<Item> {
    let mut out = kept.to_vec();
    let mut releases: HashSet<_> =
        kept.iter().filter(|i| i.is_release()).map(|i| exact_key(&i.title)).collect();
    for (n, item) in fresh.iter().enumerate() {
        if out.iter().any(|o| o.id == item.id) {
            continue;
        }
        if item.is_release() {
            let key = exact_key(&item.title);
            if item.is_album() {
                let same = |o: &Item, kind| o.kind == kind && exact_key(&o.title) == key;
                if !out.iter().any(|o| same(o, Kind::Album)) {
                    if let Some(at) = out.iter().position(|o| same(o, Kind::Playlist)) {
                        out[at] = item.clone();
                        continue;
                    }
                }
            }
            if !releases.insert(key) {
                continue;
            }
        }
        let after = fresh[..n].iter().rev().find_map(|f| out.iter().position(|o| o.id == f.id));
        out.insert(after.map_or(0, |a| a + 1), item.clone());
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use innertube::models::metadata::ArtistRun;

    pub(crate) fn album(id: &str, title: &str, year: Option<i32>) -> Item {
        Item { year, ..Item::album(id, title) }
    }

    pub(crate) fn playlist(id: &str, title: &str, author: &str) -> Item {
        Item {
            kind: Kind::Playlist,
            credits: vec![ArtistRun { text: author.into(), id: None }],
            ..album(id, title, None)
        }
    }

    fn ids(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn a_repeated_release_shows_its_best_edition_in_the_first_place() {
        let list = vec![
            album("clips", "Lauren Daigle", Some(2023)),
            album("b", "Look Up Child", Some(2018)),
            album("full", "Lauren Daigle", Some(2023)),
        ];
        let out = dedupe_releases(list, |i| u32::from(i.id == "full"));
        assert_eq!(ids(&out), ["full", "b"]);
    }

    #[test]
    fn years_tell_two_releases_apart_and_a_yearless_copy_goes() {
        let list = vec![
            playlist("PL", "X", "someone"),
            album("a", "X", Some(1987)),
            album("b", "X", Some(1995)),
        ];
        assert_eq!(ids(&dedupe_releases(list, |_| 0)), ["a", "b"]);
    }

    #[test]
    fn the_explicit_edition_wins_a_tie() {
        let mut e = album("e", "X", Some(2020));
        e.explicit = true;
        assert_eq!(ids(&dedupe_releases(vec![album("c", "X", Some(2020)), e], |_| 0)), ["e"]);
    }

    #[test]
    fn what_is_new_goes_beside_its_neighbour() {
        let kept = [album("a", "A", None), album("c", "C", None)];
        let fresh = [album("a", "A", None), album("b", "B", None), album("c", "C", None)];
        assert_eq!(ids(&with_new(&kept, &fresh)), ["a", "b", "c"]);
        let kept = [playlist("pl", "B", "u")];
        assert_eq!(ids(&with_new(&kept, &fresh[1..2])), ["b"]);
    }
}
