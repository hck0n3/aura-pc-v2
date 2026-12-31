//! An artist's whole list of albums, or of singles and EPs: what YouTube Music shows completed
//! with what the stores know (`ArtistItemsViewModel.buildCompleteDiscography`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use futures_util::StreamExt;
use innertube::SongItem;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::accept::*;
use crate::dedupe::dedupe_releases;
use crate::engine::{within, Engine, STORE_WAIT};
use crate::item::{Artist, Item, Kind};
use crate::itunes::{proven, Hit};
use crate::memory::Facts;
use crate::page::{order_by_apple, Extras};
use crate::quality::{counts_as_have, edition_rank, is_complete, songs_look_complete, Quality};
use crate::release::{distinct, Release};
use crate::titles::*;
use crate::web::Web;
use crate::youtube::Catalog;

static SINGLES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)single|sencillo|\bep\b").expect("a constant"));

/// The title of a shelf of singles and EPs.
pub fn is_singles_title(title: &str) -> bool {
    SINGLES.is_match(title)
}

pub struct Ask {
    pub artist: Artist,
    /// The list as YouTube Music gives it.
    pub base: Vec<Item>,
    pub singles: bool,
}

/// How much one run may read. The wide one is for the single repair of a run that was cut short.
#[derive(Clone, Copy)]
pub struct Caps {
    pub albums: usize,
    pub missing: usize,
}

pub const OPEN: Caps = Caps { albums: 60, missing: 80 };
pub const REPAIR: Caps = Caps { albums: 150, missing: 250 };

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Finished {
    pub items: Vec<Item>,
    /// Something was cut short (a slow network, a cap), so there may be more to find.
    pub degraded: bool,
    /// Releases YouTube Music has neither album nor playlist for, to be built from their songs.
    pub builds: Vec<Release>,
}

/// At once: more trips YouTube's throttling, which drops lookups.
const PARALLEL: usize = 6;
const LOOKUP: Duration = Duration::from_secs(12);
/// Community playlists tried for one release.
const CANDIDATES: usize = 3;

struct Lookup<'a> {
    artist: &'a Artist,
    counts: &'a TrackCounts,
    cut: &'a AtomicBool,
}

