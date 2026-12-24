//! What is finished and what is skipped on the output being used. Port of `reco/RouteTaste.kt`. A
//! computer has no car: it is headphones when the output says so and a speaker otherwise.

use std::collections::HashMap;

use crate::genre_lane;
use crate::types::{name_key, oldest_beyond, Prefs};

const MIN_EVENTS: u32 = 3;
const MAX_EVENTS: u32 = 40;
const MAX_ARTISTS: usize = 300;
const ARTIST_SHARE: f64 = 0.7;
const STYLE_SHARE: f64 = 0.3;
pub const QUEUE_RANKS: f64 = 3.0;
pub const HOME_WEIGHT: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Headphones,
    Speaker,
}

impl Route {
    pub fn key(self) -> &'static str {
        match self {
            Route::Headphones => "headphones",
            Route::Speaker => "speaker",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Counts {
    full: u32,
    skip: u32,
    last_ms: i64,
}

impl Counts {
    fn decode(value: &str) -> Option<Self> {
        let p: Vec<&str> = value.split(',').collect();
        let [full, skip, last] = p[..] else { return None };
        Some(Self {
            full: full.parse().ok()?,
            skip: skip.parse().ok()?,
            last_ms: last.parse().ok()?,
        })
    }

    fn encode(self) -> String {
        format!("{},{},{}", self.full, self.skip, self.last_ms)
    }

    fn with_play(self, full: bool, now_ms: i64) -> Self {
        let mut c = Self {
            full: self.full + u32::from(full),
            skip: self.skip + u32::from(!full),
            last_ms: now_ms,
        };
        if c.full + c.skip > MAX_EVENTS {
            c.full /= 2;
            c.skip /= 2;
        }
        c
    }
}

fn score(full: u32, skip: u32) -> Option<f64> {
    (full + skip >= MIN_EVENTS)
        .then(|| (f64::from(full) - f64::from(skip)) / f64::from(full + skip))
}

pub fn record(prefs: &mut Prefs, route: Route, artist: Option<&str>, full: bool, now_ms: i64) {
    let Some(artist) = name_key(artist) else { return };
    let prefix = format!("{}|", route.key());
    let key = format!("{prefix}{artist}");
    let next =
        prefs.get(&key).and_then(|v| Counts::decode(v)).unwrap_or_default().with_play(full, now_ms);
    prefs.insert(key, next.encode());
    let seen = prefs
        .iter()
        .filter(|(k, _)| k.starts_with(&prefix))
        .map(|(k, v)| (k.clone(), Counts::decode(v).map_or(0, |c| c.last_ms)))
        .collect();
    for old in oldest_beyond(seen, MAX_ARTISTS) {
        prefs.remove(&old);
    }
}

pub struct Bias<'a> {
    artists: HashMap<String, f64>,
    styles: HashMap<String, f64>,
    genres: &'a HashMap<String, String>,
}

impl<'a> Bias<'a> {
    pub fn now(prefs: &Prefs, route: Route, genres: &'a HashMap<String, String>) -> Option<Self> {
        let prefix = format!("{}|", route.key());
        let mut artists = HashMap::new();
        let mut by_style: HashMap<String, (u32, u32)> = HashMap::new();
        for (key, value) in prefs {
            let (Some(artist), Some(c)) = (key.strip_prefix(&prefix), Counts::decode(value)) else {
                continue;
            };
            if let Some(s) = score(c.full, c.skip) {
                artists.insert(artist.to_owned(), s);
            }
            if let Some(style) = genre_lane::style_of_track(genres, Some(artist), None, None) {
                let e = by_style.entry(style.to_owned()).or_default();
                e.0 += c.full;
                e.1 += c.skip;
            }
        }
        let styles: HashMap<String, f64> = by_style
            .into_iter()
            .filter_map(|(style, (f, s))| Some((style, score(f, s)?)))
            .collect();
        (!artists.is_empty() || !styles.is_empty()).then_some(Self { artists, styles, genres })
    }

    /// From -1 (always skipped here) to 1 (always finished here).
    pub fn lean(&self, artist: Option<&str>, title: Option<&str>, album: Option<&str>) -> f64 {
        let a = name_key(artist).and_then(|k| self.artists.get(&k)).copied().unwrap_or(0.0);
        let s = genre_lane::style_of_track(self.genres, artist, title, album)
            .and_then(|s| self.styles.get::<str>(s.as_ref()))
            .copied()
            .unwrap_or(0.0);
        (a * ARTIST_SHARE + s * STYLE_SHARE).clamp(-1.0, 1.0)
    }
}
