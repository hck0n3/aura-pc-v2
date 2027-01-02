//! What each playlist's suggestions already did: the songs turned down for that list, and those
//! seen under it on earlier days, so opening it another day brings others.
//! Port of `reco/SuggestionMemory.kt`.

use std::collections::HashSet;

const SHOWN_DAYS: i64 = 30;
const REJECTED_CAP: usize = 300;
const SHOWN_CAP: usize = 300;
/// Across every list.
const TOTAL_CAP: usize = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Rejected,
    Shown,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Entry {
    playlist: String,
    kind: Kind,
    song: String,
    day: i64,
}

/// A day in the future (the clock went back) is not recent.
fn is_recent(day: i64, today: i64) -> bool {
    (0..SHOWN_DAYS).contains(&(today - day))
}

/// `entries` plus `songs` for the list, each once (its first day is kept), within the caps.
pub fn added(
    mut entries: Vec<Entry>,
    playlist: &str,
    kind: Kind,
    songs: &[String],
    today: i64,
) -> Vec<Entry> {
    entries.retain(|e| e.kind != Kind::Shown || is_recent(e.day, today));
    let of_the_list = |e: &Entry| e.playlist == playlist && e.kind == kind;
    let mut known: HashSet<String> =
        entries.iter().filter(|e| of_the_list(e)).map(|e| e.song.clone()).collect();
    for song in songs.iter().filter(|s| !s.trim().is_empty()) {
        if known.insert(song.clone()) {
            entries.push(Entry { playlist: playlist.into(), kind, song: song.clone(), day: today });
        }
    }
    let cap = if kind == Kind::Rejected { REJECTED_CAP } else { SHOWN_CAP };
    drop_first(&mut entries, known.len().saturating_sub(cap), of_the_list);
    // What was only shown goes before anything the listener decided.
    let over = entries.len().saturating_sub(TOTAL_CAP);
    drop_first(&mut entries, over, |e| e.kind == Kind::Shown);
    let over = entries.len().saturating_sub(TOTAL_CAP);
    entries.drain(..over);
    entries
}

fn drop_first(entries: &mut Vec<Entry>, mut count: usize, which: impl Fn(&Entry) -> bool) {
    entries.retain(|e| {
        let go = count > 0 && which(e);
        count -= usize::from(go);
        !go
    });
}

/// It may be suggested for the list again.
pub fn forgiven(mut entries: Vec<Entry>, playlist: &str, song: &str) -> Vec<Entry> {
    entries.retain(|e| !(e.playlist == playlist && e.kind == Kind::Rejected && e.song == song));
    entries
}

pub fn rejected(entries: &[Entry], playlist: &str) -> HashSet<String> {
    let of_it = |e: &&Entry| e.playlist == playlist && e.kind == Kind::Rejected;
    entries.iter().filter(of_it).map(|e| e.song.clone()).collect()
}

/// Seen on an earlier day. Today's stay, so opening the list again the same day changes nothing.
pub fn shown_before(entries: &[Entry], playlist: &str, today: i64) -> HashSet<String> {
    let seen = |e: &&Entry| {
        e.playlist == playlist && e.kind == Kind::Shown && e.day != today && is_recent(e.day, today)
    };
    entries.iter().filter(seen).map(|e| e.song.clone()).collect()
}

pub fn encode(entries: &[Entry]) -> String {
    let line = |e: &Entry| {
        let kind = if e.kind == Kind::Rejected { "REJECTED" } else { "SHOWN" };
        format!("{}\t{kind}\t{}\t{}", e.playlist, e.song, e.day)
    };
    entries.iter().map(line).collect::<Vec<_>>().join("\n")
}

pub fn decode(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|line| {
            let [playlist, kind, song, day] = line.split('\t').collect::<Vec<_>>()[..] else {
                return None;
            };
            let kind = match kind {
                "REJECTED" => Kind::Rejected,
                "SHOWN" => Kind::Shown,
                _ => return None,
            };
            let named = !playlist.trim().is_empty() && !song.trim().is_empty();
            let day = day.parse().ok()?;
            named.then(|| Entry { playlist: playlist.into(), kind, song: song.into(), day })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(range: std::ops::Range<usize>) -> Vec<String> {
        range.map(|i| format!("s{i}")).collect()
    }

    #[test]
    fn a_song_turned_down_stays_out_of_that_list_until_forgiven() {
        let all = added(vec![], "A", Kind::Rejected, &ids(0..2), 10);
        assert_eq!(rejected(&all, "A").len(), 2);
        assert!(rejected(&all, "B").is_empty());
        let later = added(all, "B", Kind::Shown, &ids(0..1), 10_000);
        assert_eq!(rejected(&later, "A").len(), 2, "a decision has no end");
        assert_eq!(rejected(&forgiven(later, "A", "s0"), "A"), HashSet::from(["s1".to_owned()]));
    }

    #[test]
    fn what_was_seen_counts_from_the_next_day_and_for_a_month() {
        let all = added(vec![], "A", Kind::Shown, &ids(0..1), 10);
        let all = added(all, "A", Kind::Shown, &ids(0..2), 12);
        assert!(shown_before(&all, "A", 10).is_empty());
        assert_eq!(shown_before(&all, "A", 12), HashSet::from(["s0".to_owned()]));
        assert_eq!(shown_before(&all, "A", 39).len(), 2);
        assert_eq!(shown_before(&all, "A", 40), HashSet::from(["s1".to_owned()]));
    }

    #[test]
    fn the_oldest_go_first_and_decisions_last() {
        let all = added(vec![], "A", Kind::Shown, &ids(0..301), 1);
        assert!(all.len() == 300 && all[0].song == "s1");
        let mut all = Vec::new();
        for list in 0..20 {
            all = added(all, &format!("L{list}"), Kind::Shown, &ids(0..300), 1);
        }
        let all = added(all, "A", Kind::Rejected, &ids(0..5), 1);
        assert_eq!((all.len(), rejected(&all, "A").len()), (6000, 5));
        assert_eq!(all[0].song, "s5");
    }

    #[test]
    fn it_is_read_back_as_written() {
        let all = added(vec![], "A", Kind::Shown, &ids(0..2), 3);
        let all = added(all, "A", Kind::Rejected, &ids(1..2), 4);
        assert_eq!(decode(&encode(&all)), all);
        assert!(decode("A\tSHOWN\ts\nA\tOTHER\ts\t1\n\tSHOWN\ts\t1").is_empty());
    }
}
