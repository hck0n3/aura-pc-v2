//! The playlists other stores make of an artist: Apple Music's editorial ones ("… Essentials"),
//! Spotify's "This Is …" and those that include them. Each opens as a playlist whose tracks are
//! looked for on YouTube Music a page at a time. Its card carries an id of its own ([`PREFIX`]).

use futures_util::StreamExt;
use innertube::models::metadata::ArtistRun;
use innertube::{ArtistCarousel, ArtistPage, SongItem};

use crate::build::{is_track, song_query};
use crate::engine::Engine;
use crate::item::{Artist, Item, Kind};
use crate::page::{is_guest_title, Extras};
use crate::release::{distinct, Release, Track, APPLE, SPOTIFY};
use crate::titles::{fold, recon_key};
use crate::web::Web;
use crate::youtube::Catalog;

/// `AURA-LIST:<store id>`: `ap:<store>:pl.…` or `sp:…`.
pub const PREFIX: &str = "AURA-LIST:";

const PARALLEL: usize = 6;
/// A search answers in half a second. One YouTube refuses can take many.
const SEARCH_WAIT: std::time::Duration = std::time::Duration::from_secs(4);
/// Popular songs that are ranked (`ArtistPopularOrder.MAX_RANKED`).
const MAX_RANKED: usize = 10;
/// Ranked songs YouTube Music's own list lacks that are searched for.
const POPULAR_SEARCHES: usize = 5;
/// The artist's songs read past the few the page shows.
const POPULAR_SONGS: usize = 80;
/// Songs a search adds to the artist's list (`ArtistDiscography.missingSongs`).
const MISSING_SONGS: usize = 60;

pub fn card(list: &Release) -> Item {
    let mut item = Item::album(&format!("{PREFIX}{}", list.id), &list.title);
    item.kind = Kind::Playlist;
    item.subtitle.clone_from(&list.credit);
    item.thumbnail.clone_from(&list.artwork);
    item
}

/// "3:07", as YouTube Music writes it.
fn length(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// Edition words, accents and case aside; a live version stays apart.
fn song_key(title: &str) -> String {
    let key = recon_key(title);
    fold(&key)
        + if key.contains(crate::titles::LIVE_MARKER) { crate::titles::LIVE_MARKER } else { "" }
}

/// `songs` in the order of `ranked`, as many as they were. A ranked song they lack comes from
/// `extra`.
pub fn reorder(songs: &[SongItem], ranked: &[Ranked]) -> Vec<SongItem> {
    if songs.is_empty() || songs.iter().any(|s| s.is_video) {
        return songs.to_vec();
    }
    let top = ranked.iter().filter_map(|r| {
        songs.iter().find(|s| song_key(&s.title) == r.key).cloned().or_else(|| r.song.clone())
    });
    let mut all = distinct(top.chain(songs.iter().cloned()).collect(), |s| s.video_id.clone());
    all.truncate(songs.len());
    all
}

/// One of the artist's most played songs, and the song that plays it when the page doesn't show it.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Ranked {
    key: String,
    song: Option<SongItem>,
}

/// Put `lists` first on the page's shelf of the artist's playlists, or on a new one called `title`.
pub fn place(
    sections: &mut Vec<ArtistCarousel>,
    lists: &[Item],
    artist: Option<&str>,
    title: &str,
) {
    if lists.is_empty() {
        return;
    }
    let name = fold(artist.unwrap_or_default());
    let playlists = |s: &ArtistCarousel| {
        !s.items.is_empty()
            && s.items.iter().all(|i| i.kind == "playlist")
            && !is_guest_title(&s.title)
    };
    let titled = |s: &ArtistCarousel| {
        let t = s.title.to_lowercase();
        t.contains("playlist") || t.contains("lista")
    };
    let at = sections
        .iter()
        .position(|s| playlists(s) && !name.is_empty() && fold(&s.title).contains(&name))
        .or_else(|| sections.iter().position(|s| playlists(s) && titled(s)))
        .or_else(|| sections.iter().position(playlists));
    let items = lists.iter().map(Item::to_browse);
    match at {
        Some(at) => {
            sections[at].items.splice(0..0, items);
        }
        None => {
            let artists = |s: &ArtistCarousel| s.items.iter().all(|i| i.kind == "artist");
            let at = sections.iter().position(artists).unwrap_or(sections.len());
            sections.insert(
                at,
                ArtistCarousel {
                    title: title.to_owned(),
                    items: items.collect(),
                    more_browse_id: None,
                    more_params: None,
                },
            );
        }
    }
}