enum Found {
    Item(Item),
    /// Both searches answered and neither had it.
    Nowhere,
    Unknown,
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    pub async fn complete(
        &self,
        ask: &Ask,
        facts: &Facts,
        extras: &Extras,
        caps: Caps,
    ) -> Finished {
        let artist = &ask.artist;
        if artist.name.is_empty() {
            return Finished { items: ask.base.clone(), ..Finished::default() };
        }
        let cut = AtomicBool::new(false);
        let base_albums: Vec<&Item> = ask.base.iter().filter(|i| i.is_album()).collect();

        // --- what exists -----------------------------------------------------------------
        let own: Vec<String> =
            ask.base.iter().map(|i| i.title.clone()).chain(facts.titles()).collect();
        let stores = distinct(
            ["us", self.region, "mx", "es", "co", "ar", "cl"].map(str::to_owned).to_vec(),
            String::clone,
        );
        let reads = futures_util::future::join_all(stores.iter().map(|s| async move {
            tokio::time::timeout(STORE_WAIT, self.catalogue(&artist.name, s)).await.ok().flatten()
        }));
        let (catalogues, spotify, deezer) = tokio::join!(
            reads,
            within(STORE_WAIT, &cut, self.spotify(artist)),
            within(STORE_WAIT, &cut, self.deezer(artist)),
        );
        let hits = proven(catalogues.into_iter().flatten().flatten().collect(), &own, &artist.name);
        if spotify.as_ref().is_none_or(|s| !s.complete) || deezer.is_none() {
            cut.store(true, Ordering::Relaxed);
        }
        let counts = TrackCounts::of(hits.iter().map(|h| (h.title.as_str(), h.tracks)));
        let added = extras.for_list(ask.singles);
        let known: HashSet<String> = hits
            .iter()
            .map(|h| recon_key(&h.title))
            .chain(added.iter().map(|i| recon_key(&i.title)))
            .collect();
        let store_releases: Vec<Release> =
            Self::proven(spotify.map(|s| s.releases).unwrap_or_default(), &own, &artist.name)
                .into_iter()
                .chain(Self::proven(deezer.unwrap_or_default(), &own, &artist.name))
                .filter(|r| r.kind != Some(ReleaseKind::Compilation))
                .filter(|r| !known.contains(&recon_key(&r.itunes_title())))
                .collect();
        let mut dates: HashMap<String, String> = HashMap::new();
        let dated = hits
            .iter()
            .map(|h| (h.title.clone(), h.date.clone()))
            .chain(store_releases.iter().map(|r| (r.itunes_title(), r.when())));
        for (title, date) in dated {
            let Some(date) = date else { continue };
            let slot = dates.entry(recon_key(&title)).or_insert_with(|| date.clone());
            if date < *slot {
                *slot = date;
            }
        }

        // --- what the page already has, whole ----------------------------------------------
        let unique = distinct(base_albums.clone(), |i| i.id.clone());
        if !ask.singles && unique.len() > caps.albums {
            cut.store(true, Ordering::Relaxed);
        }
        // A single is one song by nature: there is nothing in it to judge.
        if !ask.singles {
            self.judge(unique.iter().take(caps.albums).map(|i| i.id.clone()).collect(), &cut).await;
        }
        let floor = |title: &str| counts.floor.get(&normalize_title(title)).copied();
        let have: HashSet<String> = base_albums
            .iter()
            .filter(|i| {
                ask.singles || counts_as_have(self.memory.quality.get(&i.id), floor(&i.title))
            })
            .map(|i| recon_key(&i.title))
            .collect();

        // --- what is missing ---------------------------------------------------------------
        let titles = hits
            .iter()
            .map(|h| h.title.clone())
            .chain(store_releases.iter().map(|r| r.itunes_title()));
        let mut missing: Vec<String> = distinct(
            titles
                .filter(|t| !normalize_title(t).is_empty() && !have.contains(&recon_key(t)))
                // With a shelf of singles on the page, its own list completes them. Without one,
                // this list is the only place they could show.
                .filter(|t| {
                    if ask.singles {
                        is_ep_or_single(t)
                    } else {
                        !facts.singles_shelf || !is_ep_or_single(t)
                    }
                })
                .collect(),
            |t| recon_key(t),
        );
        if missing.len() > caps.missing {
            cut.store(true, Ordering::Relaxed);
            missing.truncate(caps.missing);
        }
        tracing::info!(
            base = base_albums.len(),
            have = have.len(),
            missing = missing.len(),
            "completing a discography"
        );
        let look = Lookup { artist, counts: &counts, cut: &cut };
        let found: Vec<(String, Found)> = futures_util::stream::iter(missing.iter().cloned())
            .map(|title| {
                let look = &look;
                async move {
                    let found =
                        within(LOOKUP, look.cut, async { Some(self.look_up(&title, look).await) });
                    (title.clone(), found.await.unwrap_or(Found::Unknown))
                }
            })
            .buffered(PARALLEL)
            .collect()
            .await;
        let mut found_albums: Vec<(String, Item)> = Vec::new();
        let mut playlists: Vec<(String, Item)> = Vec::new();
        let mut nowhere: Vec<String> = Vec::new();
        // Each keeps the key it was searched FOR: filed under its own title, a live edition's hit
        // would land in the studio album's group.
        for (title, found) in found {
            match found {
                Found::Item(i) if i.is_album() => found_albums.push((recon_key(&title), i)),
                Found::Item(i) => playlists.push((recon_key(&title), i)),
                Found::Nowhere => nowhere.push(title),
                Found::Unknown => {}
            }
        }
        let ids = found_albums.iter().map(|(_, i)| i.id.clone()).collect();
        self.judge(distinct(ids, String::clone), &cut).await;

        // --- one winner per release ----------------------------------------------------------
        let mut groups: Vec<(String, Vec<Item>, bool)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        let base_pairs = base_albums.iter().map(|i| (recon_key(&i.title), (*i).clone(), true));
        for (key, item, base) in
            base_pairs.chain(found_albums.into_iter().map(|(k, i)| (k, i, false)))
        {
            let n = *at.entry(key.clone()).or_insert_with(|| {
                groups.push((key, Vec::new(), false));
                groups.len() - 1
            });
            groups[n].1.push(item);
            groups[n].2 |= base;
        }
        let playlist_of: HashMap<&str, &Item> =
            playlists.iter().map(|(k, i)| (k.as_str(), i)).collect();
        let mut winners: Vec<(String, Item)> = Vec::new();
        for (key, group, had_base) in &groups {
            let plain = plain_key(key);
            let instrumental_ok = counts.instrumental.contains(plain);
            let allowed = |i: &&Item| instrumental_ok || !is_instrumental(&i.title);
            let mut pool: Vec<&Item> = group.iter().filter(allowed).collect();
            // A release already on the page is never emptied out of it.
            if pool.is_empty() && *had_base {
                pool = group.iter().collect();
            }
            let floor = counts.floor.get(plain).copied();
            let expected = counts.expected.get(plain).copied().filter(|e| *e > 0);
            let rank = |i: &Item| {
                let q = self.memory.quality.get(&i.id);
                let songs = q.map_or(0, |q| q.songs);
                let far = expected.map_or(0, |e| i64::from(songs.abs_diff(e)));
                (is_complete(q, floor), -far, !is_instrumental(&i.title), songs)
            };
            // The first of equals.
            let best = pool.into_iter().rev().max_by_key(|i| rank(i));
            let whole = best.is_some_and(|b| is_complete(self.memory.quality.get(&b.id), floor));
            let playlist = playlist_of.get(key.as_str()).copied().filter(allowed);
            let winner = if whole { best } else { playlist.or(best) };
            if let Some(w) = winner {
                winners.push((key.clone(), w.clone()));
            }
        }
        for (key, list) in &playlists {
            let ok = counts.instrumental.contains(plain_key(key)) || !is_instrumental(&list.title);
            if ok && !winners.iter().any(|(k, _)| k == key) {
                winners.push((key.clone(), list.clone()));
            }
        }

        // --- the list --------------------------------------------------------------------------
        let mut keys = HashSet::new();
        let mut ids = HashSet::new();
        let mut out: Vec<(Option<String>, Item)> = Vec::new();
        for item in &ask.base {
            ids.insert(item.id.clone());
            if !item.is_album() {
                out.push((None, item.clone()));
                continue;
            }
            let key = recon_key(&item.title);
            let first = keys.insert(key.clone());
            if ask.singles {
                // "Libre" and "Libre (Versión Español)" share a key and are two releases.
                out.push((Some(key), item.clone()));
                continue;
            }
            if !first {
                continue;
            }
            let winner = winners.iter().find(|(k, _)| *k == key).map_or(item, |(_, w)| w).clone();
            ids.insert(winner.id.clone());
            out.push((Some(key), winner));
        }
        for (key, winner) in winners {
            if keys.insert(key.clone()) && ids.insert(winner.id.clone()) {
                out.push((Some(key), winner));
            }
        }
        // Newest first; a release no store dates goes last among them.
        let slots: Vec<usize> = (0..out.len()).filter(|i| out[*i].0.is_some()).collect();
        let mut sorted: Vec<Item> = Vec::with_capacity(slots.len());
        let mut order = slots.clone();
        order.sort_by_key(|i| {
            let key = out[*i].0.as_deref().unwrap_or_default();
            std::cmp::Reverse(dates.get(key).cloned().unwrap_or_default())
        });
        sorted.extend(order.iter().map(|i| out[*i].1.clone()));
        for (slot, item) in slots.into_iter().zip(sorted) {
            out[slot].1 = item;
        }
        let builds = nowhere
            .iter()
            .filter(|t| !keys.contains(&recon_key(t)))
            .filter_map(|t| build_for(t, &hits, &store_releases, ask.singles))
            .collect();
        Finished {
            items: out.into_iter().map(|(_, i)| i).collect(),
            degraded: cut.load(Ordering::Relaxed),
            builds,
        }
    }

