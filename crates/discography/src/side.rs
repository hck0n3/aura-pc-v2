//! The rest of an artist's page, looked for beside their releases: the latest one, the essential
//! albums, the videos YouTube Music leaves out, similar artists and who the artist is.

use std::collections::HashSet;
use std::time::Duration;

use futures_util::StreamExt;
use innertube::{ArtistCarousel, ArtistPage};
use serde::{Deserialize, Serialize};

use crate::about::Bio;
use crate::accept::{pick_release, same_release};
use crate::apple::Page;
use crate::engine::{within, Engine};
use crate::item::{Item, Kind};
use crate::itunes::parse;
use crate::latest::{Dates, Essential, Latest, When};
use crate::page::{is_guest_title, Run};
use crate::release::{distinct, is_out, rows, text, year, Release};
use crate::spotify::Info;
use crate::titles::{display_title, fold, ReleaseKind};
use crate::videos;
use crate::web::{Request, Web};
use crate::youtube::Catalog;

const PARALLEL: usize = 3;
/// How long the biography may take: up to a dozen pages are read, one after the other.
const BIO_WAIT: Duration = Duration::from_secs(40);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Side {
    /// How many people listen to them on Spotify in a month.
    pub spotify_listeners: Option<u64>,
    /// [`Page::artist`].
    pub apple_artist: Option<String>,
    pub dates: Dates,
    pub apple_latest: Option<Latest>,
    pub spotify_latest: Option<Latest>,
    pub essentials: Vec<Essential>,
    /// Videos to add to the page's.
    pub videos: Vec<Item>,
    /// Artists to add to the page's similar ones.
    pub similar: Vec<Item>,
    pub bio: Option<Bio>,
    /// Everyone was asked for it.
    pub bio_settled: bool,
}

impl Side {
    /// This run with what an earlier one had and this one hasn't (yet).
    pub fn over(self, earlier: Self) -> Self {
        fn join(mine: Vec<Item>, theirs: Vec<Item>) -> Vec<Item> {
            distinct(mine.into_iter().chain(theirs).collect(), |i| i.id.clone())
        }
        let bio_settled = self.bio_settled || (self.bio.is_none() && earlier.bio_settled);
        Self {
            spotify_listeners: self.spotify_listeners.or(earlier.spotify_listeners),
            apple_artist: self.apple_artist.or(earlier.apple_artist),
            dates: if self.dates == Dates::default() { earlier.dates } else { self.dates },
            apple_latest: self.apple_latest.or(earlier.apple_latest),
            spotify_latest: self.spotify_latest.or(earlier.spotify_latest),
            essentials: if self.essentials.is_empty() {
                earlier.essentials
            } else {
                self.essentials
            },
            videos: join(self.videos, earlier.videos),
            similar: join(self.similar, earlier.similar),
            bio: self.bio.or(earlier.bio),
            bio_settled,
        }
    }
}

