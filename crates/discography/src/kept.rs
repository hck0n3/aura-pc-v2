//! The finished discographies kept on disk, so an artist opened again shows whole at once and the
//! stores are asked again a day later at most (`ArtistDiscographyKept`).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use innertube::{ArtistCarousel, ArtistPage};
use serde::{Deserialize, Serialize};

use crate::about::Bio;
use crate::dedupe::with_new;
use crate::engine::Engine;
use crate::item::{Artist, Item};
use crate::list::{Ask, Finished, OPEN, REPAIR};
use crate::memory::Memory;
use crate::page::{Extras, Labels};
use crate::web::Web;
use crate::youtube::Catalog;

/// Raised when what is written changes meaning: an older file is then read as none.
const VERSION: u32 = 1;
pub(crate) const DAY: u64 = 24 * 60 * 60;
/// A run cut short is not repeated on the connection that cut it.
const RETRY: u64 = 10 * 60;
/// Times a list that stays cut short is tried again within its day.
const MAX_CHECKS: u32 = 3;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct KeptList {
    at: u64,
    checks: u32,
    list: Finished,
}

impl KeptList {
    fn due(&self, now: u64) -> bool {
        let age = now.saturating_sub(self.at);
        age >= DAY || (self.list.degraded && self.checks < MAX_CHECKS && age >= RETRY)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Kept {
    version: u32,
    #[serde(default)]
    extras: Option<(u64, Extras)>,
    #[serde(default)]
    albums: Option<KeptList>,
    #[serde(default)]
    singles: Option<KeptList>,
    /// The cards of pages opened by an id of ours (only in [`OPENED`]).
    #[serde(default)]
    opened: Vec<Item>,
}

/// The file those cards are in: a pinned one opens long after its artist's file changed.
const OPENED: &str = "opened";
const MAX_OPENED: usize = 500;

/// The folder of kept discographies, one file per artist.
pub struct Shelf<'a>(pub &'a Path);

impl Shelf<'_> {
    fn file(&self, artist: &str) -> Option<PathBuf> {
        let safe = !artist.is_empty()
            && artist.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        safe.then(|| self.0.join(format!("{artist}.json")))
    }

    fn read(&self, artist: &str) -> Kept {
        self.file(artist)
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice::<Kept>(&b).ok())
            .filter(|k| k.version == VERSION)
            .unwrap_or_default()
    }

    /// The card of a built release, whichever artist's file it is in. Its page is opened by id alone,
    /// from a shortcut too, long after the artist's.
    pub fn card(&self, id: &str) -> Option<Item> {
        let files = std::fs::read_dir(self.0).ok()?;
        files.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "json")).find_map(
            |f| {
                let text = std::fs::read_to_string(f.path()).ok()?;
                let kept: Kept =
                    text.contains(id).then(|| serde_json::from_str(&text).ok()).flatten()?;
                let extras = kept.extras.map(|e| e.1).unwrap_or_default();
                let latest = [extras.side.apple_latest, extras.side.spotify_latest];
                let latest = latest.into_iter().flatten().map(|l| l.item).collect();
                let lists = [kept.albums, kept.singles].into_iter().flatten();
                [
                    extras.albums,
                    extras.singles,
                    extras.live,
                    extras.compilations,
                    extras.appears_on,
                    extras.playlists,
                    latest,
                    kept.opened,
                ]
                .into_iter()
                .chain(lists.map(|l| l.list.items))
                .flatten()
                .find(|i| i.id == id)
            },
        )
    }

    /// Remember a card whose page was opened.
    pub fn opened(&self, card: Item) {
        self.change(OPENED, |k| {
            k.opened.retain(|i| i.id != card.id);
            k.opened.push(card);
            let over = k.opened.len().saturating_sub(MAX_OPENED);
            k.opened.drain(..over);
        });
    }

    /// Change one part of an artist's file, leaving what another screen wrote of it.
    fn change(&self, artist: &str, f: impl FnOnce(&mut Kept)) {
        static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let Some(file) = self.file(artist) else { return };
        let mut kept = self.read(artist);
        kept.version = VERSION;
        f(&mut kept);
        let part = file.with_extension("part");
        let written = std::fs::create_dir_all(self.0)
            .and_then(|()| std::fs::write(&part, serde_json::to_vec(&kept)?))
            .and_then(|()| std::fs::rename(&part, &file));
        if let Err(e) = written {
            tracing::warn!(error = %e, "could not keep a discography");
        }
    }
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// One of Apple's essential albums, as the page has it, and Apple's line about it.
#[derive(Clone, Debug, Serialize)]
pub struct Essential {
    pub item: innertube::BrowseItem,
    pub note: Option<String>,
}

