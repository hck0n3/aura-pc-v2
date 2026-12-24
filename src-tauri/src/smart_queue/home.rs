//! The queue's knowledge of the listener, for the shelves of Home: the same taste, history and map
//! of songs put both in order.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use aura_reco::affinity_engine::TasteProfile;
use aura_reco::dislikes::Disliked;
use aura_reco::exact_style::Facts;
use aura_reco::on_repeat;
use aura_reco::route_taste::{Bias, Route};
use aura_reco::types::{Artist, Clock, Play, Prefs, Song};
use innertube::{BrowseItem, SongItem};
use rand::Rng;

use super::tempo::Measured;
use super::{Past, SmartQueue};
use crate::db::Db;
use crate::taste::{self, song_of};

const ROUTE_WEIGHT: f64 = 0.25;
/// So the same shelf doesn't come out the same every time.
const CHANCE: f64 = 0.08;
/// Only this many are kept from having an artist's songs together.
const SPREAD: usize = 120;
/// What each earlier card by the same artist costs.
const REPEAT_COST: f64 = 0.4;
/// Heard this recently, a song is no discovery.
const JUST_HEARD_MS: i64 = 48 * 3_600_000;

pub struct Listener {
    db: Arc<Db>,
    pub taste: Arc<TasteProfile>,
    past: Arc<Past>,
    pub facts: Facts,
    pub disliked: Disliked,
    pub clock: Clock,
    /// Played too much these days; they rest from Home.
    pub tired: HashSet<String>,
    pub just_heard: HashSet<String>,
    /// What gets heard to the end and what gets skipped where the music plays now.
    route: (Route, Prefs),
}

impl SmartQueue {
    pub async fn listener(self: &Arc<Self>) -> Listener {
        let (taste, past) = (self.taste().await, self.past().await);
        let me = self.clone();
        let (theirs, ears) = (past.clone(), taste.clone());
        let read = move || {
            let facts = me.facts();
            let clock = taste::clock(&me.db);
            Listener {
                db: me.db.clone(),
                taste: ears,
                facts,
                route: (me.route(), me.db.reco("route_taste")),
                disliked: taste::dislikes(&me.db),
                tired: on_repeat::tired(&theirs.plays, clock.now_ms),
                just_heard: theirs
                    .plays
                    .iter()
                    .take_while(|p| clock.now_ms - p.at_ms < JUST_HEARD_MS)
                    .map(|p| p.song.id.clone())
                    .collect(),
                past: theirs,
                clock,
            }
        };
        tokio::task::spawn_blocking(read).await.expect("reading the listener's taste")
    }
}

impl Listener {
    /// Newest first.
    pub fn plays(&self) -> &[Play] {
        &self.past.plays
    }

    /// A song as it was last seen here, with its cover.
    pub fn heard(&self, id: &str) -> Option<BrowseItem> {
        let song: SongItem = serde_json::from_str(&self.db.listened_song(id)?).ok()?;
        (!song.is_episode).then(|| song.into())
    }

    /// Whether the start and the end of the song were both measured slow.
    pub fn slow(&self, id: &str) -> bool {
        let row = self.db.reco_get(super::tempo::STORE, id);
        row.and_then(|r| Measured::read(&r)).is_some_and(|m| m.slow())
    }

    /// How much a card is to the listener's taste, less what they asked to see less of.
    pub fn score(&self, card: &BrowseItem) -> f64 {
        let song = about(card);
        let score = if card.kind == "song" {
            self.taste.score(&song)
        } else {
            self.taste.score_names(&song.artist_names(), None)
        };
        let id = (card.kind == "song").then_some(card.id.as_str());
        score - self.taste.soft_penalty(id, &song.artists)
    }

