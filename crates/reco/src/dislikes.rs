//! What the listener marked «Not interested» (songs, artists, albums, playlists) and «Recommend
//! less» (the soft sets). Port of `dislike/DislikeStore.kt`, `DislikeMatch.kt`, `HiddenItems.kt` and
//! `reco/SoftDislikeRank.kt`. The JSON is the one Android stores, so the two apps can exchange it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::types::{key, Song};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Disliked {
    pub songs: BTreeSet<String>,
    pub artists: BTreeSet<String>,
    pub albums: BTreeSet<String>,
    pub playlists: BTreeSet<String>,
    pub soft_songs: BTreeSet<String>,
    pub soft_artists: BTreeSet<String>,
    /// Song id → title+artist key, so another upload of the same song is hidden too.
    pub song_keys: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Song,
    Artist,
    Album,
    Playlist,
    SoftSong,
    SoftArtist,
}

impl Disliked {
    /// Unreadable text is an empty list, as on Android.
    pub fn parse(json: Option<&str>) -> Self {
        let mut d: Self = json.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        for set in [
            &mut d.songs,
            &mut d.artists,
            &mut d.albums,
            &mut d.playlists,
            &mut d.soft_songs,
            &mut d.soft_artists,
        ] {
            set.retain(|s| !s.trim().is_empty());
        }
        d.song_keys.retain(|_, k| !k.trim().is_empty());
        d
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }

    fn set_mut(&mut self, kind: Kind) -> &mut BTreeSet<String> {
        match kind {
            Kind::Song => &mut self.songs,
            Kind::Artist => &mut self.artists,
            Kind::Album => &mut self.albums,
            Kind::Playlist => &mut self.playlists,
            Kind::SoftSong => &mut self.soft_songs,
            Kind::SoftArtist => &mut self.soft_artists,
        }
    }

    pub fn set(&self, kind: Kind) -> &BTreeSet<String> {
        match kind {
            Kind::Song => &self.songs,
            Kind::Artist => &self.artists,
            Kind::Album => &self.albums,
            Kind::Playlist => &self.playlists,
            Kind::SoftSong => &self.soft_songs,
            Kind::SoftArtist => &self.soft_artists,
        }
    }

    pub fn add(&mut self, kind: Kind, id: &str) {
        if !id.trim().is_empty() {
            self.set_mut(kind).insert(id.to_owned());
        }
    }

    pub fn remove(&mut self, kind: Kind, id: &str) {
        self.set_mut(kind).remove(id);
        if kind == Kind::Song {
            self.song_keys.remove(id);
        }
    }

    /// `same_song` is [`crate::no_repeat_key::version_of`] of the title and artist, when both are known.
    pub fn dislike_song(&mut self, id: &str, same_song: Option<String>) {
        self.add(Kind::Song, id);
        if let Some(k) = same_song {
            self.song_keys.insert(id.to_owned(), k);
        }
    }

    /// Liking a song (or taking the dislike back) also clears the other uploads of it.
    pub fn undislike_same_song(&mut self, id: &str, same_song: Option<&str>) {
        let ids: Vec<String> = self
            .song_keys
            .iter()
            .filter(|(_, k)| Some(k.as_str()) == same_song)
            .map(|(id, _)| id.clone())
            .chain([id.to_owned()])
            .collect();
        for id in ids {
            self.remove(Kind::Song, &id);
        }
    }

    pub fn song_disliked(&self, id: &str, same_song: Option<&str>) -> bool {
        self.songs.contains(id)
            || same_song.is_some_and(|k| self.song_keys.values().any(|v| v == k))
    }

    /// Hidden everywhere: the song itself, one of its artists, or its album.
    pub fn hides(&self, song: &Song, same_song: Option<&str>) -> bool {
        self.song_disliked(&song.id, same_song)
            || song
                .artists
                .iter()
                .any(|a| a.id.as_ref().is_some_and(|id| self.artists.contains(id)))
            || song.album_id.as_ref().is_some_and(|id| self.albums.contains(id))
    }

    /// An artist by id, or by name when the row carries no id.
    pub fn hides_artist(
        &self,
        names: &HashSet<String>,
        id: Option<&str>,
        name: Option<&str>,
    ) -> bool {
        match id.filter(|id| !id.trim().is_empty()) {
            Some(id) => self.artists.contains(id),
            None => name.is_some_and(|n| names.contains(&key(n))),
        }
    }

    /// «Recommend less»: ranked down, never removed.
    pub fn softened(&self, song_id: Option<&str>, artists: &[crate::types::Artist]) -> bool {
        if song_id.is_some_and(|id| self.soft_songs.contains(id)) {
            return true;
        }
        artists.iter().any(|a| {
            a.id.as_ref().is_some_and(|id| self.soft_artists.contains(id))
                || self.soft_artists.contains(&key(&a.name))
        })
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
            && self.artists.is_empty()
            && self.albums.is_empty()
            && self.playlists.is_empty()
            && self.soft_songs.is_empty()
            && self.soft_artists.is_empty()
    }

    /// Another device's list joins this one; nothing already hidden here comes back.
    pub fn merge(&mut self, other: &Disliked) {
        for kind in [
            Kind::Song,
            Kind::Artist,
            Kind::Album,
            Kind::Playlist,
            Kind::SoftSong,
            Kind::SoftArtist,
        ] {
            let theirs = other.set(kind).clone();
            self.set_mut(kind).extend(theirs);
        }
        for (id, k) in &other.song_keys {
            self.song_keys.entry(id.clone()).or_insert_with(|| k.clone());
        }
    }
}

/// How far a softened song sinks on Home.
pub const HOME_PENALTY: f64 = 0.5;

/// What «Recommend less» stores for an artist: the id, or the name when there is none.
pub fn soft_artist_key(id: Option<&str>, name: Option<&str>) -> Option<String> {
    crate::types::non_blank(id).map(str::to_owned).or_else(|| crate::types::name_key(name))
}