    async fn judge(&self, ids: Vec<String>, cut: &AtomicBool) {
        futures_util::stream::iter(ids)
            .map(|id| async move { within(LOOKUP, cut, self.quality(&id)).await })
            .buffer_unordered(PARALLEL)
            .collect::<Vec<_>>()
            .await;
    }

    /// One missing release on YouTube Music: its album, else the album a community playlist leads
    /// to, else that playlist.
    async fn look_up(&self, title: &str, look: &Lookup<'_>) -> Found {
        let target = normalize_title(title);
        let key = recon_key(title);
        let floor = look.counts.floor.get(&target).copied();
        let instrumental_ok = look.counts.instrumental.contains(&target);
        let album_release = look.counts.albums.contains(&target);
        let query = format!("{} {title}", look.artist.name);
        let is_it = |i: &Item| {
            look.artist.owns_album(i)
                && title_match(&i.title, &target)
                && matches_liveness(&i.title, &key)
                && (instrumental_ok || !is_instrumental(&i.title))
        };
        let albums = self.yt.albums(&query).await;
        let matches: Vec<Item> = albums.iter().flatten().filter(|i| is_it(i)).cloned().collect();
        let quality = |id: &str| self.memory.quality.get(id);
        if let Some(hit) = pick_edition(&matches, floor, &target, album_release, quality) {
            return Found::Item(hit.clone());
        }
        let last = matches.iter().find(|h| !single_for_album(h, album_release)).cloned();

        let lists = self.yt.playlists(&query).await;
        let long = target.chars().count() >= 4;
        let candidates = lists.iter().flatten().filter(|p| {
            let t = normalize_title(&p.title);
            (t == target
                || (long && (t.contains(&target) || (!t.is_empty() && target.contains(&t)))))
                && credits_list(p, look.artist)
                && matches_liveness(&p.title, &key)
        });
        for list in candidates.take(CANDIDATES) {
            let Some(songs) = self.yt.playlist(&list.id).await else { continue };
            let album = within(
                Duration::from_secs(4),
                look.cut,
                self.album_behind(&songs, &target, &key, floor, instrumental_ok, is_it),
            );
            if let Some(album) = album.await {
                return Found::Item(album);
            }
            let alt = instrumental_ok || is_alt_version(title);
            if songs_look_complete(&songs, floor) && mostly_artist_songs(&songs, look.artist, alt) {
                return Found::Item(list.clone());
            }
        }
        match last {
            Some(item) => Found::Item(item),
            None if albums.is_some() && lists.is_some() => Found::Nowhere,
            None => Found::Unknown,
        }
    }

