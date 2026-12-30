//! The release radar's first source: every followed artist's own YouTube Music page. Each release
//! of the last two months it lists goes to the radar, with the day YouTube published it (from the
//! feed of its audio playlist: the page only has the year). Same rules as Android's `OwnPages.kt`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use futures_util::StreamExt;
use innertube::releases::{ArtistReleases, ReleaseCard, ReleaseShelf};
use innertube::{Clients, InnerTube, YouTubeClient};
use tauri::Emitter;

use super::radar::{date_of, day, title_key, Followed, Kind, Release, MAX_AGE_DAYS};
use crate::db::{now_secs, Db};
use crate::state::AppState;

/// Artists in flight; each one asks for its few feeds one after another.
const AT_ONCE: usize = 4;
const PAGE_GAP: Duration = Duration::from_millis(700);
/// A page read this recently is not read again by a pass, nor by the refresh button.
pub const PASS_AGE_SECS: i64 = 5 * 3_600;
pub const PULL_AGE_SECS: i64 = 10 * 60;
/// Only the pages never read.
pub const NEW_ONES: i64 = i64::MAX;
/// One that did not answer whole waits this long, behind the others.
const RETRY_SECS: i64 = 30 * 60;
/// This many in a row without an answer: YouTube can't be reached, the rest wait for the next pass.
const GIVE_UP_AFTER: u32 = 8;
/// Albums of one row whose day was not known and turned out older than the window, in a row, before
/// the rest of it is left alone.
const OLDER_IN_A_ROW: usize = 10;

pub fn due_now(db: &Db, artists: Vec<Followed>, min_age: i64) -> Vec<Followed> {
    due(artists, &db.radar_pages(), now_secs(), min_age)
}

/// The artists whose page is due, the one looked at longest ago first.
fn due(
    artists: Vec<Followed>,
    pages: &HashMap<String, (i64, i64)>,
    now: i64,
    min_age: i64,
) -> Vec<Followed> {
    let at = |id: &str| pages.get(id).copied().unwrap_or_default();
    let mut out = artists;
    out.retain(|a| {
        let (read, tried) = at(&a.id);
        let is_due = read == 0 || read > now || now - read >= min_age;
        is_due && (tried == 0 || tried > now || now - tried >= RETRY_SECS.min(min_age))
    });
    out.sort_by_key(|a| {
        let (read, tried) = at(&a.id);
        read.max(tried)
    });
    out
}

/// The full list of a row the page cut short, if it has a recent enough release. The page shows ten,
/// and not always the newest (YouTube serves several versions of it).
fn full_list(shelf: &ReleaseShelf, first_year: i64) -> Option<&(String, Option<String>)> {
    shelf.more.as_ref().filter(|_| shelf.cards.iter().any(|c| c.year >= first_year))
}

/// When a feed's songs were published. The feed's own date is the playlist's, not used.
fn published(feed: &str) -> Vec<&str> {
    let of = |song: &'_ str| -> Option<std::ops::Range<usize>> {
        let from = song.find("<published>")? + "<published>".len();
        Some(from..from + song[from..].find("</published>")?)
    };
    feed.split("<entry>").skip(1).filter_map(|song| of(song).map(|at| &song[at])).collect()
}

/// The stores' own rule: up to three songs a single, four to six an EP, more an album.
fn kind(songs: usize) -> Kind {
    match songs {
        0..=3 => Kind::Single,
        4..=6 => Kind::Ep,
        _ => Kind::Album,
    }
}

/// What to write for the releases found of one artist, given the ones already kept: a row each. Of
/// two with the same title (the single and the album) the second carries its album in its id.
fn rows(held: &[Release], found: Vec<Release>) -> Vec<Release> {
    let mut out: Vec<Release> = Vec::new();
    for mut release in found {
        let same = held.iter().chain(&out).find(|r| r.album_id == release.album_id);
        match same {
            Some(r) if r.date.is_some() => continue,
            Some(r) => release.id = r.id.clone(),
            None => {
                let holder = held.iter().chain(&out).find(|r| r.id == release.id);
                match holder.filter(|r| r.album_id.is_some()) {
                    Some(r) if same_release(r, &release) => continue,
                    Some(_) => {
                        let album = release.album_id.as_deref().unwrap_or_default();
                        release.id = format!("{}|{album}", release.id);
                    }
                    None => {}
                }
            }
        }
        out.push(release);
    }
    out
}

/// YouTube lists the explicit and the clean edition apart: one title, the same days, the same kind.
fn same_release(a: &Release, b: &Release) -> bool {
    let days = |r: &Release| r.date.as_deref().and_then(day);
    let near = days(a).zip(days(b)).is_some_and(|(a, b)| (a - b).abs() <= 1);
    a.kind == b.kind && near && a.title.to_lowercase() == b.title.to_lowercase()
}

