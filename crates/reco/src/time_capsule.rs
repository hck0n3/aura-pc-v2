//! What was heard a year ago and in the year before. Port of `reco/TimeCapsule.kt`, with the two
//! rankings by time heard its shelves are read with.

use std::collections::HashMap;
use std::ops::Range;

use crate::calendar::{civil, day_of, year_before};
use crate::types::{Clock, Play, Song, DAY_MS};

const WINDOW_DAYS: i64 = 7;
pub const ONE_YEAR_MIN: usize = 5;
pub const YEAR_MIN: usize = 10;
pub const SIZE: usize = 25;
/// Read before the hidden ones are taken out.
pub const FETCH: usize = 40;

/// The local days `from..to` as moments.
fn moments(clock: Clock, days: Range<i64>) -> Range<i64> {
    days.start * DAY_MS - clock.offset_ms..days.end * DAY_MS - clock.offset_ms
}

/// A week either side of this date a year ago.
pub fn one_year_ago(clock: Clock) -> Range<i64> {
    let then = year_before(clock.day_of(clock.now_ms));
    moments(clock, then - WINDOW_DAYS..then + WINDOW_DAYS + 1)
}

/// Last year's number, and the whole of it.
pub fn last_year(clock: Clock) -> (i64, Range<i64>) {
    let year = civil(clock.day_of(clock.now_ms)).0;
    (year - 1, moments(clock, day_of(year - 1, 1, 1)..day_of(year, 1, 1)))
}

/// The songs heard for longest in a stretch of time.
pub fn most_played(plays: &[Play], when: Range<i64>, limit: usize) -> Vec<Song> {
    let mut songs: HashMap<&str, (i64, usize)> = HashMap::new();
    for (i, p) in plays.iter().enumerate().filter(|(_, p)| when.contains(&p.at_ms)) {
        songs.entry(&p.song.id).or_insert((0, i)).0 += p.play_ms;
    }
    let mut out: Vec<(i64, usize)> = songs.into_values().collect();
    out.sort_by_key(|(ms, at)| (std::cmp::Reverse(*ms), *at));
    out.into_iter().take(limit).map(|(_, at)| plays[at].song.clone()).collect()
}

/// The songs heard before and hardly at all in the last month, the most heard first.
pub fn forgotten(plays: &[Play], now_ms: i64, limit: usize) -> Vec<Song> {
    let month = now_ms - 30 * DAY_MS;
    let mut songs: HashMap<&str, (i64, i64, usize)> = HashMap::new();
    for (i, p) in plays.iter().enumerate() {
        let s = songs.entry(&p.song.id).or_insert((0, 0, i));
        if p.at_ms < month {
            s.0 += p.play_ms;
        } else {
            s.1 += p.play_ms;
        }
    }
    let mut out: Vec<_> =
        songs.into_values().filter(|(old, new, _)| *old > 0 && new * 5 < *old).collect();
    out.sort_by_key(|(old, _, at)| (std::cmp::Reverse(*old), *at));
    out.into_iter().take(limit).map(|(.., at)| plays[at].song.clone()).collect()
}

/// A shelf with too few songs is not shown.
pub fn shelf<T>(mut songs: Vec<T>, min: usize) -> Vec<T> {
    if songs.len() < min {
        songs.clear();
    }
    songs.truncate(SIZE);
    songs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_are_local_days() {
        let hour = 3_600_000;
        // 23:00 of 24 December in Honduras, already the 25th in UTC.
        let clock =
            Clock { now_ms: day_of(2026, 12, 25) * DAY_MS + 5 * hour, offset_ms: -6 * hour };
        let then = one_year_ago(clock);
        assert_eq!(then.start, day_of(2025, 12, 17) * DAY_MS + 6 * hour);
        assert_eq!(then.end, day_of(2026, 1, 1) * DAY_MS + 6 * hour);
        assert_eq!(last_year(clock).0, 2025);
        assert_eq!(last_year(clock).1.start, day_of(2025, 1, 1) * DAY_MS + 6 * hour);
    }

    #[test]
    fn time_heard_decides() {
        let play = |id: &str, at_ms, play_ms| Play {
            song: Song { id: id.into(), ..Song::default() },
            at_ms,
            play_ms,
        };
        let now = 100 * DAY_MS;
        let plays = [
            play("new", now, 900),
            play("short", 5, 10),
            play("short", 6, 10),
            play("long", 7, 500),
            play("back", 8, 100),
            play("back", now, 100),
        ];
        let ids = |songs: Vec<Song>| songs.into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(most_played(&plays, 0..10, 2)), ["long", "back"]);
        assert_eq!(ids(forgotten(&plays, now, 9)), ["long", "short"]);
        assert!(shelf(vec![1, 2], 3).is_empty());
    }
}