    /// The album a playlist's songs come from, when it is the release and whole. The playlist is
    /// only how it was found: whoever made it may have added a few of its tracks.
    async fn album_behind(
        &self,
        songs: &[SongItem],
        target: &str,
        key: &str,
        floor: Option<u32>,
        instrumental_ok: bool,
        is_it: impl Fn(&Item) -> bool,
    ) -> Option<Item> {
        let mut refs: Vec<(&str, &str, usize)> = Vec::new();
        for (id, name) in songs.iter().filter_map(|s| s.album_id.as_deref().zip(s.album.as_deref()))
        {
            match refs.iter_mut().find(|r| r.0 == id) {
                Some(r) => r.2 += 1,
                None => refs.push((id, name, 1)),
            }
        }
        refs.retain(|(_, name, _)| {
            title_match(name, target)
                && matches_liveness(name, key)
                && (instrumental_ok || !is_instrumental(name))
        });
        if refs.iter().any(|r| normalize_title(r.1) == target) {
            refs.retain(|r| normalize_title(r.1) == target);
        }
        let id = refs.iter().rev().max_by_key(|r| r.2)?.0;
        let (album, quality): (Item, Option<Quality>) = match self.memory.albums.get(id) {
            Some(known) => known,
            None => {
                let read = self.yt.album(id).await?;
                let q = Quality::of(&read.songs).map(|q| self.memory.judge(id, q));
                let read = (read.item?, q);
                self.memory.albums.put(id, read.clone());
                read
            }
        };
        (is_it(&album) && is_complete(quality, floor)).then_some(album)
    }

    /// `items` as the list shows them: without a namesake's albums, with what the page added, each
    /// release once, in Apple's order. "See all" is all of it: what the page already shows, a live
    /// album on its own shelf included, is here too.
    pub fn present(
        &self,
        items: Vec<Item>,
        ask: &Ask,
        facts: &Facts,
        extras: &Extras,
    ) -> Vec<Item> {
        let hidden = self.namesakes(&ask.base, facts);
        let mut marks = self.namesake_marks(&hidden, &ask.artist.id);
        marks.extend(
            ask.base
                .iter()
                .filter(|i| hidden.contains(&i.id))
                .flat_map(|i| writing_marks(&i.title)),
        );
        let mut out: Vec<Item> = items
            .into_iter()
            .filter(|i| !hidden.contains(&i.id) && !is_marked(&i.title, &marks))
            .collect();
        let ids: HashSet<String> = out.iter().map(|i| i.id.clone()).collect();
        let titles: HashSet<String> =
            out.iter().filter(|i| i.is_release()).map(|i| recon_key(&i.title)).collect();
        out.extend(
            extras
                .for_list(ask.singles)
                .iter()
                .filter(|i| !ids.contains(&i.id) && !titles.contains(&recon_key(&i.title)))
                .cloned(),
        );
        let mut out = dedupe_releases(out, |i| edition_rank(self.memory.quality.get(&i.id)));
        out.sort_by_key(|i| std::cmp::Reverse(i.year.unwrap_or(0)));
        order_by_apple(out, extras.order(ask.singles))
    }