/// Rows of the artist that knew less than their page does: with only a year where the day is known
/// now, or already out and never found on YouTube.
fn superseded(held: &[Release], learned: &[(String, i64)], today: i64) -> Vec<String> {
    let knew_less = |r: &&Release| match r.date.as_deref().and_then(day) {
        None => learned.iter().any(|(album, _)| r.album_id.as_ref() == Some(album)),
        Some(d) => d <= today && r.album_id.is_none(),
    };
    held.iter().filter(knew_less).map(|r| r.id.clone()).collect()
}

/// Whether pages and feeds are answering, across the artists in flight.
#[derive(Default)]
struct Pass {
    failed_pages: AtomicU32,
    failed_feeds: AtomicU32,
    read: AtomicUsize,
    new: AtomicUsize,
}

/// Read these pages. Each artist's releases are kept as soon as they are known. Answers whether
/// YouTube was there to the end.
pub async fn read(state: &AppState, artists: Vec<Followed>) -> bool {
    let changed = || {
        let _ = state.app.emit("radar-changed", ());
    };
    read_pages(&state.it, &state.clients, &state.db, artists, &changed).await
}

async fn read_pages(
    it: &InnerTube,
    clients: &Clients,
    db: &Db,
    artists: Vec<Followed>,
    changed: &impl Fn(),
) -> bool {
    let Some(client) = clients.get(innertube::METADATA_CLIENT) else { return false };
    let asked = artists.len();
    let days = db.radar_days();
    let pass = Pass::default();
    futures_util::stream::iter(artists)
        .for_each_concurrent(AT_ONCE, |who| {
            let (days, pass) = (&days, &pass);
            async move {
                if pass.failed_pages.load(Ordering::Relaxed) < GIVE_UP_AFTER {
                    if read_one(it, client, db, &who, days, pass).await > 0 {
                        changed();
                    }
                    tokio::time::sleep(PAGE_GAP).await;
                }
            }
        })
        .await;
    let read = pass.read.load(Ordering::Relaxed);
    let new = pass.new.load(Ordering::Relaxed);
    tracing::info!(asked, read, new, "release radar: the artists' own pages");
    let gave_up = |failed: &AtomicU32| failed.load(Ordering::Relaxed) >= GIVE_UP_AFTER;
    read > 0 && !gave_up(&pass.failed_pages) && !gave_up(&pass.failed_feeds)
}

/// YouTube answered that there is no such page (a closed channel): it says nothing about the others.
fn no_such_page(error: &innertube::Error) -> bool {
    let status = match error {
        innertube::Error::Http(e) => e.status().map(|s| s.as_u16()),
        _ => None,
    };
    matches!(status, Some(400 | 404 | 410))
}

