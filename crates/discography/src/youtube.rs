//! What the completion asks YouTube Music for, behind a trait so its rules can be tested offline.

use std::future::Future;

use innertube::{InnerTube, SongItem, YouTubeClient};

use crate::item::Item;

/// An album as its page gives it. `None` fields of the page keep the caller's card.
#[derive(Clone, Debug, Default)]
pub struct AlbumRead {
    pub item: Option<Item>,
    pub songs: Vec<SongItem>,
}

/// `None` is always "it did not answer", never "it has nothing".
pub trait Catalog: Send + Sync {
    fn albums(&self, query: &str) -> impl Future<Output = Option<Vec<Item>>> + Send;
    fn playlists(&self, query: &str) -> impl Future<Output = Option<Vec<Item>>> + Send;
    fn songs(&self, query: &str) -> impl Future<Output = Option<Vec<SongItem>>> + Send;
    /// The songs the search box offers for `query`: a few, without how long they are, but five times
    /// sooner than [`Self::songs`], and YouTube does not limit them as it does searches.
    fn suggested(&self, _query: &str) -> impl Future<Output = Option<Vec<SongItem>>> + Send {
        async { None }
    }
    /// Everything the search box offers for `query`. An offered song says which album it is on.
    fn offered(&self, _query: &str) -> impl Future<Output = Option<Vec<Item>>> + Send {
        async { None }
    }
    /// More of the same search than [`Self::songs`] reads.
    fn many_songs(&self, query: &str) -> impl Future<Output = Option<Vec<SongItem>>> + Send;
    fn videos(&self, query: &str) -> impl Future<Output = Option<Vec<SongItem>>> + Send;
    /// [`Self::videos`] without users' uploads, each with whether it is an official music video.
    fn official_videos(
        &self,
        query: &str,
    ) -> impl Future<Output = Option<Vec<(SongItem, bool)>>> + Send;
    fn artists(&self, query: &str) -> impl Future<Output = Option<Vec<Item>>> + Send;
    fn album(&self, id: &str) -> impl Future<Output = Option<AlbumRead>> + Send;
    fn playlist(&self, id: &str) -> impl Future<Output = Option<Vec<SongItem>>> + Send;
    fn grid(
        &self,
        id: &str,
        params: Option<&str>,
    ) -> impl Future<Output = Option<Vec<Item>>> + Send;
}

pub struct YouTube<'a> {
    pub it: &'a InnerTube,
    pub client: &'a YouTubeClient,
}

impl Catalog for YouTube<'_> {
    async fn albums(&self, query: &str) -> Option<Vec<Item>> {
        let found = self.it.search_cards(self.client, query, "albums").await.ok()?;
        Some(found.iter().filter(|b| b.kind == "album").map(Item::search_row).collect())
    }

    async fn playlists(&self, query: &str) -> Option<Vec<Item>> {
        let found = self.it.search_cards(self.client, query, "playlists").await.ok()?;
        Some(found.iter().filter(|b| b.kind == "playlist").map(Item::search_row).collect())
    }

    async fn songs(&self, query: &str) -> Option<Vec<SongItem>> {
        Some(self.it.search_songs(self.client, query, false).await.ok()?.items)
    }

    async fn suggested(&self, query: &str) -> Option<Vec<SongItem>> {
        let found = self.it.search_suggestions(self.client, query).await.ok()?;
        Some(found.items.into_iter().filter(|b| b.kind == "song").map(offered).collect())
    }

    async fn offered(&self, query: &str) -> Option<Vec<Item>> {
        let found = self.it.search_suggestions(self.client, query).await.ok()?;
        Some(found.items.iter().map(Item::search_row).collect())
    }

    async fn many_songs(&self, query: &str) -> Option<Vec<SongItem>> {
        self.it.search_songs_twice(self.client, query).await.ok()
    }

    async fn videos(&self, query: &str) -> Option<Vec<SongItem>> {
        Some(self.it.search_videos(self.client, query).await.ok()?.items)
    }

    async fn official_videos(&self, query: &str) -> Option<Vec<(SongItem, bool)>> {
        self.it.search_official_videos(self.client, query).await.ok()
    }

    async fn artists(&self, query: &str) -> Option<Vec<Item>> {
        let found = self.it.search_cards(self.client, query, "artists").await.ok()?;
        Some(found.iter().filter(|b| b.kind == "artist").map(Item::card).collect())
    }

    async fn album(&self, id: &str) -> Option<AlbumRead> {
        let page = self.it.album(self.client, id).await.ok()?;
        let item = page.title.clone().map(|title| {
            let mut item = Item::album(id, &title);
            item.year = page.subtitle.as_deref().and_then(crate::item::year_in);
            item.subtitle = page.subtitle.clone();
            item.thumbnail = page.thumbnail.clone();
            item.explicit = page.explicit;
            item.credits = page.artist_runs.clone();
            if let (true, Some(name)) = (item.credits.is_empty(), &page.artist) {
                item.credits = vec![innertube::models::metadata::ArtistRun {
                    text: name.clone(),
                    id: page.artist_id.clone(),
                }];
            }
            item
        });
        Some(AlbumRead { item, songs: page.items })
    }

    async fn playlist(&self, id: &str) -> Option<Vec<SongItem>> {
        Some(self.it.playlist(self.client, id, None).await.ok()?.items)
    }

    async fn grid(&self, id: &str, params: Option<&str>) -> Option<Vec<Item>> {
        let found = self.it.browse_grid(self.client, id, params).await.ok()?;
        Some(found.iter().map(Item::card).collect())
    }
}

fn offered(b: innertube::BrowseItem) -> SongItem {
    SongItem {
        video_id: b.id,
        title: b.title,
        artists: b.subtitle.unwrap_or_default(),
        artist_id: b.artist_runs.iter().find_map(|r| r.id.clone()),
        artist_runs: b.artist_runs,
        album_id: b.album_id,
        thumbnail: b.thumbnail,
        duration: b.duration,
        explicit: b.explicit,
        is_video: b.is_video,
        ..SongItem::default()
    }
}
