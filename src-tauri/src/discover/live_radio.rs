//! Live radio: the stations of Radio Browser (community-run, no key) with AirwaveDB's verified
//! streams beside them, by country and genre. A station plays as a queue of one that never ends.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use innertube::SongItem;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::db::{now_secs, Db};
use crate::orchestrator::PlaybackData;

/// A station's id in the queue: this and its own id.
const STATION_PREFIX: &str = "RADIO:";
const SERVERS: [&str; 3] = ["all.api", "de1.api", "de2.api"];
const AIRWAVE: &str = "https://raw.githubusercontent.com/AirwaveDB/api/main/v1/countries";
const USER_AGENT: &str = "Aura/1.0 (desktop; live radio)";
const PAGE: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(20);
const CACHE_FOR: Duration = Duration::from_secs(30 * 60);
/// AirwaveDB lists whole countries in one file; these are too big to fetch on a whim.
const HEAVY: [&str; 13] =
    ["US", "DE", "FR", "GB", "BR", "MX", "ES", "IT", "CA", "AU", "RU", "IN", "CN"];

/// Language, its name on Radio Browser, and where it is spoken, the first one first.
const LANGUAGES: [(&str, &str, &[&str]); 15] = [
    ("en", "english", &["GB", "US", "CA", "AU", "IE", "NZ"]),
    ("es", "spanish", &["ES", "MX", "AR", "CO", "CL", "PE", "HN"]),
    ("pt", "portuguese", &["PT", "BR", "AO"]),
    ("fr", "french", &["FR", "BE", "CA", "CH", "SN"]),
    ("de", "german", &["DE", "AT", "CH"]),
    ("it", "italian", &["IT", "CH", "SM"]),
    ("nl", "dutch", &["NL", "BE"]),
    ("pl", "polish", &["PL"]),
    ("ru", "russian", &["RU", "BY", "KZ"]),
    ("ar", "arabic", &["SA", "EG", "AE", "MA", "DZ", "JO", "LB"]),
    ("ja", "japanese", &["JP"]),
    ("ko", "korean", &["KR"]),
    ("zh", "chinese", &["CN", "TW", "HK", "SG"]),
    ("hi", "hindi", &["IN"]),
    ("tr", "turkish", &["TR"]),
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub url: String,
    pub icon: Option<String>,
    pub country: String,
    pub language: String,
    pub tags: Vec<String>,
    pub codec: String,
    pub bitrate: u32,
    pub votes: u32,
    pub clicks: u32,
    pub works: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Popular,
    Music,
    Rock,
    Jazz,
    News,
    /// One country, picked by the listener.
    Worldwide,
}