/// An artist's page as it stands: its shelves, and the guest records found for "Appears on".
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// The popular songs in the order they are really played, in place of the page's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_songs: Option<Vec<innertube::SongItem>>,
    /// The release to pin above the rest, its year as subtitle.
    pub latest: Option<innertube::BrowseItem>,
    pub essentials: Vec<Essential>,
    pub sections: Vec<ArtistCarousel>,
    /// Where among `sections` the user's own songs of the artist go.
    pub library: usize,
    /// Where among `sections` the "Appears on" shelf goes.
    pub tail: usize,
    /// Who the artist is, when YouTube Music doesn't say.
    pub bio: Option<Bio>,
    /// Everyone was asked for it.
    pub bio_settled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spotify_listeners: Option<u64>,
    /// Where Apple's moving picture of the artist is asked for (`us/471744`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apple_artist: Option<String>,
    pub appears_on: Vec<innertube::BrowseItem>,
    /// There are guest records left to look for.
    pub more_guests: bool,
}

impl Memory {
    /// The card of a page opened by an id of ours. Reads the disk.
    pub fn card(&self, shelf: &Shelf<'_>, id: &str) -> Option<Item> {
        let card = self.cards.get(id).or_else(|| shelf.card(id))?;
        shelf.opened(card.clone());
        Some(card)
    }
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    fn view(&self, artist: &Artist, page: &ArtistPage, extras: &Extras, labels: &Labels) -> View {
        for list in
            [&extras.albums, &extras.singles, &extras.live, &extras.compilations, &extras.playlists]
        {
            self.note(list);
        }
        let side = &extras.side;
        for pinned in [&side.apple_latest, &side.spotify_latest].into_iter().flatten() {
            self.note(std::slice::from_ref(&pinned.item));
        }
        let layout = self.merge(&artist.id, page, extras, labels);
        let latest = layout.latest.map(|i| {
            let year = i.year.map(|y| y.to_string());
            Item { subtitle: year.or(i.subtitle.clone()), ..i }.to_browse()
        });
        let essentials = layout.essentials.into_iter();
        View {
            top_songs: extras.top_songs(page),
            latest,
            essentials: essentials
                .map(|(item, note)| Essential { item: item.to_browse(), note })
                .collect(),
            sections: layout.sections,
            library: layout.library,
            tail: layout.tail,
            bio: side.bio.clone(),
            bio_settled: side.bio_settled,
            spotify_listeners: side.spotify_listeners,
            apple_artist: side.apple_artist.clone(),
            appears_on: extras.appears_on.iter().map(Item::to_browse).collect(),
            more_guests: !extras.guests_left.is_empty(),
        }
    }

    /// Keep the cards YouTube Music knows nothing of, to open their pages by.
    fn note(&self, items: &[Item]) {
        for i in items.iter().filter(|i| i.id.starts_with("AURA-")) {
            self.memory.cards.put(&i.id, i.clone());
        }
    }

