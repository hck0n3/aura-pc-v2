//! What a download becomes on disk. Aura ships no ffmpeg, so the two containers it writes are done
//! here: [`mp3`] encodes PCM with LAME, [`id3`] writes the tag in front of it, and [`mp4`] joins
//! YouTube's separate picture and sound into one file without touching either.
//!
//! Nothing in this crate knows about the network, the database or the UI.

pub mod id3;
pub mod mp3;
pub mod mp4;
pub mod wav;
