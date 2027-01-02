//! The songs that stand for a listener when looking for new ones. Port of `reco/RecoTasteSeeds.kt`
//! and `reco/TasteInputs.kt`.

use std::collections::HashSet;

use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};

use crate::artist_taste_edits::Edits;
use crate::dislikes::Disliked;
use crate::time_capsule::most_played;
use crate::types::{non_blank, Play, Song, DAY_MS};

const LAST_2_DAYS: usize = 10;
const LAST_7_DAYS: usize = 8;
const LAST_30_DAYS: usize = 6;
const LIKED: usize = 6;
const THIN_HISTORY: usize = 10;
/// The most played songs looked at of each stretch.
pub const PER_SOURCE: usize = 20;
const FALLBACK_POOL: usize = 12;
const FALLBACK_SEEDS: usize = 8;
const DAILY_MIXES: usize = 3;
const DAILY_POOL: usize = 9;

/// The songs that speak for the listener now, the last days first. What they asked to see less of
/// only fills a short list; what they asked to forget does not come at all.
pub fn seeds(
    plays: &[Play],
    liked: &[Song],
    disliked: &Disliked,
    edits: &Edits,
    now_ms: i64,
) -> Vec<Song> {
    let since = |days: i64| now_ms - days * DAY_MS;
    let heard = |from: i64| most_played(plays, from..i64::MAX, PER_SOURCE);
    let sources = [
        (heard(since(2)), since(2), LAST_2_DAYS),
        (heard(since(7)), since(7), LAST_7_DAYS),
        (heard(since(30)), since(30), LAST_30_DAYS),
        (heard(i64::MIN), 0, usize::MAX),
        (liked.iter().take(PER_SOURCE).cloned().collect(), 0, LIKED),
    ];
    let counts = |song: &Song, at: i64| {
        let Some(main) = song.artists.first() else { return true };
        !edits.forgets(main.id.as_deref(), Some(&main.name), at)
    };
    let select = |soft: bool| {
        let mut seen = HashSet::new();
        let mut out: Vec<Song> = Vec::new();
        for (songs, from, cap) in &sources {
            // Everything ever played only makes up for a short history.
            let cap =
                if *cap == usize::MAX { THIN_HISTORY.saturating_sub(out.len()) } else { *cap };
            let fits = songs.iter().filter(|s| {
                disliked.softened(Some(&s.id), &s.artists) == soft
                    && counts(s, s.saved_at_ms.unwrap_or(*from))
                    && !disliked.hides(s, None)
            });
            out.extend(fits.filter(|s| seen.insert(s.id.clone())).take(cap).cloned());
        }
        out
    };
    let mut own = select(false);
    if own.len() < THIN_HISTORY {
        own.extend(select(true).into_iter().take(THIN_HISTORY - own.len()));
    }
    own
}

/// A few of the first, in any order: each asks YouTube what is related to it.
pub fn asked(mut seeds: Vec<Song>, rng: &mut impl Rng) -> Vec<Song> {
    seeds.truncate(FALLBACK_POOL);
    seeds.shuffle(rng);
    seeds.truncate(FALLBACK_SEEDS);
    seeds
}

/// `count` of the best `pool`, each by a different artist, best first. The same all through `seed`.
pub fn different_artists<T: Clone>(
    ranked: &[T],
    seed: u64,
    count: usize,
    pool: usize,
    id: impl Fn(&T) -> &str,
    artist: impl Fn(&T) -> Option<&str>,
) -> Vec<T> {
    let mut seen = HashSet::new();
    let mut best: Vec<(usize, T)> = ranked
        .iter()
        .filter(|item| {
            seen.insert(match non_blank(artist(item)) {
                Some(artist) => artist.to_owned(),
                None => format!("\0{}", id(item)),
            })
        })
        .take(pool)
        .cloned()
        .enumerate()
        .collect();
    best.shuffle(&mut StdRng::seed_from_u64(seed));
    best.truncate(count);
    best.sort_by_key(|(place, _)| *place);
    best.into_iter().map(|(_, item)| item).collect()
}

/// The songs today's mixes start from.
pub fn of_the_day(ranked: &[Song], day: i64) -> Vec<Song> {
    different_artists(
        ranked,
        day as u64,
        DAILY_MIXES,
        DAILY_POOL,
        |s| &s.id,
        |s| s.artists.first()?.id.as_deref(),
    )
}

/// [`different_artists`] from three times as many, filled up with the best when there are not enough.
pub fn similar<T: Clone>(
    ranked: &[T],
    seed: u64,
    count: usize,
    id: impl Fn(&T) -> &str,
    artist: impl Fn(&T) -> Option<&str>,
) -> Vec<T> {
    let mut out = different_artists(ranked, seed, count, count * 3, &id, artist);
    let mut seen: HashSet<String> = out.iter().map(|i| id(i).to_owned()).collect();
    out.extend(ranked.iter().filter(|i| seen.insert(id(i).to_owned())).cloned());
    out.truncate(count);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Artist;

    fn song(id: &str, artist: &str) -> Song {
        let artists = vec![Artist { id: Some(artist.into()), name: artist.into() }];
        Song { id: id.into(), title: id.into(), artists, ..Song::default() }
    }

    #[test]
    fn the_last_days_speak_first_and_a_long_history_does_not_need_the_rest() {
        let now = 1_000 * DAY_MS;
        let play = |i: usize, days: i64| Play {
            song: song(&format!("{days}-{i}"), &format!("A{i}")),
            at_ms: now - days * DAY_MS + 1,
            play_ms: 1000,
        };
        let plays: Vec<Play> =
            [1, 5, 20, 300].iter().flat_map(|d| (0..12).map(|i| play(i, *d))).collect();
        let liked = [song("liked", "L")];
        let none = Disliked::default();
        let got = seeds(&plays, &liked, &none, &Edits::default(), now);
        let from = |d: &str| got.iter().filter(|s| s.id.starts_with(d)).count();
        assert_eq!((from("1-"), from("300-"), from("liked")), (12, 0, 1));
        assert!(got[0].id.starts_with("1-"));

        let old = seeds(&plays[36..], &liked, &none, &Edits::default(), now);
        assert_eq!(old.len(), THIN_HISTORY + 1);
    }

    #[test]
    fn a_days_mixes_start_from_different_artists() {
        let ranked: Vec<Song> =
            (0..20).map(|i| song(&format!("s{i}"), &format!("A{}", i / 2))).collect();
        let day = of_the_day(&ranked, 9);
        assert_eq!(day.len(), DAILY_MIXES);
        assert_eq!(day.iter().map(|s| s.primary()).collect::<HashSet<_>>().len(), 3);
        assert_eq!(day, of_the_day(&ranked, 9));
        assert!((0..9).any(|d| of_the_day(&ranked, d) != day));
        let few = similar(&ranked[..4], 1, 4, |s| &s.id, |s| s.primary());
        assert_eq!(few.len(), 4);
    }
}
