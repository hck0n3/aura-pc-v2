//! Aura's own finds, put ahead of what YouTube brought: songs by the artists related to the seed's
//! (from Deezer and ListenBrainz), and songs other people hear next to it. Port of
//! `AuraOwnCandidates.kt`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aura_reco::artist_sources::{credit_names, norm, Track};
use aura_reco::aura_candidates::{
    artists_for, interleave, pick_artists, Budget, MAX_OWN_PER_BATCH, SONGS_PER_ARTIST,
};
use aura_reco::skip_memory::rejected_artists;
use aura_reco::style_continuity::Target;
use aura_reco::types::{key, Song};
use innertube::models::metadata::SongItem;

use super::{lock, Heard, QueueMemory, SmartQueue};
use crate::music_facts::{self, now_ms};
use crate::taste::{self, song_of};

const OWN_WAIT: Duration = Duration::from_millis(4_000);
const RELATED_WAIT: Duration = Duration::from_millis(2_500);
const SEARCHES_A_MINUTE: usize = 12;
const TRACK_SEARCHES: usize = 6;
const FAITH_SEEDS: usize = 2;
const SIMILAR_RETRY: Duration = Duration::from_secs(10 * 60);

/// The latest `cap` answers.
struct Kept<T> {
    rows: HashMap<String, T>,
    order: VecDeque<String>,
    cap: usize,
}

impl<T: Clone> Kept<T> {
    fn new(cap: usize) -> Self {
        Self { rows: HashMap::new(), order: VecDeque::new(), cap }
    }

    fn get(&mut self, k: &str) -> Option<T> {
        let found = self.rows.get(k).cloned()?;
        self.order.retain(|o| o != k);
        self.order.push_back(k.to_owned());
        Some(found)
    }

    fn has(&self, k: &str) -> bool {
        self.rows.contains_key(k)
    }

    fn put(&mut self, k: String, value: T) {
        self.order.retain(|o| *o != k);
        self.order.push_back(k.clone());
        self.rows.insert(k, value);
        while self.order.len() > self.cap {
            if let Some(oldest) = self.order.pop_front() {
                self.rows.remove(&oldest);
            }
        }
    }
}

pub(super) struct OwnState {
    by_artist: Kept<Vec<SongItem>>,
    similar: Kept<Vec<Track>>,
    similar_failed: HashMap<String, Instant>,
    by_track: Kept<Option<SongItem>>,
    /// Artists with nothing new left.
    worn: Kept<()>,
    /// Artists this queue already looked at, the last ones last.
    recent: Vec<String>,
    asking: HashSet<String>,
    proposed: Kept<()>,
    budget: Budget,
}

impl Default for OwnState {
    fn default() -> Self {
        Self {
            by_artist: Kept::new(80),
            similar: Kept::new(40),
            similar_failed: HashMap::new(),
            by_track: Kept::new(300),
            worn: Kept::new(200),
            recent: Vec::new(),
            asking: HashSet::new(),
            proposed: Kept::new(600),
            budget: Budget::new(SEARCHES_A_MINUTE, 60_000),
        }
    }
}

impl OwnState {
    pub(super) fn another_queue(&mut self) {
        self.recent.clear();
    }

    pub(super) fn proposed(&self, id: &str) -> bool {
        self.proposed.has(id)
    }
}

impl SmartQueue {
    /// `theirs` with Aura's own finds ahead.
    pub(super) async fn with_own(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        playing: &Song,
        theirs: Vec<SongItem>,
        heard: &Heard,
        wait: bool,
    ) -> Vec<SongItem> {
        if mem.wanted.artist.is_some() {
            return theirs;
        }
        let seeds = seed_artists(mem, playing);
        if seeds.is_empty() {
            return theirs;
        }
        let ours = self.own_songs(mem, &seeds, playing, &theirs, heard, wait).await;
        if ours.is_empty() {
            return theirs;
        }
        {
            let mut own = lock(&self.own);
            ours.iter().for_each(|i| own.proposed.put(i.video_id.clone(), ()));
        }
        let mut ids = HashSet::new();
        ours.into_iter().chain(theirs).filter(|i| ids.insert(i.video_id.clone())).collect()
    }

