//! The mix of this moment: what is usually played on this day of the week at this time, and the name
//! its songs give it. Port of `reco/DayMixName.kt` and of the mix in `reco/TimeOfDayTaste.kt`.

use std::collections::{HashMap, HashSet};

use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::SeedableRng;

use crate::calendar::weekday;
use crate::exact_style::Facts;
use crate::hour_taste::{bucket_of, CANDIDATES, MIN_SONGS};
use crate::music_style::WORSHIP;
use crate::types::{counts, largest, Clock, Play, Song};

const HOUR_SHARE: usize = 8;
pub const SIZE: usize = 12;
/// Two measures of one song agree within this share.
const TEMPO_AGREE: f64 = 0.04;
const ENERGETIC_BPM: f64 = 105.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Morning,
    Afternoon,
    Night,
    LateNight,
}

impl Part {
    pub fn of(hour: i64) -> Self {
        match hour {
            0..=4 => Part::LateNight,
            5..=11 => Part::Morning,
            12..=18 => Part::Afternoon,
            _ => Part::Night,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Part::Morning => "morning",
            Part::Afternoon => "afternoon",
            Part::Night => "night",
            Part::LateNight => "late_night",
        }
    }
}

fn top<'a>(plays: impl Iterator<Item = &'a Play>) -> Vec<String> {
    let mut songs: HashMap<&str, (usize, i64)> = HashMap::new();
    for p in plays {
        let s = songs.entry(&p.song.id).or_insert((0, i64::MIN));
        *s = (s.0 + 1, s.1.max(p.at_ms));
    }
    let mut out: Vec<_> = songs.into_iter().collect();
    out.sort_by(|(a, x), (b, y)| y.cmp(x).then(a.cmp(b)));
    out.into_iter().take(CANDIDATES).map(|(id, _)| id.to_owned()).collect()
}

/// The songs most played on this day of the week at this part of the day.
pub fn of_this_day(plays: &[Play], clock: Clock) -> Vec<String> {
    let (day, part) = (weekday(clock.day_of(clock.now_ms)), Part::of(clock.hour()));
    top(plays.iter().filter(|p| {
        Part::of(clock.hour_of(p.at_ms)) == part && weekday(clock.day_of(p.at_ms)) == day
    }))
}

/// The songs most played at this time, any day.
pub fn of_this_hour(plays: &[Play], clock: Clock) -> Vec<String> {
    let bucket = bucket_of(clock.hour());
    top(plays.iter().filter(|p| bucket_of(clock.hour_of(p.at_ms)) == bucket))
}

/// Most of the mix from this time's own songs, the rest from `pool`. The same all through `seed`.
/// `None`: too few songs of this time.
pub fn mix<T: Clone>(own: &[T], pool: &[T], seed: u64, id: impl Fn(&T) -> &str) -> Option<Vec<T>> {
    let unseen = |songs: &[T], seen: &mut HashSet<String>| -> Vec<T> {
        songs.iter().filter(|s| seen.insert(id(s).to_owned())).cloned().collect()
    };
    let mut own = unseen(own, &mut HashSet::new());
    if own.len() < MIN_SONGS {
        return None;
    }
    own.shuffle(&mut StdRng::seed_from_u64(seed));
    own.truncate(HOUR_SHARE);
    let mut taken: HashSet<String> = own.iter().map(|s| id(s).to_owned()).collect();
    let mut rest = unseen(pool, &mut taken);
    rest.shuffle(&mut StdRng::seed_from_u64(seed));
    own.extend(rest);
    own.truncate(SIZE);
    own.shuffle(&mut StdRng::seed_from_u64(seed.wrapping_add(1)));
    Some(own)
}

/// The start and the end of a song both measured slow, and alike.
pub fn is_slow(start: Option<f64>, end: Option<f64>) -> bool {
    let bpms: Vec<f64> = [start, end].into_iter().flatten().filter(|b| *b > 0.0).collect();
    let top = bpms.iter().copied().fold(0.0, f64::max);
    let low = bpms.iter().copied().fold(f64::MAX, f64::min);
    !bpms.is_empty() && top - low <= TEMPO_AGREE * top && top < ENERGETIC_BPM
}

/// What a mix is called, beside its day and its hour.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Label {
    pub style: Option<String>,
    pub praise: bool,
    pub calm: bool,
}

