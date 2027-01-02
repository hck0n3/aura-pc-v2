//! What the titles of each artist have said about their style. Port of the pure part of
//! `reco/ArtistStyleMemory.kt`; the rows (artist to "style:count,...,#seen") are stored by the caller in
//! Android's own format.

use crate::music_style;
use crate::rx;
use crate::text::fold;
use indexmap::IndexMap;
use std::collections::HashMap;

pub const MIN_EVIDENCE: i32 = 2;
pub const MIN_SHARE: f64 = 0.7;
pub const MAX_ARTISTS: usize = 4000;
const MAX_SEEN: usize = 40;

/// Artist key to how many titles said each style.
pub type Memory = HashMap<String, IndexMap<String, i32>>;

pub fn key(artist: Option<&str>) -> Option<String> {
    artist.map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty())
}

/// The text that proves the style, without remix or version tags, so two uploads of it count once.
pub fn evidence_of(title: Option<&str>, album: Option<&str>, style: &str) -> Option<String> {
    let tag = rx!(r"(?i)[(\[][^)\]]*\b(?:version|versión|remix|mix)\b[^)\]]*[)\]]");
    let plain = |s: Option<&str>| s.map(|s| tag.replace_all(s, " ").into_owned());
    let (title, album) = (plain(title), plain(album));
    let says = |s: &str| music_style::from_text(s) == Some(style);
    let both: Vec<&str> = [&title, &album].into_iter().flatten().map(String::as_str).collect();
    let source = if title.as_deref().is_some_and(says) {
        title.as_deref()
    } else if album.as_deref().is_some_and(says) {
        album.as_deref()
    } else if says(&both.join(" ")) {
        title.as_deref()
    } else {
        None
    }?;
    let base = fold(&rx!(r"[(\[][^)\]]*[)\]]").replace_all(source, " "));
    Some(if base.is_empty() { fold(source) } else { base }).filter(|s| !s.is_empty())
}

pub(crate) fn leader(counts: &IndexMap<String, i32>) -> Option<String> {
    let total: i32 = counts.values().sum();
    if total < MIN_EVIDENCE {
        return None;
    }
    let mut best: Option<(&String, i32)> = None;
    for (id, n) in counts {
        if best.is_none_or(|(_, b)| *n > b) {
            best = Some((id, *n));
        }
    }
    best.filter(|(_, n)| f64::from(*n) / f64::from(total) >= MIN_SHARE).map(|(id, _)| id.clone())
}

pub fn style_of(memory: &Memory, artist: Option<&str>) -> Option<String> {
    leader(memory.get(&key(artist)?)?)
}

pub fn merged(memory: &Memory, observations: &[(String, String)], max_artists: usize) -> Memory {
    let mut out = memory.clone();
    for (artist, style) in observations {
        let Some(k) = key(Some(artist)) else { continue };
        if out.contains_key(&k) || out.len() < max_artists {
            *out.entry(k).or_default().entry(style.clone()).or_insert(0) += 1;
        }
    }
    out
}

pub fn encode(counts: &IndexMap<String, i32>) -> String {
    counts.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(",")
}

pub fn decode(value: &str) -> IndexMap<String, i32> {
    value
        .split(',')
        .filter_map(|part| {
            let (id, n) = part.rsplit_once(':')?;
            Some((id.to_string(), n.parse().ok()?)).filter(|(id, _): &(String, i32)| !id.is_empty())
        })
        .collect()
}

fn seen_of(value: &str) -> Vec<String> {
    let seen = value.split(',').find_map(|p| p.strip_prefix('#')).unwrap_or("");
    seen.split('.').filter(|h| !h.is_empty()).map(String::from).collect()
}

/// Java's `String.hashCode` in hex, so rows written by either app are read by the other.
fn hash_of(evidence: &str) -> String {
    let h =
        evidence.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)));
    format!("{h:x}")
}

/// The stored rows that change after these `(artist, style)` observations. `evidence[i]` is what proved
/// observation `i` ([`evidence_of`]); the same evidence never counts twice.
pub fn learn(
    rows: &HashMap<String, String>,
    observations: &[(String, String)],
    evidence: &[Option<String>],
) -> Vec<(String, String)> {
    let mut seen: IndexMap<String, Vec<String>> = IndexMap::new();
    let mut fresh = Vec::new();
    for (i, (artist, style)) in observations.iter().enumerate() {
        let Some(k) = key(Some(artist)) else { continue };
        let known = seen
            .entry(k.clone())
            .or_insert_with(|| rows.get(&k).map(|v| seen_of(v)).unwrap_or_default());
        if let Some(hash) = evidence.get(i).cloned().flatten().map(|e| hash_of(&e)) {
            if known.contains(&hash) {
                continue;
            }
            known.push(hash);
        }
        fresh.push((k, style.clone()));
    }
    let before: Memory = rows.iter().map(|(k, v)| (k.clone(), decode(v))).collect();
    let after = merged(&before, &fresh, MAX_ARTISTS);
    crate::text::distinct(fresh.into_iter().map(|(k, _)| k))
        .into_iter()
        .filter_map(|k| {
            let counts = after.get(&k)?;
            if before.get(&k) == Some(counts) {
                return None;
            }
            let hashes = &seen[&k];
            let mut row = encode(counts);
            if !hashes.is_empty() {
                let from = hashes.len().saturating_sub(MAX_SEEN);
                row.push_str(&format!(",#{}", hashes[from..].join(".")));
            }
            Some((k, row))
        })
        .collect()
}