    async fn own_songs(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        seeds: &[String],
        playing: &Song,
        theirs: &[SongItem],
        heard: &Heard,
        wait: bool,
    ) -> Vec<SongItem> {
        let facts = self.facts();
        let christian = mem.state().session.seed_faith == Some(true);
        let mut from: Vec<String> = Vec::new();
        if christian {
            let played = self.christian_played(mem, &facts);
            from.extend(played.into_iter().take(FAITH_SEEDS).map(|(name, _)| name));
        }
        from.extend(seeds.iter().cloned());
        let mut seen = HashSet::new();
        from.retain(|n| seen.insert(key(n)));

        let related = || distinct_keys(music_facts::related(&self.db, &from));
        let mut near = related();
        let asking = {
            let (db, from) = (self.db.clone(), from.clone());
            tokio::spawn(async move { music_facts::enrich_related(&db, &from).await })
        };
        if near.is_empty() && wait {
            let _ = tokio::time::timeout(RELATED_WAIT, asking).await;
            near = related();
        }

        let disliked = taste::dislikes(&self.db);
        let hidden = self.hidden_artist_names(&disliked);
        let taste = self.taste().await;
        let faith_of = |name: &str| facts.faith_of_name(name);
        let secular: HashSet<String> = if christian {
            near.iter().filter(|n| faith_of(n) == Some(false)).cloned().collect()
        } else {
            HashSet::new()
        };
        let (locked, mut rejected) = {
            let st = mem.state();
            let styles = st.session.locked_styles.clone();
            (Target { styles, ..Target::default() }, st.session.skipped_artists.clone())
        };
        rejected.extend(rejected_artists(&self.db.reco("continuation_skip_memory"), now_ms()));
        near.retain(|name| {
            let off = !locked.styles.is_empty()
                && facts.artist_style(Some(name)).is_some_and(|s| !locked.styles.contains(&s));
            !rejected.contains(name) && !off
        });
        if christian {
            near.sort_by_key(|n| faith_of(n) != Some(true));
        }
        let artists = {
            let mut own = lock(&self.own);
            let fresh: Vec<String> = near.iter().filter(|n| !own.worn.has(n)).cloned().collect();
            let artists = pick_artists(
                if fresh.is_empty() { &near } else { &fresh },
                seeds,
                |name| taste.artist_weight(name),
                &own.recent,
                artists_for(MAX_OWN_PER_BATCH),
                &hidden.union(&secular).cloned().collect(),
            );
            own.recent.retain(|r| !artists.contains(r));
            own.recent.extend(artists.iter().cloned());
            artists
        };

        let mut searches = tokio::task::JoinSet::new();
        for artist in &artists {
            let start = {
                let mut own = lock(&self.own);
                !own.by_artist.has(artist)
                    && !own.asking.contains(artist)
                    && own.budget.try_take(now_ms())
                    && own.asking.insert(artist.clone())
            };
            if start {
                let (me, artist) = (self.clone(), artist.clone());
                searches.spawn(async move { me.search_artist(&artist).await });
            }
        }
        let title = playing_or_anchor_title(mem, playing, seeds);
        let anchor = title.map(|title| Track { artist: seeds[0].clone(), title });
        if let Some(anchor) = &anchor {
            let (me, anchor) = (self.clone(), anchor.clone());
            let skip: Vec<String> = seeds.iter().chain(&hidden).cloned().collect();
            searches.spawn(async move { me.search_similar(&anchor, &skip).await });
        }
        if wait {
            let all = async { while searches.join_next().await.is_some() {} };
            let _ = tokio::time::timeout(OWN_WAIT, all).await;
        }
        // What is still being asked goes on by itself and serves the next batch.
        searches.detach_all();

        let mut picked: HashSet<String> = theirs.iter().map(|i| i.video_id.clone()).collect();
        let mut fits = |item: &SongItem| {
            let song = song_of(item);
            let key = taste::same_song(&song.title, song.primary());
            !disliked.song_disliked(&song.id, key.as_deref())
                && !song.artists.iter().any(|a| {
                    a.id.as_ref().is_some_and(|id| disliked.artists.contains(id))
                        || hidden.contains(&aura_reco::types::key(&a.name))
                })
                && !self.is_unavailable(&song.id)
                && !heard.has(&song)
                && picked.insert(song.id)
        };
        let mut own = lock(&self.own);
        let skip: Vec<String> = seeds.iter().chain(&hidden).cloned().collect();
        let tracks: Vec<SongItem> = anchor
            .and_then(|a| own.similar.get(&a.key()))
            .unwrap_or_default()
            .iter()
            .filter(|t| !skip.iter().any(|n| credit_names(&t.artist, n)))
            .filter_map(|t| own.by_track.get(&t.key()).flatten())
            .filter(|i| fits(i))
            .collect();
        let mut offered = artists.clone();
        if !wait {
            let ready = near.iter().filter(|n| {
                !artists.contains(n)
                    && !seeds.iter().any(|s| key(s) == **n)
                    && !hidden.contains(*n)
                    && !secular.contains(*n)
                    && own.by_artist.has(n)
            });
            offered.extend(ready.cloned().collect::<Vec<_>>());
        }
        let mut per_artist = Vec::new();
        for artist in offered {
            let Some(songs) = own.by_artist.get(&artist) else { continue };
            if songs.iter().all(|i| heard.has(&song_of(i))) {
                own.worn.put(artist, ());
            }
            per_artist.push(
                songs.into_iter().filter(|i| fits(i)).take(SONGS_PER_ARTIST).collect::<Vec<_>>(),
            );
        }
        let by_artist = interleave(per_artist, |i: &SongItem| &i.video_id);
        let mut ours = interleave(vec![tracks, by_artist], |i: &SongItem| &i.video_id);
        ours.truncate(MAX_OWN_PER_BATCH);
        ours
    }

