//! What Aura knows about music, ported from Aura for Android so both apps decide the same: which style a
//! song is, what a request asks for, what fits after what is playing.
//!
//! Everything here is pure. No network, no disk, no clock: callers pass the time and what they have stored.
//! One module per Kotlin file, same names, so a change on either side is easy to find on the other.

pub mod tables;
pub mod text;

// Classification and "Pedir música".
pub mod artist_language_memory;
pub mod artist_popularity;
pub mod artist_style_memory;
pub mod genre_lane;
pub mod live_version;
pub mod music_style;
pub mod no_repeat_key;
pub mod request;
pub mod style_continuity;
pub mod title_language;
