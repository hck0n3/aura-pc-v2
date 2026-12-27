//! The Aura subscription on the desktop: the same Gumroad keys, the same license server and the same
//! rules as the Android app (`hck0n3/aura-hi-res-v2`, packages `license` and `tvlink`).
//!
//! - [`logic`]: the state machine (demo, active, expired, offline grace). Pure.
//! - [`backend`]: the license server (`/verify`, `/demo`).
//! - [`link`]: the one-use QR code the phone scans, and the sealed blobs behind it. Pure.
//! - [`local`]: the phone over the shared Wi-Fi, when the relay fails.
//! - [`person`]: whose device it is, for the server to count people. Pure.
//! - [`relay`]: the socket that waits for the phone while the code is on screen.
//!
//! Nothing here logs, and nothing returns an error carrying a key, an email, a code or a session.
//! What is stored where is the app's business (`src-tauri/src/license.rs`).

pub mod backend;
pub mod link;
pub mod local;
pub mod logic;
pub mod person;
pub mod relay;
