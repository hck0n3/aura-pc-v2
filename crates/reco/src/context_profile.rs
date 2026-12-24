//! What a finished playlist or album was made of, so what follows sounds like it. Port of
//! `reco/ContextProfile.kt`.

use std::collections::{HashMap, HashSet};

use crate::genre_lane;
use crate::types::{key, name_key, Song};

const MIN_COVERAGE: f64 = 0.3;
const MIN_KNOWN_ARTISTS: usize = 3;
const STEER_MIN: f64 = -5.5;
const STEER_MAX: f64 = 8.0;
const ARTIST_PULL: f64 = -4.5;
const GENRE_PULL_SCALE: f64 = -5.5;
const OFF_GENRE_PUSH: f64 = 8.0;
const LANGUAGE_TIEBREAK: f64 = -1.0;
pub const UNKNOWN_GENRE_PUSH: f64 = 1.0;

const ES_GENRE_MARKERS: [&str; 16] = [
    "latin",
    "salsa",
    "tropical",
    "urbano",
    "mexican",
    "reggaeton",
    "bachata",
    "merengue",
    "cumbia",
    "banda",
    "ranchera",
    "mariachi",
    "norteñ",
    "corrido",
    "flamenco",
    "español",
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    /// Lower-case names of everyone in the collection.
    pub artist_set: HashSet<String>,
    pub genre_share: HashMap<String, f64>,
    pub coverage: f64,
    pub known_artists: usize,
    pub spanish: bool,
}

impl Profile {
    /// Enough is known about the collection to steer by it.
    pub fn active(&self) -> bool {
        self.coverage >= MIN_COVERAGE || self.known_artists >= MIN_KNOWN_ARTISTS
    }
}

pub fn blocks_exploration(steer: f64, genre: Option<&str>) -> bool {
    steer > 0.0 && genre.is_some()
}

pub fn build(pool: &[Song], genres: &HashMap<String, String>) -> Option<Profile> {
    if pool.is_empty() {
        return None;
    }
    let mut artist_set = HashSet::new();
    let mut lanes: HashMap<String, usize> = HashMap::new();
    let mut known_names = HashSet::new();
    let mut known = 0usize;
    for track in pool {
        artist_set.extend(track.artists.iter().filter_map(|a| name_key(Some(&a.name))));
        let lane = genre_lane::lane_of_track(
            genres,
            track.primary(),
            Some(&track.title),
            track.album_title.as_deref(),
        );
        if let Some(lane) = lane {
            known += 1;
            *lanes.entry(lane.to_string()).or_default() += 1;
            known_names.extend(name_key(track.primary()));
        }
    }
    let genre_share: HashMap<String, f64> =
        lanes.into_iter().map(|(l, n)| (l, n as f64 / known as f64)).collect();
    let spanish: f64 =
        genre_share.iter().filter(|(g, _)| is_spanish_genre(g)).map(|(_, s)| s).sum();
    Some(Profile {
        artist_set,
        genre_share,
        coverage: known as f64 / pool.len() as f64,
        known_artists: known_names.len(),
        spanish: spanish > 0.5,
    })
}

/// Ranks to add to a candidate: negative pulls it up, positive pushes it down.
pub fn steer_term(profile: &Profile, artists: &[String], genre: Option<&str>) -> f64 {
    if !profile.active() {
        return 0.0;
    }
    let mut term = if artists.iter().any(|a| profile.artist_set.contains(&key(a))) {
        ARTIST_PULL
    } else if let Some(share) = genre.and_then(|g| profile.genre_share.get(g)) {
        GENRE_PULL_SCALE * share
    } else if profile.genre_share.is_empty() {
        0.0
    } else if genre.is_some() {
        OFF_GENRE_PUSH
    } else {
        UNKNOWN_GENRE_PUSH
    };
    if profile.spanish && genre.is_some_and(is_spanish_genre) {
        term += LANGUAGE_TIEBREAK;
    }
    term.clamp(STEER_MIN, STEER_MAX)
}

pub fn is_spanish_genre(genre: &str) -> bool {
    let g = genre.to_lowercase();
    ES_GENRE_MARKERS.iter().any(|m| g.contains(m))
}
