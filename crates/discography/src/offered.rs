//! Finding releases while YouTube refuses the searches, which it limits by address. What the search
//! box offers while typing is not limited and stays out of the search history: it rarely names an
//! album, but the songs it names say which album they are on, and reading that is no search.

use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

use futures_util::StreamExt;
use innertube::SongItem;
use regex::Regex;

use crate::engine::Engine;
use crate::item::{Artist, Item, Kind};
use crate::quality::Quality;
use crate::release::{distinct, Release, Track};
use crate::titles::{credit_names, credit_parts, fold};
use crate::web::Web;
use crate::youtube::Catalog;

/// An answer comes in about one second. The app asks again as the account when it is refused one, so
/// this leaves it the time for both.
pub(crate) const SEARCH_WAIT: Duration = Duration::from_secs(14);
/// Albums read to see which one is the release.
const ALBUMS_READ: usize = 4;
/// How many of a release's tracks are asked for to find it.
const TRACKS_ASKED: usize = 3;
const PARALLEL: usize = 2;

static BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*[(\[][^)\]]*[)\]]").expect("a constant"));

/// `query` without what follows a title: the search box offers nothing for a long one.
fn bare(query: &str) -> String {
    let title = BRACKETS.replace_all(query, "");
    title.split(" - ").next().unwrap_or_default().trim().to_owned()
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    /// What `search` answers, or `offer` while searches are refused. `None`: neither answered.
    async fn or_offered<T>(
        &self,
        search: impl Future<Output = Option<T>>,
        offer: impl Future<Output = Option<T>>,
    ) -> Option<T> {
        if !self.memory.searches.refused() {
            if let Ok(Some(found)) = tokio::time::timeout(SEARCH_WAIT, search).await {
                return Some(found);
            }
        }
        let offered = offer.await;
        // The search box answers and the search doesn't: it is the searches YouTube refuses.
        if offered.is_some() && !self.memory.searches.refused() {
            self.memory.searches.refuse();
        }
        offered
    }

    /// A search for albums.
    pub(crate) async fn find_albums(&self, query: &str) -> Option<Vec<Item>> {
        self.or_offered(self.yt.albums(query), self.offered_albums(query)).await
    }

    /// A search for videos, each with whether it is an official one. The search box doesn't say
    /// that, so it finds none while searches are refused.
    pub(crate) async fn find_videos(&self, query: &str) -> Option<Vec<(SongItem, bool)>> {
        if self.memory.searches.refused() {
            return Some(Vec::new());
        }
        let offer = async { self.yt.offered(query).await.map(|_| Vec::new()) };
        self.or_offered(self.yt.official_videos(query), offer).await
    }

    /// [`Self::song_for`], or the official song the search box offers when a search doesn't answer.
    pub(crate) async fn song_of(
        &self,
        track: &Track,
        artist: &Artist,
        uploads: bool,
    ) -> Option<Option<SongItem>> {
        if !self.memory.searches.refused() {
            let found = tokio::time::timeout(SEARCH_WAIT, self.song_for(track, artist, uploads));
            if let Ok(Some(found)) = found.await {
                return Some(found);
            }
        }
        self.play(track).await
    }

    /// A search for artists.
    pub(crate) async fn find_artists(&self, query: &str) -> Option<Vec<Item>> {
        let offer = async {
            let cards = self.yt.offered(query).await?;
            Some(cards.into_iter().filter(|i| i.kind == Kind::Artist).collect())
        };
        self.or_offered(self.yt.artists(query), offer).await
    }

    /// The albums the search box offers for `query`, and those its songs are on.
    async fn offered_albums(&self, query: &str) -> Option<Vec<Item>> {
        let cards = self.yt.offered(&bare(query)).await?;
        let (mut albums, rest): (Vec<Item>, Vec<Item>) =
            cards.into_iter().partition(Item::is_album);
        let ids = rest.into_iter().filter_map(|i| i.album_id);
        let ids: Vec<String> = distinct(ids.collect(), String::clone)
            .into_iter()
            .filter(|id| !albums.iter().any(|a| a.id == *id))
            .take(ALBUMS_READ)
            .collect();
        let read: Vec<Option<Item>> = futures_util::stream::iter(ids)
            .map(|id| async move { self.album_card(&id).await.map(|a| a.0) })
            .buffered(PARALLEL)
            .collect()
            .await;
        albums.extend(read.into_iter().flatten());
        Some(albums)
    }

    /// An album's card as its page gives it, and the verdict on it. `None`: it could not be read.
    pub(crate) async fn album_card(&self, id: &str) -> Option<(Item, Option<Quality>)> {
        if let Some(known) = self.memory.albums.get(id) {
            return Some(known);
        }
        let read = self.yt.album(id).await?;
        let quality = Quality::of(&read.songs).map(|q| self.memory.judge(id, q));
        let read = (read.item?, quality);
        self.memory.albums.put(id, read.clone());
        Some(read)
    }

    /// While searches are refused: the album `pick` chooses among those the songs of `r` are on.
    pub(crate) async fn by_its_songs(
        &self,
        r: &Release,
        artist: &Artist,
        pick: impl Fn(&[Item]) -> Option<Item>,
    ) -> Option<Item> {
        if !self.memory.searches.refused() {
            return None;
        }
        let mut tracks = self.tracks(&r.id).await?;
        // On somebody else's record, the ones the artist sings on first.
        let name = fold(&artist.name);
        tracks.sort_by_key(|t| !t.artists.iter().any(|a| credit_names(a).contains(&name)));
        for track in tracks.iter().take(TRACKS_ASKED) {
            let by = track.artists.first().and_then(|a| credit_parts(a).first().copied());
            let by = by.unwrap_or(&artist.name);
            let mut queries = vec![format!("{by} {}", track.title)];
            if fold(by) != name {
                queries.push(format!("{} {}", artist.name, track.title));
            }
            for query in queries {
                if let Some(hit) = pick(&self.offered_albums(&query).await?) {
                    return Some(hit);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::Memory;
    use crate::page::Run;
    use crate::side::tests::Nothing;
    use crate::youtube::AlbumRead;
    use innertube::models::metadata::ArtistRun;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// YouTube Music refusing every search, ten seconds each, while the search box still answers.
    #[derive(Default)]
    struct Refusing {
        searched: AtomicUsize,
    }

    impl Refusing {
        async fn refuse<T>(&self) -> Option<T> {
            self.searched.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(10)).await;
            None
        }
    }

    fn song(title: &str, album: &str) -> Item {
        let mut item = Item::album(title, title);
        item.kind = Kind::Song;
        item.album_id = Some(album.into());
        item
    }

    impl Catalog for Refusing {
        async fn albums(&self, _: &str) -> Option<Vec<Item>> {
            self.refuse().await
        }
        async fn playlists(&self, _: &str) -> Option<Vec<Item>> {
            self.refuse().await
        }
        async fn songs(&self, _: &str) -> Option<Vec<SongItem>> {
            self.refuse().await
        }
        async fn offered(&self, query: &str) -> Option<Vec<Item>> {
            Some(match query {
                "Lauren Navidad" => vec![song("Navidad", "other"), song("Navidad", "single")],
                "Lauren Third" => vec![song("Third", "album")],
                "Mandisa" => vec![Item { kind: Kind::Artist, ..Item::album("UC1", "Mandisa") }],
                _ => Vec::new(),
            })
        }
        async fn many_songs(&self, _: &str) -> Option<Vec<SongItem>> {
            self.refuse().await
        }
        async fn videos(&self, _: &str) -> Option<Vec<SongItem>> {
            self.refuse().await
        }
        async fn official_videos(&self, _: &str) -> Option<Vec<(SongItem, bool)>> {
            self.refuse().await
        }
        async fn artists(&self, _: &str) -> Option<Vec<Item>> {
            self.refuse().await
        }
        async fn album(&self, id: &str) -> Option<AlbumRead> {
            let (title, by) = match id {
                "single" => ("Navidad", "UCme"),
                "other" => ("Navidad", "UCother"),
                _ => ("Look Up Child", "UCme"),
            };
            let mut item = Item::album(id, title);
            item.year = Some(2018);
            item.credits = vec![ArtistRun { text: "Lauren".into(), id: Some(by.into()) }];
            Some(AlbumRead { item: Some(item), songs: Vec::new() })
        }
        async fn playlist(&self, _: &str) -> Option<Vec<SongItem>> {
            None
        }
        async fn grid(&self, _: &str, _: Option<&str>) -> Option<Vec<Item>> {
            None
        }
    }

    #[tokio::test(start_paused = true)]
    async fn refused_searches_do_not_empty_a_discography() {
        let me = Artist::new("UCme", "Lauren");
        let (yt, memory) = (Refusing::default(), Memory::default());
        let engine =
            Engine { yt: &yt, web: &Nothing, memory: &memory, region: "hn", language: "es" };
        let run = Run::new(&me);
        let pick = |r: Release| {
            let me = Artist::new("UCme", "Lauren");
            move |hits: &[Item]| crate::accept::pick_release(&r, hits, &me, false).cloned()
        };

        // Named by a song of the same name, and not by a namesake's.
        let single = Release::new("ap:us:1".into(), "Navidad - Single", Some(2018));
        let of_it = pick(single.clone());
        let found = engine.matched(&run, &single.id, "Lauren Navidad", of_it).await;
        assert_eq!(found.flatten().map(|i| i.id).as_deref(), Some("single"));

        // Named only by its third song. Until then it is unknown, not missing.
        let album = Release::new("ap:us:2".into(), "Look Up Child", Some(2018));
        let track =
            |t: &str| Track { title: t.into(), artists: vec!["Lauren & Friends".into()], ms: None };
        memory.tracks.put("ap:us:2", ["First", "Second", "Third"].map(track).to_vec());
        let none =
            engine.matched(&run, &album.id, "Lauren Look Up Child", pick(album.clone())).await;
        assert_eq!(none, Some(None));
        assert_eq!(memory.matches.get("UCme|ap:us:2"), None);
        assert!(run.cut.load(Ordering::Relaxed));
        let found = engine.by_its_songs(&album, &me, pick(album.clone())).await;
        assert_eq!(found.map(|i| i.id).as_deref(), Some("album"));

        assert_eq!(engine.find_artists("Mandisa").await.map(|a| a.len()), Some(1));
        assert_eq!(engine.find_videos("Lauren").await.map(|v| v.len()), Some(0));
        // One refusal is enough: nothing else waits for one.
        assert_eq!(yt.searched.load(Ordering::Relaxed), 1);
        assert!(!run.down());
    }

    #[test]
    fn the_search_box_is_asked_for_the_bare_title() {
        assert_eq!(bare("Me Look Up Child (Live) [feat. You]"), "Me Look Up Child");
        assert_eq!(bare("Me Noel - Live at Home"), "Me Noel");
    }
}
