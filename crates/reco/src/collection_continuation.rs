//! What may follow a finished list: its language, its styles, its next radio seed. Port of
//! `reco/CollectionContinuation.kt`.

use std::collections::HashSet;

use rand::seq::SliceRandom;
use rand::Rng;

use crate::genre_lane::STYLE_WORSHIP;
use crate::types::{counts, largest};
use crate::{music_style, title_language};

const MIN_DECIDED: usize = 4;
const DOMINANT_SHARE: f64 = 0.8;
const STYLE_FLOOR: f64 = 0.15;

pub fn is_collection(anchored: bool, pool: usize) -> bool {
    !anchored && pool > 1
}

fn distinct(items: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    items.iter().filter(|i| seen.insert(*i)).cloned().collect()
}

/// Seeds not used yet first, then the ones that were.
pub fn rotate_seeds(candidates: &[String], used: &[String], max: usize) -> Vec<String> {
    let (old, mut fresh): (Vec<_>, Vec<_>) =
        distinct(candidates).into_iter().partition(|c| used.contains(c));
    fresh.extend(old);
    fresh.truncate(max);
    fresh
}

pub fn fallback_seed(
    current: Option<&str>,
    collection: &[String],
    used: &[String],
    anchored: bool,
    rng: &mut impl Rng,
) -> Option<String> {
    let current = current.map(str::to_owned);
    if !is_collection(anchored, collection.len())
        || current.as_ref().is_some_and(|c| collection.contains(c))
    {
        return current;
    }
    let unused: Vec<&String> = collection.iter().filter(|c| !used.contains(c)).collect();
    unused.choose(rng).copied().or_else(|| collection.choose(rng)).cloned().or(current)
}

pub fn dominant_language(titles: &[String]) -> Option<&'static str> {
    let decided: Vec<_> = titles.iter().filter_map(|t| title_language::detect(t)).collect();
    if decided.len() < MIN_DECIDED {
        return None;
    }
    let total = decided.len() as f64;
    let (lang, n) = largest(&counts(decided))?;
    (n as f64 / total >= DOMINANT_SHARE).then_some(lang)
}

pub fn off_language(dominant: Option<&str>, text: &str) -> bool {
    let (Some(dominant), Some(lang)) = (dominant, title_language::detect(text)) else {
        return false;
    };
    lang != dominant
}

pub fn allowed_styles(tracks: &[Option<String>], title: Option<&str>) -> Option<HashSet<String>> {
    if let Some(style) = title {
        return Some([style.to_owned()].into());
    }
    let known: Vec<String> = tracks.iter().flatten().cloned().collect();
    if known.len() < MIN_DECIDED {
        return None;
    }
    let total = known.len() as f64;
    let kept: HashSet<String> = counts(known)
        .into_iter()
        .filter(|(_, n)| *n as f64 / total >= STYLE_FLOOR)
        .map(|(s, _)| s)
        .collect();
    (!kept.is_empty()).then_some(kept)
}

/// A list filed only as worship that is really, say, Christian salsa.
pub fn label_hides_style(
    allowed: Option<&HashSet<String>>,
    title: Option<&str>,
    exact: Option<&HashSet<String>>,
) -> bool {
    title.is_none()
        && allowed.is_some_and(|a| a.len() == 1 && a.contains(STYLE_WORSHIP))
        && exact.is_some_and(|e| e.iter().any(|s| !music_style::is_yielding(s)))
}

pub fn off_style(allowed: Option<&HashSet<String>>, style: Option<&str>) -> bool {
    matches!((allowed, style), (Some(allowed), Some(style)) if !allowed.contains(style))
}