impl Extras {
    /// The page's popular songs in the order they are really played. `None` when nothing says it.
    pub fn top_songs(&self, page: &ArtistPage) -> Option<Vec<SongItem>> {
        (!self.ranked.is_empty()).then(|| reorder(&page.top_songs, &self.ranked))
    }
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    /// The artist's most played songs, `tracks` in order, each with the song that plays it.
    pub(crate) async fn ranking(&self, page: &ArtistPage, mut tracks: Vec<Track>) -> Vec<Ranked> {
        tracks.truncate(MAX_RANKED);
        if tracks.is_empty() || page.top_songs.is_empty() {
            return Vec::new();
        }
        let tracks = distinct(tracks, |t| song_key(&t.title));
        let shown = |key: &str| page.top_songs.iter().any(|s| song_key(&s.title) == key);
        let mut more = match &page.top_songs_id {
            Some(id) if !tracks.iter().all(|t| shown(&song_key(&t.title))) => {
                self.yt.playlist(id).await.unwrap_or_default()
            }
            _ => Vec::new(),
        };
        more.truncate(POPULAR_SONGS);
        more.retain(|s| !s.is_video);
        let mut searches = 0;
        let ranked: Vec<(Track, String, Option<SongItem>, bool)> = tracks
            .into_iter()
            .map(|t| {
                let key = song_key(&t.title);
                let song = more.iter().find(|s| song_key(&s.title) == key).cloned();
                let search = song.is_none() && !shown(&key) && searches < POPULAR_SEARCHES;
                searches += usize::from(search);
                (t, key, song, search)
            })
            .collect();
        futures_util::stream::iter(ranked)
            .map(|(track, key, song, search)| async move {
                let song = match search {
                    true => self.play(&track).await.flatten(),
                    false => song,
                };
                Ranked { key, song }
            })
            .buffered(PARALLEL)
            .collect()
            .await
    }

    /// The official song of a list's track. The outer `None`: YouTube Music did not answer.
    ///
    /// The search box's own offer first: it is quicker, and YouTube limits searches by address. A
    /// search has the last word when the offer has no such song, or more than one.
    pub(crate) async fn play(&self, track: &Track) -> Option<Option<SongItem>> {
        let by = track.artists.first().map_or("", String::as_str);
        let artist = Artist::new("", by);
        let key = song_query(track, "", false);
        if let Some(known) = self.memory.songs.get(&key) {
            return Some(known);
        }
        let offered = self.yt.suggested(&format!("{by} {}", track.title)).await;
        let answered = offered.is_some();
        let fits = offered.into_iter().flatten().filter(|s| !s.is_video);
        let fits = fits.filter(|s| is_track(track, s, &artist)).collect();
        let mut fits: Vec<SongItem> = distinct(fits, |s: &SongItem| s.video_id.clone());
        for song in &mut fits {
            // It doesn't say how long it is. The store does.
            song.duration = song.duration.take().or_else(|| track.ms.map(length));
        }
        let one = fits.len() == 1;
        let first = fits.into_iter().next();
        if !one && !self.memory.searches.refused() {
            let search = self.song_for(track, &artist, false);
            match tokio::time::timeout(SEARCH_WAIT, search).await.ok().flatten() {
                Some(None) if first.is_some() => {}
                Some(song) => return Some(song),
                // The search box answers and the search doesn't: it is the searches YouTube refuses.
                None if answered => self.memory.searches.refuse(),
                None => return None,
            }
        }
        if !answered {
            return None;
        }
        // Not proved to be missing, only not found: looked for again another day (`unsure`).
        self.memory.unsure.put(&key, first.is_none());
        self.memory.songs.put(&key, first.clone());
        Some(first)
    }

    /// The tracks the store lists.
    pub(crate) async fn list_tracks(&self, id: &str) -> Option<Vec<Track>> {
        let tracks = if let Some(rest) = id.strip_prefix(APPLE) {
            let (store, list) = rest.split_once(':')?;
            crate::apple::playlist_tracks(self.web, store, list).await?
        } else {
            let list = id.strip_prefix(SPOTIFY)?;
            crate::spotify::playlist_tracks(self.web, &self.memory.token, list).await?
        };
        (!tracks.is_empty()).then_some(tracks)
    }