/// Add `similar` to the page's shelf of artists, or as one, called `title` either way.
pub fn place_similar(sections: &mut Vec<ArtistCarousel>, similar: &[Item], title: &str) {
    let at = sections
        .iter()
        .position(|s| !s.items.is_empty() && s.items.iter().all(|i| i.kind == "artist"));
    let mut shelf = match at {
        Some(at) => sections.remove(at),
        None => ArtistCarousel {
            title: String::new(),
            items: Vec::new(),
            more_browse_id: None,
            more_params: None,
        },
    };
    shelf.title = title.to_owned();
    let mut ids: HashSet<String> = shelf.items.iter().map(|i| i.id.clone()).collect();
    let mut names: HashSet<String> = shelf.items.iter().map(|i| fold(&i.title)).collect();
    let new = similar.iter().filter(|a| ids.insert(a.id.clone()) && names.insert(fold(&a.title)));
    shelf.items.extend(new.map(Item::to_browse));
    if !shelf.items.is_empty() {
        sections.push(shelf);
    }
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    /// Look for all of it at once, `note` taking each part as it is found. `apple` and `spotify` are
    /// this artist's, or empty.
    pub(crate) async fn side(
        &self,
        run: &Run<'_>,
        page: &ArtistPage,
        apple: &Page,
        spotify: &Info,
        note: &(dyn Fn(&dyn Fn(&mut Side)) + Sync),
    ) {
        note(&|s| {
            s.essentials.clone_from(&apple.essentials);
            s.apple_artist.clone_from(&apple.artist);
            s.spotify_listeners = spotify.monthly_listeners;
        });
        let latest = async {
            let from_apple = async {
                let r = self.dated(run, apple.latest.as_ref()?).await;
                // Apple pins an album from the day it is announced.
                if !is_out(r.date.as_deref()) {
                    return None;
                }
                let item = self.stand_in(run, page, &r).await?;
                Some(Latest { item, date: r.when() })
            }
            .await;
            if from_apple.is_some() {
                note(&|s| s.apple_latest.clone_from(&from_apple));
            }
            let newest = spotify
                .releases
                .iter()
                .filter(|r| r.kind != Some(ReleaseKind::Compilation))
                .filter(|r| is_out(r.date.as_deref()))
                .max_by_key(|r| r.when());
            let Some(r) = newest else { return };
            let (day, known) = (r.when(), from_apple.and_then(|l| l.date));
            if !When::new(day.as_deref(), None).newer_than(When::new(known.as_deref(), None)) {
                return;
            }
            if let Some(item) = self.stand_in(run, page, r).await {
                let found = Latest { item, date: day };
                note(&|s| s.spotify_latest = Some(found.clone()));
            }
        };
        let dates = async {
            let dates = Dates::of(&self.hits(run.artist, &run.cut).await);
            note(&|s| s.dates.clone_from(&dates));
        };
        let videos = async {
            let videos = self.more_videos(run, page, &apple.videos).await;
            note(&|s| s.videos.clone_from(&videos));
        };
        let similar = async {
            let names: Vec<String> =
                apple.similar.iter().chain(&spotify.similar).cloned().collect();
            let similar = self.similar(run, page, names).await;
            note(&|s| s.similar.clone_from(&similar));
        };
        let bio = async {
            let biography = spotify.biography.as_deref();
            let find = async {
                Some(crate::about::find(self.web, page, self.language, &apple.bio, biography).await)
            };
            let (bio, settled) = within(BIO_WAIT, &run.cut, find).await.unwrap_or((None, false));
            if !settled {
                run.cut.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            note(&|s| {
                s.bio.clone_from(&bio);
                s.bio_settled = settled;
            });
        };
        tokio::join!(latest, dates, videos, similar, bio);
    }

    /// `r` with the day iTunes says it came out: Apple's page writes it in words.
    async fn dated(&self, run: &Run<'_>, r: &Release) -> Release {
        let mut r = r.clone();
        if r.date.is_some() {
            return r;
        }
        let mut id = r.id.split(':').skip(1);
        let (Some(store), Some(id)) = (id.next(), id.next()) else { return r };
        let ask = Request::get(format!("https://itunes.apple.com/lookup?id={id}&country={store}"));
        let body = run.note(self.memory.itunes(self.web, ask).await.and_then(|a| a.ok()));
        r.date = body
            .as_deref()
            .and_then(parse)
            .and_then(|v| rows(&v, "/results").iter().find_map(|row| text(row, "/releaseDate")));
        r.year = r.date.as_deref().and_then(year).or(r.year);
        r
    }

    /// A store's release as YouTube Music has it: on the page, found by its search, or built from
    /// its songs.
    async fn stand_in(&self, run: &Run<'_>, page: &ArtistPage, r: &Release) -> Option<Item> {
        let own = page.sections.iter().filter(|s| !is_guest_title(&s.title)).flat_map(|s| &s.items);
        let own = own.filter(|i| i.kind == "album").map(Item::card);
        if let Some(item) = own.into_iter().find(|i| same_release(r, i)) {
            return Some(item);
        }
        let query = format!("{} {}", run.artist.name, display_title(&r.title));
        let found = self
            .matched(run, &format!("latest|{}", r.id), &query, |hits| {
                pick_release(r, hits, run.artist, false).cloned()
            })
            .await?;
        let found = match found {
            Some(item) => Some(item),
            None => {
                let pick = |hits: &[Item]| pick_release(r, hits, run.artist, false).cloned();
                self.by_its_songs(r, run.artist, pick).await
            }
        };
        match found {
            Some(item) => Some(item),
            None => self.fallback(run, r, true).await,
        }
    }

    /// The artist's official videos the page lacks: Apple's, and the ones of a search when it shows
    /// none.
    async fn more_videos(&self, run: &Run<'_>, page: &ArtistPage, apple: &[String]) -> Vec<Item> {
        let artist = run.artist;
        let mut sections = page.sections.clone();
        videos::official_only(&mut sections, &page.user_videos);
        let mut out = Vec::new();
        if !sections.iter().any(videos::is_music_videos) && !run.down() {
            let found = run.note(self.find_videos(&artist.name).await).unwrap_or_default();
            out = videos::theirs(&found, artist);
            videos::place(&mut sections, &out, &artist.name, "Videos");
        }
        let wanted = videos::wanted(apple, &sections, &artist.name);
        let found: Vec<Option<Item>> = futures_util::stream::iter(wanted)
            .map(|title| async move {
                if run.down() {
                    return None;
                }
                let query = format!("{} {title}", artist.name);
                let found = run.note(self.find_videos(&query).await)?;
                videos::pick(&title, &found, artist)
            })
            .buffered(PARALLEL)
            .collect()
            .await;
        out.extend(found.into_iter().flatten());
        out
    }

    /// The artists of `names`, each the one of exactly that name, that the page doesn't show.
    async fn similar(&self, run: &Run<'_>, page: &ArtistPage, names: Vec<String>) -> Vec<Item> {
        let shown = page.sections.iter().flat_map(|s| &s.items).filter(|i| i.kind == "artist");
        let mut known: HashSet<String> = shown.map(|i| fold(&i.title)).collect();
        known.insert(fold(&run.artist.name));
        known.insert(String::new());
        let wanted: Vec<String> = names.into_iter().filter(|n| known.insert(fold(n))).collect();
        let found: Vec<Option<Item>> = futures_util::stream::iter(wanted)
            .map(|name| async move {
                if run.down() {
                    return None;
                }
                let hits = run.note(self.find_artists(&name).await)?;
                hits.into_iter().find(|a| {
                    a.kind == Kind::Artist
                        && a.id.starts_with("UC")
                        && a.id != run.artist.id
                        && fold(&a.title) == fold(&name)
                })
            })
            .buffered(PARALLEL)
            .collect()
            .await;
        distinct(found.into_iter().flatten().collect(), |a| a.id.clone())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::item::Artist;
    use crate::memory::Memory;
    use crate::page::{Extras, Labels};
    use innertube::models::metadata::ArtistRun;
    use innertube::SongItem;

    fn artist(id: &str, name: &str) -> Item {
        Item { kind: Kind::Artist, ..Item::album(id, name) }
    }

    #[test]
    fn similar_artists_join_the_pages_and_none_is_there_twice() {
        let mut page = vec![ArtistCarousel {
            title: "Fans".into(),
            items: vec![artist("UC1", "Kari Jobe").to_browse()],
            more_browse_id: None,
            more_params: None,
        }];
        let more = [artist("UC9", "KARI JOBE"), artist("UC2", "Mandisa"), artist("UC2", "Mandisa")];
        place_similar(&mut page, &more, "Similar");
        let ids: Vec<&str> = page[0].items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!((page[0].title.as_str(), ids), ("Similar", vec!["UC1", "UC2"]));
        let mut none = Vec::new();
        place_similar(&mut none, &[], "Similar");
        assert!(none.is_empty());
    }

    #[test]
    fn a_run_cut_short_keeps_what_an_earlier_one_found() {
        let bio = |t: &str| {
            Some(Bio { text: t.into(), source: crate::about::Source::Spotify, language: None })
        };
        let earlier = Side { bio: bio("a"), bio_settled: true, ..Side::default() };
        let kept = Side::default().over(earlier.clone());
        assert_eq!((kept.bio, kept.bio_settled), (bio("a"), true));
        let new = Side { bio: bio("b"), ..Side::default() }.over(earlier);
        assert_eq!((new.bio, new.bio_settled), (bio("b"), false));
    }

    /// YouTube Music with nothing in it but what these tests look for.
    pub(crate) struct Fake;

    impl Catalog for Fake {
        async fn albums(&self, query: &str) -> Option<Vec<Item>> {
            let mut hit = Item::album("MPREb_new", "Navidad");
            hit.year = Some(2026);
            hit.credits = vec![ArtistRun { text: "Lauren".into(), id: Some("UCme".into()) }];
            Some(if query == "Lauren Navidad" { vec![hit] } else { Vec::new() })
        }
        async fn playlists(&self, _: &str) -> Option<Vec<Item>> {
            Some(Vec::new())
        }
        async fn songs(&self, _: &str) -> Option<Vec<SongItem>> {
            Some(Vec::new())
        }
        async fn many_songs(&self, _: &str) -> Option<Vec<SongItem>> {
            Some(Vec::new())
        }
        async fn videos(&self, _: &str) -> Option<Vec<SongItem>> {
            Some(Vec::new())
        }
        async fn official_videos(&self, query: &str) -> Option<Vec<(SongItem, bool)>> {
            let video = |id: &str, title: &str| SongItem {
                video_id: id.into(),
                title: title.into(),
                artists: "Lauren".into(),
                is_video: true,
                ..SongItem::default()
            };
            Some(match query {
                "Lauren Rescue" => vec![(video("v2", "Rescue"), true)],
                _ => Vec::new(),
            })
        }
        async fn artists(&self, query: &str) -> Option<Vec<Item>> {
            Some(vec![artist("UCx", "Someone Else"), artist(&format!("UC{query}"), query)])
        }
        async fn album(&self, _: &str) -> Option<crate::youtube::AlbumRead> {
            None
        }
        async fn playlist(&self, _: &str) -> Option<Vec<SongItem>> {
            None
        }
        async fn grid(&self, _: &str, _: Option<&str>) -> Option<Vec<Item>> {
            None
        }
    }

    /// Every store and Wikipedia answer that they have nothing.
    pub(crate) struct Nothing;

    impl Web for Nothing {
        async fn send(&self, _: Request) -> Option<crate::web::Answer> {
            Some(crate::web::Answer { status: 404, body: String::new() })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_page_gets_all_of_it_in_apples_order() {
        let shelf = |title: &str, items: &[Item]| ArtistCarousel {
            title: title.into(),
            items: items.iter().map(Item::to_browse).collect(),
            more_browse_id: None,
            more_params: None,
        };
        let mut old = Item::album("MPREb_old", "Look Up Child");
        old.subtitle = Some("2018".into());
        let video = Item { kind: Kind::Song, is_video: true, ..Item::album("v1", "You Say") };
        let list = |id: &str| Item { kind: Kind::Playlist, ..Item::album(id, id) };
        let page = ArtistPage {
            name: Some("Lauren".into()),
            sections: vec![
                shelf("Videos", &[video]),
                shelf("Featured on", &[list("VL1"), list("MPSPpodcast")]),
                shelf("Fans might also like", &[artist("UC1", "Kari Jobe")]),
                shelf("Albums", &[old]),
            ],
            ..ArtistPage::default()
        };
        let mut newest = Release::new("ap:us:9".into(), "Navidad - Single", Some(2026));
        newest.date = Some("2026-10-30".into());
        let essential = Essential {
            id: "ap:us:5".into(),
            title: "Look Up Child (Deluxe Edition)".into(),
            note: Some("Her best.".into()),
            year: Some(2018),
        };
        let apple = Page {
            latest: Some(newest),
            essentials: vec![essential],
            videos: vec!["You Say".into(), "Rescue".into()],
            similar: vec!["KARI JOBE".into(), "Mandisa".into()],
            ..Page::default()
        };
        let me = Artist::new("UCme", "Lauren");
        let memory = Memory::default();
        let engine =
            Engine { yt: &Fake, web: &Nothing, memory: &memory, region: "hn", language: "es" };
        let run = Run::new(&me);
        let side = std::sync::Mutex::new(Side::default());
        let note = |f: &dyn Fn(&mut Side)| f(&mut side.lock().unwrap());
        engine.side(&run, &page, &apple, &Info::default(), &note).await;
        let extras = Extras { side: side.into_inner().unwrap(), ..Extras::default() };
        assert!(extras.side.bio_settled);
        let labels = Labels {
            playlists: "Playlists".into(),
            similar: "Similar".into(),
            ..Labels::default()
        };
        let out = engine.merge("UCme", &page, &extras, &labels);
        assert_eq!(out.latest.unwrap().id, "MPREb_new");
        assert_eq!(out.essentials[0].0.id, "MPREb_old");
        let seen: Vec<(String, Vec<&str>)> = out
            .sections
            .iter()
            .map(|s| (s.title.clone(), s.items.iter().map(|i| i.id.as_str()).collect()))
            .collect();
        let want = [
            // Their one album is essential: it isn't shown twice.
            ("Videos", vec!["v1", "v2"]),
            ("Playlists", vec!["VL1"]),
            ("Featured on", vec!["MPSPpodcast"]),
            ("Similar", vec!["UC1", "UCMandisa"]),
        ];
        assert_eq!(seen, want.map(|(t, ids)| (t.to_owned(), ids)));
        // The user's own songs go after the records and videos, before the playlists.
        assert_eq!((out.library, out.tail), (1, 3));
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_of_the_users_files_is_told_who_the_artist_is() {
        let me = Artist::new("UCme", "Lauren");
        let page = ArtistPage { name: Some("Lauren".into()), ..ArtistPage::default() };
        let memory = Memory::default();
        let engine =
            Engine { yt: &Fake, web: &Nothing, memory: &memory, region: "hn", language: "es" };
        let folder = std::path::Path::new("/nonexistent/aura");
        let shelf = crate::kept::Shelf(folder);
        assert_eq!(engine.bio(&shelf, &me, &page).await, None);
        // What completing their own page found is used as it is.
        let bio =
            Bio { text: "Cantante.".into(), source: crate::about::Source::Apple, language: None };
        let side = Side { bio: Some(bio.clone()), ..Side::default() };
        let memory = Memory::default();
        memory.extras.put("UCme", Extras { side, ..Extras::default() });
        let engine = Engine { memory: &memory, ..engine };
        assert_eq!(engine.bio(&shelf, &me, &page).await, Some(bio));
    }
}
