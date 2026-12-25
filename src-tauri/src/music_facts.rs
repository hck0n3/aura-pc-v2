//! What is known about artists and songs beyond YouTube: genre, style, language, faith and who is
//! related to whom. Read from the engine's memories, filled from iTunes, Deezer, MusicBrainz and
//! ListenBrainz. The host side of Android's `GenreCache`, `DeezerRelated`, `ListenBrainzSimilar`,
//! `ListenBrainzTracks` and `ArtistStyleMemory`. The answers are parsed in [`aura_reco::artist_sources`].

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use aura_reco::artist_faith::Sources;
use aura_reco::artist_sources::{self as sources, Track};
use aura_reco::aura_candidates::Budget;
use aura_reco::genre_lane::{is_christian_genre, Genres};
use aura_reco::types::{key, Prefs};
use aura_reco::{artist_language_memory, artist_style_memory, genre_lane, seed_artist_study};
use tokio::time::Instant;

use crate::db::Db;

const GENRES: &str = "artist_genres";
const RECORD_GENRES: &str = "artist_itunes_record_genre";
const ITUNES_IDS: &str = "artist_itunes_id";
const STYLES: &str = "artist_style_memory";
const LANGUAGES: &str = "artist_language_memory";
const DEEZER: &str = "deezer_related";
const SIMILAR: &str = "listenbrainz_similar";
const MB_STYLES: &str = "musicbrainz_artist_style";
const MB_FAITH: &str = "musicbrainz_artist_faith";
const SIMILAR_TRACKS: &str = "listenbrainz_similar_tracks";
const USER_FAITH: &str = "user_artist_faith";
const STUDY: &str = "seed_artist_study";

const MAX_GENRE_BATCH: usize = 15;
const MAX_RELATED_BATCH: usize = 5;
/// iTunes lookups a minute kept for questions the queue cannot do without.
const RESERVED_LOOKUPS: usize = 4;
const MAX_FAILURES_IN_A_ROW: usize = 3;
const RELATED_RETRY: Duration = Duration::from_secs(5 * 60);
const MUSICBRAINZ_GAP: Duration = Duration::from_millis(1_100);
const STORED_ANCHORS: usize = 200;
const UA: &str = "AuraPC/1.5 (music player)";