impl Category {
    fn tag(self) -> Option<&'static str> {
        match self {
            Self::Popular | Self::Worldwide => None,
            Self::Music => Some("music"),
            Self::Rock => Some("rock"),
            Self::Jazz => Some("jazz"),
            Self::News => Some("news"),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Page {
    pub stations: Vec<Station>,
    /// Where the next page starts, `None` on the last one.
    pub next: Option<usize>,
}

#[derive(Debug, Default, Serialize)]
pub struct Kept {
    pub favorites: Vec<Station>,
    pub recent: Vec<Station>,
}

pub fn is_station(video_id: &str) -> bool {
    video_id.starts_with(STATION_PREFIX)
}

pub fn kept(db: &Db) -> Kept {
    Kept { favorites: db.favorite_stations(), recent: db.recent_stations() }
}

pub fn song(station: &Station) -> SongItem {
    let place = [&station.country, &station.language].into_iter().find(|s| !s.is_empty());
    let quality = match (station.codec.as_str(), station.bitrate) {
        ("" | "UNKNOWN", 0) => None,
        ("" | "UNKNOWN", rate) => Some(format!("{rate} kbps")),
        (codec, 0) => Some(codec.to_owned()),
        (codec, rate) => Some(format!("{codec} / {rate} kbps")),
    };
    SongItem {
        video_id: format!("{STATION_PREFIX}{}", station.id),
        title: station.name.clone(),
        artists: place.map_or_else(|| "Radio".to_owned(), Clone::clone),
        album: quality,
        thumbnail: station.icon.clone(),
        ..Default::default()
    }
}

/// What mpv needs to play a station heard before. `None` when nothing is known of it.
pub fn playback_data(db: &Db, video_id: &str) -> Option<PlaybackData> {
    let station = db.station(video_id.strip_prefix(STATION_PREFIX)?)?;
    Some(PlaybackData {
        video_id: video_id.to_owned(),
        stream_url: station.url,
        itag: 0,
        headers: HashMap::new(),
        expires_in_seconds: i64::MAX / 2,
        loudness_db: None,
        playback_ping: None,
        title: None,
        artists: None,
        duration: None,
        is_video: None,
        is_episode: None,
        live: true,
        thumbnail: None,
        stream_client: "radio".to_owned(),
    })
}

// --- asking --------------------------------------------------------------------------------------

static CACHE: Mutex<Option<HashMap<String, (Instant, Page)>>> = Mutex::new(None);

/// A page of a category. `language` is the app's, and decides what is popular here.
pub async fn browse(
    category: Category,
    country: Option<&str>,
    language: &str,
    offset: usize,
) -> Result<Page, String> {
    let key = format!("{category:?}|{country:?}|{language}|{offset}");
    if let Some((at, page)) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        if at.elapsed() < CACHE_FOR {
            return Ok(page.clone());
        }
    }
    let here = spoken(language);
    let mut page = if category == Category::Popular && offset == 0 {
        Page { stations: popular_here(here).await?, next: Some(PAGE) }
    } else {
        let country = match category {
            Category::Popular => Some(here.2[0]),
            Category::Worldwide => Some(country.ok_or("no country")?),
            _ => None,
        };
        let mut filter = Vec::new();
        if let Some(country) = country {
            filter.push(("countrycode", country.to_uppercase()));
        }
        if let Some(tag) = category.tag() {
            filter.push(("tag", tag.to_owned()));
        }
        let by = if category == Category::Worldwide { "clickcount" } else { "votes" };
        let (listed, verified) = tokio::join!(
            stations(filter, by, true, offset, PAGE),
            airwave(country.unwrap_or(here.2[0]), category, offset, PAGE)
        );
        let mut all = listed?;
        let next = (all.len() >= PAGE / 2).then_some(offset + PAGE);
        all.extend(verified);
        Page { stations: all, next }
    };
    page.stations = ranked(page.stations);
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    cache.retain(|_, (at, _)| at.elapsed() < CACHE_FOR);
    cache.insert(key, (Instant::now(), page.clone()));
    Ok(page)
}

fn spoken(language: &str) -> (&'static str, &'static str, &'static [&'static str]) {
    let code = language.split(['-', '_']).next().unwrap_or("").to_lowercase();
    *LANGUAGES.iter().find(|l| l.0 == code).unwrap_or(&LANGUAGES[0])
}

/// The first page of the popular ones: the countries of the language, and the language itself.
async fn popular_here(
    (_, language, countries): (&str, &str, &[&str]),
) -> Result<Vec<Station>, String> {
    let ask = |field, value: String, limit| stations(vec![(field, value)], "votes", true, 0, limit);
    let mut lists = vec![
        ask("countrycode", countries[0].to_owned(), PAGE),
        ask("language", language.to_owned(), 18),
    ];
    lists.extend(countries.iter().skip(1).take(2).map(|c| ask("countrycode", (*c).to_owned(), 10)));
    let light: Vec<&str> = countries.iter().filter(|c| !HEAVY.contains(c)).copied().collect();
    let verified = light
        .iter()
        .take(3)
        .map(|c| airwave(c, Category::Popular, 0, if *c == countries[0] { PAGE } else { 12 }));
    let (listed, verified) = tokio::join!(
        futures_util::future::join_all(lists),
        futures_util::future::join_all(verified)
    );
    if let Some(Err(error)) = listed.iter().find(|_| listed.iter().all(Result::is_err)) {
        return Err(error.clone());
    }
    Ok(listed.into_iter().flatten().flatten().chain(verified.into_iter().flatten()).collect())
}

