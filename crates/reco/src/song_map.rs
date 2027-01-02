//! A map of the listener's own songs, learned from what they play together (skip-gram with negative
//! sampling). Port of `reco/SongMap.kt`, random numbers included, so the same history gives the same
//! map on the phone and on the computer.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::types::name_key;

const SESSION_GAP_MS: i64 = 20 * 60_000;
const MAX_SONGS: usize = 2_000;
pub const DIM: usize = 16;
/// Songs heard last that make up the point the queue looks from.
pub const WINDOW: usize = 5;
const NEGATIVES: usize = 5;
const SKIP_NEGATIVES: usize = 2;
const EPOCHS: usize = 20;
const ALPHA: f64 = 0.025;
const MIN_ALPHA: f64 = 0.0001;
const MIN_SONGS: usize = 50;
/// Newest plays read.
pub const MAX_PLAYS: usize = 20_000;
pub const TRAIN_EVERY_MS: i64 = 20 * 60 * 60_000;
const QUEUE_RANKS: f64 = 3.0;
const HOME_WEIGHT: f64 = 0.25;
const TABLE: usize = 100_000;

pub type Vector = [f32; DIM];

pub struct Play {
    pub song_id: String,
    pub end_ms: i64,
    pub play_ms: i64,
}

pub struct Skip {
    pub song_id: String,
    pub at_ms: i64,
}

struct Session {
    songs: Vec<String>,
    from_ms: i64,
    to_ms: i64,
}

/// `java.util.Random`.
struct JavaRandom(u64);

impl JavaRandom {
    const MASK: u64 = (1 << 48) - 1;

    fn new(seed: u64) -> Self {
        Self((seed ^ 0x5_DEEC_E66D) & Self::MASK)
    }

    fn bits(&mut self, n: u32) -> i32 {
        self.0 = self.0.wrapping_mul(0x5_DEEC_E66D).wrapping_add(0xB) & Self::MASK;
        (self.0 >> (48 - n)) as u32 as i32
    }

    fn below(&mut self, bound: usize) -> usize {
        let bound = bound as i32;
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.bits(31))) >> 31) as usize;
        }
        loop {
            let bits = self.bits(31);
            let val = bits % bound;
            if bits.wrapping_sub(val).wrapping_add(bound - 1) >= 0 {
                return val as usize;
            }
        }
    }

    fn float(&mut self) -> f32 {
        self.bits(24) as f32 / (1 << 24) as f32
    }
}

fn sessions(plays: &[Play]) -> Vec<Session> {
    let mut sorted: Vec<&Play> = plays.iter().collect();
    sorted.sort_by_key(|p| p.end_ms);
    let mut out: Vec<Session> = Vec::new();
    for p in sorted {
        let start = p.end_ms - p.play_ms.max(0);
        match out.last_mut() {
            Some(s) if start - s.to_ms <= SESSION_GAP_MS => {
                s.songs.push(p.song_id.clone());
                s.to_ms = p.end_ms;
            }
            _ => out.push(Session {
                songs: vec![p.song_id.clone()],
                from_ms: start,
                to_ms: p.end_ms,
            }),
        }
    }
    out
}

fn vocabulary(plays: &[Play], skips: &[Skip]) -> Vec<String> {
    let mut all: Vec<(&str, i64)> = plays.iter().map(|p| (p.song_id.as_str(), p.end_ms)).collect();
    all.extend(skips.iter().map(|s| (s.song_id.as_str(), s.at_ms)));
    all.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    let mut seen = HashSet::new();
    all.into_iter()
        .filter(|(id, _)| seen.insert(*id))
        .take(MAX_SONGS)
        .map(|(id, _)| id.to_owned())
        .collect()
}

/// Which session each skip belongs to: the nearest within the gap.
fn skip_sessions(sessions: &[Session], skips: &[&Skip]) -> HashMap<usize, Vec<String>> {
    let mut out: HashMap<usize, Vec<String>> = HashMap::new();
    for k in skips {
        let gap = |s: &Session| (s.from_ms - k.at_ms).max(k.at_ms - s.to_ms).max(0);
        let nearest = sessions.iter().enumerate().min_by_key(|(_, s)| gap(s));
        if let Some((i, s)) = nearest {
            if gap(s) <= SESSION_GAP_MS {
                out.entry(i).or_default().push(k.song_id.clone());
            }
        }
    }
    out
}

fn step(v: &Vector, u: &mut Vector, label: f32, alpha: f32, grad: &mut Vector) {
    let dot: f64 = (0..DIM).map(|d| f64::from(v[d] * u[d])).sum();
    let g = ((f64::from(label) - 1.0 / (1.0 + (-dot.clamp(-6.0, 6.0)).exp())) * f64::from(alpha))
        as f32;
    for d in 0..DIM {
        grad[d] += g * u[d];
        u[d] += g * v[d];
    }
}

fn add(v: &mut Vector, grad: &Vector) {
    v.iter_mut().zip(grad).for_each(|(v, g)| *v += g);
}

