//! What the listener likes, from everything they did: plays, skips, likes, dislikes, saves, follows.
//! Port of `reco/AffinityEngine.kt`; the weights are Android's.

use std::collections::{HashMap, HashSet};

use crate::artist_taste_edits::{self, Edits};
use crate::dislikes::{Disliked, HOME_PENALTY};
use crate::genre_lane;
use crate::quick_skip_log;
use crate::soft_like_log;
use crate::types::{key, non_blank, Artist, Clock, Play, Song, DAY_MS};

const HALF_LIFE_DAYS: f64 = 30.0;
const MAX_EVENTS: usize = 3000;
const SKIP_PIVOT: f64 = 0.30;
const ONBOARDING_GENRE_SEED: f64 = 2.0;
const LIBRARY_SEED: f64 = 0.2;
const LIBRARY_LIKED_SEED: f64 = 0.4;
/// The most the library, skips, dislikes or soft likes can move one artist.
const KEY_CAP: f64 = 2.0;
const LIBRARY_GENRE_CAP: f64 = 4.0;
pub const MAX_LIBRARY: usize = 6000;
const FOLLOWED_ARTIST_SEED: f64 = 0.6;
const DISLIKED_SONG_ARTIST_WEIGHT: f64 = SKIP_PIVOT / (1.0 - SKIP_PIVOT);
const LIKE_PLAY_WEIGHT: f64 = 0.5;
const SOFT_LIKE_WEIGHT: f64 = LIKE_PLAY_WEIGHT * 0.4;

/// A hidden song: ranked below everything.
pub const AVOID: f64 = -1_000_000.0;
const LANE_BONUS: f64 = 0.4;
const LIKE_BONUS: f64 = 0.35;
const GENRE_BONUS: f64 = 0.55;

#[derive(Default)]
pub struct Followed {
    pub artist: Artist,
    pub at_ms: Option<i64>,
}

#[derive(Default)]
pub struct Inputs<'a> {
    /// Newest first.
    pub events: &'a [Play],
    pub disliked: Disliked,
    /// Lower-case artist name → normalised genre.
    pub artist_genres: HashMap<String, String>,
    pub onboarding_genres: Vec<String>,
    pub library: &'a [Song],
    pub followed: Vec<Followed>,
    pub external_artist_weights: HashMap<String, f64>,
    pub quick_skips: Vec<quick_skip_log::Entry>,
    /// The disliked songs whose title and artist are known.
    pub disliked_songs: Vec<Song>,
    pub soft_likes: Vec<soft_like_log::Entry>,
    pub edits: Edits,
}

type Weights = HashMap<String, f64>;

fn bump(map: &mut Weights, key: &str, by: f64) {
    if let Some(v) = map.get_mut(key) {
        *v += by;
    } else {
        map.insert(key.to_owned(), by);
    }
}

fn bump_capped(into: &mut Weights, from: &Weights, cap: f64, sign: f64) {
    for (k, v) in from {
        bump(into, k, sign * v.min(cap));
    }
}

fn decay(now_ms: i64, at_ms: i64) -> f64 {
    let age_days = ((now_ms - at_ms) as f64 / DAY_MS as f64).max(0.0);
    (-std::f64::consts::LN_2 * age_days / HALF_LIFE_DAYS).exp()
}

fn time_boost(hour: i64, now_hour: i64) -> f64 {
    let d = (hour - now_hour).abs();
    if d.min(24 - d) <= 3 {
        1.25
    } else {
        1.0
    }
}

fn quality(completion: f64) -> f64 {
    (completion - SKIP_PIVOT) / (1.0 - SKIP_PIVOT)
}

fn quick_skip_weight(e: &quick_skip_log::Entry, clock: Clock) -> f64 {
    let completion = if e.duration_ms > 0 {
        (e.listened_ms as f64 / e.duration_ms as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let boost = time_boost(clock.hour_of(e.at_ms), clock.hour());
    (decay(clock.now_ms, e.at_ms) * quality(completion) * boost).min(0.0)
}

/// The hard-disliked artists as they were met, by id, so rows with only a name are caught too.
struct HardNames<'a> {
    ids: &'a Disliked,
    names: HashSet<String>,
}

impl HardNames<'_> {
    fn is(&mut self, id: Option<&str>, name: &str) -> bool {
        let hard = id.is_some_and(|id| self.ids.artists.contains(id));
        if hard && !name.trim().is_empty() {
            self.names.insert(name.to_lowercase());
        }
        hard
    }
}