/// Stations whose name, country, language or genre is `query`. Falls back to its words.
pub async fn search(db: &Db, query: &str, offset: usize) -> Result<Page, String> {
    let query: String = query.trim().chars().take(80).collect();
    if query.chars().count() < 2 {
        return Ok(Page::default());
    }
    let plain = normalized(&query);
    // The last of each: only a word of what was asked, so the answers still have to match it all.
    let mut asks: Vec<(&str, String, bool)> = ["name", "country", "language", "tag"]
        .iter()
        .map(|field| (*field, query.clone(), false))
        .collect();
    if !plain.is_empty() && plain != query.to_lowercase() {
        asks.push(("name", plain.clone(), false));
    }
    let mut words: Vec<&str> = words(&plain).into_iter().filter(|w| !GENERIC.contains(w)).collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    asks.extend(words.iter().take(4).map(|w| ("name", (*w).to_owned(), true)));
    let mut seen = HashSet::new();
    asks.retain(|(field, value, _)| seen.insert((*field, value.to_lowercase())));

    let answers = futures_util::future::join_all(asks.iter().map(|(field, value, _)| {
        stations(vec![(*field, value.clone())], "votes", false, offset, PAGE)
    }))
    .await;
    if let Some(Err(error)) = answers.iter().find(|_| answers.iter().all(Result::is_err)) {
        return Err(error.clone());
    }
    let more = answers.iter().flatten().any(|page| page.len() >= PAGE);
    let mut found: Vec<Station> = Vec::new();
    if offset == 0 {
        found.extend(db.favorite_stations().into_iter().filter(|s| answers_to(s, &plain)));
    }
    for ((_, _, by_word), page) in asks.iter().zip(answers) {
        let page = page.unwrap_or_default().into_iter();
        found.extend(page.filter(|s| !by_word || answers_to(s, &plain)));
    }
    found.retain(playable);
    found.sort_by_key(|s| std::cmp::Reverse(relevance(s, &plain)));
    Ok(Page { stations: distinct(found), next: more.then_some(offset + PAGE) })
}

/// The countries that have stations, the ones with most first.
pub async fn countries() -> Result<Vec<String>, String> {
    let query = [("order", "stationcount".to_owned()), ("reverse", "true".to_owned())];
    let answer = ask("countrycodes", &query).await?;
    let codes = answer.as_array().ok_or("no countries")?.iter();
    let mut codes: Vec<String> = codes
        .filter_map(|c| c["name"].as_str())
        .filter(|c| c.len() == 2 && c.chars().all(|c| c.is_ascii_alphabetic()))
        .map(str::to_uppercase)
        .collect();
    codes.dedup();
    Ok(codes)
}

/// Tell Radio Browser a station was picked, which is how its popularity is counted.
pub async fn count_click(id: &str) {
    if is_uuid(id) {
        let _ = ask(&format!("url/{id}"), &[]).await;
    }
}

