//! "Smart mix": the songs of a list not heard yet in this lap, shuffled, with new songs that fit it
//! woven in, one in every three. The order is made here and played as it is, so shuffle stays off
//! for that queue; the list's no-repeat memory still records what is heard.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use aura_reco::{artist_faith, music_style, no_repeat_key, style_continuity};
use innertube::{Rating, SongItem};
use rand::seq::SliceRandom;

use super::shuffle::{shuffle_context, shuffle_spaced};
use super::{prefer_version, wants_video, AppState};
use crate::music_facts;

/// Never more new songs than this in one mix.
const MAX_SUGGESTIONS: usize = 30;
/// One song in every `PERIOD` is a new one.
const PERIOD: usize = 3;
/// The songs of the list whose related songs are asked for.
const SEEDS: usize = 4;
/// Songs by one artist among the first picks.
const PER_ARTIST: usize = 2;
/// The new songs may not hold the music up for longer than this.
const SEARCH_LIMIT: Duration = Duration::from_secs(12);
const FACTS_LIMIT: Duration = Duration::from_secs(5);

/// What the mix ended up being, for the message that announces it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartMix {
    /// Songs of the list in the queue. 0: the lap was finished, so everything is new.
    pub own: usize,
    /// New songs in the queue. 0: none was found, and nothing was started.
    pub suggestions: usize,
}

fn suggestion_count(own: usize) -> usize {
    (own / PERIOD).min(MAX_SUGGESTIONS)
}

/// `own` untouched, with a suggestion after every two songs: never first, never two in a row.
fn weave(own: Vec<SongItem>, suggestions: Vec<SongItem>) -> Vec<SongItem> {
    let mut new = suggestions.into_iter().take(suggestion_count(own.len()));
    let mut out = Vec::with_capacity(own.len() + new.len());
    for (i, song) in own.into_iter().enumerate() {
        out.push(song);
        if (i + 1) % (PERIOD - 1) == 0 {
            out.extend(new.next());
        }
    }
    out
}

fn primary(song: &SongItem) -> &str {
    let first = song.artist_runs.iter().find(|r| r.id.is_some()).map(|r| r.text.as_str());
    first.unwrap_or_else(|| song.artists.split(['&', ',']).next().unwrap_or("")).trim()
}

/// The same song under another link (its video, a remaster, a re-upload) has the same key.
fn key(song: &SongItem) -> String {
    no_repeat_key::queue_of(&song.title, Some(primary(song)))
}

/// A song from each lane in turn, once each; an artist's third song and later go to the end.
fn blend(lanes: Vec<Vec<SongItem>>) -> Vec<SongItem> {
    let mut seen = HashSet::new();
    let mut by_artist: HashMap<String, usize> = HashMap::new();
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    let longest = lanes.iter().map(Vec::len).max().unwrap_or(0);
    let mut lanes: Vec<_> = lanes.into_iter().map(Vec::into_iter).collect();
    for _ in 0..longest {
        for song in lanes.iter_mut().filter_map(Iterator::next) {
            if !seen.insert(key(&song)) {
                continue;
            }
            let n = by_artist.entry(primary(&song).to_lowercase()).or_default();
            *n += 1;
            if *n > PER_ARTIST { &mut tail } else { &mut head }.push(song);
        }
    }
    head.extend(tail);
    head
}

/// What kind of music the list holds, as far as its artists are known.
struct ListTaste {
    faith: artist_faith::Sources,
    genres: HashMap<String, String>,
    /// `Some(true)`: Christian music. `Some(false)`: none of it is.
    christian: Option<bool>,
    families: HashSet<&'static str>,
    own_artists: HashSet<String>,
}

impl ListTaste {
    fn read(db: &crate::db::Db, list: &[SongItem]) -> Self {
        let genres = music_facts::genres(db);
        let faith = music_facts::faith_sources(db, &genres);
        let known: Vec<bool> = list.iter().filter_map(|s| faith.of(Some(primary(s)))).collect();
        let yes = known.iter().filter(|c| **c).count();
        let christian = match known.len() {
            0..=2 => None,
            n if yes * 10 >= n * 6 => Some(true),
            n if yes * 10 <= n => Some(false),
            _ => None,
        };
        let mut taste = Self {
            faith,
            genres,
            christian,
            families: HashSet::new(),
            own_artists: list.iter().map(|s| primary(s).to_lowercase()).collect(),
        };
        let styles: Vec<String> = list.iter().filter_map(|s| taste.style(s)).collect();
        let mut count: HashMap<&str, usize> = HashMap::new();
        for style in &styles {
            *count.entry(style).or_default() += 1;
        }
        // A style of one song in ten or fewer says nothing about the list.
        let of_the_list =
            styles.iter().filter(|s| count[s.as_str()] * 10 > styles.len()).cloned().collect();
        if styles.len() >= 3 {
            taste.families = music_style::neighbour_families(&of_the_list).into_iter().collect();
        }
        taste
    }

