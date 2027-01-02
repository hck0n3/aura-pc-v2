//! The music of the time of year. Port of `reco/SeasonalShelf.kt` and of the listener's faith read in
//! `viewmodels/SeasonalHomeViewModel.kt`.

use std::collections::{HashMap, HashSet};

use crate::calendar::{civil, day_of};
use crate::exact_style::Facts;
use crate::suggestion_fit::TASTE_FAITH_SHARE;
use crate::types::{Play, Song};

pub const LISTENING_DAYS: i64 = 30;
const FAITH_MIN_KNOWN_SONGS: usize = 3;
/// The shelf's length.
pub const SHOWN: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Season {
    NewYear,
    Winter,
    Valentine,
    HolyWeek,
    Spring,
    MothersDay,
    Summer,
    Autumn,
    Christmas,
}

impl Season {
    pub fn key(self) -> &'static str {
        match self {
            Season::NewYear => "new_year",
            Season::Winter => "winter",
            Season::Valentine => "valentine",
            Season::HolyWeek => "holy_week",
            Season::Spring => "spring",
            Season::MothersDay => "mothers_day",
            Season::Summer => "summer",
            Season::Autumn => "autumn",
            Season::Christmas => "christmas",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taste {
    Christian,
    Secular,
    Both,
}

/// The day since the epoch of a year's Easter Sunday.
pub fn easter_sunday(year: i64) -> i64 {
    let (a, b, c) = (year % 19, year / 100, year % 100);
    let (d, e) = (b / 4, b % 4);
    let g = (b - (b + 8) / 25 + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    day_of(year, n / 31, n % 31 + 1)
}

pub fn is_southern(country: &str) -> bool {
    const COUNTRIES: &[&str] = &[
        "AR", "CL", "UY", "PY", "BO", "PE", "BR", "AU", "NZ", "ZA", "NA", "BW", "ZW", "MZ", "LS",
        "SZ", "MG",
    ];
    COUNTRIES.contains(&country.trim().to_uppercase().as_str())
}

/// The season of a local day since the epoch.
pub fn season_of(day: i64, southern: bool) -> Season {
    match (northern(day), southern) {
        (Season::Winter, true) => Season::Summer,
        (Season::Summer, true) => Season::Winter,
        (Season::Spring, true) => Season::Autumn,
        (Season::Autumn, true) => Season::Spring,
        (season, _) => season,
    }
}

fn northern(day: i64) -> Season {
    let (year, month, of_month) = civil(day);
    let easter = easter_sunday(year);
    if (easter - 9..=easter + 1).contains(&day) {
        return Season::HolyWeek;
    }
    match month * 100 + of_month {
        ..=106 | 1226.. => Season::NewYear,
        1201.. => Season::Christmas,
        ..=131 => Season::Winter,
        ..=214 => Season::Valentine,
        ..=319 => Season::Winter,
        ..=430 => Season::Spring,
        ..=531 => Season::MothersDay,
        ..=620 => Season::Spring,
        ..=922 => Season::Summer,
        _ => Season::Autumn,
    }
}

/// What a song's own faith is, when anything says it.
fn faith_of(facts: &Facts, song: &Song) -> Option<bool> {
    if facts.christian(song) {
        Some(true)
    } else {
        facts.faith_of(song).filter(|christian| !christian)
    }
}

/// Whether the shelf looks for Christian music, for the rest, or for both.
pub fn taste_of(facts: &Facts, plays: &[Play]) -> Taste {
    let mut known: HashMap<&str, Option<bool>> = HashMap::new();
    for p in plays {
        known.entry(&p.song.id).or_insert_with(|| faith_of(facts, &p.song));
    }
    if known.values().flatten().count() < FAITH_MIN_KNOWN_SONGS {
        return Taste::Both;
    }
    let timed = plays.iter().any(|p| p.play_ms > 0);
    let (mut christian, mut total) = (0, 0);
    for p in plays {
        let Some(faith) = known[p.song.id.as_str()] else { continue };
        let weight = if timed { p.play_ms.max(0) } else { 1 };
        total += weight;
        christian += if faith { weight } else { 0 };
    }
    share(christian, total)
}

pub fn share(christian: i64, total: i64) -> Taste {
    if total <= 0 {
        Taste::Both
    } else if christian as f64 >= TASTE_FAITH_SHARE * total as f64 {
        Taste::Christian
    } else if christian * 5 < total {
        Taste::Secular
    } else {
        Taste::Both
    }
}

/// What to search for.
pub fn queries(season: Season, taste: Taste, spanish: bool) -> Vec<&'static str> {
    match taste {
        Taste::Christian => vec![query(season, true, spanish)],
        Taste::Secular => vec![query(season, false, spanish)],
        Taste::Both => vec![query(season, true, spanish), query(season, false, spanish)],
    }
}

pub fn query(season: Season, christian: bool, spanish: bool) -> &'static str {
    // Christian, then the rest.
    let (faith, rest) = match (season, spanish) {
        (Season::NewYear, true) => ("alabanzas de año nuevo", "música para año nuevo"),
        (Season::Winter, true) => ("música cristiana de invierno", "música de invierno"),
        (Season::Valentine, true) => {
            ("canciones cristianas de amor", "canciones de amor san valentín")
        }
        (Season::HolyWeek, true) => ("alabanzas de semana santa", "música para semana santa"),
        (Season::Spring, true) => ("música cristiana de primavera", "música de primavera"),
        (Season::MothersDay, true) => {
            ("canciones cristianas para las madres", "canciones para el día de las madres")
        }
        (Season::Summer, true) => ("música cristiana de verano", "música de verano"),
        (Season::Autumn, true) => ("música cristiana de otoño", "música de otoño"),
        (Season::Christmas, true) => ("música cristiana de navidad", "música navideña"),
        (Season::NewYear, false) => ("christian new year worship", "new year party songs"),
        (Season::Winter, false) => ("christian winter songs", "winter songs"),
        (Season::Valentine, false) => ("christian love songs", "valentine's day love songs"),
        (Season::HolyWeek, false) => ("easter worship songs", "easter songs"),
        (Season::Spring, false) => ("christian spring songs", "spring songs"),
        (Season::MothersDay, false) => ("christian mother's day songs", "mother's day songs"),
        (Season::Summer, false) => ("christian summer songs", "summer hits"),
        (Season::Autumn, false) => ("christian autumn songs", "autumn songs"),
        (Season::Christmas, false) => ("christian christmas songs", "christmas songs"),
    };
    if christian {
        faith
    } else {
        rest
    }
}

/// One of each search in turn, without repeats, up to [`SHOWN`].
pub fn interleave<T>(lists: Vec<Vec<T>>, id: impl Fn(&T) -> &str) -> Vec<T> {
    let mut seen = HashSet::new();
    let mut lists: Vec<_> = lists.into_iter().map(Vec::into_iter).collect();
    let mut out = Vec::new();
    loop {
        let round: Vec<T> = lists.iter_mut().filter_map(Iterator::next).collect();
        if round.is_empty() || out.len() >= SHOWN {
            out.truncate(SHOWN);
            return out;
        }
        out.extend(round.into_iter().filter(|t| seen.insert(id(t).to_owned())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_of_the_year_has_its_music() {
        let on = |m, d| season_of(day_of(2026, m, d), false);
        assert_eq!(on(12, 24), Season::Christmas);
        assert_eq!(on(12, 26), Season::NewYear);
        assert_eq!(on(1, 6), Season::NewYear);
        assert_eq!(on(1, 7), Season::Winter);
        assert_eq!(on(2, 14), Season::Valentine);
        assert_eq!(on(5, 31), Season::MothersDay);
        assert_eq!(on(9, 23), Season::Autumn);
        assert_eq!(civil(easter_sunday(2026)), (2026, 4, 5));
        assert_eq!(on(3, 27), Season::HolyWeek);
        assert_eq!(on(4, 6), Season::HolyWeek);
        assert_eq!(on(4, 7), Season::Spring);
        assert_eq!(season_of(day_of(2026, 7, 15), true), Season::Winter);
        assert!(is_southern(" ar ") && !is_southern("HN"));
    }

    #[test]
    fn the_faith_heard_decides_the_search() {
        assert_eq!(share(9, 10), Taste::Christian);
        assert_eq!(share(2, 10), Taste::Both);
        assert_eq!(share(1, 10), Taste::Secular);
        assert_eq!(share(0, 0), Taste::Both);
        assert_eq!(queries(Season::Christmas, Taste::Both, true).len(), 2);
    }

    #[test]
    fn both_searches_share_the_shelf() {
        let lists = vec![vec!["a", "b", "c"], vec!["a", "d"]];
        assert_eq!(interleave(lists, |s| s), ["a", "b", "d", "c"]);
    }
}