    /// Complete an artist's page: what was kept at once, then what is found, step by step.
    pub async fn open_page(
        &self,
        shelf: &Shelf<'_>,
        artist: &Artist,
        page: &ArtistPage,
        guests: &[Item],
        labels: &Labels,
        emit: &(dyn Fn(View) + Send + Sync),
    ) {
        let kept = shelf.read(&artist.id).extras;
        let earlier = kept.as_ref().map(|k| k.1.clone()).unwrap_or_default();
        if let Some((at, extras)) = kept {
            self.memory.extras.put(&artist.id, extras.clone());
            emit(self.view(artist, page, &extras, labels));
            let age = now().saturating_sub(at);
            if age < RETRY || (extras.complete && age < DAY) {
                return;
            }
        } else {
            // The page alone already says which release is the latest.
            emit(self.view(artist, page, &Extras::default(), labels));
        }
        let show = |e: &Extras| {
            emit(self.view(artist, page, &e.clone().over(earlier.clone()), labels));
        };
        let found = self.extras(artist, page, guests, &show).await;
        // A run that heard from everyone replaces what was kept, mistakes included.
        let extras = if found.complete { found } else { found.over(earlier.clone()) };
        self.memory.extras.put(&artist.id, extras.clone());
        shelf.change(&artist.id, |k| k.extras = Some((now(), extras.clone())));
        emit(self.view(artist, page, &extras, labels));
    }

    /// The guest records the page left for later.
    pub async fn open_guests(
        &self,
        shelf: &Shelf<'_>,
        artist: &Artist,
        emit: &(dyn Fn(Vec<innertube::BrowseItem>) + Send + Sync),
    ) {
        let Some(mut extras) = self.known_extras(shelf, &artist.id) else { return };
        let mut found = Vec::new();
        let left = std::mem::take(&mut extras.guests_left);
        let sink = std::sync::Mutex::new(&mut found);
        let answered = self
            .more_guests(artist, left.clone(), &|items| {
                emit(items.iter().map(Item::to_browse).collect());
                sink.lock().unwrap_or_else(|e| e.into_inner()).extend(items);
            })
            .await;
        extras.appears_on.extend(found);
        extras.appears_on =
            crate::release::distinct(std::mem::take(&mut extras.appears_on), |i| i.id.clone());
        if !answered {
            extras.guests_left = left;
        }
        self.memory.extras.put(&artist.id, extras.clone());
        shelf.change(&artist.id, |k| {
            if let Some((_, e)) = &mut k.extras {
                *e = extras;
            }
        });
    }

    /// Who the artist is, when YouTube Music doesn't say, for a page that shows nothing else of them:
    /// what completing their page found, else asked of the same sources.
    pub async fn bio(&self, shelf: &Shelf<'_>, artist: &Artist, page: &ArtistPage) -> Option<Bio> {
        let key = format!("{}|{}", artist.id, self.language);
        if let Some(known) = self.memory.bios.get(&key) {
            return known;
        }
        if let Some(bio) = self.known_extras(shelf, &artist.id).and_then(|e| e.side.bio) {
            return Some(bio);
        }
        let own = crate::page::facts(page).titles();
        let cut = std::sync::atomic::AtomicBool::new(false);
        let (apple, spotify) = tokio::join!(self.apple(artist, &own, &cut), self.spotify(artist));
        let answered = spotify.is_some() && !cut.into_inner();
        // A namesake's words are not the artist's.
        let spotify = spotify
            .filter(|s| !Self::proven(s.releases.clone(), &own, &artist.name).is_empty())
            .and_then(|s| s.biography);
        let (bio, settled) =
            crate::about::find(self.web, page, self.language, &apple.bio, spotify.as_deref()).await;
        if bio.is_some() || (settled && answered) {
            self.memory.bios.put(&key, bio.clone());
        }
        bio
    }

    fn known_extras(&self, shelf: &Shelf<'_>, artist: &str) -> Option<Extras> {
        self.memory.extras.get(artist).or_else(|| shelf.read(artist).extras.map(|e| e.1))
    }