    /// The artist's songs a search finds and their own list (`listed`) leaves out.
    pub async fn missing_songs(&self, artist: &Artist, listed: &[Listed]) -> Option<Vec<SongItem>> {
        let found = self.yt.many_songs(&artist.name).await?;
        Some(missing(artist, listed, found))
    }
}

/// A song already on the list.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Listed {
    pub id: String,
    pub title: String,
    /// The first artist's name.
    pub by: String,
}

fn missing(artist: &Artist, listed: &[Listed], found: Vec<SongItem>) -> Vec<SongItem> {
    let key = |title: &str, by: &str| format!("{}|{}", fold(title), fold(by));
    let mut ids: std::collections::HashSet<String> = listed.iter().map(|l| l.id.clone()).collect();
    let mut titles: std::collections::HashSet<String> =
        listed.iter().map(|l| key(&l.title, &l.by)).collect();
    let by = |s: &SongItem| {
        let run = |r: &ArtistRun| r.text.clone();
        s.artist_runs.first().map_or_else(|| s.artists.clone(), run)
    };
    found
        .into_iter()
        .filter(|s| !s.is_video && artist.owns_song(s))
        .filter(|s| ids.insert(s.video_id.clone()) && titles.insert(key(&s.title, &by(s))))
        .take(MISSING_SONGS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, title: &str, artist: &str) -> SongItem {
        SongItem {
            video_id: id.into(),
            title: title.into(),
            artists: artist.into(),
            ..SongItem::default()
        }
    }

    fn ranked(title: &str, song: Option<SongItem>) -> Ranked {
        Ranked { key: song_key(title), song }
    }

    #[test]
    fn popular_songs_go_in_the_stores_order_and_stay_as_many() {
        let page = [song("a", "Uno", "X"), song("b", "Dos", "X"), song("c", "Tres", "X")];
        let order = [
            ranked("Tres (Remastered 2011)", None),
            ranked("Nueva", Some(song("n", "Nueva", "X"))),
            ranked("Dos (En Vivo)", None),
        ];
        let ids: Vec<String> = reorder(&page, &order).into_iter().map(|s| s.video_id).collect();
        assert_eq!(ids, ["c", "n", "a"]);
        assert_eq!(reorder(&page, &[]).len(), 3);
    }

    #[test]
    fn a_shelf_with_videos_keeps_its_order() {
        let mut page = [song("a", "Uno", "X"), song("b", "Dos", "X")];
        page[0].is_video = true;
        assert_eq!(reorder(&page, &[ranked("Dos", None)])[0].video_id, "a");
    }

    #[test]
    fn only_the_artists_own_unlisted_songs_are_added() {
        let me = Artist::new("", "Mora");
        let listed = [Listed { id: "1".into(), title: "Tuyo".into(), by: "Mora".into() }];
        let found = vec![
            song("1", "Tuyo", "Mora"),
            song("2", "TUYO", "Mora"),
            song("3", "Modelito", "Mora"),
            song("4", "Otra", "Morat"),
        ];
        let ids: Vec<String> =
            missing(&me, &listed, found).into_iter().map(|s| s.video_id).collect();
        assert_eq!(ids, ["3"]);
    }

    #[test]
    fn lists_join_the_artists_playlists_or_make_a_shelf_before_the_similar_artists() {
        let shelf = |title: &str, kind| ArtistCarousel {
            title: title.into(),
            items: vec![Item { kind, ..Item::album("x", "X") }.to_browse()],
            more_browse_id: None,
            more_params: None,
        };
        let lists = [card(&Release::new("ap:us:pl.1".into(), "Mora Essentials", None))];
        let mut with =
            vec![shelf("Featured on", Kind::Playlist), shelf("Playlists by Mora", Kind::Playlist)];
        place(&mut with, &lists, Some("Mora"), "Playlists");
        assert_eq!((with.len(), with[1].items[0].id.as_str()), (2, "AURA-LIST:ap:us:pl.1"));
        let mut without = vec![shelf("Featured on", Kind::Playlist), shelf("Fans", Kind::Artist)];
        place(&mut without, &lists, Some("Mora"), "Playlists");
        assert_eq!(without[1].title, "Playlists");
    }
}