async fn stations(
    filter: Vec<(&'static str, String)>,
    order: &str,
    only_working: bool,
    offset: usize,
    limit: usize,
) -> Result<Vec<Station>, String> {
    let mut query = filter;
    query.extend([
        ("order", order.to_owned()),
        ("reverse", "true".to_owned()),
        ("hidebroken", only_working.to_string()),
        ("offset", offset.to_string()),
        ("limit", limit.to_string()),
    ]);
    let answer = ask("stations/search", &query).await?;
    Ok(answer.as_array().ok_or("no stations")?.iter().filter_map(listed).collect())
}

/// Radio Browser is a set of volunteer servers: when one doesn't answer, the next one is asked.
async fn ask(path: &str, query: &[(&str, String)]) -> Result<Value, String> {
    static TURN: AtomicUsize = AtomicUsize::new(0);
    let turn = TURN.fetch_add(1, Ordering::Relaxed);
    let mut failure = String::new();
    for i in 0..SERVERS.len() {
        let server = SERVERS[(turn + i) % SERVERS.len()];
        let url = format!("https://{server}.radio-browser.info/json/{path}");
        match fetch(&url, query).await {
            Ok(answer) => return Ok(answer),
            Err(error) => {
                tracing::debug!(server, %error, "radio: no answer");
                failure = error;
            }
        }
    }
    Err(failure)
}

async fn fetch(url: &str, query: &[(&str, String)]) -> Result<Value, String> {
    let request = crate::http::client()
        .get(url)
        .query(query)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/json")
        .timeout(TIMEOUT);
    // Without its URL: that has what was searched for in it, and errors end up in the log.
    let answer = request.send().await.and_then(reqwest::Response::error_for_status);
    let text = answer.map_err(|e| e.without_url().to_string())?.text().await;
    let text = text.map_err(|e| e.without_url().to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// AirwaveDB's stations of a country. Extra, so no answer is no stations.
async fn airwave(country: &str, category: Category, offset: usize, limit: usize) -> Vec<Station> {
    let country = country.to_lowercase();
    if country.len() != 2 || !country.chars().all(|c| c.is_ascii_lowercase()) {
        return Vec::new();
    }
    let Ok(answer) = fetch(&format!("{AIRWAVE}/{country}.json"), &[]).await else {
        return Vec::new();
    };
    let genre = category.tag().filter(|_| category != Category::Music);
    let all = answer["stations"].as_array().into_iter().flatten().filter_map(verified);
    let of_genre = all.filter(|s| genre.is_none_or(|g| s.tags.iter().any(|t| t == g)));
    of_genre.skip(offset).take(limit).collect()
}

// --- reading -------------------------------------------------------------------------------------

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_owned()
}

fn number(v: &Value) -> u32 {
    v.as_u64().unwrap_or(0).min(u32::MAX.into()) as u32
}

fn icon(v: &Value) -> Option<String> {
    Some(text(v)).filter(|url| allowed(url))
}

fn listed(v: &Value) -> Option<Station> {
    let id = text(&v["stationuuid"]);
    let url = ["url_resolved", "url"].iter().map(|k| text(&v[*k])).find(|url| allowed(url))?;
    Some(Station {
        id: Some(id).filter(|id| is_uuid(id))?,
        name: text(&v["name"]),
        url,
        icon: icon(&v["favicon"]),
        country: Some(text(&v["country"]))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| text(&v["countrycode"])),
        language: text(&v["language"]),
        tags: v["tags"]
            .as_str()
            .unwrap_or("")
            .split(',')
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .take(24)
            .collect(),
        codec: text(&v["codec"]).to_uppercase(),
        bitrate: number(&v["bitrate"]),
        votes: number(&v["votes"]),
        clicks: number(&v["clickcount"]),
        works: v["lastcheckok"].as_u64() == Some(1),
    })
}

fn verified(v: &Value) -> Option<Station> {
    let strings = |v: &Value| -> Vec<String> {
        v.as_array().into_iter().flatten().map(text).filter(|s| !s.is_empty()).collect()
    };
    let has =
        |stream: &Value, source: &str| strings(&stream["sources"]).iter().any(|s| s == source);
    let best = v["streams"]
        .as_array()?
        .iter()
        .filter(|s| s["lastCheckOk"].as_bool().unwrap_or(true))
        .filter(|s| allowed(&text(&s["url"])) && !is_playlist(&text(&s["url"])))
        .max_by_key(|s| {
            let sure = if has(s, "verified-radio-streams") { 5_000 } else { 0 };
            sure + number(&s["bitrate"]).min(512)
        })?;
    // The same station on both lists has to be the same row.
    let shared = strings(&best["sourceIds"]).into_iter().find(|id| is_uuid(id));
    let mut tags = strings(&v["tags"]);
    tags.extend(strings(&v["categories"]));
    Some(Station {
        id: shared.unwrap_or_else(|| text(&v["id"])),
        name: text(&v["name"]),
        url: text(&best["url"]),
        icon: icon(&v["favicon"]),
        country: text(&v["country"]).to_uppercase(),
        language: strings(&v["languages"]).into_iter().next().unwrap_or_default(),
        tags,
        codec: text(&best["codec"]).to_uppercase(),
        bitrate: number(&best["bitrate"]),
        votes: if has(best, "verified-radio-streams") { 50 } else { 0 },
        clicks: 0,
        works: true,
    })
}

fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Anyone can add a station to these lists, so its address has to be a public HTTPS one: never this
/// computer or its network.
fn allowed(address: &str) -> bool {
    let Ok(url) = tauri::Url::parse(address) else { return false };
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    // The host parser turns every spelling of an address (`0x7f.1`, `2130706433`) into four numbers.
    let Some(host) = url.host_str().map(|h| h.trim_end_matches('.').to_lowercase()) else {
        return false;
    };
    if host.starts_with('[') {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        let shared = ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]);
        return !(ip.is_private()
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_multicast()
            || ip.is_broadcast()
            || shared);
    }
    host.contains('.')
        && ![".localhost", ".local", ".internal"].iter().any(|end| host.ends_with(end))
}

