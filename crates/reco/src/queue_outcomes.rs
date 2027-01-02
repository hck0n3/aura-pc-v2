//! How well each singer's songs end when they play: +1 heard whole, negative when left early,
//! halved every month. Port of `playback/QueueOutcomes.kt`.

use std::collections::HashMap;

use crate::types::{name_key, Play, DAY_MS};

const HALF_LIFE_DAYS: f64 = 30.0;
const SKIP_PIVOT: f64 = 0.30;
const PRIOR: f64 = 2.0;
/// Newest listens read.
pub const ROWS: usize = 3000;
pub const RANKS: f64 = 6.0;

pub fn artist_outcomes(listens: &[Play], now_ms: i64) -> HashMap<String, f64> {
    let mut sums: HashMap<String, (f64, f64)> = HashMap::new();
    for l in listens {
        let Some(artist) = name_key(l.song.primary()) else { continue };
        if l.song.duration_secs <= 0 {
            continue;
        }
        let completion = (l.play_ms as f64 / (l.song.duration_secs * 1000) as f64).clamp(0.0, 1.0);
        let quality = (completion - SKIP_PIVOT) / (1.0 - SKIP_PIVOT);
        let age_days = (now_ms - l.at_ms).max(0) as f64 / DAY_MS as f64;
        let weight = 0.5f64.powf(age_days / HALF_LIFE_DAYS);
        let s = sums.entry(artist).or_default();
        s.0 += quality * weight;
        s.1 += weight;
    }
    sums.into_iter().map(|(a, (sum, weight))| (a, sum / (weight + PRIOR))).collect()
}
