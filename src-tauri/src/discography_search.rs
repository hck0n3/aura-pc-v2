//! YouTube Music as the completion of an artist asks it. The searches go without the account, and with
//! it when YouTube refuses those (`lookup`), as Aura on Android does them. Everything else is no search
//! and goes as always.

use std::sync::Arc;

use ::discography::item::Item;
use ::discography::youtube::{AlbumRead, Catalog, YouTube};
use innertube::{Error, InnerTube, SongItem, YouTubeClient};

use crate::lookup;
use crate::state::AppState;

pub struct Searching<'a> {
    anonymous: &'a InnerTube,
    account: Option<InnerTube>,
    client: &'a YouTubeClient,
}

impl<'a> Searching<'a> {
    pub fn new(state: &'a Arc<AppState>) -> Result<Self, String> {
        Ok(Self {
            anonymous: &state.it,
            account: state.it.as_account_in(lookup::locale(&state.db)),
            client: crate::commands::metadata_client(state)?,
        })
    }

    fn plain(&self) -> YouTube<'_> {
        YouTube { it: self.anonymous, client: self.client }
    }

    async fn ask<T, F>(&self, search: impl Fn(InnerTube) -> F) -> Option<T>
    where
        F: std::future::Future<Output = Option<T>>,
    {
        let search = |it| {
            let answer = search(it);
            async { answer.await.ok_or_else(|| Error::Other("no answer".into())) }
        };
        lookup::ask(self.anonymous, self.account.as_ref(), search).await.ok()
    }
}

/// `$what` of the [`YouTube`] of whoever ends up asking.
macro_rules! search {
    ($self:ident, $what:ident, $query:ident) => {{
        let client = $self.client;
        $self.ask(|it| async move { YouTube { it: &it, client }.$what($query).await }).await
    }};
}

impl Catalog for Searching<'_> {
    async fn albums(&self, query: &str) -> Option<Vec<Item>> {
        search!(self, albums, query)
    }
    async fn playlists(&self, query: &str) -> Option<Vec<Item>> {
        search!(self, playlists, query)
    }
    async fn songs(&self, query: &str) -> Option<Vec<SongItem>> {
        search!(self, songs, query)
    }
    async fn many_songs(&self, query: &str) -> Option<Vec<SongItem>> {
        search!(self, many_songs, query)
    }
    async fn videos(&self, query: &str) -> Option<Vec<SongItem>> {
        search!(self, videos, query)
    }
    async fn official_videos(&self, query: &str) -> Option<Vec<(SongItem, bool)>> {
        search!(self, official_videos, query)
    }
    async fn artists(&self, query: &str) -> Option<Vec<Item>> {
        search!(self, artists, query)
    }
    async fn suggested(&self, query: &str) -> Option<Vec<SongItem>> {
        self.plain().suggested(query).await
    }
    async fn offered(&self, query: &str) -> Option<Vec<Item>> {
        self.plain().offered(query).await
    }
    async fn album(&self, id: &str) -> Option<AlbumRead> {
        self.plain().album(id).await
    }
    async fn playlist(&self, id: &str) -> Option<Vec<SongItem>> {
        self.plain().playlist(id).await
    }
    async fn grid(&self, id: &str, params: Option<&str>) -> Option<Vec<Item>> {
        self.plain().grid(id, params).await
    }
}