/// Answers how many releases are new.
async fn read_one(
    it: &InnerTube,
    client: &YouTubeClient,
    db: &Db,
    who: &Followed,
    days: &HashMap<String, i64>,
    pass: &Pass,
) -> usize {
    let page = match page(it, client, &who.id).await {
        Ok(page) => page,
        Err(e) => {
            if !no_such_page(&e) {
                pass.failed_pages.fetch_add(1, Ordering::Relaxed);
            }
            db.radar_page_read(&who.id, false, now_secs());
            return 0;
        }
    };
    pass.failed_pages.store(0, Ordering::Relaxed);
    pass.read.fetch_add(1, Ordering::Relaxed);

    let today = day(&db.local_now().0).unwrap_or(0);
    let oldest = today - MAX_AGE_DAYS;
    let first_year = date_of(oldest)[..4].parse().unwrap_or(0);
    let mut whole = true;
    let mut lists: Vec<Vec<ReleaseCard>> = Vec::new();
    for shelf in page.shelves {
        if let Some((id, params)) = full_list(&shelf, first_year) {
            match it.release_list(client, id, params.as_deref()).await {
                Ok(all) => lists.push(all),
                Err(_) => whole = false,
            }
        }
        lists.push(shelf.cards);
    }

    let held = kept_of(db, who);
    let dated: HashSet<&str> =
        held.iter().filter(|r| r.date.is_some()).filter_map(|r| r.album_id.as_deref()).collect();
    let mut found: Vec<(bool, Release)> = Vec::new();
    let mut learned: Vec<(String, i64)> = Vec::new();
    let mut looked: HashSet<String> = HashSet::new();
    for list in lists {
        let mut older = 0;
        for card in list.into_iter().filter(|c| c.year >= first_year) {
            let album = card.item.id.clone();
            let known = days.get(&album).copied();
            let is_kept = known.is_some_and(|d| {
                let (id, date) =
                    (format!("{}|{}", who.id, title_key(&card.item.title)), date_of(d));
                held.iter().any(|r| r.id == id && r.date.as_ref() == Some(&date))
            });
            if known.is_some_and(|d| d < oldest)
                || dated.contains(album.as_str())
                || is_kept
                || (known.is_none() && older >= OLDER_IN_A_ROW)
                || !looked.insert(album.clone())
            {
                continue;
            }
            if pass.failed_feeds.load(Ordering::Relaxed) >= GIVE_UP_AFTER {
                whole = false;
                break;
            }
            let Some(feed) = feed(&card.playlist_id).await else {
                pass.failed_feeds.fetch_add(1, Ordering::Relaxed);
                whole = false;
                continue;
            };
            pass.failed_feeds.store(0, Ordering::Relaxed);
            let songs = published(&feed);
            // Its newest song's day, as an album can hold singles published before.
            let out = songs.iter().filter_map(|m| db.local_date(m)).filter_map(|d| day(&d)).max();
            let Some(out) = out.filter(|d| *d <= today) else { continue };
            learned.push((album.clone(), out));
            if out < oldest {
                older += 1;
                continue;
            }
            older = 0;
            found.push((
                card.item.explicit,
                Release {
                    id: format!("{}|{}", who.id, title_key(&card.item.title)),
                    artist_id: who.id.clone(),
                    artist: who.name.clone(),
                    title: card.item.title,
                    kind: kind(songs.len()),
                    date: Some(date_of(out)),
                    album_id: Some(album),
                    thumbnail: card.item.thumbnail,
                },
            ));
        }
    }
    // The explicit edition first: it stays when the clean one is the same release.
    found.sort_by_key(|(explicit, _)| !explicit);

    // Two reads of one artist can overlap (a pass, and the button just tapped).
    static KEEPING: LazyLock<std::sync::Mutex<()>> = LazyLock::new(Default::default);
    let new = {
        let _one = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
        let held = kept_of(db, who);
        let new = rows(&held, found.into_iter().map(|(_, r)| r).collect());
        if whole {
            let mut gone = superseded(&held, &learned, today);
            gone.retain(|id| !new.iter().any(|r| r.id == *id));
            db.drop_radar(&gone);
        }
        db.add_radar(&new, now_secs());
        db.save_radar_days(&learned);
        db.radar_page_read(&who.id, whole, now_secs());
        if let Some(channel) = &page.channel {
            db.set_radar_channel(&who.id, channel);
        }
        new.len()
    };
    pass.new.fetch_add(new, Ordering::Relaxed);
    new
}

fn kept_of(db: &Db, who: &Followed) -> Vec<Release> {
    db.radar_releases().into_iter().filter(|r| r.artist_id == who.id).collect()
}

/// One without a single release is asked for once more: YouTube sometimes leaves the rows out.
async fn page(
    it: &InnerTube,
    client: &YouTubeClient,
    channel: &str,
) -> Result<ArtistReleases, innertube::Error> {
    let first = it.artist_releases(client, channel).await?;
    if !first.shelves.is_empty() {
        return Ok(first);
    }
    Ok(it.artist_releases(client, channel).await.unwrap_or(first))
}

