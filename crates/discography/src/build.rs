//! A release YouTube Music has no album and no playlist for, built from its songs: the store says
//! the tracks, YouTube Music plays them. Its card carries an id of its own ([`PREFIX`]).

use std::collections::BTreeMap;

use futures_util::StreamExt;
use innertube::SongItem;

use crate::accept::close;
use crate::engine::Engine;
use crate::item::{seconds, song_credits, Artist, Item};
use crate::release::{Release, Track, APPLE, DEEZER, SPOTIFY};
use crate::titles::*;
use crate::web::Web;
use crate::youtube::Catalog;

/// `AURA-REL:<store id>`, as `LOCALALBUM:` marks an album of files.
pub const PREFIX: &str = "AURA-REL:";

/// How many of the first tracks may be the one that shows the release can be played.
const CHECKED: usize = 3;

pub fn card(r: &Release, artist: &Artist) -> Item {
    let mut item = Item::album(&format!("{PREFIX}{}", r.id), &display_title(&r.title));
    item.year = r.year;
    item.subtitle = r.year.map(|y| y.to_string());
    item.thumbnail.clone_from(&r.artwork);
    // Its page is opened by id alone, so the card says whose it is.
    item.credits = vec![innertube::models::metadata::ArtistRun {
        text: artist.name.clone(),
        id: Some(artist.id.clone()).filter(|id| !id.is_empty()),
    }];
    item
}

/// `song` is the store's `track`: the same title, version and liveness, by one of its artists, and
/// as long.
pub(crate) fn is_track(track: &Track, song: &SongItem, artist: &Artist) -> bool {
    let key = album_key(&track.title);
    let versions = |t: &str| store_version(t);
    let names: std::collections::BTreeSet<String> = track
        .artists
        .iter()
        .flat_map(|a| credit_names(a))
        .chain([fold(&artist.name)])
        .filter(|n| !n.is_empty())
        .collect();
    let credited = artist.owns_song(song)
        || song_credits(song).iter().any(|c| !credit_names(&c.text).is_disjoint(&names));
    let title = album_key(&song.title);
    !key.is_empty()
        && (title == key || (song.is_video && has_words(&title, &key)))
        && is_live(&song.title) == is_live(&track.title)
        && versions(&song.title) == versions(&track.title)
        && (is_alt_version(&track.title) || !is_alt_version(&song.title))
        && credited
        && track.ms.zip(seconds(song.duration.as_deref())).is_none_or(|(ms, s)| close(ms, s))
}

fn best<'a>(track: &Track, found: &'a [SongItem], artist: &Artist) -> Option<&'a SongItem> {
    found.iter().filter(|s| is_track(track, s, artist)).min_by_key(|s| {
        track
            .ms
            .zip(seconds(s.duration.as_deref()))
            .map_or(u64::MAX, |(ms, s)| ms.abs_diff(u64::from(s) * 1000) / 2_000)
    })
}

fn query(track: &Track, artist: &str) -> String {
    let by = track.artists.first().map_or(artist, String::as_str);
    format!("{by} {}", track.title)
}