fn negative_table(counts: &[u32], rnd: &mut JavaRandom) -> Vec<usize> {
    let weights: Vec<f64> = counts.iter().map(|c| f64::from(*c).powf(0.75)).collect();
    let sum: f64 = weights.iter().sum();
    if sum <= 0.0 {
        return vec![0];
    }
    let mut out = Vec::with_capacity(TABLE);
    let mut i = 0;
    let mut acc = weights[0] / sum;
    for k in 0..TABLE {
        out.push(i);
        if (k + 1) as f64 / TABLE as f64 > acc && i + 1 < weights.len() {
            i += 1;
            acc += weights[i] / sum;
        }
    }
    for k in (1..TABLE).rev() {
        out.swap(k, rnd.below(k + 1));
    }
    out
}

fn normalised(mut v: Vector) -> Option<Vector> {
    let s: f64 = v.iter().map(|x| f64::from(x * x)).sum();
    if s <= 0.0 || s.is_nan() {
        return None;
    }
    let n = s.sqrt() as f32;
    v.iter_mut().for_each(|x| *x /= n);
    Some(v)
}

/// `None` until fifty different songs have been played in company.
pub fn train(
    plays: &[Play],
    skips: &[Skip],
    artist_of: &HashMap<String, String>,
) -> Option<SongMap> {
    let vocab = vocabulary(plays, skips);
    let index: HashMap<&str, usize> =
        vocab.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
    let all = sessions(plays);
    let known: Vec<&Skip> =
        skips.iter().filter(|s| index.contains_key(s.song_id.as_str())).collect();
    let by_session = skip_sessions(&all, &known);
    let kept: Vec<(Vec<usize>, Vec<usize>)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let songs: Vec<usize> =
                s.songs.iter().filter_map(|id| index.get(id.as_str()).copied()).collect();
            if songs.len() < 2 {
                return None;
            }
            let mut negatives = Vec::new();
            for id in by_session.get(&i).into_iter().flatten() {
                let n = index[id.as_str()];
                if !negatives.contains(&n) {
                    negatives.push(n);
                }
            }
            Some((songs, negatives))
        })
        .collect();
    // In order: the mean of so many small numbers depends on it in its last digits.
    let mut exported: BTreeSet<usize> =
        kept.iter().flat_map(|(songs, _)| songs.iter().copied()).collect();
    if exported.len() < MIN_SONGS {
        return None;
    }
    let mut rnd = JavaRandom::new(1907);
    let mut input: Vec<Vector> =
        vocab.iter().map(|_| std::array::from_fn(|_| (rnd.float() - 0.5) / DIM as f32)).collect();
    let mut output: Vec<Vector> = vec![[0.0; DIM]; vocab.len()];
    let mut counts = vec![0u32; vocab.len()];
    kept.iter().flat_map(|(songs, _)| songs).for_each(|i| counts[*i] += 1);
    let table = negative_table(&counts, &mut rnd);
    let total = (EPOCHS * kept.iter().map(|(songs, _)| songs.len()).sum::<usize>()) as f64;
    let mut done = 0usize;
    for _ in 0..EPOCHS {
        for (ids, negatives) in &kept {
            for (c, &center) in ids.iter().enumerate() {
                let alpha = (ALPHA - (ALPHA - MIN_ALPHA) * done as f64 / total) as f32;
                done += 1;
                for &other in &ids[c.saturating_sub(WINDOW)..=(c + WINDOW).min(ids.len() - 1)] {
                    if other == center {
                        continue;
                    }
                    let mut grad = [0.0; DIM];
                    step(&input[center], &mut output[other], 1.0, alpha, &mut grad);
                    for _ in 0..NEGATIVES {
                        let neg = table[rnd.below(table.len())];
                        if neg != other {
                            step(&input[center], &mut output[neg], 0.0, alpha, &mut grad);
                        }
                    }
                    add(&mut input[center], &grad);
                }
                if negatives.is_empty() {
                    continue;
                }
                for _ in 0..SKIP_NEGATIVES {
                    let neg = negatives[rnd.below(negatives.len())];
                    if neg == center {
                        continue;
                    }
                    let mut grad = [0.0; DIM];
                    step(&input[center], &mut output[neg], 0.0, alpha, &mut grad);
                    add(&mut input[center], &grad);
                    let mut grad = [0.0; DIM];
                    step(&input[neg], &mut output[center], 0.0, alpha, &mut grad);
                    add(&mut input[neg], &grad);
                    exported.insert(neg);
                }
            }
        }
    }
    let mut mean = [0.0f32; DIM];
    for &i in &exported {
        (0..DIM).for_each(|d| mean[d] += input[i][d] / exported.len() as f32);
    }
    let songs = exported
        .into_iter()
        .filter_map(|i| {
            Some((vocab[i].clone(), normalised(std::array::from_fn(|d| input[i][d] - mean[d]))?))
        })
        .collect();
    Some(SongMap::new(songs, artist_of))
}

#[derive(Debug, Clone, Default)]
pub struct SongMap {
    songs: BTreeMap<String, Vector>,
    artist_of: HashMap<String, String>,
    artists: HashMap<String, Vector>,
}

