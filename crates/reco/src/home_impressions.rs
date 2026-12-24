//! What Home showed again and again without being opened goes last. Port of `reco/HomeImpressions.kt`.

use std::collections::HashSet;

use crate::types::{oldest_beyond, Prefs};

const SINK_SHOWS: u32 = 5;
const SINK_DAYS: u32 = 3;
const CAP: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    shows: u32,
    days: u32,
    last_day: i64,
}

fn decode(value: &str) -> Option<Entry> {
    let mut parts = value.split(',');
    let entry = Entry {
        shows: parts.next()?.parse().ok()?,
        days: parts.next()?.parse().ok()?,
        last_day: parts.next()?.parse().ok()?,
    };
    parts.next().is_none().then_some(entry)
}

/// These were on screen today. Once a visit for each is the caller's to keep.
pub fn shown<'a>(prefs: &mut Prefs, ids: impl IntoIterator<Item = &'a str>, day: i64) {
    for id in ids.into_iter().filter(|id| !id.trim().is_empty()) {
        let next = match prefs.get(id).and_then(|v| decode(v)) {
            None => Entry { shows: 1, days: 1, last_day: day },
            Some(e) => Entry {
                shows: e.shows + 1,
                days: e.days + u32::from(e.last_day != day),
                last_day: day,
            },
        };
        prefs.insert(id.to_owned(), format!("{},{},{}", next.shows, next.days, next.last_day));
    }
    let last = |v: &String| decode(v).map_or(i64::MIN, |e| e.last_day);
    let seen = prefs.iter().map(|(id, v)| (id.clone(), last(v))).collect();
    for id in oldest_beyond(seen, CAP) {
        prefs.remove(&id);
    }
}

/// It was opened: it starts over.
pub fn tapped(prefs: &mut Prefs, id: &str) {
    prefs.remove(id);
}

/// Shown at least five times on three days and never opened.
pub fn sunk(prefs: &Prefs) -> HashSet<String> {
    let tired = |e: Entry| e.shows >= SINK_SHOWS && e.days >= SINK_DAYS;
    prefs.iter().filter(|(_, v)| decode(v).is_some_and(tired)).map(|(id, _)| id.clone()).collect()
}

pub fn sink_last<T>(items: Vec<T>, sunk: &HashSet<String>, id: impl Fn(&T) -> &str) -> Vec<T> {
    let (down, mut up): (Vec<T>, Vec<T>) = items.into_iter().partition(|i| sunk.contains(id(i)));
    up.extend(down);
    up
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_for_days_goes_last_until_opened() {
        let mut prefs = Prefs::new();
        for day in [1, 1, 1, 1, 2] {
            shown(&mut prefs, ["a"], day);
        }
        assert!(sunk(&prefs).is_empty(), "five times, but on two days");
        shown(&mut prefs, ["a", "b", " "], 3);
        assert_eq!(prefs["a"], "6,3,3");
        assert_eq!(sink_last(vec!["a", "b"], &sunk(&prefs), |s| s), ["b", "a"]);
        tapped(&mut prefs, "a");
        assert!(sunk(&prefs).is_empty());
    }

    #[test]
    fn the_oldest_are_forgotten() {
        let mut prefs = Prefs::new();
        shown(&mut prefs, ["old"], 1);
        let ids: Vec<String> = (0..CAP).map(|i| i.to_string()).collect();
        shown(&mut prefs, ids.iter().map(String::as_str), 2);
        assert_eq!(prefs.len(), CAP);
        assert!(!prefs.contains_key("old"));
    }
}
