//! Who is asking: what they have played, what they like and what they never want to hear.

use std::collections::HashSet;

use aura_reco::affinity_engine::TasteProfile;
use aura_reco::artist_taste_edits::name_key;
use aura_reco::dislikes::Disliked;
use aura_reco::no_repeat_key;
use aura_reco::request::focus::{artist_variants, song_key, Focus, Listener};
use aura_reco::request::song::Song;
use aura_reco::types;
use innertube::SongItem;

use super::youtube::song_of;
use crate::db::{now_secs, Db};
use crate::taste;

pub struct Taste {
    pub profile: TasteProfile,
    pub disliked: Disliked,
}

fn as_types(song: &Song) -> types::Song {
    types::Song {
        id: song.id.clone(),
        title: song.title.clone(),
        artists: artists(song),
        album_id: song.album_id.clone(),
        album_title: song.album.clone(),
        ..types::Song::default()
    }
}

fn artists(song: &Song) -> Vec<types::Artist> {
    song.artists.iter().map(|a| types::Artist { id: a.id.clone(), name: a.name.clone() }).collect()
}

impl Taste {
    pub fn read(db: &Db) -> Self {
        Self { profile: taste::profile(db), disliked: taste::dislikes(db) }
    }

    /// How much the song is to their taste. [`aura_reco::affinity_engine::AVOID`] for one to avoid.
    pub fn score(&self, song: &Song) -> f64 {
        let names: Vec<String> = song.names().into_iter().map(String::from).collect();
        self.profile.score_names(&names, Some(&song.title))
            - self.profile.soft_penalty(Some(&song.id), &artists(song))
    }

    pub fn hides(&self, song: &Song) -> bool {
        let same = taste::same_song(&song.title, song.primary());
        let names = &self.profile.disliked_names;
        self.disliked.hides(&as_types(song), same.as_deref())
            || song
                .artists
                .iter()
                .any(|a| self.disliked.hides_artist(names, a.id.as_deref(), Some(&a.name)))
    }
}

/// Every song played here, with the seconds each was heard, the most heard first.
pub fn most_heard(db: &Db) -> Vec<(SongItem, i64)> {
    let rows = db.listened_songs(0, now_secs() + 1).into_iter();
    let rows =
        rows.filter_map(|(json, _, secs, _)| Some((serde_json::from_str(&json).ok()?, secs)));
    let mut songs: Vec<(SongItem, i64)> =
        rows.filter(|(s, _): &(SongItem, i64)| s.video_id.len() == 11 && !s.is_episode).collect();
    songs.sort_by_key(|(_, secs)| std::cmp::Reverse(*secs));
    songs
}

pub struct Who {
    pub taste: Taste,
    focus: Focus,
    ids: HashSet<String>,
    keys: HashSet<String>,
    played_artists: HashSet<String>,
    /// Artists they asked Aura to forget: not new to them.
    forgotten: HashSet<String>,
}

impl Who {
    pub fn read(db: &Db, focus: Focus) -> Self {
        let heard: Vec<Song> = most_heard(db).iter().map(|(item, _)| song_of(item)).collect();
        let forgotten = taste::edits(db).forgotten;
        let forgotten = forgotten.iter().filter_map(|f| name_key(Some(&f.name))).collect();
        let played = heard.iter().filter_map(|s| s.primary());
        Self {
            taste: Taste::read(db),
            focus,
            ids: heard.iter().map(|s| s.id.clone()).collect(),
            keys: heard.iter().map(song_key).collect(),
            forgotten,
            played_artists: played.map(no_repeat_key::normalize_artist).collect(),
        }
    }
}

impl Listener for Who {
    fn is_familiar(&self, song: &Song) -> bool {
        let profile = &self.taste.profile;
        song.artists.iter().flat_map(|a| artist_variants(&a.name)).any(|name| {
            profile.is_known_artist(&name)
                || (self.focus == Focus::Discover
                    && self.played_artists.contains(&no_repeat_key::normalize_artist(&name))
                    && (profile.has_heard_artist(&name)
                        || name_key(Some(&name)).is_some_and(|k| self.forgotten.contains(&k))))
        })
    }

    fn is_played(&self, song: &Song) -> bool {
        self.ids.contains(&song.id) || self.keys.contains(&song_key(song))
    }

    fn familiarity(&self, song: &Song) -> f64 {
        self.taste.score(song)
    }
}