impl SongMap {
    fn new(songs: BTreeMap<String, Vector>, artist_of: &HashMap<String, String>) -> Self {
        let artist_of: HashMap<String, String> = songs
            .keys()
            .filter_map(|id| Some((id.clone(), name_key(artist_of.get(id).map(String::as_str))?)))
            .collect();
        let mut sums: HashMap<String, Vector> = HashMap::new();
        for (id, v) in &songs {
            if let Some(a) = artist_of.get(id) {
                add(sums.entry(a.clone()).or_insert([0.0; DIM]), v);
            }
        }
        let artists = sums.into_iter().filter_map(|(a, v)| Some((a, normalised(v)?))).collect();
        Self { songs, artist_of, artists }
    }

    pub fn len(&self) -> usize {
        self.songs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    fn of(&self, id: &str, artist: Option<&str>) -> Option<&Vector> {
        self.songs.get(id).or_else(|| self.artists.get(&name_key(artist)?))
    }

    /// The point the last songs heard (id, singer) leave the listener at.
    pub fn here(&self, last_heard: &[(String, Option<String>)]) -> Option<Here<'_>> {
        let mut seen: Vec<&(String, Option<String>)> = Vec::new();
        for s in last_heard {
            if seen.len() < WINDOW && !seen.contains(&s) {
                seen.push(s);
            }
        }
        let mut sum = [0.0; DIM];
        for (id, artist) in seen {
            if let Some(v) = self.of(id, artist.as_deref()) {
                add(&mut sum, v);
            }
        }
        Some(Here { map: self, query: normalised(sum)? })
    }

    /// One line per song: id, singer, coordinates.
    pub fn encode(&self) -> String {
        let mut out = String::new();
        for (id, v) in &self.songs {
            let artist =
                self.artist_of.get(id).map_or("", String::as_str).replace(['\t', '\n'], " ");
            let nums: Vec<String> = v.iter().map(f32::to_string).collect();
            out += &format!("{id}\t{artist}\t{}\n", nums.join(","));
        }
        out
    }

    pub fn decode(text: &str) -> Option<Self> {
        let mut songs = BTreeMap::new();
        let mut artist_of = HashMap::new();
        for line in text.lines() {
            let p: Vec<&str> = line.split('\t').collect();
            let [id, artist, nums] = p[..] else { return None };
            let v: Vec<f32> = nums.split(',').map(str::parse).collect::<Result<_, _>>().ok()?;
            let v: Vector = v.try_into().ok()?;
            if v.iter().any(|x| !x.is_finite()) {
                return None;
            }
            songs.insert(id.to_owned(), v);
            artist_of.insert(id.to_owned(), artist.to_owned());
        }
        Some(Self::new(songs, &artist_of))
    }
}

pub struct Here<'a> {
    map: &'a SongMap,
    query: Vector,
}

impl Here<'_> {
    pub fn similarity(&self, id: &str, artist: Option<&str>) -> Option<f64> {
        let v = self.map.of(id, artist)?;
        let dot: f64 = (0..DIM).map(|d| f64::from(self.query[d] * v[d])).sum();
        Some(dot.clamp(-1.0, 1.0))
    }

    /// Places a song moves up for being close.
    pub fn ranks(&self, id: &str, artist: Option<&str>) -> f64 {
        self.similarity(id, artist).unwrap_or(0.0).max(0.0) * QUEUE_RANKS
    }

    pub fn home_lift(&self, id: &str, artist: Option<&str>) -> f64 {
        self.similarity(id, artist).unwrap_or(0.0).max(0.0) * HOME_WEIGHT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_random_matches_the_jvm() {
        // new java.util.Random(42): nextInt(10) ×5
        let mut r = JavaRandom::new(42);
        assert_eq!((0..5).map(|_| r.below(10)).collect::<Vec<_>>(), [0, 3, 8, 4, 0]);
    }

    #[test]
    fn songs_played_together_end_up_close() {
        let mut plays = Vec::new();
        let mut at = 0;
        for round in 0..40i64 {
            let group = round % 2;
            at += 3 * 3_600_000;
            for k in 0..15i64 {
                at += 200_000;
                plays.push(Play {
                    song_id: format!("g{group}-{}", (k * 7 + round) % 30),
                    end_ms: at,
                    play_ms: 200_000,
                });
            }
        }
        let artists =
            plays.iter().map(|p| (p.song_id.clone(), format!("Singer {}", p.song_id))).collect();
        let map = train(&plays, &[], &artists).unwrap();
        let map = SongMap::decode(&map.encode()).unwrap();
        assert_eq!(map.len(), 60);
        let here = map.here(&[("g0-1".into(), None), ("g0-2".into(), None)]).unwrap();
        let mean = |g: i32| {
            (3..30).map(|i| here.similarity(&format!("g{g}-{i}"), None).unwrap()).sum::<f64>()
                / 27.0
        };
        assert!(mean(0) > mean(1) + 0.5, "{} {}", mean(0), mean(1));
        assert!(train(&plays[..15], &[], &artists).is_none());
    }
}