/// A file that names streams is not one.
fn is_playlist(address: &str) -> bool {
    let path = tauri::Url::parse(address).map(|u| u.path().to_lowercase()).unwrap_or_default();
    [".pls", ".m3u", ".asx", ".xspf", ".ram", ".wax"].iter().any(|end| path.ends_with(end))
}

pub fn playable(station: &Station) -> bool {
    !station.id.is_empty()
        && (2..=160).contains(&station.name.chars().count())
        && allowed(&station.url)
        && !is_playlist(&station.url)
}

// --- ranking -------------------------------------------------------------------------------------

/// Words that say nothing about which station is meant.
const GENERIC: [&str; 4] = ["fm", "am", "radio", "the"];

fn normalized(name: &str) -> String {
    let plain = aura_reco::text::unaccent(name).replace(['\'', '’', 'ʼ', '`', '´'], "");
    let spaced: String = plain.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn words(normalized: &str) -> Vec<&str> {
    let mut seen = HashSet::new();
    let all = normalized.split(' ').filter(|w| w.chars().count() >= 2 && seen.insert(*w));
    all.take(8).collect()
}

fn answers_to(station: &Station, query: &str) -> bool {
    let all = words(query);
    let telling: Vec<&str> = all.iter().filter(|w| !GENERIC.contains(w)).copied().collect();
    let wanted = if telling.is_empty() { all } else { telling };
    let about =
        [&station.name, &station.country, &station.language].map(|s| normalized(s)).join(" ");
    let about = format!("{about} {}", normalized(&station.tags.join(" ")));
    !wanted.is_empty() && wanted.iter().all(|w| about.contains(w))
}

fn score(s: &Station) -> u64 {
    let known = ["AAC", "AAC+", "MP3", "OGG", "OPUS", "FLAC"].contains(&s.codec.as_str());
    let rate = match s.bitrate {
        48..=320 => 3_000,
        24..=512 => 1_000,
        _ => 0,
    };
    let codec = if known { 4_000 } else { 0 };
    u64::from(s.votes.min(200_000)) * 12 + u64::from(s.clicks.min(1_000_000)) + codec + rate
}

fn relevance(s: &Station, query: &str) -> u64 {
    let name = normalized(&s.name);
    let said = if name == query {
        30_000_000
    } else if name.starts_with(query) {
        20_000_000
    } else if words(query).iter().all(|w| name.contains(w)) {
        10_000_000
    } else {
        0
    };
    said + if s.works { 1_000_000 } else { 0 } + score(s)
}

fn ranked(mut stations: Vec<Station>) -> Vec<Station> {
    stations.retain(|s| s.works && playable(s));
    stations.sort_by_key(|s| std::cmp::Reverse(score(s)));
    distinct(stations)
}

/// One row a station, and one a stream: the same one is often listed several times.
fn distinct(stations: Vec<Station>) -> Vec<Station> {
    let mut seen = HashSet::new();
    let stream = |s: &Station| {
        let address = s.url.split_once("://").map_or(s.url.as_str(), |(_, rest)| rest);
        address.trim_end_matches(['/', ';']).to_owned()
    };
    stations
        .into_iter()
        .filter(|s| seen.insert(s.id.to_lowercase()) && seen.insert(stream(s)))
        .collect()
}

/// Keep a station so it can be found by its id: to play it, and to play it again.
pub fn remember(db: &Db, station: &Station) {
    db.station_played(station, now_secs());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn station(id: &str, name: &str, url: &str, votes: u32) -> Station {
        Station {
            id: id.into(),
            name: name.into(),
            url: url.into(),
            votes,
            works: true,
            ..Default::default()
        }
    }

    #[test]
    fn only_public_https_streams_are_played() {
        for ok in ["https://stream.zeno.fm/abc", "https://8.8.8.8:8443/live"] {
            assert!(allowed(ok), "{ok}");
        }
        for no in [
            "http://stream.zeno.fm/abc",
            "https://localhost/a",
            "https://router/a",
            "https://192.168.1.1/a",
            "https://2130706433/a",
            "https://0x7f.1/a",
            "https://[::1]/a",
            "https://user:pass@radio.com/a",
            "https://nas.local/a",
            "file:///etc/passwd",
        ] {
            assert!(!allowed(no), "{no}");
        }
        assert!(is_playlist("https://radio.com/listen.M3U?x=1"));
        assert!(!is_playlist("https://radio.com/live/index.m3u8"));
    }

    #[test]
    fn the_same_stream_is_listed_once_and_the_loved_one_first() {
        let all = vec![
            station("a", "Uno", "https://r.com/one", 5),
            station("b", "Uno otra vez", "https://r.com/one/", 9),
            station("c", "Dos", "https://r.com/two", 7),
            Station { works: false, ..station("d", "Rota", "https://r.com/three", 99) },
        ];
        let ids: Vec<String> = ranked(all).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["b", "c"]);
    }

    #[test]
    fn a_name_is_found_without_its_accents() {
        let s = station("a", "Estéreo Clásica 92.9 FM", "https://r.com/one", 0);
        assert!(answers_to(&s, &normalized("estereo clasica")));
        assert!(!answers_to(&s, &normalized("radio globo")));
        assert!(relevance(&s, "estereo clasica") > relevance(&s, "clasica"));
    }

    #[test]
    fn a_verified_station_takes_the_id_it_has_on_the_other_list() {
        let id = "d5bc0c1b-53f2-43a2-ae65-7b7e39cd478b";
        let v = serde_json::json!({
            "id": "awb_1", "name": "1 FM Hits", "country": "HN", "languages": ["es"],
            "categories": ["pop"], "tags": ["hits"], "favicon": "http://x.com/i.ico",
            "streams": [{
                "url": "https://stream.zeno.fm/a", "codec": "mp3", "bitrate": 128,
                "sources": ["radio-browser"], "sourceIds": [id], "lastCheckOk": true
            }]
        });
        let s = verified(&v).unwrap();
        assert_eq!((s.id.as_str(), s.icon.as_deref()), (id, None));
        let row = song(&s);
        assert!(is_station(&row.video_id));
        assert_eq!(row.album.as_deref(), Some("MP3 / 128 kbps"));
    }

    #[tokio::test]
    #[ignore = "asks the station lists"]
    async fn live_radio_live() {
        let page = browse(Category::Popular, None, "es", 0).await.unwrap();
        assert!(page.stations.len() > 20);
        let page = browse(Category::Worldwide, Some("HN"), "es", 0).await.unwrap();
        assert!(page.stations.len() > 10);
        assert!(browse(Category::Jazz, None, "es", 32).await.unwrap().stations.len() > 10);
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        assert!(!search(&db, "Musiquera", 0).await.unwrap().stations.is_empty());
        assert!(countries().await.unwrap().iter().any(|c| c == "HN"));
    }
}