    fn style(&self, song: &SongItem) -> Option<String> {
        let genre = aura_reco::genre_lane::lookup_genre(&self.genres, Some(primary(song)));
        style_continuity::track_style(Some(&song.title), None, genre)
    }

    fn fits(&self, song: &SongItem) -> bool {
        if self.own_artists.contains(&primary(song).to_lowercase()) {
            return true;
        }
        let texts = [Some(song.title.as_str()), song.album.as_deref()];
        let christian = match self.faith.of(Some(primary(song))) {
            None if aura_reco::genre_lane::says_christian(&texts) => Some(true),
            known => known,
        };
        match self.christian {
            // A list of worship never gets a song that isn't known to belong.
            Some(true) if christian != Some(true) => return false,
            Some(false) if christian == Some(true) => return false,
            _ => {}
        }
        let family = self.style(song).and_then(|s| music_style::family_of(&s));
        family.is_none_or(|f| self.families.is_empty() || self.families.contains(f))
    }
}

impl AppState {
    /// Build and play the mix of a list. `items` is the whole list in its own order.
    pub async fn play_smart_mix(
        self: &Arc<Self>,
        items: Vec<SongItem>,
        source_id: String,
        source_name: Option<String>,
    ) -> SmartMix {
        let heard: HashSet<String> = shuffle_context(&source_id, &items)
            .map(|ctx| self.db.shuffle_lap(&ctx).ids.into_iter().collect())
            .unwrap_or_default();
        let mut seen = HashSet::new();
        let mut own: Vec<SongItem> = items
            .iter()
            .filter(|i| seen.insert(i.video_id.as_str()) && !heard.contains(&i.video_id))
            .cloned()
            .collect();
        shuffle_spaced(&mut own, &[]);
        let wanted = if own.is_empty() { MAX_SUGGESTIONS } else { suggestion_count(own.len()) };
        let asked = self.generation.load(std::sync::atomic::Ordering::SeqCst);
        let new = if wanted == 0 {
            Vec::new()
        } else {
            self.songs_that_fit(&items, &own, &source_id, wanted).await
        };
        let mix = SmartMix { own: own.len(), suggestions: new.len().min(wanted) };
        let moved_on = self.generation.load(std::sync::atomic::Ordering::SeqCst) != asked;
        if new.is_empty() || moved_on {
            return mix;
        }
        let queue = if own.is_empty() { new } else { weave(own, new) };
        // The order is already made: a shuffle that sticks across queues must not redo it.
        self.queue.lock().await.shuffle_orig = None;
        self.play_tracks(queue, Some(0), Some(source_id), source_name, false, None).await;
        mix
    }

    /// Up to `limit` songs the user doesn't have, related to several songs of the list.
    pub async fn songs_that_fit(
        &self,
        list: &[SongItem],
        own: &[SongItem],
        source_id: &str,
        limit: usize,
    ) -> Vec<SongItem> {
        let Some(client) = self.clients.get(innertube::METADATA_CLIENT) else { return Vec::new() };
        let mut artists = HashSet::new();
        let mut seeds: Vec<&SongItem> = if own.is_empty() { list } else { own }.iter().collect();
        seeds.shuffle(&mut rand::thread_rng());
        seeds.retain(|s| {
            !crate::local::off_youtube(&s.video_id) && artists.insert(primary(s).to_lowercase())
        });
        seeds.truncate(SEEDS);
        let related = futures_util::future::join_all(seeds.iter().map(|seed| async move {
            let radio = format!("RDAMVM{}", seed.video_id);
            let page = self.it.next(client, Some(&seed.video_id), Some(&radio)).await.ok()?;
            let mut items = page.items;
            for item in &mut items {
                item.suggested = Some(seed.title.clone());
            }
            Some(items)
        }));
        let lanes = tokio::time::timeout(SEARCH_LIMIT, related).await.unwrap_or_default();
        let mut found = blend(lanes.into_iter().flatten().collect());
        self.keep_new(&mut found, list, source_id);
        let online = !source_id.is_empty() && !super::is_local_playlist(source_id);
        if found.len() < limit && online {
            let more = self.it.playlist_suggestions(client, source_id, None);
            if let Ok(Ok(mut page)) = tokio::time::timeout(SEARCH_LIMIT, more).await {
                for item in &mut page.items {
                    item.suggested = Some(String::new());
                }
                found.extend(page.items);
                self.keep_new(&mut found, list, source_id);
            }
        }

        let names: Vec<String> = list.iter().chain(&found).map(|s| primary(s).to_owned()).collect();
        // What isn't known in time is simply not judged by it.
        let _ =
            tokio::time::timeout(FACTS_LIMIT, music_facts::enrich_genres(&self.db, &names)).await;
        let taste = ListTaste::read(&self.db, list);
        found.retain(|s| taste.fits(s));
        found.truncate(limit);
        let video = wants_video(&self.db);
        for item in &mut found {
            prefer_version(item, video);
        }
        found
    }

