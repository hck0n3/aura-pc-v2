//! The language each artist's titles are written in. Port of the pure part of
//! `reco/ArtistLanguageMemory.kt`.

pub use crate::artist_style_memory::decode;
pub use crate::artist_style_memory::Memory;
use crate::artist_style_memory::{encode, key, leader, merged, MAX_ARTISTS};
use std::collections::HashMap;

pub fn language_of(memory: &Memory, artist: Option<&str>) -> Option<String> {
    leader(memory.get(&key(artist)?)?)
}

/// The stored rows that change after these `(artist, language)` observations.
pub fn learn(
    rows: &HashMap<String, String>,
    observations: &[(String, String)],
) -> Vec<(String, String)> {
    let before: Memory = rows.iter().map(|(k, v)| (k.clone(), decode(v))).collect();
    let after = merged(&before, observations, MAX_ARTISTS);
    after
        .iter()
        .filter(|(k, counts)| before.get(*k) != Some(counts))
        .map(|(k, counts)| (k.clone(), encode(counts)))
        .collect()
}