    async fn search_artist(&self, artist: &str) {
        if let Some(page) = self.search(artist, None).await {
            let theirs = |items: Vec<SongItem>| {
                items
                    .into_iter()
                    .filter(|i| song_of(i).artists.iter().any(|a| key(&a.name) == artist))
                    .collect::<Vec<_>>()
            };
            let mut found = theirs(page.items);
            let served = |i: &SongItem| lock(&self.served).ids.contains(&i.video_id);
            let few = found.iter().filter(|i| !served(i)).count() < SONGS_PER_ARTIST;
            if let Some(more) = page.continuation.filter(|_| few && !found.is_empty()) {
                if lock(&self.own).budget.try_take(now_ms()) {
                    if let Some(page) = self.search(artist, Some(&more)).await {
                        let mut ids: HashSet<String> =
                            found.iter().map(|i| i.video_id.clone()).collect();
                        let more = theirs(page.items);
                        found.extend(more.into_iter().filter(|i| ids.insert(i.video_id.clone())));
                    }
                }
            }
            lock(&self.own).by_artist.put(artist.to_owned(), found);
        }
        lock(&self.own).asking.remove(artist);
    }

    /// Songs heard next to this one by ListenBrainz's listeners, found on YouTube.
    async fn search_similar(&self, anchor: &Track, skip: &[String]) {
        let id = anchor.key();
        let asking = format!("track:{id}");
        {
            let mut own = lock(&self.own);
            let failed = own.similar_failed.get(&id);
            if failed.is_some_and(|at| at.elapsed() < SIMILAR_RETRY)
                || !own.asking.insert(asking.clone())
            {
                return;
            }
        }
        if !lock(&self.own).similar.has(&id) {
            let found = match music_facts::stored_similar_tracks(&self.db, &id) {
                Some(kept) => Some(kept),
                None => {
                    music_facts::similar_tracks(&self.db, &id, &anchor.artist, &anchor.title).await
                }
            };
            let mut own = lock(&self.own);
            match found {
                Some(tracks) => {
                    own.similar_failed.remove(&id);
                    own.similar.put(id.clone(), tracks);
                }
                None => {
                    own.similar_failed.insert(id.clone(), Instant::now());
                }
            }
        }
        let todo: Vec<Track> = {
            let mut own = lock(&self.own);
            let tracks = own.similar.get(&id).unwrap_or_default();
            tracks
                .into_iter()
                .filter(|t| {
                    !skip.iter().any(|n| credit_names(&t.artist, n)) && !own.by_track.has(&t.key())
                })
                .take(TRACK_SEARCHES)
                .collect()
        };
        let lookups = todo.into_iter().map(|t| async move {
            if !lock(&self.own).budget.try_take(now_ms()) {
                return;
            }
            let query = format!("{} {}", t.artist, t.title);
            let Some(page) = self.search(&query, None).await else { return };
            let found = page.items.into_iter().find(|i| {
                norm(&i.title) == norm(&t.title)
                    && song_of(i).artists.iter().any(|a| credit_names(&t.artist, &a.name))
            });
            lock(&self.own).by_track.put(t.key(), found);
        });
        futures_util::future::join_all(lookups).await;
        lock(&self.own).asking.remove(&asking);
    }

