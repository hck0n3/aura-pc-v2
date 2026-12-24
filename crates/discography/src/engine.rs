//! The stores and albums both screens read, each asked once.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::item::Artist;
use crate::itunes::Hit;
use crate::memory::Memory;
use crate::quality::Quality;
use crate::release::{distinct, Release};
use crate::spotify::Info;
use crate::titles::proven_same_artist;
use crate::web::Web;
use crate::youtube::Catalog;

/// How long a store may take before the completion goes on without it.
pub(crate) const STORE_WAIT: Duration = Duration::from_secs(12);

pub struct Engine<'a, Y, W> {
    pub yt: &'a Y,
    pub web: &'a W,
    pub memory: &'a Memory,
    /// The user's country, lowercase ("hn"): their store may have what the US one lacks.
    pub region: &'a str,
    /// The app's language ("es", "pt-BR"): what the stores write is asked for in it.
    pub language: &'a str,
}

/// `f` within `time`, noting in `cut` when it ran out. The result alone can't say: a lookup that
/// finished and found nothing is `None` too.
pub(crate) async fn within<T>(
    time: Duration,
    cut: &AtomicBool,
    f: impl Future<Output = Option<T>>,
) -> Option<T> {
    match tokio::time::timeout(time, f).await {
        Ok(v) => v,
        Err(_) => {
            cut.store(true, Ordering::Relaxed);
            None
        }
    }
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    pub(crate) fn stores(&self) -> Vec<String> {
        distinct(vec!["us".to_owned(), self.region.to_owned()], String::clone)
    }

    pub(crate) async fn catalogue(&self, artist: &str, store: &str) -> Option<Vec<Hit>> {
        let key = format!("{}|{store}", artist.trim().to_lowercase());
        if let Some(known) = self.memory.catalogues.get(&key) {
            return Some(known);
        }
        let hits = crate::itunes::catalogue(self.web, artist, store).await?;
        self.memory.catalogues.put(&key, hits.clone());
        Some(hits)
    }

    pub(crate) async fn spotify(&self, artist: &Artist) -> Option<Info> {
        if let Some(known) = self.memory.spotify.get(&artist.id) {
            return Some(known);
        }
        let info = crate::spotify::info(self.web, &self.memory.token, &artist.name).await?;
        if info.complete {
            self.memory.spotify.put(&artist.id, info.clone());
        }
        Some(info)
    }

    pub(crate) async fn deezer(&self, artist: &Artist) -> Option<Vec<Release>> {
        if let Some(known) = self.memory.deezer.get(&artist.id) {
            return Some(known);
        }
        let found = crate::deezer::releases(self.web, &artist.name).await?;
        self.memory.deezer.put(&artist.id, found.clone());
        Some(found)
    }

    /// `releases` when their titles prove they are this artist's, else none of them.
    pub(crate) fn proven(releases: Vec<Release>, own: &[String], artist: &str) -> Vec<Release> {
        let his = proven_same_artist(
            releases.iter().map(|r| r.title.as_str()),
            own.iter().map(String::as_str),
            artist,
        );
        if his {
            releases
        } else {
            Vec::new()
        }
    }

    /// Read an album and judge it. `None` when it could not be read, or came with no songs.
    pub(crate) async fn quality(&self, id: &str) -> Option<Quality> {
        if let Some(q) = self.memory.quality.get(id) {
            return Some(q);
        }
        let read = self.yt.album(id).await?;
        Some(self.memory.judge(id, Quality::of(&read.songs)?))
    }
}