/// The feed of an album's playlist. Empty when YouTube has none yet, `None` when it didn't answer.
async fn feed(playlist_id: &str) -> Option<String> {
    let request = crate::http::client()
        .get("https://www.youtube.com/feeds/videos.xml")
        .query(&[("playlist_id", playlist_id)])
        .header("User-Agent", crate::http::WEB_UA)
        .timeout(Duration::from_secs(20));
    let answer = request.send().await.ok()?;
    if answer.status() == reqwest::StatusCode::NOT_FOUND {
        return Some(String::new());
    }
    answer.error_for_status().ok()?.text().await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Live, against a real follow list: `cargo test -p aura-app own_pages_live -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn own_pages_live() {
        let it = InnerTube::new(Default::default(), None).unwrap();
        let clients = Clients::bundled();
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let channels = std::env::var("RADAR_CHANNELS").unwrap_or("UCmS75G-98QihSusY7NfCZtw".into());
        let artists: Vec<Followed> = channels.split(',').map(who).collect();
        assert!(read_pages(&it, &clients, &db, artists.clone(), &|| ()).await);
        let mut kept = db.radar_releases();
        kept.sort_by(|a, b| b.date.cmp(&a.date));
        for r in &kept {
            println!("{} {} {:?} {}", r.date.as_deref().unwrap(), r.artist_id, r.kind, r.title);
        }
        assert_eq!(db.radar_pages().len(), artists.len());
        assert!(read_pages(&it, &clients, &db, artists, &|| ()).await);
        for r in db.radar_releases().iter().filter(|r| !kept.contains(r)) {
            println!("found only the second time: {r:?}");
        }
    }

    fn who(id: &str) -> Followed {
        Followed { id: id.into(), name: "A".into() }
    }

    fn release(title: &str, date: Option<&str>, album: Option<&str>) -> Release {
        Release {
            id: format!("UC1|{}", title_key(title)),
            artist_id: "UC1".into(),
            artist: "A".into(),
            title: title.into(),
            kind: Kind::Single,
            date: date.map(Into::into),
            album_id: album.map(Into::into),
            thumbnail: None,
        }
    }

    #[test]
    fn every_followed_artist_is_due_the_longest_unread_first() {
        let artists: Vec<Followed> = (0..200).map(|i| who(&format!("UC{i}"))).collect();
        assert_eq!(due(artists.clone(), &HashMap::new(), 1_000_000, NEW_ONES).len(), 200);
        let now = 1_000_000;
        let pages = HashMap::from([
            ("UC0".to_owned(), (now - 60, 0)),
            ("UC1".to_owned(), (now - 7 * 3_600, 0)),
            ("UC2".to_owned(), (now - 6 * 3_600, 0)),
            ("UC3".to_owned(), (0, now - 60)),
            ("UC4".to_owned(), (0, now - 3_600)),
        ]);
        let ids = |age| -> Vec<String> {
            due(artists[..5].to_vec(), &pages, now, age).into_iter().map(|a| a.id).collect()
        };
        assert_eq!(ids(PASS_AGE_SECS), ["UC1", "UC2", "UC4"]);
        assert_eq!(ids(NEW_ONES), ["UC4"]);
    }

    #[test]
    fn a_feed_says_when_its_songs_came_out() {
        let feed = "<feed><published>2020-01-01T00:00:00+00:00</published>
            <entry><published>2026-12-29T05:00:00+00:00</published></entry>
            <entry><title>x</title></entry></feed>";
        assert_eq!(published(feed), ["2026-12-29T05:00:00+00:00"]);
        assert!(published("").is_empty());
    }

    #[test]
    fn a_full_list_is_read_only_when_the_row_may_hide_more() {
        let item = |year| ReleaseCard {
            item: innertube::BrowseItem {
                kind: "album",
                id: "MPREb_1".into(),
                title: "X".into(),
                subtitle: None,
                thumbnail: None,
                duration: None,
                album_id: None,
                artist_runs: Vec::new(),
                play_count: None,
                is_video: false,
                is_upload: false,
                explicit: false,
            },
            playlist_id: "OLAK5uy_1".into(),
            year,
        };
        let more = Some(("MPAD".to_owned(), None));
        let some_new = ReleaseShelf { cards: vec![item(2024), item(2026)], more: more.clone() };
        assert!(full_list(&some_new, 2026).is_some());
        let all_old = ReleaseShelf { cards: vec![item(2025), item(2024)], more };
        assert!(full_list(&all_old, 2026).is_none());
    }

    #[test]
    fn every_release_of_an_artist_has_a_row() {
        let held = [
            release("Old", Some("2026-12-01"), Some("MPREb_old")),
            release("Year", None, Some("MPREb_year")),
            release("Song", Some("2026-11-01"), Some("MPREb_single")),
        ];
        let found = vec![
            release("Old", Some("2026-12-01"), Some("MPREb_old")),
            release("Year", Some("2026-12-20"), Some("MPREb_year")),
            release("Song", Some("2026-12-24"), Some("MPREb_album")),
            release("One", Some("2026-12-28"), Some("MPREb_explicit")),
            release("one", Some("2026-12-28"), Some("MPREb_clean")),
            release("Two", Some("2026-12-29"), Some("MPREb_two")),
        ];
        let rows = rows(&held, found);
        let of = |r: &Release| (r.id.clone(), r.album_id.clone().unwrap());
        let got: Vec<_> = rows.iter().map(of).collect();
        let want = [
            ("UC1|year", "MPREb_year"),
            ("UC1|song|MPREb_album", "MPREb_album"),
            ("UC1|one", "MPREb_explicit"),
            ("UC1|two", "MPREb_two"),
        ];
        assert_eq!(got, want.map(|(a, b)| (a.to_owned(), b.to_owned())));
    }

    #[test]
    fn what_the_page_knows_better_goes_and_the_announced_stays() {
        let held = [
            release("Year", None, Some("MPREb_year")),
            release("Lost", Some("2026-12-20"), None),
            release("Soon", Some("2027-01-15"), None),
            release("Kept", Some("2026-12-20"), Some("MPREb_kept")),
        ];
        let today = day("2026-12-29").unwrap();
        assert_eq!(superseded(&held, &[], today), ["UC1|lost"]);
        let learned = [("MPREb_year".to_owned(), today)];
        assert_eq!(superseded(&held, &learned, today), ["UC1|year", "UC1|lost"]);
    }
}
