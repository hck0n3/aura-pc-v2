//! The release radar: what the artists the user follows have put out in the last two months, and
//! what they have announced. What is out comes from each artist's own YouTube Music page
//! (own_pages.rs); what is announced comes from iTunes, where an artist counts as the same one only
//! if two of their titles match.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use innertube::{BrowseItem, SongItem};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use super::own_pages;
use crate::db::{now_secs, Db};
use crate::state::AppState;
use crate::taste;

/// How long a release counts as new.
pub const MAX_AGE_DAYS: i64 = 60;
/// Late news is still news for this long; past it, no notice.
const FRESH_DAYS: i64 = 14;
/// Titles an iTunes artist has to share with the YouTube one to be taken for them.
const PROOF: usize = 2;
/// Apart enough to stay under iTunes' limit of some twenty requests a minute.
const ITUNES_GAP: Duration = Duration::from_millis(3_200);
const YOUTUBE_GAP: Duration = Duration::from_millis(700);
const LOOKUP_BATCH: usize = 10;
/// An artist iTunes doesn't have is looked for again after this.
const IDENTITY_RETRY_SECS: i64 = 30 * 86_400;
/// The account is asked who it subscribes to this often while the page is not opened.
const SUBSCRIPTIONS_SECS: i64 = 6 * 3_600;
/// iTunes, one slow request after another, is asked for what is announced this often.
const ANNOUNCED_SECS: i64 = 12 * 3_600;
/// This many artists in a row it doesn't answer for: the rest wait for the next time.
const GIVE_UP_AFTER: u32 = 5;
/// No notice before nine or after ten at night.
const NOTICE_HOURS: std::ops::Range<i64> = 9..22;

const FOLLOWED: &str = "radar_followed";
const LAST_RUN: &str = "radar_last_read";
const LAST_SUBSCRIPTIONS: &str = "radar_last_subscriptions";
const LAST_ANNOUNCED: &str = "radar_last_announced";
const LAST_NOTICE: &str = "radar_last_notice";
/// The setting that turns the notices off.
const NOTICES: &str = "radar_notifications";

static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static ASKING_ITUNES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static JUST_FOLLOWED: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Changing the list of the followed: read, change, write.
static FOLLOWING: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Followed {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Single,
    Ep,
    Album,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    /// Artist and title, so the same release found twice is one row.
    pub id: String,
    pub artist_id: String,
    pub artist: String,
    pub title: String,
    pub kind: Kind,
    /// `YYYY-MM-DD`. Absent when only the year is known.
    pub date: Option<String>,
    /// YouTube's page for it. Absent until it is out there.
    pub album_id: Option<String>,
    pub thumbnail: Option<String>,
}

/// What the page draws.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Radar {
    pub out: Vec<Release>,
    pub upcoming: Vec<Release>,
    /// Artists the radar looks at. 0: the user follows nobody yet.
    pub following: usize,
    pub refreshing: bool,
    pub updated_at: Option<i64>,
}

// --- the pure part ---------------------------------------------------------------------------

