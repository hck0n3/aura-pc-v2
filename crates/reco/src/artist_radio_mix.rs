//! An artist's radio: one of theirs, then two by similar artists. Port of `playback/ArtistRadioMix.kt`,
//! made in one go instead of page by page.

use std::collections::{HashMap, HashSet};

use crate::live_version::fold_marks;
use crate::no_repeat_key;
use crate::rx;
use crate::skip_memory::is_derivative;
use crate::text::{hit, squeeze};
use crate::types::Song;

/// One of every three is the artist's.
const PATTERN: usize = 3;
/// Songs taken from one similar artist.
pub const PER_ARTIST: usize = 5;
/// Similar artists whose songs are asked for.
pub const SIMILAR: usize = 5;
/// With this many the artist's songs do not follow one another just to make it longer.
const ENOUGH: usize = 24;
const ALT_SAMPLE: usize = 10;
/// The same artist rests for two songs.
const WINDOW: usize = 2;

pub fn artist_key(name: Option<&str>) -> Option<String> {
    Some(no_repeat_key::normalize_artist(name?)).filter(|k| !k.is_empty())
}

fn song_key(song: &Song) -> String {
    let key = no_repeat_key::of(&song.title, song.primary());
    let (title, artist) = key.rsplit_once('|').unwrap_or((&key, ""));
    let version = rx!(
        r"(?<![\p{L}\p{N}])(en vivo|en directo|directo|en concierto|live|unplugged|acustico|acoustic|acustic|remix|remixed)(?![\p{L}\p{N}])"
    );
    format!("{}|{artist}", squeeze(&version.replace_all(title, " ")))
}

/// Live, acoustic, a remix, a karaoke: not the recording people know.
fn is_alt(song: &Song) -> bool {
    let album = song.album_title.as_deref();
    let version = rx!(
        r"(?<![\p{L}\p{N}])(en vivo|en directo|en concierto|live|unplugged|acustico|acoustic|remix|remixed)(?![\p{L}\p{N}])"
    );
    let says = |t: &str| hit(version, &fold_marks(t));
    says(&song.title) || album.is_some_and(says) || is_derivative(&[Some(&song.title), album])
}

struct Entry<T> {
    item: T,
    key: String,
    artist: Option<String>,
    /// Videos after songs, other versions after both.
    tier: usize,
    alt: bool,
}

/// `own`: the artist's best known songs. `rest`: their radio and the songs of similar artists, one
/// list each; the artist's own songs among them count as theirs.
pub fn mix<T>(
    name: &str,
    own: Vec<T>,
    rest: Vec<Vec<T>>,
    song: impl Fn(&T) -> Song,
    is_video: impl Fn(&T) -> bool,
) -> Vec<T> {
    let seed = artist_key(Some(name));
    let entry = |item: T| {
        let song = song(&item);
        let alt = is_alt(&song);
        Entry {
            key: song_key(&song),
            artist: artist_key(song.primary()),
            tier: usize::from(alt) * 2 + usize::from(is_video(&item)),
            alt,
            item,
        }
    };
    let mut own: Vec<Entry<T>> = own.into_iter().map(entry).collect();
    // An artist of live recordings is heard live.
    let head = &own[..own.len().min(ALT_SAMPLE)];
    let likes_alt = !own.is_empty() && head.iter().filter(|e| e.alt).count() * 2 >= head.len();
    let mut similar: Vec<(String, Vec<Entry<T>>)> = Vec::new();
    for list in rest {
        for e in list.into_iter().map(entry) {
            if e.artist.is_some() && e.artist == seed {
                own.push(e);
                continue;
            }
            let artist = e.artist.clone().unwrap_or_default();
            match similar.iter_mut().find(|(a, _)| *a == artist) {
                Some((_, songs)) if songs.len() >= PER_ARTIST => {}
                Some((_, songs)) => songs.push(e),
                None => similar.push((artist, vec![e])),
            }
        }
    }
    if likes_alt {
        own.iter_mut().chain(similar.iter_mut().flat_map(|(_, s)| s)).for_each(|e| e.tier %= 2);
    }

    let mut heard: HashSet<String> = HashSet::new();
    let mut last_use: HashMap<String, usize> = HashMap::new();
    let mut recent: Vec<Option<String>> = Vec::new();
    let mut out = Vec::new();
    loop {
        own.retain(|e| !heard.contains(&e.key));
        similar.iter_mut().for_each(|(_, songs)| songs.retain(|e| !heard.contains(&e.key)));
        similar.retain(|(_, songs)| !songs.is_empty());
        let last = recent.last().cloned().flatten();
        let resting: Vec<&String> = recent.iter().rev().take(WINDOW).flatten().collect();
        let turn = |free: &dyn Fn(&String) -> bool| {
            let ready = similar.iter().enumerate().filter(|(_, (a, _))| a.is_empty() || free(a));
            ready.min_by_key(|(_, (a, _))| last_use.get(a).map_or(0, |at| at + 1)).map(|(i, _)| i)
        };
        let next_similar =
            turn(&|a| !resting.contains(&a)).or_else(|| turn(&|a| Some(a) != last.as_ref()));
        let own_rests = last.is_some() && last == seed;
        let own_turn = out.len() % PATTERN == 0;
        let from_own = !own.is_empty()
            && ((own_turn && !own_rests)
                || (next_similar.is_none() && (!own_rests || out.len() < ENOUGH)));
        let picked = if from_own {
            own.remove(best(&own))
        } else if let Some(i) = next_similar {
            last_use.insert(similar[i].0.clone(), out.len());
            let songs = &mut similar[i].1;
            songs.remove(best(songs))
        } else {
            return out;
        };
        heard.insert(picked.key);
        recent.push(picked.artist);
        out.push(picked.item);
    }
}

fn best<T>(songs: &[Entry<T>]) -> usize {
    (0..songs.len()).min_by_key(|i| songs[*i].tier).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Artist;

    fn song(title: &str, artist: &str) -> Song {
        let artists = vec![Artist { id: None, name: artist.into() }];
        Song { id: format!("{title}{artist}"), title: title.into(), artists, ..Song::default() }
    }

    fn titles(songs: &[Song]) -> Vec<&str> {
        songs.iter().map(|s| s.title.as_str()).collect()
    }

    #[test]
    fn one_of_theirs_and_two_of_others() {
        let own = (1..=4).map(|i| song(&format!("Own {i}"), "Barak")).collect();
        let others = ["Uno", "Dos", "Tres"]
            .map(|a| (1..=2).map(|i| song(&format!("{a} {i}"), a)).collect::<Vec<_>>());
        let got = mix("Barak", own, others.to_vec(), Song::clone, |_| false);
        assert_eq!(
            titles(&got),
            [
                "Own 1", "Uno 1", "Dos 1", "Own 2", "Tres 1", "Uno 2", "Own 3", "Dos 2", "Tres 2",
                "Own 4"
            ]
        );
    }

    #[test]
    fn the_known_recording_goes_first_and_the_same_song_once() {
        let own =
            vec![song("Cielo (En Vivo)", "Barak"), song("Cielo", "Barak"), song("Fuego", "Barak")];
        let got = mix("Barak", own, vec![], Song::clone, |_| false);
        assert_eq!(titles(&got), ["Cielo", "Fuego"], "alone, it is still a radio");
    }

    #[test]
    fn their_songs_in_the_radio_are_theirs() {
        let radio = vec![song("Own", "Barak"), song("Other", "Uno")];
        let got = mix("Barak", vec![], vec![radio], Song::clone, |_| false);
        assert_eq!(titles(&got), ["Own", "Other"]);
    }
}
