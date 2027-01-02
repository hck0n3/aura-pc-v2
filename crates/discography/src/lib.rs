//! Completes an artist's discography the way Aura for Android does: the stores say which releases
//! exist, YouTube Music is searched for each one it doesn't list, and only a release that is
//! provably this artist's, and whole, is added.

pub mod about;
pub mod accept;
pub mod apple;
pub mod build;
pub mod dedupe;
pub mod deezer;
pub mod engine;
pub mod item;
pub mod itunes;
pub mod kept;
pub mod latest;
pub mod list;
pub mod lists;
pub mod memory;
pub mod offered;
pub mod page;
pub mod prepared;
pub mod quality;
pub mod release;
pub mod side;
pub mod spotify;
pub mod stores;
pub mod titles;
pub mod videos;
pub mod web;
pub mod youtube;
