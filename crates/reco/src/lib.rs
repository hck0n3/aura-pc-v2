//! What Aura knows about music, ported from Aura for Android so both apps decide the same: which style a
//! song is, what a request asks for, what fits after what is playing.
//!
//! Everything here is pure. No network, no disk, no clock: callers pass the time and what they have stored.
//! One module per Kotlin file, same names, so a change on either side is easy to find on the other.

pub mod tables;
pub mod text;

// Classification and "Pedir música".
pub mod ai_music;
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

// The smart queue, radio, likes and dislikes. The memories are `types::Prefs`, in Android's text formats.
pub mod affinity_engine;
pub mod artist_faith;
pub mod artist_sources;
pub mod artist_spacing;
pub mod artist_taste_edits;
pub mod aura_candidates;
pub mod beats;
pub mod browse_burst;
pub mod collection_continuation;
pub mod context_lane;
pub mod context_pattern;
pub mod context_profile;
pub mod dislikes;
pub mod exact_style;
pub mod hour_taste;
pub mod match_order;
pub mod on_repeat;
pub mod queue_model;
pub mod queue_outcomes;
pub mod queue_stats;
pub mod quick_skip_log;
pub mod ranking;
pub mod route_taste;
pub mod seed_artist_first;
pub mod seed_artist_study;
pub mod seed_song_faith;
pub mod session_moment;
pub mod session_style;
pub mod skip_memory;
pub mod soft_like_log;
pub mod song_chain;
pub mod song_key;
pub mod song_map;
pub mod tail_rerank;
pub mod types;

// Home, the lists Aura makes by itself, the radio of an artist and the search.
pub mod artist_radio_mix;
pub mod calendar;
pub mod day_mix;
pub mod discovery_plan;
pub mod home_impressions;
pub mod listenbrainz_taste;
pub mod onboarding_genres;
pub mod search_memory;
pub mod seasonal_shelf;
pub mod suggestion_fit;
pub mod suggestion_memory;
pub mod taste_mix;
pub mod taste_seeds;
pub mod time_capsule;