    /// Drop what the user already has: in the list, in another playlist, heard, liked or disliked,
    /// and what they turned down for this list.
    /// Blocked artists never get here, the YouTube client leaves them out.
    fn keep_new(&self, songs: &mut Vec<SongItem>, list: &[SongItem], source_id: &str) {
        let rejected = crate::suggestion_memory::rejected(&self.db, source_id);
        let mut keys: HashSet<String> = list.iter().map(key).collect();
        let ids: HashSet<&str> = list.iter().map(|i| i.video_id.as_str()).collect();
        let heard: HashSet<String> = self.db.play_counts(0).into_iter().map(|(id, _)| id).collect();
        let saved = self.db.playlist_memberships();
        let liked = self.db.liked_ids();
        let disliked = crate::taste::dislikes(&self.db);
        songs.retain(|s| {
            let had = ids.contains(s.video_id.as_str())
                || rejected.contains(&s.video_id)
                || heard.contains(&s.video_id)
                || saved.contains_key(&s.video_id)
                || matches!(s.rating, Some(Rating::Like | Rating::Dislike))
                || liked.contains(&s.video_id)
                || disliked.hides(&crate::taste::song_of(s), Some(&key(s)));
            !had && keys.insert(key(s))
        });
    }

    /// "Remove all suggestions": every new song still to come leaves the queue, unless the whole
    /// queue is made of them.
    pub async fn remove_suggestions(self: &Arc<Self>) {
        {
            let mut q = self.queue.lock().await;
            if !drop_suggestions(&mut q) {
                return;
            }
            if q.lookahead_loaded.take().is_some() {
                let _ = self.player.clear_playlist();
            }
        }
        self.emit_queue().await;
        self.persist_queue().await;
        self.prime_lookahead(self.generation.load(std::sync::atomic::Ordering::SeqCst)).await;
    }

    /// A suggestion the user added to the list is one of its songs from here on.
    pub async fn keep_suggestion(&self, video_id: &str) {
        {
            let mut q = self.queue.lock().await;
            for item in q.items.iter_mut().filter(|i| i.video_id == video_id) {
                item.suggested = None;
            }
        }
        self.emit_queue().await;
        self.persist_queue().await;
    }
}

pub(super) fn drop_suggestions(q: &mut super::QueueState) -> bool {
    if q.items.iter().all(|i| i.suggested.is_some()) {
        return false;
    }
    let before = q.items.len();
    let mut i = 0;
    let current = q.current;
    q.items.retain(|item| {
        i += 1;
        i - 1 <= current || item.suggested.is_none()
    });
    q.items.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: &str) -> SongItem {
        SongItem {
            video_id: id.into(),
            title: format!("Song {id}"),
            artists: artist.into(),
            ..Default::default()
        }
    }

    fn new(id: &str) -> SongItem {
        SongItem { suggested: Some("Song a".into()), ..song(id, id) }
    }

    fn ids(items: &[SongItem]) -> Vec<&str> {
        items.iter().map(|i| i.video_id.as_str()).collect()
    }

    #[test]
    fn suggestions_take_every_third_place() {
        let own = ["a", "b", "c", "d", "e", "f", "g"].map(|i| song(i, i)).to_vec();
        let mix = weave(own, ["1", "2", "3"].map(new).to_vec());
        assert_eq!(ids(&mix), ["a", "b", "1", "c", "d", "2", "e", "f", "g"]);
        assert_eq!(suggestion_count(2), 0);
        assert_eq!(suggestion_count(300), 30);
    }

    #[test]
    fn lanes_take_turns_and_one_artist_never_fills_the_start() {
        let lane = |ids: &[&str], artist: &str| ids.iter().map(|i| song(i, artist)).collect();
        let all = blend(vec![lane(&["1", "2", "3"], "X"), lane(&["4", "1"], "Y")]);
        assert_eq!(ids(&all), ["1", "4", "2", "1", "3"]);
    }

    #[test]
    fn removing_the_suggestions_keeps_what_already_played() {
        let mut q = crate::state::QueueState {
            items: vec![song("a", ""), new("1"), song("b", ""), new("2"), song("c", "")],
            current: 1,
            ..Default::default()
        };
        assert!(drop_suggestions(&mut q));
        assert_eq!(ids(&q.items), ["a", "1", "b", "c"]);
        let mut only_new =
            crate::state::QueueState { items: vec![new("1"), new("2")], ..Default::default() };
        assert!(!drop_suggestions(&mut only_new));
    }
}