    /// The best first, without an artist's cards one after another.
    pub fn rank(&self, cards: Vec<BrowseItem>) -> Vec<BrowseItem> {
        let point = |p: &Play| (p.song.id.clone(), p.song.primary().map(str::to_owned));
        let last: Vec<_> = self.plays().iter().take(2).map(point).collect();
        let here = self.past.map.as_ref().and_then(|m| m.here(&last));
        let route = Bias::now(&self.route.1, self.route.0, &self.facts.genres);
        let mut rng = rand::thread_rng();
        let scored = cards.into_iter().map(|card| {
            let by = about(&card);
            let lean =
                route.as_ref().map_or(0.0, |r| r.lean(by.primary(), Some(&card.title), None));
            let lift = here.as_ref().map_or(0.0, |h| h.home_lift(&card.id, by.primary()));
            let score = self.score(&card)
                + lean * ROUTE_WEIGHT
                + lift
                + rng.gen::<f64>() * CHANCE;
            (score, by.artists.first().and_then(|a| a.id.clone()), card)
        });
        spread(scored.collect())
    }

    /// Whether the listener said they don't want it.
    pub fn hides(&self, card: &BrowseItem) -> bool {
        let song = about(card);
        let bare = card.id.strip_prefix("VL").unwrap_or(&card.id);
        match card.kind {
            "song" => {
                let same = taste::same_song(&song.title, song.primary());
                self.disliked.hides(&song, same.as_deref())
            }
            "playlist" => {
                self.disliked.playlists.contains(bare)
                    || self.disliked.playlists.contains(&format!("VL{bare}"))
            }
            "artist" => self.disliked.artists.contains(&card.id),
            _ => {
                self.disliked.albums.contains(&card.id)
                    || song.artists.iter().any(|a| {
                        a.id.as_ref().is_some_and(|id| self.disliked.artists.contains(id))
                    })
            }
        }
    }
}

/// The artists of a card in the engine's words. An artist's own card is about themselves.
pub fn about(card: &BrowseItem) -> Song {
    if card.kind == "artist" {
        let artist = Artist { id: Some(card.id.clone()), name: card.title.clone() };
        return Song { artists: vec![artist], ..Song::default() };
    }
    let mut song = song_of(&card.clone().into_song());
    if card.kind != "song" {
        // A list's second line is not always an artist: only the linked names are.
        song.artists.retain(|a| a.id.is_some());
    }
    song
}

fn spread(mut scored: Vec<(f64, Option<String>, BrowseItem)>) -> Vec<BrowseItem> {
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    if !(2..=SPREAD).contains(&scored.len()) {
        return scored.into_iter().map(|(_, _, card)| card).collect();
    }
    let mut shown: HashMap<String, f64> = HashMap::new();
    let mut out = Vec::with_capacity(scored.len());
    while !scored.is_empty() {
        let worth = |(score, artist, _): &(f64, Option<String>, BrowseItem)| {
            let before = artist.as_ref().and_then(|a| shown.get(a)).copied().unwrap_or(0.0);
            score - before * REPEAT_COST
        };
        let mut best = 0;
        for i in 1..scored.len() {
            if worth(&scored[i]) > worth(&scored[best]) {
                best = i;
            }
        }
        let (_, artist, card) = scored.remove(best);
        if let Some(artist) = artist {
            *shown.entry(artist).or_default() += 1.0;
        }
        out.push(card);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str) -> BrowseItem {
        SongItem { video_id: id.into(), title: id.into(), ..SongItem::default() }.into()
    }

    #[test]
    fn an_artist_does_not_take_the_whole_start_of_a_shelf() {
        let a = Some("UCa".to_owned());
        let rows = vec![
            (0.9, a.clone(), card("a1")),
            (0.8, a.clone(), card("a2")),
            (0.6, Some("UCb".to_owned()), card("b1")),
            (0.1, None, card("x")),
        ];
        let ids: Vec<String> = spread(rows).into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["a1", "b1", "a2", "x"]);
    }

    #[test]
    fn an_artist_card_is_about_itself_and_a_list_only_about_linked_names() {
        let artist = BrowseItem { kind: "artist", ..card("UCa") };
        assert_eq!(about(&artist).artists[0].id.as_deref(), Some("UCa"));
        let list = BrowseItem { kind: "playlist", subtitle: Some("50 songs".into()), ..card("PL") };
        assert!(about(&list).artists.is_empty());
    }
}