    /// Ids of a namesake's albums among `base` and the page's, from the catalogues read so far.
    pub(crate) fn namesakes(&self, base: &[Item], facts: &Facts) -> HashSet<String> {
        let albums: Vec<Item> = distinct(
            base.iter().chain(&facts.releases).filter(|i| i.kind == Kind::Album).cloned().collect(),
            |i| i.id.clone(),
        );
        let catalogue: Vec<String> = self
            .stores()
            .iter()
            .filter_map(|s| {
                self.memory.catalogues.get(&format!("{}|{s}", facts.name.trim().to_lowercase()))
            })
            .flatten()
            .map(|h| h.title)
            .collect();
        namesake_albums(&albums, &facts.others, &distinct(catalogue, String::clone))
    }
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    /// The writings of the `hidden` albums. Once some are proven a namesake's, a single in the same
    /// writing is theirs too: Spotify mixes both artists as well.
    pub(crate) fn namesake_marks(
        &self,
        hidden: &HashSet<String>,
        artist: &str,
    ) -> BTreeSet<&'static str> {
        let facts = self.memory.facts.get(artist).unwrap_or_default();
        let theirs = facts.releases.iter().filter(|i| hidden.contains(&i.id));
        theirs.flat_map(|i| writing_marks(&i.title)).collect()
    }
}

pub(crate) fn is_marked(title: &str, marks: &BTreeSet<&'static str>) -> bool {
    !marks.is_empty() && !writing_marks(title).is_disjoint(marks)
}

/// Where the release called `title` can be built from: Apple's fullest edition of its own type,
/// else Spotify's or Deezer's.
fn build_for(title: &str, hits: &[Hit], stores: &[Release], singles: bool) -> Option<Release> {
    let same: Vec<&Hit> = hits
        .iter()
        .filter(|h| h.collection.is_some() && recon_key(&h.title) == recon_key(title))
        .collect();
    let typed = |h: &&&Hit| is_ep_or_single(&h.title) == is_ep_or_single(title);
    let apple = same
        .iter()
        .filter(typed)
        .rev()
        .max_by_key(|h| h.tracks)
        .or_else(|| same.iter().rev().max_by_key(|h| h.tracks).filter(|_| !singles));
    match apple {
        Some(h) => h.release(),
        None => stores.iter().find(|r| r.itunes_title() == title).cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dedupe::tests::album;
    use crate::kept::Shelf;
    use crate::memory::Memory;
    use crate::side::tests::{Fake, Nothing};

    /// The user opened "See all" and what the page was showing (its live album, an EP filed under
    /// albums) was not in it.
    #[tokio::test(start_paused = true)]
    async fn see_all_has_what_the_page_shows_too() {
        let memory = Memory::default();
        let live = album("live", "Sinfónico (En Vivo)", Some(2021));
        let extras = Extras {
            live: vec![live.clone(), album("tour", "La Gira", Some(2015))],
            ..Extras::default()
        };
        memory.extras.put("UCme", extras);
        memory.facts.put("UCme", Facts { singles_shelf: true, ..Facts::default() });
        let engine =
            Engine { yt: &Fake, web: &Nothing, memory: &memory, region: "us", language: "en" };
        let base = vec![
            album("a", "Uno", Some(2024)),
            live,
            album("ep", "Dos - EP", Some(2020)),
            album("tour", "La Gira", Some(2015)),
        ];
        let ask = Ask { artist: Artist::new("UCme", "Lauren"), base, singles: false };
        let dir = std::env::temp_dir().join(format!("aura-seeall-{}", std::process::id()));
        // The first visit, and one that starts from what was kept.
        for _ in 0..2 {
            let seen = std::sync::Mutex::new(Vec::new());
            engine
                .open_list(&Shelf(&dir), &ask, &|items| {
                    seen.lock()
                        .unwrap()
                        .push(items.iter().map(|i| i.id.clone()).collect::<Vec<_>>())
                })
                .await;
            let seen = seen.into_inner().unwrap();
            assert!(!seen.is_empty());
            assert!(seen.iter().all(|ids| *ids == ["a", "live", "ep", "tour"]), "{seen:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