    /// Christian singers heard to the end in this queue, the last ones first: `(name, id)`.
    pub(super) fn christian_played(
        &self,
        mem: &QueueMemory,
        facts: &aura_reco::exact_style::Facts,
    ) -> Vec<(String, String)> {
        let blocked = taste::dislikes(&self.db).artists;
        let st = mem.state();
        let plays = &st.session.recent_plays;
        let skipped: HashSet<String> = plays
            .iter()
            .filter(|p| !p.kept)
            .filter_map(|p| p.song.primary().map(key))
            .chain(st.session.skipped_artists.iter().cloned())
            .collect();
        let mut out: Vec<(String, String)> = Vec::new();
        for play in plays.iter().rev().filter(|p| p.kept) {
            let Some(artist) = play.song.artists.first() else { continue };
            let Some(id) = artist.id.clone().filter(|id| id.starts_with("UC")) else { continue };
            if !blocked.contains(&id)
                && !skipped.contains(&key(&artist.name))
                && facts.faith_of(&play.song) == Some(true)
                && !out.iter().any(|(_, have)| *have == id)
            {
                out.push((artist.name.trim().to_owned(), id));
            }
        }
        out
    }

    /// The names of the artists that are not to be recommended.
    pub(super) fn hidden_artist_names(
        &self,
        disliked: &aura_reco::dislikes::Disliked,
    ) -> HashSet<String> {
        let kind = aura_reco::dislikes::Kind::Artist;
        let named = disliked.artists.iter().filter_map(|id| taste::hidden_name(&self.db, kind, id));
        named.map(|n| key(&n.title)).filter(|n| !n.is_empty()).collect()
    }

    pub(super) fn is_unavailable(&self, id: &str) -> bool {
        lock(&self.unavailable).contains(id)
    }
}

fn distinct_keys(names: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    names.iter().map(|n| key(n)).filter(|n| !n.is_empty() && seen.insert(n.clone())).collect()
}

/// Whose neighbours to look at: the anchor's artists, or a list's own.
fn seed_artists(mem: &QueueMemory, playing: &Song) -> Vec<String> {
    let cx = mem.context();
    let names = |s: &Song| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for name in s.artists.iter().map(|a| a.name.trim()).filter(|n| !n.is_empty()) {
            if !out.iter().any(|o| o == name) {
                out.push(name.to_owned());
            }
        }
        out
    };
    if let Some(anchor) = &cx.anchor {
        return names(anchor);
    }
    if cx.pool.len() > 1 {
        let own = cx.own_artists();
        if !playing.by_any_of(&own) {
            if let Some(last) = cx.pool.iter().rev().find(|s| !names(s).is_empty()) {
                return names(last);
            }
        }
    }
    names(playing)
}

/// The title of the song those artists were taken from.
fn playing_or_anchor_title(mem: &QueueMemory, playing: &Song, seeds: &[String]) -> Option<String> {
    let anchor = mem.context().anchor;
    let by_seeds = |s: &&Song| {
        let mut names: Vec<&str> = s.artists.iter().map(|a| a.name.trim()).collect();
        names.retain(|n| !n.is_empty());
        names.len() == seeds.len() && names.iter().all(|n| seeds.iter().any(|s| s == n))
    };
    let song = anchor.as_ref().into_iter().chain([playing]).find(by_seeds)?;
    Some(song.title.trim().to_owned()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::Kept;

    #[test]
    fn the_oldest_answer_leaves_first() {
        let mut kept = Kept::new(2);
        kept.put("a".into(), 1);
        kept.put("b".into(), 2);
        assert_eq!(kept.get("a"), Some(1));
        kept.put("c".into(), 3);
        assert!(kept.has("a") && !kept.has("b") && kept.has("c"));
    }
}
