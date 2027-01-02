//! Artists nobody listens to. Port of the pure part of `reco/ArtistPopularity.kt`.

use crate::artist_style_memory::key;
use std::collections::HashMap;

/// Fewer Last.fm listeners than this is an unknown artist.
pub const MIN_LISTENERS: i64 = 100;

/// `strict`: an artist Last.fm answered zero for is unknown too, and not just unanswered.
pub fn is_unknown_artist(
    listeners: &HashMap<String, i64>,
    artist: Option<&str>,
    strict: bool,
) -> bool {
    match key(artist).and_then(|k| listeners.get(&k)) {
        None => false,
        Some(n) if *n <= 0 => strict,
        Some(n) => *n < MIN_LISTENERS,
    }
}