/// Days since 1970-01-01 of a `YYYY-MM-DD`.
pub fn day(date: &str) -> Option<i64> {
    let mut parts = date.get(..10)?.split('-').map(|p| p.parse::<i64>());
    let (y, m, d) = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let day_of_year = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

/// The `YYYY-MM-DD` of [`day`].
pub fn date_of(day: i64) -> String {
    let z = day + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// iTunes writes the format into the title: "X - Single", "X - EP".
fn split_kind(title: &str, tracks: i64) -> (&str, Kind) {
    if let Some(t) = title.strip_suffix(" - Single") {
        return (t, Kind::Single);
    }
    if let Some(t) = title.strip_suffix(" - EP") {
        return (t, Kind::Ep);
    }
    (title, if tracks <= 3 { Kind::Single } else { Kind::Album })
}

pub fn title_key(title: &str) -> String {
    aura_reco::no_repeat_key::normalize_title(split_kind(title, 0).0)
}

fn artist_key(name: &str) -> String {
    aura_reco::no_repeat_key::normalize_artist(name)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItunesAlbum {
    artist_id: i64,
    #[serde(default)]
    artist_name: String,
    #[serde(default)]
    collection_name: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    track_count: i64,
    #[serde(default)]
    artwork_url100: Option<String>,
}

#[derive(Deserialize)]
struct ItunesPage {
    results: Vec<ItunesAlbum>,
}

/// The iTunes artist of this name who shares enough titles with the YouTube one.
fn identify(name: &str, titles: &HashSet<String>, albums: &[ItunesAlbum]) -> Option<i64> {
    let mut shared: HashMap<i64, HashSet<String>> = HashMap::new();
    for album in albums.iter().filter(|a| artist_key(&a.artist_name) == artist_key(name)) {
        let key = album.collection_name.as_deref().map(title_key).unwrap_or_default();
        let known = shared.entry(album.artist_id).or_default();
        if titles.contains(&key) {
            known.insert(key);
        }
    }
    let alone = shared.len() == 1;
    // With hardly anything out, one title and the only artist of that name is all there can be.
    let needed = if alone && titles.len() < PROOF { 1 } else { PROOF };
    shared
        .into_iter()
        .map(|(id, titles)| (titles.len(), id))
        .filter(|(n, _)| *n >= needed)
        .max()
        .map(|(_, id)| id)
}

/// The lookup answers with each artist's row followed by their releases, collaborations included.
fn by_artist(rows: Vec<serde_json::Value>) -> HashMap<i64, Vec<ItunesAlbum>> {
    let mut out: HashMap<i64, Vec<ItunesAlbum>> = HashMap::new();
    let mut of = None;
    for row in rows {
        if row["wrapperType"] == "artist" {
            of = row["artistId"].as_i64();
        } else if let (Some(id), Ok(album)) = (of, serde_json::from_value(row)) {
            out.entry(id).or_default().push(album);
        }
    }
    out
}

fn release_of(who: &Followed, album: &ItunesAlbum, today: i64) -> Option<Release> {
    let date = album.release_date.as_deref()?.get(..10)?;
    if today - day(date)? > MAX_AGE_DAYS {
        return None;
    }
    let (title, kind) = split_kind(album.collection_name.as_deref()?, album.track_count);
    Some(Release {
        id: format!("{}|{}", who.id, title_key(title)),
        artist_id: who.id.clone(),
        artist: who.name.clone(),
        title: title.to_owned(),
        kind,
        date: Some(date.to_owned()),
        album_id: None,
        thumbnail: album.artwork_url100.as_ref().map(|u| u.replace("100x100", "600x600")),
    })
}

/// Every release once, the newest first and those of only a year last. An artist followed under two
/// channels has their releases twice.
fn newest_first(mut all: Vec<Release>) -> Vec<Release> {
    all.sort_by(|a, b| b.date.cmp(&a.date));
    let mut albums = HashSet::new();
    all.retain(|r| r.album_id.as_ref().is_none_or(|id| albums.insert(id.clone())));
    all
}

/// "Nuevo de A", "Nuevo de A y B", "Nuevo de A y 3 más".
fn notice_title(names: &[String], spanish: bool) -> Option<String> {
    let (new, and, more) =
        if spanish { ("Nuevo de", "y", "más") } else { ("New from", "and", "more") };
    Some(match names {
        [] => return None,
        [a] => format!("{new} {a}"),
        [a, b] => format!("{new} {a} {and} {b}"),
        [a, rest @ ..] => format!("{new} {a} {and} {} {more}", rest.len()),
    })
}

/// Whose they are, each once.
fn artists_of(news: &[Release]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for release in news {
        if !names.contains(&release.artist) {
            names.push(release.artist.clone());
        }
    }
    names
}

fn worth_a_notice(release: &Release, today: i64) -> bool {
    let age = release.date.as_deref().and_then(day).map(|d| today - d);
    age.is_some_and(|a| (0..=FRESH_DAYS).contains(&a))
}

// --- reading -----------------------------------------------------------------------------------

pub fn followed(db: &Db) -> Vec<Followed> {
    db.get_setting(FOLLOWED).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// The release as one of its songs, which is what the list of the hidden knows how to judge.
fn as_song(r: &Release) -> SongItem {
    SongItem {
        artists: r.artist.clone(),
        artist_id: Some(r.artist_id.clone()),
        album_id: r.album_id.clone(),
        ..Default::default()
    }
}

/// How [`Db::radar_seen`] knows a release.
pub fn seen_as(r: &Release) -> &str {
    r.album_id.as_deref().unwrap_or(&r.id)
}

/// How many artists they are: one can be followed by two channels.
fn following(ids: &HashSet<String>, channels: &HashMap<String, String>) -> usize {
    ids.iter().map(|id| channels.get(id).unwrap_or(id)).collect::<HashSet<_>>().len()
}

/// Whether a song of the release was heard.
fn played(db: &Db) -> impl Fn(&Release) -> bool {
    let albums = db.played_albums(now_secs() - (MAX_AGE_DAYS + 30) * 86_400);
    move |r| r.album_id.as_ref().is_some_and(|id| albums.contains(id))
}

pub fn read(db: &Db) -> Radar {
    let today = day(&db.local_now().0).unwrap_or(0);
    let follows: HashSet<String> = followed(db).into_iter().map(|f| f.id).collect();
    let played = played(db);
    let seen = db.radar_seen();
    let mut all: Vec<Release> = db.radar_releases();
    // One heard before the page ever showed it is still news there.
    all.retain(|r| follows.contains(&r.artist_id) && !(seen.contains(seen_as(r)) && played(r)));
    let hidden = crate::taste::hidden_from_home(db);
    all.retain(|r| !hidden.leaves_out(&as_song(r)));
    let days = |r: &Release| r.date.as_deref().and_then(day);
    all.retain(|r| days(r).is_none_or(|d| today - d <= MAX_AGE_DAYS));
    let (mut upcoming, out): (Vec<_>, Vec<_>) =
        all.into_iter().partition(|r| days(r).is_some_and(|d| d > today));
    upcoming.sort_by(|a, b| a.date.cmp(&b.date));
    Radar {
        out: newest_first(out),
        upcoming,
        following: following(&follows, &db.radar_channels()),
        refreshing: RUNNING.try_lock().is_err(),
        updated_at: db.get_setting(LAST_RUN).and_then(|s| s.parse().ok()),
    }
}

async fn itunes<T: serde::de::DeserializeOwned>(path: &str, query: &[(&str, &str)]) -> Option<T> {
    let url = format!("https://itunes.apple.com/{path}");
    let request = crate::http::client()
        .get(url)
        .query(query)
        .header("User-Agent", crate::http::WEB_UA)
        .timeout(Duration::from_secs(20));
    let answer = request.send().await.ok()?.error_for_status().ok()?;
    let out = serde_json::from_str(&answer.text().await.ok()?).ok();
    tokio::time::sleep(ITUNES_GAP).await;
    out
}

/// Everything the artist has on YouTube Music's own page: albums, singles and EPs.
async fn on_youtube(state: &AppState, id: &str) -> Vec<BrowseItem> {
    let Some(client) = state.clients.get(innertube::METADATA_CLIENT) else { return Vec::new() };
    let page = state.it.artist(client, id).await;
    tokio::time::sleep(YOUTUBE_GAP).await;
    let sections = page.map(|p| p.sections).unwrap_or_default();
    sections.into_iter().flat_map(|s| s.items).filter(|i| i.kind == "album").collect()
}

/// Which iTunes artist each followed one is, asking only for those not known yet.
async fn identities(state: &AppState, artists: &[Followed]) -> HashMap<i64, Followed> {
    let mut out = HashMap::new();
    let mut silent = 0;
    for who in artists {
        let known = state.db.radar_identity(&who.id);
        let itunes_id = match known {
            Some((Some(id), _)) => Some(id),
            Some((None, at)) if now_secs() - at < IDENTITY_RETRY_SECS => None,
            _ if silent >= GIVE_UP_AFTER => None,
            _ => {
                let titles: HashSet<String> = on_youtube(state, &who.id)
                    .await
                    .iter()
                    .map(|i| title_key(&i.title))
                    .filter(|t| !t.is_empty())
                    .collect();
                let query = [
                    ("term", who.name.as_str()),
                    ("entity", "album"),
                    ("attribute", "artistTerm"),
                    ("limit", "200"),
                ];
                let page: Option<ItunesPage> = itunes("search", &query).await;
                // No answer is not an answer: ask again on the next pass.
                silent = if page.is_some() { 0 } else { silent + 1 };
                let Some(page) = page.filter(|_| !titles.is_empty()) else { continue };
                let id = identify(&who.name, &titles, &page.results);
                state.db.set_radar_identity(&who.id, id, now_secs());
                id
            }
        };
        if let Some(id) = itunes_id {
            out.insert(id, who.clone());
        }
    }
    out
}

/// Read the page of every followed artist not read in `min_age` seconds. The rows found stay until
/// they are old, or seen and played.
pub async fn refresh(state: &Arc<AppState>, min_age: i64) {
    let Ok(_one) = RUNNING.try_lock() else { return };
    let due = own_pages::due_now(&state.db, followed(&state.db), min_age);
    if due.is_empty() {
        return;
    }
    let _ = state.app.emit("radar-changed", ());
    if own_pages::read(state, due).await {
        state.db.save_radar(&[], now_secs(), now_secs() - (MAX_AGE_DAYS + 5) * 86_400);
        state.db.set_setting(LAST_RUN, &now_secs().to_string());
    }
}

fn is_time(db: &Db, last: &str, every: i64) -> bool {
    let last = db.get_setting(last).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    now_secs() - last >= every
}

/// Ask iTunes what the followed artists have announced, when it is time.
pub async fn look_for_announced(state: &Arc<AppState>) {
    let Ok(_one) = ASKING_ITUNES.try_lock() else { return };
    if !is_time(&state.db, LAST_ANNOUNCED, ANNOUNCED_SECS) {
        return;
    }
    let known = identities(state, &followed(&state.db)).await;
    let today = day(&state.db.local_now().0).unwrap_or(0);
    let ids: Vec<String> = known.keys().map(i64::to_string).collect();
    let mut found: Vec<Release> = Vec::new();
    let mut answered = ids.is_empty();
    for batch in ids.chunks(LOOKUP_BATCH) {
        let ids = batch.join(",");
        let query = [("id", ids.as_str()), ("entity", "album"), ("limit", "8"), ("sort", "recent")];
        let Some(page) = itunes::<serde_json::Value>("lookup", &query).await else { continue };
        answered = true;
        let rows = page["results"].as_array().cloned().unwrap_or_default();
        for (id, albums) in by_artist(rows) {
            let Some(who) = known.get(&id) else { continue };
            found.extend(albums.iter().filter_map(|a| release_of(who, a, today)));
        }
    }
    if !answered {
        return; // offline or turned away: keep what there is and try on the next pass
    }
    announced(&mut found, &state.db.radar_releases(), today);
    state.db.add_radar(&found, now_secs());
    state.db.set_setting(LAST_ANNOUNCED, &now_secs().to_string());
    tracing::info!(artists = known.len(), releases = found.len(), "release radar: announced");
    let _ = state.app.emit("radar-changed", ());
}

/// Leave only what is not out yet. One with the title of a release that is (its first single) goes
/// beside it.
fn announced(found: &mut Vec<Release>, kept: &[Release], today: i64) {
    found.retain(|r| r.date.as_deref().and_then(day).is_some_and(|d| d > today));
    for release in found {
        if kept.iter().any(|k| k.id == release.id && k.album_id.is_some()) {
            release.id.push_str("|next");
        }
    }
}

/// The artists the account subscribes to, with what was tapped lately put right.
pub async fn subscriptions(state: &AppState) -> Result<Vec<Followed>, String> {
    let client = state.clients.get(innertube::METADATA_CLIENT).ok_or("no metadata client")?;
    let cards = state.it.library_subscriptions(client).await.map_err(|e| e.to_string())?;
    let mut artists = cards.into_iter().map(|a| (a.id, a.title)).collect();
    taste::with_recent_follows(&state.db, &mut artists);
    Ok(artists.into_iter().map(|(id, name)| Followed { id, name }).collect())
}

/// An artist followed just now, here or on another device: their releases don't wait for a pass.
pub fn follow_tapped(app: &AppHandle, channel: &str, name: &str, on: bool) {
    let Some(state) = app.try_state::<Arc<AppState>>() else { return };
    let state = state.inner().clone();
    if !channel.starts_with("UC") {
        return;
    }
    follow_one(&state.db, channel, name, on);
    let _ = state.app.emit("radar-changed", ());
    if on {
        state.db.forget_radar_page(channel);
        let who = Followed { id: channel.to_owned(), name: name.to_owned() };
        tauri::async_runtime::spawn(async move {
            // Another device can bring hundreds at once.
            let _one = JUST_FOLLOWED.lock().await;
            let due = own_pages::due_now(&state.db, vec![who], own_pages::NEW_ONES);
            own_pages::read(&state, due).await;
        });
    }
}

/// Answers whether the list changed.
fn follow_one(db: &Db, channel: &str, name: &str, on: bool) -> bool {
    let _one = FOLLOWING.lock().unwrap_or_else(|e| e.into_inner());
    let mut artists = followed(db);
    let before = artists.len();
    let channels = db.radar_channels();
    let theirs =
        |a: &Followed| a.id == channel || channels.get(&a.id).is_some_and(|c| c == channel);
    if !on {
        artists.retain(|a| !theirs(a));
    } else if !artists.iter().any(theirs) {
        artists.push(Followed { id: channel.to_owned(), name: name.to_owned() });
    }
    if artists.len() != before {
        db.set_setting(FOLLOWED, &serde_json::to_string(&artists).unwrap_or_default());
    }
    artists.len() != before
}

/// Keep who is followed. Answers whether it is not the same as before.
pub fn follow(db: &Db, artists: &[Followed]) -> bool {
    let _one = FOLLOWING.lock().unwrap_or_else(|e| e.into_inner());
    if followed(db) == artists {
        return false;
    }
    db.set_setting(FOLLOWED, &serde_json::to_string(artists).unwrap_or_default());
    true
}

/// One notice a day at most, in daytime, for what came out in the last two weeks.
fn announce(state: &AppState) {
    let db = &state.db;
    let (date, hour) = db.local_now();
    let Some(today) = day(&date) else { return };
    if db.get_setting(NOTICES).as_deref() == Some("false")
        || !NOTICE_HOURS.contains(&hour)
        || db.get_setting(LAST_NOTICE).as_deref() == Some(date.as_str())
    {
        return;
    }
    let told = db.radar_announced();
    let mut news = read(db).out;
    let played = played(db);
    news.retain(|r| !told.contains(&r.id) && worth_a_notice(r, today) && !played(r));
    let names = artists_of(&news);
    let spanish = db.get_setting("locale").is_some_and(|l| l.starts_with("es"));
    let Some(title) = notice_title(&names, spanish) else { return };
    let body = news.iter().take(3).map(|r| r.title.as_str()).collect::<Vec<_>>().join(" · ");
    crate::notify::track_changed(&state.app, &title, &body, true);
    db.mark_radar_announced(&news.iter().map(|r| r.id.as_str()).collect::<Vec<_>>());
    db.set_setting(LAST_NOTICE, &date);
}

/// Read each page a few times a day while the app is open, tray included, and tell the user what came out.
pub async fn watch(state: Arc<AppState>) {
    tokio::time::sleep(Duration::from_secs(90)).await;
    loop {
        if state.it.is_logged_in() && is_time(&state.db, LAST_SUBSCRIPTIONS, SUBSCRIPTIONS_SECS) {
            // Followed since with YouTube Music itself. Nobody is taken off here: only the page knows
            // who is saved on this computer.
            if let Ok(artists) = subscriptions(&state).await {
                for artist in artists {
                    follow_one(&state.db, &artist.id, &artist.name, true);
                }
                state.db.set_setting(LAST_SUBSCRIPTIONS, &now_secs().to_string());
            }
        }
        refresh(&state, own_pages::PASS_AGE_SECS).await;
        let _ = state.app.emit("radar-changed", ());
        announce(&state);
        look_for_announced(&state).await;
        tokio::time::sleep(Duration::from_secs(20 * 60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who() -> Followed {
        Followed { id: "UC1".into(), name: "KAROL G".into() }
    }

    fn album(id: i64, name: &str, title: &str, date: &str) -> ItunesAlbum {
        ItunesAlbum {
            artist_id: id,
            artist_name: name.into(),
            collection_name: Some(title.into()),
            release_date: Some(format!("{date}T07:00:00Z")),
            track_count: 10,
            artwork_url100: None,
        }
    }

    #[test]
    fn dates_count_days() {
        assert_eq!(day("1970-01-01"), Some(0));
        assert_eq!(day("2000-03-01"), Some(11_017));
        assert_eq!(day("2026-12-24").unwrap() - day("2026-02-28").unwrap(), 299);
        assert_eq!(day("2026"), None);
        for date in ["1970-01-01", "2024-02-29", "2026-12-29", "2027-01-01"] {
            assert_eq!(date_of(day(date).unwrap()), date);
        }
        assert_eq!(day("2026-13-01"), None);
    }

    #[test]
    fn a_namesake_is_not_the_artist() {
        let titles = HashSet::from([title_key("Ocean"), title_key("Tropicoqueta")]);
        let real = [
            album(1, "Karol G", "OCEAN", "2019-05-03"),
            album(1, "Karol G", "Tropicoqueta", "2025-06-20"),
            album(2, "KAROL G", "Ocean - Single", "2020-01-01"),
        ];
        assert_eq!(identify("KAROL G", &titles, &real), Some(1));
        assert_eq!(identify("KAROL G", &titles, &real[2..]), None);
    }

    #[test]
    fn releases_keep_two_months_and_the_announced_ones() {
        let today = day("2026-12-24").unwrap();
        let of =
            |date: &str| release_of(&who(), &album(1, "Karol G", "BbY WOW - Single", date), today);
        assert_eq!(of("2026-08-05"), None);
        let new = of("2026-12-03").unwrap();
        assert_eq!((new.title.as_str(), new.kind), ("BbY WOW", Kind::Single));
        assert!(worth_a_notice(&of("2026-12-20").unwrap(), today));
        assert!(!worth_a_notice(&new, today), "three weeks late is no news");
        assert!(!worth_a_notice(&of("2027-01-15").unwrap(), today), "not out yet");
    }

    fn out(title: &str, date: &str, album: Option<&str>) -> Release {
        let row = &super::tests::album(1, "Karol G", title, date);
        let row = release_of(&who(), row, day("2026-12-24").unwrap()).unwrap();
        Release { album_id: album.map(str::to_owned), ..row }
    }

    #[test]
    fn an_artist_shows_everything_that_came_out_once() {
        let shown = newest_first(vec![
            out("Old", "2026-11-01", Some("MPREb_1")),
            out("New", "2026-12-03", Some("MPREb_2")),
            out("New", "2026-12-03", Some("MPREb_2")),
        ]);
        let titles: Vec<&str> = shown.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["New", "Old"]);
        assert_eq!(artists_of(&shown), ["KAROL G"]);
    }

    #[test]
    fn itunes_only_says_what_is_not_out_yet() {
        let today = day("2026-12-24").unwrap();
        let mut found = vec![
            out("Out", "2026-12-20", None),
            out("Soon", "2027-01-15", None),
            out("Song", "2027-01-20", None),
        ];
        announced(&mut found, &[out("Song", "2026-12-01", Some("MPREb_1"))], today);
        let ids: Vec<&str> = found.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["UC1|soon", "UC1|song|next"]);
    }

    #[test]
    fn a_release_stays_until_it_was_shown_and_played() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let today = db.local_now().0;
        let old = date_of(day(&today).unwrap() - MAX_AGE_DAYS - 1);
        let new = Release { date: Some(today), ..out("New", "2026-12-20", Some("MPREb_1")) };
        let past = Release { date: Some(old), ..out("Past", "2026-12-20", Some("MPREb_2")) };
        db.add_radar(&[new.clone(), past], now_secs());
        assert!(read(&db).out.is_empty(), "nobody is followed");
        assert!(follow_one(&db, "UC1", "KAROL G", true));
        assert!(!follow_one(&db, "UC1", "KAROL G", true));
        assert_eq!(read(&db).out, [new.clone()]);
        let song = SongItem {
            video_id: "abcdefghijk".into(),
            album_id: Some("MPREb_1".into()),
            ..Default::default()
        };
        db.record_listen("abcdefghijk", &serde_json::to_string(&song).unwrap(), now_secs(), 200);
        assert_eq!(read(&db).out.len(), 1, "never shown");
        db.mark_radar_seen([seen_as(&new)].into_iter());
        assert!(read(&db).out.is_empty());
        assert!(follow_one(&db, "UC1", "", false));
        assert!(followed(&db).is_empty());
    }

    #[test]
    fn the_lookup_belongs_to_the_artist_above_it() {
        let rows = serde_json::json!([
            {"wrapperType": "artist", "artistId": 1, "artistName": "KAROL G"},
            {"wrapperType": "collection", "artistId": 9, "artistName": "John", "collectionName": "X"},
            {"wrapperType": "artist", "artistId": 2, "artistName": "Bad Bunny"},
            {"wrapperType": "collection", "artistId": 2, "artistName": "Bad Bunny", "collectionName": "Y"}
        ]);
        let grouped = by_artist(rows.as_array().unwrap().clone());
        assert_eq!(grouped[&1][0].collection_name.as_deref(), Some("X"));
        assert_eq!(grouped[&2].len(), 1);
    }

    #[test]
    fn the_notice_names_who_it_is_from() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(notice_title(&[], true), None);
        assert_eq!(notice_title(&names(&["A"]), true).unwrap(), "Nuevo de A");
        assert_eq!(notice_title(&names(&["A", "B"]), true).unwrap(), "Nuevo de A y B");
        assert_eq!(notice_title(&names(&["A", "B", "C"]), false).unwrap(), "New from A and 2 more");
    }

    /// Live: `cargo test -p aura-app radar_live -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn radar_live() {
        let query = [
            ("id", "290814601,1126808565"),
            ("entity", "album"),
            ("limit", "8"),
            ("sort", "recent"),
        ];
        let page: serde_json::Value = itunes("lookup", &query).await.expect("iTunes answered");
        let grouped = by_artist(page["results"].as_array().unwrap().clone());
        assert!(grouped[&290814601].iter().any(|a| a.release_date.is_some()));
    }
}