#[derive(Debug, Clone)]
struct About {
    style: Option<String>,
    christian: bool,
    slow: bool,
}

fn label(facts: &[About]) -> Label {
    let most = |n: usize| n * 2 > facts.len();
    let style = largest(&counts(facts.iter().filter_map(|f| f.style.clone())))
        .filter(|(_, n)| most(*n))
        .map(|(style, _)| style);
    let worship = style.as_deref() == Some(WORSHIP);
    let praise = most(facts.iter().filter(|f| f.christian).count()) && (style.is_none() || worship);
    let style = style.filter(|_| !worship);
    let calm = (praise || style.is_some()) && most(facts.iter().filter(|f| f.slow).count());
    Label { style, praise, calm }
}

/// The name of a mix, and its songs: one called praise keeps only the Christian ones.
pub fn named<T: Clone>(
    songs: &[T],
    facts: &Facts,
    song_of: impl Fn(&T) -> Song,
    slow: impl Fn(&str) -> bool,
) -> (Label, Vec<T>) {
    let about: Vec<About> = songs
        .iter()
        .map(|s| {
            let song = song_of(s);
            About {
                style: facts.style_or_learned(&song),
                christian: facts.faith_of(&song) == Some(true),
                slow: slow(&song.id),
            }
        })
        .collect();
    let whole = label(&about);
    if !whole.praise {
        return (whole, songs.to_vec());
    }
    let (kept, about): (Vec<T>, Vec<About>) =
        songs.iter().cloned().zip(about).filter(|(_, a)| a.christian).unzip();
    if kept.len() < MIN_SONGS {
        return (Label::default(), songs.to_vec());
    }
    (label(&about), kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::DAY_MS;

    fn play(id: &str, at_ms: i64) -> Play {
        let song = Song { id: id.into(), title: id.into(), ..Song::default() };
        Play { song, at_ms, play_ms: 1 }
    }

    #[test]
    fn a_day_of_the_week_has_its_own_songs() {
        // 1970-01-08 was a Thursday; it is 20:00.
        let clock = Clock { now_ms: 7 * DAY_MS + 20 * 3_600_000, offset_ms: 0 };
        let last_week = clock.now_ms - 7 * DAY_MS;
        let plays = [
            play("thursday", last_week),
            play("thursday", last_week + 1),
            play("late", last_week + 5 * 3_600_000),
            play("yesterday", clock.now_ms - DAY_MS),
        ];
        assert_eq!(of_this_day(&plays, clock), ["thursday"]);
        assert_eq!(of_this_hour(&plays, clock), ["thursday", "yesterday", "late"]);
    }

    #[test]
    fn most_of_the_mix_is_of_this_time_and_it_does_not_change() {
        let own: Vec<String> = (0..10).map(|i| format!("own{i}")).collect();
        let pool: Vec<String> = (0..20).map(|i| format!("pool{i}")).chain(own.clone()).collect();
        let mixed = mix(&own, &pool, 7, |s| s).unwrap();
        assert_eq!(mixed.len(), SIZE);
        assert!(mixed.iter().filter(|s| s.starts_with("own")).count() >= HOUR_SHARE);
        assert_eq!(mixed.iter().collect::<HashSet<_>>().len(), SIZE);
        assert_eq!(Some(mixed), mix(&own, &pool, 7, |s| s));
        assert_eq!(mix(&own[..3], &pool, 7, |s| s), None);
    }

    #[test]
    fn the_songs_name_the_mix() {
        let about = |style: Option<&str>, christian, slow| About {
            style: style.map(str::to_owned),
            christian,
            slow,
        };
        let salsa = [about(Some("salsa"), false, true), about(Some("salsa"), false, true)];
        assert_eq!(label(&salsa), Label { style: Some("salsa".into()), praise: false, calm: true });
        let praise = [about(Some(WORSHIP), true, false), about(None, true, true)];
        assert_eq!(label(&praise), Label { style: None, praise: true, calm: false });
        assert_eq!(label(&[about(Some("salsa"), false, true), about(None, false, true)]), {
            Label::default()
        });
        assert!(is_slow(Some(80.0), Some(82.0)) && is_slow(Some(80.0), None));
        assert!(!is_slow(Some(80.0), Some(100.0)) && !is_slow(Some(120.0), None));
        assert!(!is_slow(None, None));
    }
}
