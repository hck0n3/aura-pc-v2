//! The "Todo / Conocido / Descubrir" filter and why each song is there. Port of `MusicRequestFocus.kt` and
//! `MusicRequestReason.kt`.

use serde::{Deserialize, Serialize};

use super::song::Song;
use crate::no_repeat_key;
use crate::rx;
use crate::text::{distinct, sort_desc};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Focus {
    #[default]
    All,
    Familiar,
    Discover,
}

/// What the person has listened to, as the filter needs it.
pub trait Listener {
    fn is_familiar(&self, song: &Song) -> bool;
    fn is_played(&self, song: &Song) -> bool;
    fn familiarity(&self, song: &Song) -> f64;
}

pub const MIN_STRICT: usize = 4;

/// How many songs to look for so the filter still leaves a full batch.
pub fn candidates_for(focus: Focus, batch: usize) -> usize {
    match focus {
        Focus::All => batch,
        Focus::Familiar => batch * 3,
        Focus::Discover => batch * 2,
    }
}

/// With ONE artist the songs are what is known or new, not the artist.
pub fn fits(focus: Focus, song: &Song, who: &dyn Listener, one_artist: bool) -> bool {
    match focus {
        Focus::All => true,
        Focus::Familiar if one_artist => who.is_played(song),
        Focus::Familiar => who.is_familiar(song),
        Focus::Discover => !who.is_played(song) && (one_artist || !who.is_familiar(song)),
    }
}

/// The songs that pass, and whether there were too few. Nothing passes: all of them, never an empty list.
pub fn select(
    focus: Focus,
    songs: &[Song],
    who: &dyn Listener,
    one_artist: bool,
) -> (Vec<Song>, bool) {
    if focus == Focus::All {
        return (songs.to_vec(), false);
    }
    let mut kept: Vec<Song> =
        songs.iter().filter(|s| fits(focus, s, who, one_artist)).cloned().collect();
    if kept.is_empty() {
        return (songs.to_vec(), true);
    }
    if focus == Focus::Familiar {
        sort_desc(&mut kept, |s| who.familiarity(s));
    }
    let relaxed = kept.len() < MIN_STRICT;
    (kept, relaxed)
}

pub fn song_key(song: &Song) -> String {
    no_repeat_key::of(&song.title, song.primary())
}

/// The songs of `more` that are not in `base`, by id or by title and artist.
pub fn distinct_from(base: &[Song], more: Vec<Song>) -> Vec<Song> {
    let mut ids: HashSet<String> = base.iter().map(|s| s.id.clone()).collect();
    let mut keys: HashSet<String> = base.iter().map(song_key).collect();
    more.into_iter().filter(|s| ids.insert(s.id.clone()) && keys.insert(song_key(s))).collect()
}

/// "X - Topic" and "XVEVO" are the artist X.
pub fn artist_variants(name: &str) -> Vec<String> {
    let name = name.trim();
    let no_topic = rx!(r"(?i)\s*-\s*topic$").replace(name, "").trim().to_string();
    let n = no_topic.chars().count();
    let vevo = n > 5 && no_topic.to_lowercase().ends_with("vevo");
    let no_vevo = if vevo { crate::text::take(&no_topic, n - 4) } else { no_topic.clone() };
    let all = [name.to_string(), no_topic, no_vevo.trim().to_string()];
    distinct(all.into_iter().filter(|v| !v.is_empty()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Played,
    KnownArtist,
    NewToYou,
}

/// Said under each song. `knows_artists`: the taste profile could be read.
pub fn reason(
    song: &Song,
    who: &dyn Listener,
    one_artist: bool,
    knows_artists: bool,
) -> Option<Reason> {
    if who.is_played(song) {
        Some(Reason::Played)
    } else if !knows_artists {
        None
    } else if !one_artist && who.is_familiar(song) {
        Some(Reason::KnownArtist)
    } else {
        Some(Reason::NewToYou)
    }
}