pub fn build_profile(inputs: Inputs, clock: Clock) -> TasteProfile {
    let Inputs {
        events,
        disliked,
        artist_genres,
        onboarding_genres,
        library,
        followed,
        external_artist_weights,
        quick_skips,
        disliked_songs,
        soft_likes,
        edits,
    } = inputs;
    let mut by_id = Weights::new();
    let mut by_name = Weights::new();
    let mut lane = Weights::new();
    let mut genre = Weights::new();
    let mut hard = HardNames { ids: &disliked, names: HashSet::new() };
    let genre_of = |name: &str| {
        artist_genres.get(&name.to_lowercase()).filter(|g| !g.trim().is_empty()).cloned()
    };
    let lane_of = |song: &Song| {
        let names = song.artist_names().join(" ");
        genre_lane::lane_of(&[
            Some(&song.title),
            genre_lane::faith_artist_text(Some(&names)).as_deref(),
        ])
    };

    for ev in events.iter().take(MAX_EVENTS) {
        let song = &ev.song;
        let fade = decay(clock.now_ms, ev.at_ms);
        let completion = if song.duration_secs > 0 {
            (ev.play_ms as f64 / (song.duration_secs * 1000) as f64).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let mut w = fade * quality(completion) * time_boost(clock.hour_of(ev.at_ms), clock.hour());
        if song.liked {
            w += fade * LIKE_PLAY_WEIGHT;
        }
        if disliked.songs.contains(&song.id)
            || song.album_id.as_ref().is_some_and(|a| disliked.albums.contains(a))
        {
            continue;
        }
        let usable: Vec<&Artist> =
            song.artists.iter().filter(|a| !hard.is(a.id.as_deref(), &a.name)).collect();
        if !song.artists.is_empty() && usable.is_empty() {
            continue;
        }
        for a in usable {
            if edits.forgets(a.id.as_deref(), Some(&a.name), ev.at_ms) {
                continue;
            }
            if let Some(id) = &a.id {
                bump(&mut by_id, id, w);
            }
            if !a.name.trim().is_empty() {
                bump(&mut by_name, &a.name.to_lowercase(), w);
                if let Some(g) = genre_of(&a.name) {
                    bump(&mut genre, &g, w);
                }
            }
        }
        if let Some(l) = lane_of(song) {
            bump(&mut lane, l.as_ref(), w);
        }
    }

    let (mut ids, mut names) = (Weights::new(), Weights::new());
    for s in &quick_skips {
        let id = non_blank(s.artist_id.as_deref());
        let name = non_blank(s.artist_name.as_deref());
        if disliked.songs.contains(&s.song_id)
            || (id.is_some() && hard.is(id, name.unwrap_or_default()))
            || edits.forgets(id, name, s.at_ms)
        {
            continue;
        }
        let w = quick_skip_weight(s, clock);
        if w >= 0.0 {
            continue;
        }
        if let Some(id) = id {
            bump(&mut ids, id, -w);
        }
        if let Some(name) = name {
            bump(&mut names, &name.to_lowercase(), -w);
        }
    }
    bump_capped(&mut by_id, &ids, KEY_CAP, -1.0);
    bump_capped(&mut by_name, &names, KEY_CAP, -1.0);

    let (mut ids, mut names) = (Weights::new(), Weights::new());
    let mut seen = HashSet::new();
    for s in &disliked_songs {
        if !seen.insert(&s.id) || !disliked.songs.contains(&s.id) {
            continue;
        }
        let Some(a) = s.artists.first() else { continue };
        if hard.is(a.id.as_deref(), &a.name)
            || edits.forgets_undated(a.id.as_deref(), Some(&a.name))
        {
            continue;
        }
        if let Some(id) = &a.id {
            bump(&mut ids, id, DISLIKED_SONG_ARTIST_WEIGHT);
        }
        if !a.name.trim().is_empty() {
            bump(&mut names, &a.name.to_lowercase(), DISLIKED_SONG_ARTIST_WEIGHT);
        }
    }
    bump_capped(&mut by_id, &ids, KEY_CAP, -1.0);
    bump_capped(&mut by_name, &names, KEY_CAP, -1.0);

    let (mut ids, mut names) = (Weights::new(), Weights::new());
    let mut seen = HashSet::new();
    for s in &soft_likes {
        if !seen.insert((&s.song_id, clock.day_of(s.at_ms))) {
            continue;
        }
        let Some(id) = non_blank(s.artist_id.as_deref()) else { continue };
        let name = non_blank(s.artist_name.as_deref());
        if disliked.songs.contains(&s.song_id)
            || disliked.soft_songs.contains(&s.song_id)
            || hard.is(Some(id), name.unwrap_or_default())
            || disliked.soft_artists.contains(id)
            || name.is_some_and(|n| disliked.soft_artists.contains(&key(n)))
            || edits.forgets(Some(id), name, s.at_ms)
        {
            continue;
        }
        let w = SOFT_LIKE_WEIGHT * decay(clock.now_ms, s.at_ms);
        bump(&mut ids, id, w);
        if let Some(name) = name {
            bump(&mut names, &name.to_lowercase(), w);
        }
    }
    bump_capped(&mut by_id, &ids, KEY_CAP, 1.0);
    bump_capped(&mut by_name, &names, KEY_CAP, 1.0);

    let (mut ids, mut names) = (Weights::new(), Weights::new());
    let (mut genres, mut lanes) = (Weights::new(), Weights::new());
    for s in library.iter().take(MAX_LIBRARY) {
        let w = if s.liked { LIBRARY_LIKED_SEED } else { LIBRARY_SEED };
        if disliked.songs.contains(&s.id)
            || s.album_id.as_ref().is_some_and(|a| disliked.albums.contains(a))
        {
            continue;
        }
        let usable: Vec<&Artist> =
            s.artists.iter().filter(|a| !hard.is(a.id.as_deref(), &a.name)).collect();
        if !s.artists.is_empty() && usable.is_empty() {
            continue;
        }
        for a in usable {
            if forgets(&edits, a, s.saved_at_ms) {
                continue;
            }
            if let Some(id) = &a.id {
                bump(&mut ids, id, w);
            }
            if !a.name.trim().is_empty() {
                bump(&mut names, &a.name.to_lowercase(), w);
                if let Some(g) = genre_of(&a.name) {
                    bump(&mut genres, &g, w);
                }
            }
        }
        if let Some(l) = lane_of(s) {
            bump(&mut lanes, l.as_ref(), w);
        }
    }
    bump_capped(&mut by_id, &ids, KEY_CAP, 1.0);
    bump_capped(&mut by_name, &names, KEY_CAP, 1.0);
    bump_capped(&mut genre, &genres, LIBRARY_GENRE_CAP, 1.0);
    bump_capped(&mut lane, &lanes, LIBRARY_GENRE_CAP, 1.0);

    for g in onboarding_genres.iter().filter(|g| !g.trim().is_empty()) {
        bump(&mut genre, g, ONBOARDING_GENRE_SEED);
    }
    for f in &followed {
        let a = &f.artist;
        if hard.is(a.id.as_deref(), &a.name) || forgets(&edits, a, f.at_ms) {
            continue;
        }
        if let Some(id) = &a.id {
            bump(&mut by_id, id, FOLLOWED_ARTIST_SEED);
        }
        if !a.name.trim().is_empty() {
            bump(&mut by_name, &a.name.to_lowercase(), FOLLOWED_ARTIST_SEED);
            if let Some(g) = genre_of(&a.name) {
                bump(&mut genre, &g, FOLLOWED_ARTIST_SEED);
            }
        }
    }
    for (k, v) in &external_artist_weights {
        if !edits.forgets_undated(None, Some(k)) {
            bump(&mut by_name, k, v.min(KEY_CAP));
        }
    }

    let disliked_names = std::mem::take(&mut hard.names);
    by_id.retain(|id, _| !disliked.artists.contains(id));
    by_name.retain(|n, _| !disliked_names.contains(n));
    let top = |m: &Weights| m.values().copied().fold(0.0, f64::max);
    let or_one = |v: f64| if v > 0.0 { v } else { 1.0 };
    let max_artist = or_one(top(&by_id));
    let max_genre = or_one(top(&genre));
    for p in &edits.pins {
        let name = artist_taste_edits::name_key(Some(&p.name));
        let gone =
            |k: &Option<String>| k.as_ref().is_some_and(|k| disliked.soft_artists.contains(k));
        if p.id.as_ref().is_some_and(|id| disliked.artists.contains(id))
            || name.as_ref().is_some_and(|n| disliked_names.contains(n))
            || gone(&p.id)
            || gone(&name)
        {
            continue;
        }
        if let Some(id) = &p.id {
            let v = by_id.entry(id.clone()).or_insert(0.0);
            *v = v.max(max_artist);
        }
        if let Some(name) = name {
            let v = by_name.entry(name).or_insert(0.0);
            *v = v.max(max_artist);
        }
    }
    TasteProfile {
        by_id,
        by_name,
        lane,
        genre,
        artist_genres,
        disliked,
        max_artist,
        max_genre,
        disliked_names,
    }
}

fn forgets(edits: &Edits, a: &Artist, at_ms: Option<i64>) -> bool {
    match at_ms {
        Some(at) => edits.forgets(a.id.as_deref(), Some(&a.name), at),
        None => edits.forgets_undated(a.id.as_deref(), Some(&a.name)),
    }
}

#[derive(Debug, Clone, Default)]
pub struct TasteProfile {
    by_id: Weights,
    by_name: Weights,
    lane: Weights,
    genre: Weights,
    artist_genres: HashMap<String, String>,
    pub disliked: Disliked,
    max_artist: f64,
    max_genre: f64,
    /// Hard-disliked artists by lower-case name.
    pub disliked_names: HashSet<String>,
}

impl TasteProfile {
    pub fn score(&self, song: &Song) -> f64 {
        let d = &self.disliked;
        if d.songs.contains(&song.id)
            || song.album_id.as_ref().is_some_and(|a| d.albums.contains(a))
            || song.artists.iter().any(|a| {
                a.id.as_ref().is_some_and(|id| d.artists.contains(id))
                    || self.disliked_names.contains(&key(&a.name))
            })
        {
            return AVOID;
        }
        let raw = song
            .artists
            .iter()
            .map(|a| {
                a.id.as_ref()
                    .and_then(|id| self.by_id.get(id))
                    .or_else(|| self.by_name.get(&a.name.to_lowercase()))
                    .copied()
                    .unwrap_or(0.0)
            })
            .reduce(f64::max)
            .unwrap_or(0.0);
        let names = song.artist_names();
        let mut s = self.norm(raw) + self.genre_score(&names);
        if self.lane_fits(Some(&song.title), &names.join(" ")) {
            s += LANE_BONUS;
        }
        if song.liked {
            s += LIKE_BONUS;
        }
        s
    }

    pub fn score_names(&self, names: &[String], title: Option<&str>) -> f64 {
        if names.iter().any(|n| self.disliked_names.contains(&key(n))) {
            return AVOID;
        }
        let raw = names
            .iter()
            .map(|n| self.by_name.get(&n.to_lowercase()).copied().unwrap_or(0.0))
            .reduce(f64::max)
            .unwrap_or(0.0);
        let mut s = self.norm(raw) + self.genre_score(names);
        if self.lane_fits(title, &names.join(" ")) {
            s += LANE_BONUS;
        }
        s
    }

    pub fn artist_weight(&self, name: &str) -> f64 {
        if name.trim().is_empty() || self.disliked_names.contains(&key(name)) {
            return 0.0;
        }
        self.by_name.get(&name.to_lowercase()).copied().unwrap_or(0.0)
    }

    pub fn is_known_artist(&self, name: &str) -> bool {
        self.artist_weight(name) > 0.0
    }

    pub fn has_heard_artist(&self, name: &str) -> bool {
        !name.trim().is_empty()
            && (self.disliked_names.contains(&key(name)) || self.artist_weight(name) != 0.0)
    }

    pub fn soft_penalty(&self, song_id: Option<&str>, artists: &[Artist]) -> f64 {
        if self.disliked.softened(song_id, artists) {
            HOME_PENALTY
        } else {
            0.0
        }
    }

    fn genre_score(&self, names: &[String]) -> f64 {
        names
            .iter()
            .find_map(|n| self.artist_genres.get(&n.to_lowercase()))
            .and_then(|g| self.genre.get(g))
            .map_or(0.0, |w| genre_bonus(w / self.max_genre))
    }

    fn lane_fits(&self, title: Option<&str>, artists: &str) -> bool {
        genre_lane::lane_of(&[title, genre_lane::faith_artist_text(Some(artists)).as_deref()])
            .and_then(|l| self.lane.get::<str>(l.as_ref()))
            .is_some_and(|w| *w > 0.0)
    }

    fn norm(&self, w: f64) -> f64 {
        if self.max_artist > 0.0 {
            (w / self.max_artist).clamp(-1.0, 1.0)
        } else {
            0.0
        }
    }
}

fn genre_bonus(ratio: f64) -> f64 {
    let r = ratio.clamp(-1.0, 1.0);
    (if r > 0.0 { r.sqrt() } else { r }) * GENRE_BONUS
}
