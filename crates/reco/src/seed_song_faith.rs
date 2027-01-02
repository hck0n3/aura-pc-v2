//! Which of the chosen singer's songs share the faith of the one chosen: a singer may have changed.
//! Port of `reco/SeedSongFaith.kt`.

use std::collections::HashSet;

use crate::genre_lane::is_christian_genre;
use crate::rx;
use crate::seed_artist_study::{own_words_christian, plainly_faith};
use crate::text::{fold, hit};

#[derive(Debug, Clone)]
pub struct Album {
    pub title: String,
    pub genre: Option<String>,
    /// ISO date.
    pub released: Option<String>,
}

#[derive(Debug, Default)]
pub struct Chosen<'a> {
    pub title: &'a str,
    pub album: Option<&'a str>,
}

/// What is known when the queue starts.
#[derive(Debug, Default)]
pub struct Known {
    /// The listener's own correction.
    pub corrected: Option<bool>,
    pub queue: Option<bool>,
    pub voted: Option<bool>,
    pub hint_only: bool,
    /// The biography tells of music before their faith.
    pub secular_past: bool,
}

pub struct SeedSongFaith {
    proven: Option<bool>,
    christian_albums: HashSet<String>,
    secular_albums: HashSet<String>,
    pub queue_christian: Option<bool>,
}

fn album_key(album: &str) -> String {
    let plain = rx!(r"(?i)\s+-\s+(single|ep)\s*$").replace_all(album, "");
    fold(&rx!(r"[(\[][^)\]]*[)\]]").replace_all(&plain, " "))
}

fn says_faith(title: &str, album: Option<&str>) -> bool {
    own_words_christian(&[Some(title), album].into_iter().flatten().collect::<Vec<_>>().join(" "))
}

impl SeedSongFaith {
    pub fn new(chosen: &Chosen, known: &Known, albums: &[Album]) -> Self {
        let proven = known.voted.filter(|v| *v || !known.hint_only);
        let christian_albums: HashSet<String> = albums
            .iter()
            .filter(|a| a.genre.as_deref().is_some_and(is_christian_genre))
            .map(|a| album_key(&a.title))
            .collect();
        let day = |a: &Album| a.released.as_ref().map(|r| r.chars().take(10).collect::<String>());
        let turned = albums
            .iter()
            .filter(|a| {
                christian_albums.contains(&album_key(&a.title)) || own_words_christian(&a.title)
            })
            .filter_map(day)
            .min();
        let secular_albums = match turned.filter(|_| known.secular_past) {
            None => HashSet::new(),
            Some(turned) => albums
                .iter()
                .filter(|a| a.genre.as_deref().is_some_and(|g| !g.trim().is_empty()))
                .filter(|a| day(a).is_some_and(|d| d < turned))
                .map(|a| album_key(&a.title))
                .filter(|k| !christian_albums.contains(k))
                .collect(),
        };
        let words =
            [Some(chosen.title), chosen.album].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let queue_christian = if known.corrected.is_some() {
            known.corrected
        } else if proven == Some(true)
            || chosen.album.is_some_and(|a| christian_albums.contains(&album_key(a)))
            || plainly_faith(&words)
        {
            Some(true)
        } else if proven == Some(false) {
            Some(false)
        } else if known.queue == Some(true) || says_faith(chosen.title, chosen.album) {
            Some(true)
        } else if known.queue == Some(false) || known.voted == Some(false) {
            (christian_albums.len() < 2).then_some(false)
        } else {
            None
        };
        Self { proven, christian_albums, secular_albums, queue_christian }
    }

    /// `guests`: the faith of the other singers, when it is proven.
    pub fn fits(&self, title: &str, album: Option<&str>, guests: &[Option<bool>]) -> bool {
        let Some(christian) = self.queue_christian else { return true };
        let key = album.map(album_key).filter(|k| !k.is_empty());
        let in_set = |set: &HashSet<String>| key.as_ref().is_some_and(|k| set.contains(k));
        let christian_song = says_faith(title, album) || in_set(&self.christian_albums);
        if !christian {
            return !christian_song && !guests.contains(&Some(true));
        }
        christian_song
            || (self.proven != Some(false)
                && !guests.contains(&Some(false))
                && !in_set(&self.secular_albums))
    }
}

pub fn secular_past(description: Option<&str>) -> bool {
    let past = rx!(concat!(
        r"(?<!\p{L})((musica|carrera|cantante|artista|musico|etapa|canciones|music|career|artist|singer)\s+(secular(es)?|mundan[oa]s?)|secular\s+(music|career|artist|singer)|",
        r"convirti\p{L}*\s+(al|a)\s+(cristian\p{L}*|evangel\p{L}*|cristo|dios|senor)|",
        r"conversion\s+(al|a)\s+(cristian\p{L}*|cristo|dios)|converted\s+to\s+christ\p{L}*|(became|becoming)\s+a\s+(born\s+again\s+)?christian)(?!\p{L})"
    ));
    description.is_some_and(|d| hit(past, &fold(d)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_singer_keeps_only_the_songs_since() {
        let album = |title: &str, genre: &str, released: &str| Album {
            title: title.into(),
            genre: Some(genre.into()),
            released: Some(released.into()),
        };
        let albums = [
            album("Noche", "Urbano latino", "2008-01-01"),
            album("Luz (Deluxe)", "Christian", "2015-01-01"),
        ];
        let known = Known { voted: Some(true), secular_past: true, ..Default::default() };
        let rule =
            SeedSongFaith::new(&Chosen { title: "Luz", album: Some("Luz") }, &known, &albums);
        assert_eq!(rule.queue_christian, Some(true));
        assert!(!rule.fits("Baila", Some("Noche"), &[]));
        assert!(rule.fits("Volver", Some("Luz"), &[]));
        assert!(!rule.fits("Volver", None, &[Some(false)]));
    }
}