/// What the song of `track` is remembered by.
pub(crate) fn song_query(track: &Track, artist: &str, video: bool) -> String {
    format!("{video}|{}|{}", query(track, artist), track.ms.unwrap_or(0))
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    /// A store release's tracks. `Some(empty)` when the store has none, `None` when it did not
    /// answer.
    pub async fn tracks(&self, id: &str) -> Option<Vec<Track>> {
        if let Some(t) = self.memory.tracks.get(id) {
            return Some(t);
        }
        let tracks = if let Some(rest) = id.strip_prefix(APPLE) {
            let (store, album) = rest.split_once(':')?;
            crate::itunes::tracks(self.memory, self.web, store, &[album]).await?.remove(album)?
        } else if let Some(album) = id.strip_prefix(SPOTIFY) {
            crate::spotify::tracks(self.web, album).await?
        } else {
            crate::deezer::tracks(self.web, id.strip_prefix(DEEZER)?).await?
        };
        self.memory.tracks.put(id, tracks.clone());
        Some(tracks)
    }

    /// Read the tracks of Apple's `releases` many at a time: iTunes takes one request every three
    /// seconds, so asked one by one, fifty singles are two and a half minutes.
    pub(crate) async fn read_tracks(&self, releases: impl Iterator<Item = &Release>) {
        let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for r in releases.filter(|r| self.memory.tracks.get(&r.id).is_none()) {
            if let Some((store, id)) = r.id.strip_prefix(APPLE).and_then(|i| i.split_once(':')) {
                by.entry(store).or_default().push(id);
            }
        }
        for (store, ids) in by {
            let found = crate::itunes::tracks(self.memory, self.web, store, &ids).await;
            for (id, tracks) in found.into_iter().flatten() {
                self.memory.tracks.put(&format!("{APPLE}{store}:{id}"), tracks);
            }
        }
    }

    /// The official song that plays `track`, or, with `uploads`, a video of it when there is none.
    /// The outer `None`: YouTube Music did not answer.
    pub(crate) async fn song_for(
        &self,
        track: &Track,
        artist: &Artist,
        uploads: bool,
    ) -> Option<Option<SongItem>> {
        let query = query(track, &artist.name);
        for video in [false, true] {
            if video && !uploads {
                break;
            }
            let key = song_query(track, &artist.name, video);
            let found = match self.memory.songs.get(&key) {
                Some(known) => known,
                None => {
                    let hits = match video {
                        true => self.yt.videos(&query).await?,
                        false => self.yt.songs(&query).await?,
                    };
                    let found = best(track, &hits, artist).cloned();
                    self.memory.songs.put(&key, found.clone());
                    found
                }
            };
            if found.is_some() {
                return Some(found);
            }
        }
        Some(None)
    }

    /// The card of a release that can be played from its songs. `Some(None)`: none of the tracks
    /// checked is on YouTube Music. `None`: something did not answer.
    pub async fn built(&self, r: &Release, artist: &Artist, uploads: bool) -> Option<Option<Item>> {
        for track in self.tracks(&r.id).await?.iter().take(CHECKED) {
            if self.song_for(track, artist, uploads).await?.is_some() {
                return Some(Some(card(r, artist)));
            }
        }
        Some(None)
    }

    /// Every track of a built release that YouTube Music has, in the store's order.
    pub async fn songs_of(&self, store_id: &str, artist: &Artist) -> Option<Vec<SongItem>> {
        let tracks = self.tracks(store_id).await?;
        let found: Vec<Option<SongItem>> = futures_util::stream::iter(tracks)
            .map(|t| async move { self.song_for(&t, artist, true).await.flatten() })
            .buffered(6)
            .collect()
            .await;
        Some(crate::release::distinct(found.into_iter().flatten().collect(), |s| {
            s.video_id.clone()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str, artist: &str, duration: &str) -> SongItem {
        serde_json::from_value(serde_json::json!({
            "video_id": title, "title": title, "artists": artist, "duration": duration,
        }))
        .unwrap()
    }

    #[test]
    fn a_track_is_not_played_by_another_version_or_another_artist() {
        let me = Artist::new("", "Funky");
        let track = Track {
            title: "Te Necesito (feat. Manny)".into(),
            artists: vec!["Funky".into()],
            ms: Some(200_000),
        };
        let plays = |s: SongItem| best(&track, &[s], &me).is_some();
        assert!(plays(song("Te Necesito", "Funky", "3:22")));
        assert!(!plays(song("Te Necesito (En Vivo)", "Funky", "3:22")));
        assert!(!plays(song("Te Necesito (Karaoke)", "Funky", "3:22")));
        assert!(!plays(song("Te Necesito", "Someone Else", "3:22")));
        assert!(!plays(song("Te Necesito", "Funky", "5:22")));
    }
}
