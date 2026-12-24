//! Songs made with AI: left out of a request, unless it asks for them or the user already keeps music
//! of that artist. What is known: a list of channels, and what YouTube says of each song asked about.

use std::collections::{HashMap, HashSet};

use crate::rx;
use crate::text::hit;
use crate::types::{key, Artist};

const CLEAN_DAYS: i64 = 14;
pub const MAX_NOTES: usize = 6_000;
const ARTIST_MIN_MARKED: usize = 3;
pub const MAX_ASKED: usize = 60;

/// What YouTube said of a song on `day` (days since 1970).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub ai: bool,
    pub day: i64,
    pub artist_id: Option<String>,
}

pub fn encode(note: &Note) -> String {
    let artist = note.artist_id.as_deref().unwrap_or_default();
    format!("{} {} {artist}", u8::from(note.ai), note.day).trim_end().to_string()
}

pub fn decode(row: &str) -> Option<Note> {
    let mut parts = row.split(' ');
    let ai = parts.next()? == "1";
    let day = parts.next()?.parse().ok()?;
    Some(Note { ai, day, artist_id: parts.next().filter(|a| !a.is_empty()).map(String::from) })
}

pub struct Track<'a> {
    pub id: &'a str,
    pub artists: &'a [Artist],
}

/// The artists the user keeps music of.
#[derive(Debug, Clone, Default)]
pub struct Own {
    ids: HashSet<String>,
    names: HashSet<String>,
    names_without_channel: HashSet<String>,
}

impl Own {
    pub fn new<'a>(artists: impl IntoIterator<Item = &'a Artist>) -> Self {
        let mut own = Self::default();
        for a in artists {
            own.names.insert(key(&a.name));
            match a.id.as_ref().filter(|id| id.starts_with("UC")) {
                Some(id) => own.ids.insert(id.clone()),
                None => own.names_without_channel.insert(key(&a.name)),
            };
        }
        own
    }

    fn has(&self, a: &Artist) -> bool {
        match a.id.as_deref().filter(|id| !id.trim().is_empty()) {
            Some(id) => self.ids.contains(id) || self.names_without_channel.contains(&key(&a.name)),
            None => self.names.contains(&key(&a.name)),
        }
    }
}

pub struct Knowledge<'a> {
    listed: &'a HashSet<&'a str>,
    notes: HashMap<String, Note>,
    learned: HashSet<String>,
    own: Own,
}

impl<'a> Knowledge<'a> {
    pub fn new(listed: &'a HashSet<&'a str>, notes: HashMap<String, Note>, own: Own) -> Self {
        let mut by_artist: HashMap<&str, (usize, usize)> = HashMap::new();
        for note in notes.values() {
            if let Some(id) = &note.artist_id {
                let (marked, all) = by_artist.entry(id).or_default();
                *marked += usize::from(note.ai);
                *all += 1;
            }
        }
        let learned = by_artist
            .into_iter()
            .filter(|(_, (marked, all))| *marked >= ARTIST_MIN_MARKED && marked * 2 > *all)
            .map(|(id, _)| id.to_string())
            .collect();
        Self { listed, notes, learned, own }
    }

    fn spares(&self, t: &Track) -> bool {
        t.artists.iter().any(|a| self.own.has(a))
    }

    pub fn is_ai(&self, t: &Track) -> bool {
        let artist = t.artists.first().and_then(|a| a.id.as_deref());
        !self.spares(t)
            && (self.notes.get(t.id).is_some_and(|n| n.ai)
                || artist.is_some_and(|id| self.listed.contains(id) || self.learned.contains(id)))
    }

    pub fn is_answered(&self, t: &Track) -> bool {
        self.notes.contains_key(t.id) || self.spares(t)
    }

    /// Whether YouTube should be asked about the song: unknown, or answered too long ago.
    pub fn worth_asking(&self, t: &Track, today: i64) -> bool {
        let in_catalogue = t.id.len() == 11
            && t.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        let fresh = |n: &Note| (0..CLEAN_DAYS).contains(&(today - n.day));
        in_catalogue
            && !self.spares(t)
            && !self.is_ai(t)
            && !self.notes.get(t.id).is_some_and(fresh)
    }
}

/// Whether the request wants music made with AI.
pub fn asked_for(prompt: &str) -> bool {
    let asks = rx!(
        r"(?i)(?<![\p{L}\p{N}])(ia|ai|suno|udio|inteligencia artificial|artificial intelligence)(?![\p{L}\p{N}])"
    );
    let refuses = rx!(
        r"(?i)(?<![\p{L}\p{N}])(sin|nada|no|ni|excepto|menos|without|not|except)\s+(\p{L}+\s+){0,4}(ia|ai|suno|udio|inteligencia artificial|artificial intelligence)(?![\p{L}\p{N}])"
    );
    hit(asks, prompt) && !hit(refuses, prompt)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by(id: &str, name: &str) -> Vec<Artist> {
        vec![Artist { id: Some(id.into()), name: name.into() }]
    }

    #[test]
    fn an_artist_is_learned_from_their_songs() {
        let note = |ai| Note { ai, day: 100, artist_id: Some("UCx".into()) };
        let notes = |n: usize| (0..n).map(|i| (format!("s{i}"), note(true))).collect();
        let listed = HashSet::from(["UClisted"]);
        let (x, listed_artist) = (by("UCx", "X"), by("UClisted", "L"));
        let song = Track { id: "new", artists: &x };
        assert!(!Knowledge::new(&listed, notes(2), Own::default()).is_ai(&song));
        let known = Knowledge::new(&listed, notes(3), Own::default());
        assert!(known.is_ai(&song));
        assert!(known.is_ai(&Track { id: "other", artists: &listed_artist }));
        assert!(!Knowledge::new(&listed, notes(3), Own::new(&x)).is_ai(&song));
    }

    #[test]
    fn a_song_is_asked_about_once_in_two_weeks() {
        let listed = HashSet::new();
        let artists = by("UCx", "X");
        let song = Track { id: "abcdefghijk", artists: &artists };
        let note = Note { ai: false, day: 100, artist_id: None };
        assert_eq!(decode(&encode(&note)), Some(note.clone()));
        let known =
            Knowledge::new(&listed, HashMap::from([(song.id.into(), note)]), Own::default());
        assert!(!known.worth_asking(&song, 113));
        assert!(known.worth_asking(&song, 114));
    }

    #[test]
    fn hears_who_wants_ai_music() {
        assert!(asked_for("música hecha con IA"));
        assert!(!asked_for("rock sin nada de IA"));
        assert!(!asked_for("salsa"));
    }
}