/// Who did not answer, and what is being asked now, so no request is made twice.
struct Asked {
    genres_failed: HashSet<String>,
    records_failed: HashSet<String>,
    deezer_failed: HashMap<String, Instant>,
    similar_failed: HashMap<String, Instant>,
    asking: HashSet<(&'static str, String)>,
    itunes: Budget,
    itunes_reserved: Budget,
}

static ASKED: LazyLock<Mutex<Asked>> = LazyLock::new(|| {
    Mutex::new(Asked {
        genres_failed: HashSet::new(),
        records_failed: HashSet::new(),
        deezer_failed: HashMap::new(),
        similar_failed: HashMap::new(),
        asking: HashSet::new(),
        itunes: Budget::new(MAX_GENRE_BATCH, 60_000),
        itunes_reserved: Budget::new(RESERVED_LOOKUPS, 60_000),
    })
});

fn asked() -> MutexGuard<'static, Asked> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Marks names as being asked about until dropped.
struct Asking(&'static str, Vec<String>);

impl Asking {
    fn about(source: &'static str, names: Vec<String>) -> Self {
        let mut asked = asked();
        Self(source, names.into_iter().filter(|n| asked.asking.insert((source, key(n)))).collect())
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        let mut asked = asked();
        for name in &self.1 {
            asked.asking.remove(&(self.0, key(name)));
        }
    }
}

fn recently(failed: &HashMap<String, Instant>, name: &str) -> bool {
    failed.get(name).is_some_and(|at| at.elapsed() < RELATED_RETRY)
}

/// Room for one more question to iTunes this minute.
pub fn may_ask_itunes() -> bool {
    asked().itunes.try_take(now_ms())
}

pub(crate) async fn get(url: &str, params: &[(&str, &str)]) -> Option<String> {
    let request = crate::http::client().get(url).query(params).header("User-Agent", UA);
    let answer = request.timeout(Duration::from_secs(20)).send().await.ok()?;
    answer.error_for_status().ok()?.text().await.ok()
}

/// The names worth asking about, once each.
fn unknown(names: &[String], is_known: impl Fn(&str) -> bool) -> Vec<String> {
    let mut seen = HashSet::new();
    let clean = names.iter().map(|n| n.trim()).filter(|n| !n.is_empty());
    clean.filter(|n| !is_known(&key(n)) && seen.insert(key(n))).map(str::to_owned).collect()
}

fn filled(rows: Prefs) -> HashMap<String, String> {
    rows.into_iter().filter(|(_, v)| !v.trim().is_empty()).collect()
}

// --- genre (iTunes) ------------------------------------------------------------------------

pub fn genres(db: &Db) -> Genres {
    filled(db.reco(GENRES))
}

/// Those iTunes was never asked about, or did not answer for in this run.
pub fn without_genre(db: &Db, names: &[String]) -> Vec<String> {
    let rows = db.reco(GENRES);
    let asked = asked();
    unknown(names, |k| rows.contains_key(k) || asked.genres_failed.contains(k))
}

pub async fn enrich_genres(db: &Db, names: &[String]) {
    enrich(db, names, false).await;
}

/// [`enrich_genres`] with the lookups kept aside for what cannot wait.
pub async fn enrich_genres_reserved(db: &Db, names: &[String]) {
    enrich(db, names, true).await;
}

async fn enrich(db: &Db, names: &[String], reserved: bool) {
    let mut pending = without_genre(db, names);
    pending.truncate(MAX_GENRE_BATCH);
    let mut failures = 0;
    for four in pending.chunks(4) {
        if failures >= MAX_FAILURES_IN_A_ROW {
            break;
        }
        let lookups = four.iter().map(|name| async move {
            {
                let mut asked = asked();
                let now = now_ms();
                if !(reserved && asked.itunes_reserved.try_take(now)) && !asked.itunes.try_take(now)
                {
                    return None;
                }
            }
            Some((
                key(name),
                itunes_albums_answer(name, "10")
                    .await
                    .and_then(|b| sources::itunes_artist(&b, name)),
            ))
        });
        for (name, answer) in futures_util::future::join_all(lookups).await.into_iter().flatten() {
            let Some(answer) = answer else {
                asked().genres_failed.insert(name);
                failures += 1;
                continue;
            };
            failures = 0;
            if let Some(id) = answer.id {
                db.reco_put(ITUNES_IDS, &[(name.clone(), id)]);
            }
            db.reco_put(GENRES, &[(name, answer.genre)]);
        }
    }
    enrich_records(db, names, MAX_GENRE_BATCH - pending.len()).await;
}

async fn itunes_albums_answer(artist: &str, limit: &str) -> Option<String> {
    let params = [
        ("term", artist),
        ("entity", "album"),
        ("attribute", "artistTerm"),
        ("limit", limit),
        ("country", "us"),
    ];
    get("https://itunes.apple.com/search", &params).await
}

/// The artist's albums with their genre and date, for a singer who may have changed.
pub async fn albums_of(artist: &str) -> Vec<aura_reco::seed_song_faith::Album> {
    let body = itunes_albums_answer(artist, "200").await;
    body.and_then(|b| sources::itunes_albums(&b, artist)).unwrap_or_default()
}

/// A second look at the ones iTunes calls Christian: what their own record says.
async fn enrich_records(db: &Db, names: &[String], room: usize) {
    let (albums, records, ids) = (db.reco(GENRES), db.reco(RECORD_GENRES), db.reco(ITUNES_IDS));
    let failed = asked().records_failed.clone();
    let pending = unknown(names, |k| {
        records.contains_key(k)
            || failed.contains(k)
            || !albums.get(k).is_some_and(|g| is_christian_genre(g))
    });
    let mut failures = 0;
    let with_id = pending.iter().filter_map(|n| Some((key(n), ids.get(&key(n))?)));
    for (name, id) in with_id.take(room) {
        if failures >= MAX_FAILURES_IN_A_ROW || !asked().itunes.try_take(now_ms()) {
            return;
        }
        let body = get("https://itunes.apple.com/lookup", &[("id", id), ("country", "us")]).await;
        match body.and_then(|b| sources::itunes_record_genre(&b, id)) {
            Some(genre) => {
                failures = 0;
                db.reco_put(RECORD_GENRES, &[(name, genre)]);
            }
            None => {
                failures += 1;
                asked().records_failed.insert(name);
            }
        }
    }
}

// --- style and language ---------------------------------------------------------------------

pub fn artist_styles(db: &Db) -> artist_style_memory::Memory {
    let rows = db.reco(STYLES);
    rows.into_iter().map(|(k, v)| (k, artist_style_memory::decode(&v))).collect()
}

/// `evidence[i]` is the text that proves observation `i`.
pub fn learn_styles(db: &Db, observations: &[(String, String)], evidence: &[Option<String>]) {
    if observations.is_empty() {
        return;
    }
    db.reco_edit(STYLES, |rows| {
        let known = rows.clone().into_iter().collect();
        rows.extend(artist_style_memory::learn(&known, observations, evidence));
    });
}

pub fn artist_languages(db: &Db) -> artist_language_memory::Memory {
    let rows = db.reco(LANGUAGES);
    rows.into_iter().map(|(k, v)| (k, artist_language_memory::decode(&v))).collect()
}

pub fn learn_languages(db: &Db, observations: &[(String, String)]) {
    if observations.is_empty() {
        return;
    }
    db.reco_edit(LANGUAGES, |rows| {
        let known = rows.clone().into_iter().collect();
        rows.extend(artist_language_memory::learn(&known, observations));
    });
}

/// The style MusicBrainz tags each artist with.
pub fn tagged_styles(db: &Db) -> HashMap<String, String> {
    let stored = db.reco(MB_STYLES);
    let weak = stored.values().any(|v| v.starts_with('?'));
    let memory = if weak { artist_styles(db) } else { HashMap::new() };
    let genres = genres(db);
    let trusted = |k: &str, v: &str| {
        let style = sources::trusted_style(k, v, &memory)?;
        (!sources::too_broad_a_tag(style, genre_lane::lookup_genre(&genres, Some(k))))
            .then(|| style.to_owned())
    };
    stored.iter().filter_map(|(k, v)| Some((k.clone(), trusted(k, v)?))).collect()
}

// --- faith ----------------------------------------------------------------------------------

pub fn faith_sources(db: &Db, itunes_albums: &Genres) -> Sources {
    let now = now_ms();
    let study = db.reco(STUDY).into_iter().filter_map(|(k, at)| {
        let (kind, artist) = k.split_once(':')?;
        let christian = match kind {
            "c" => true,
            "s" => false,
            _ => return None,
        };
        let age = now - at.parse::<i64>().ok()?;
        (0..seed_artist_study::FAITH_TTL_MS).contains(&age).then(|| (artist.to_string(), christian))
    });
    let said = |rows: Prefs, yes: &str, no: &str| {
        let answer = |v: String| if v == yes { Some(true) } else { (v == no).then_some(false) };
        rows.into_iter().filter_map(|(k, v)| Some((k, answer(v)?))).collect()
    };
    Sources {
        itunes_albums: itunes_albums.clone(),
        itunes_artist: filled(db.reco(RECORD_GENRES)),
        study: study.collect(),
        music_brainz: said(db.reco(MB_FAITH), "c", "s"),
        user: said(db.reco(USER_FAITH), "true", "false"),
    }
}

/// The listener said whether this artist is Christian. It counts more than any other source.
pub fn record_user_faith(db: &Db, artist: &str, christian: bool) {
    let artist = key(artist);
    if !artist.is_empty() {
        db.reco_put(USER_FAITH, &[(artist, christian.to_string())]);
    }
}

/// Whether this artist's own page was read lately.
pub fn is_studied(db: &Db, browse_id: &str) -> bool {
    let at = db.reco_get(STUDY, &format!("t:{browse_id}")).and_then(|v| v.parse::<i64>().ok());
    at.is_some_and(|at| (0..seed_artist_study::TTL_MS).contains(&(now_ms() - at)))
}

/// Artists whose neighbours were found not to be Christian.
pub fn secular_circle(db: &Db) -> HashSet<String> {
    let now = now_ms();
    let fresh = |at: &str| {
        let at = at.parse::<i64>().ok();
        at.is_some_and(|at| (0..seed_artist_study::FAITH_TTL_MS).contains(&(now - at)))
    };
    let rows = db.reco(STUDY).into_iter();
    rows.filter(|(_, at)| fresh(at))
        .filter_map(|(k, _)| k.strip_prefix("n:").map(str::to_owned))
        .collect()
}

/// Keep what an artist's page said about them.
pub fn record_study(
    db: &Db,
    browse_id: &str,
    artist: &str,
    christian: Option<bool>,
    circle_secular: bool,
) {
    let now = now_ms();
    db.reco_edit(STUDY, |rows| {
        rows.retain(|k, at| {
            let ttl = if k.starts_with("t:") {
                seed_artist_study::TTL_MS
            } else {
                seed_artist_study::FAITH_TTL_MS
            };
            at.parse::<i64>().is_ok_and(|at| (0..ttl).contains(&(now - at)))
        });
        rows.insert(format!("t:{browse_id}"), now.to_string());
        let artist = key(artist);
        if artist.is_empty() {
            return;
        }
        let mut put = |kind: &str, on: bool| {
            let row = format!("{kind}:{artist}");
            if on {
                rows.insert(row, now.to_string());
            } else {
                rows.remove(&row);
            }
        };
        if let Some(christian) = christian {
            put("c", christian);
            put("s", !christian);
        }
        put("n", circle_secular);
    });
}

/// Everything stored about artists, for one batch of songs.
pub fn all(db: &Db, years: HashMap<String, i32>) -> aura_reco::exact_style::Facts {
    let genres = genres(db);
    aura_reco::exact_style::Facts {
        faith: faith_sources(db, &genres),
        genres,
        styles: artist_styles(db),
        languages: artist_languages(db),
        tagged: tagged_styles(db),
        secular_circle: secular_circle(db),
        years,
    }
}

// --- related artists ------------------------------------------------------------------------

/// The artists related to any of these, one list per source, in lower case.
pub fn related_by_source(db: &Db, names: &[String]) -> [HashSet<String>; 2] {
    [DEEZER, SIMILAR].map(|source| {
        let rows = names.iter().filter_map(|n| db.reco_get(source, &key(n)));
        rows.flat_map(|row| row.split('\n').map(key).collect::<Vec<_>>())
            .filter(|r| !r.is_empty())
            .collect()
    })
}

/// Those whose style or faith MusicBrainz was never asked about.
pub fn without_tags(db: &Db, names: &[String]) -> Vec<String> {
    let (styles, faith) = (db.reco(MB_STYLES), db.reco(MB_FAITH));
    unknown(names, |k| styles.contains_key(k) && faith.contains_key(k))
}

/// The artists related to any of these, Deezer's first, in lower case.
pub fn related(db: &Db, names: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for source in [DEEZER, SIMILAR] {
        for row in names.iter().filter_map(|n| db.reco_get(source, &key(n))) {
            out.extend(
                row.split('\n')
                    .filter(|r| !r.trim().is_empty() && seen.insert(r.to_string()))
                    .map(str::to_owned),
            );
        }
    }
    out
}

pub async fn enrich_related(db: &Db, names: &[String]) {
    tokio::join!(enrich_deezer(db, names), enrich_similar(db, names));
}

async fn enrich_deezer(db: &Db, names: &[String]) {
    let known = db.reco(DEEZER);
    let mut pending = {
        let asked = asked();
        unknown(names, |k| known.contains_key(k) || recently(&asked.deezer_failed, k))
    };
    pending.truncate(MAX_RELATED_BATCH);
    let mine = Asking::about(DEEZER, pending);
    for name in &mine.1 {
        let Some(related) = deezer(name).await else {
            asked().deezer_failed.insert(key(name), Instant::now());
            return;
        };
        db.reco_put(DEEZER, &[(key(name), related.join("\n"))]);
    }
}

async fn deezer(artist: &str) -> Option<Vec<String>> {
    let hits =
        get("https://api.deezer.com/search/artist", &[("q", artist), ("limit", "5")]).await?;
    let Some(id) = sources::deezer_artist(&hits, artist)? else { return Some(Vec::new()) };
    let url = format!("https://api.deezer.com/artist/{id}/related");
    sources::deezer_related(&get(&url, &[("limit", "25")]).await?)
}

/// ListenBrainz's similar artists, and MusicBrainz's tags on the way.
async fn enrich_similar(db: &Db, names: &[String]) {
    let (known, styles) = (db.reco(SIMILAR), db.reco(MB_STYLES));
    let mut pending = {
        let asked = asked();
        let is_known = |k: &str| known.contains_key(k) && styles.contains_key(k);
        unknown(names, |k| is_known(k) || recently(&asked.similar_failed, k))
    };
    pending.truncate(MAX_RELATED_BATCH);
    let mine = Asking::about(SIMILAR, pending);
    for name in &mine.1 {
        let related = match musicbrainz(db, name).await {
            None => None,
            Some(None) => Some(Vec::new()),
            Some(Some(id)) => {
                let params = [
                    ("artist_mbids", id.as_str()),
                    ("algorithm", sources::SIMILAR_ARTISTS_ALGORITHM),
                ];
                let body =
                    get("https://labs.api.listenbrainz.org/similar-artists/json", &params).await;
                body.and_then(|b| sources::listenbrainz_artists(&b))
            }
        };
        let Some(related) = related else {
            asked().similar_failed.insert(key(name), Instant::now());
            return;
        };
        db.reco_put(SIMILAR, &[(key(name), related.join("\n"))]);
    }
}

/// Style and faith from MusicBrainz's tags, for the artists that lack either.
pub async fn enrich_tagged_styles(db: &Db, names: &[String], still_wanted: impl Fn() -> bool) {
    let (styles, faith) = (db.reco(MB_STYLES), db.reco(MB_FAITH));
    let mut pending = {
        let asked = asked();
        let is_known = |k: &str| styles.contains_key(k) && faith.contains_key(k);
        unknown(names, |k| is_known(k) || recently(&asked.similar_failed, k))
    };
    pending.sort_by_key(|n| styles.contains_key(&key(n)));
    pending.truncate(MAX_RELATED_BATCH);
    let mine = Asking::about(SIMILAR, pending);
    for name in &mine.1 {
        if !still_wanted() {
            return;
        }
        if musicbrainz(db, name).await.is_none() {
            asked().similar_failed.insert(key(name), Instant::now());
            return;
        }
    }
}

/// Looks the artist up, keeps their style and faith, and gives their id. Its limit is one request a
/// second.
async fn musicbrainz(db: &Db, artist: &str) -> Option<Option<String>> {
    static TURN: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);
    let mut last = TURN.lock().await;
    let query = format!("artist:\"{}\"", artist.replace('"', " "));
    for _ in 0..2 {
        if let Some(at) = *last {
            tokio::time::sleep_until(at + MUSICBRAINZ_GAP).await;
        }
        let params = [("query", query.as_str()), ("limit", "5"), ("fmt", "json")];
        let body = get("https://musicbrainz.org/ws/2/artist", &params).await;
        *last = Some(Instant::now());
        let Some(found) = body.and_then(|b| sources::musicbrainz_artist(&b, artist)) else {
            continue;
        };
        let faith = match found.as_ref().and_then(|a| a.faith()) {
            Some(true) => "c",
            Some(false) => "s",
            None => "",
        };
        let style = found.as_ref().map(|a| a.stored_style()).unwrap_or_default();
        db.reco_put(MB_STYLES, &[(key(artist), style)]);
        db.reco_put(MB_FAITH, &[(key(artist), faith.into())]);
        return Some(found.map(|a| a.id));
    }
    None
}

// --- similar songs (ListenBrainz) -----------------------------------------------------------

pub fn stored_similar_tracks(db: &Db, anchor: &str) -> Option<Vec<Track>> {
    db.reco_get(SIMILAR_TRACKS, anchor)
        .and_then(|v| sources::decode_tracks(&v))
        .map(|(_, tracks)| tracks)
}

/// `None` when ListenBrainz did not answer.
pub async fn similar_tracks(
    db: &Db,
    anchor: &str,
    artist: &str,
    title: &str,
) -> Option<Vec<Track>> {
    const BASE: &str = "https://labs.api.listenbrainz.org";
    let query = format!("{artist} {title}");
    let hits = get(&format!("{BASE}/recording-search/json"), &[("query", &query)]).await?;
    let mut tracks = Vec::new();
    for id in sources::recording_ids(&hits, artist, title)? {
        let params =
            [("recording_mbids", id.as_str()), ("algorithm", sources::SIMILAR_TRACKS_ALGORITHM)];
        tracks = sources::similar_tracks(
            &get(&format!("{BASE}/similar-recordings/json"), &params).await?,
        )?;
        if !tracks.is_empty() {
            break;
        }
    }
    db.reco_edit(SIMILAR_TRACKS, |rows| {
        rows.insert(anchor.to_string(), sources::encode_tracks(now_ms(), &tracks));
        let age = |v: &str| sources::decode_tracks(v).map_or(0, |(at, _)| at);
        while rows.len() > STORED_ANCHORS {
            let Some(oldest) = rows.iter().min_by_key(|(_, v)| age(v)).map(|(k, _)| k.clone())
            else {
                break;
            };
            rows.remove(&oldest);
        }
    });
    Some(tracks)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