    /// Complete an artist's list of albums, or of singles: what was kept at once, the finished one
    /// when it is due, and then each release that had to be built from its songs.
    pub async fn open_list(
        &self,
        shelf: &Shelf<'_>,
        ask: &Ask,
        emit: &(dyn Fn(Vec<Item>) + Send + Sync),
    ) {
        let id = &ask.artist.id;
        let facts = self.memory.facts.get(id).unwrap_or_default();
        let extras = self.known_extras(shelf, id).unwrap_or_default();
        let show = |items: Vec<Item>| {
            self.note(&items);
            emit(self.present(items, ask, &facts, &extras));
        };
        let file = shelf.read(id);
        let kept = if ask.singles { file.singles } else { file.albums };
        let keep = |list: &KeptList| {
            shelf.change(id, |k| {
                *(if ask.singles { &mut k.singles } else { &mut k.albums }) = Some(list.clone());
            });
        };
        let mut current = kept.clone().unwrap_or_default();
        if kept.is_some() {
            // What YouTube Music lists today is there too.
            current.list.items = with_new(&current.list.items, &ask.base);
            show(current.list.items.clone());
        }
        let retry = current.list.degraded;
        if kept.as_ref().is_none_or(|k| k.due(now())) {
            let caps = if retry { REPAIR } else { OPEN };
            let fresh = self.complete(ask, &facts, &extras, caps).await;
            let items = match &kept {
                Some(_) => with_new(&current.list.items, &fresh.items),
                None => fresh.items,
            };
            let checks = if fresh.degraded && retry { current.checks + 1 } else { 0 };
            current = KeptList { at: now(), checks, list: Finished { items, ..fresh } };
            keep(&current);
            show(current.list.items.clone());
        }
        let builds = std::mem::take(&mut current.list.builds);
        self.read_tracks(builds.iter()).await;
        let mut left = builds.clone();
        let mut results = std::pin::pin!(futures_util::stream::iter(builds)
            .map(|r| async move {
                let built = self.built(&r, &ask.artist, true).await;
                (r, built)
            })
            .buffered(2));
        while let Some((r, built)) = results.next().await {
            let Some(built) = built else { continue };
            left.retain(|l| l.id != r.id);
            if let Some(item) = built {
                current.list.items.push(item);
                show(current.list.items.clone());
            }
            current.list.builds.clone_from(&left);
            keep(&current);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dedupe::tests::album;

    #[test]
    fn a_kept_list_is_read_again_and_another_part_stays() {
        let dir = std::env::temp_dir().join(format!("aura-disc-{}", std::process::id()));
        let shelf = Shelf(&dir);
        let list = KeptList {
            at: 5,
            checks: 0,
            list: Finished { items: vec![album("a", "A", Some(2020))], ..Finished::default() },
        };
        shelf.change("UCx", |k| k.albums = Some(list.clone()));
        shelf.change("UCx", |k| k.singles = Some(KeptList::default()));
        assert_eq!(shelf.read("UCx").albums.unwrap().list.items, list.list.items);
        assert_eq!(shelf.card("a"), Some(album("a", "A", Some(2020))));
        assert_eq!(shelf.card("b"), None);
        shelf.opened(album("AURA-REL:x", "X", None));
        assert!(shelf.card("AURA-REL:x").is_some());
        shelf.change("../UCx", |k| k.albums = None);
        assert!(shelf.read("UCx").albums.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_whole_list_is_checked_daily_and_a_cut_one_sooner() {
        let mut k = KeptList { at: 1_000, ..KeptList::default() };
        assert!(!k.due(1_000 + RETRY));
        assert!(k.due(1_000 + DAY));
        k.list.degraded = true;
        assert!(!k.due(1_000 + 60));
        assert!(k.due(1_000 + RETRY));
        k.checks = MAX_CHECKS;
        assert!(!k.due(1_000 + RETRY));
    }
}
