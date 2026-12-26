//! "Your taste" in a few sentences: what the listener's own plays say, for the page to word. Android
//! has an AI on a server write it; here it is worked out from the history on this computer.
//! The base is Android's `reco/TasteSummary.kt`.

use std::collections::{HashMap, HashSet};

use aura_reco::artist_taste_edits::name_key;
use serde::Serialize;

use super::my_taste::{ArtistRow, Share};
use crate::db::Db;
use crate::stats::{self, TopArtist};

const DAY: i64 = 86_400;
/// With fewer plays there is no taste to tell yet.
const MIN_PLAYS: i64 = 10;
const ARTISTS: usize = 3;
/// How many of the most played songs give the decades, and how many of them must have a year.
const TOP_SONGS: usize = 100;
const MIN_DATED: usize = 5;
const DECADES: usize = 2;
/// Percent of the taste that makes one style, or two, nearly all of it.
const MOSTLY_ONE: u32 = 60;
const MOSTLY_TWO: u32 = 70;
/// Percent of the plays that makes a part of the day the usual one.
const USUAL_PART: u32 = 40;
/// An artist first heard this recently is new, if there is history from well before.
const NEW_DAYS: i64 = 30;
const HISTORY_DAYS: i64 = 60;
const NEW_PLAYS: i64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Focus {
    /// Nearly always one style.
    One,
    /// Between two.
    Two,
    /// A bit of everything.
    Many,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// None while no style is known.
    pub focus: Option<Focus>,
    /// As many as `focus` speaks of: one, two or up to three.
    pub styles: Vec<String>,
    /// The most played first.
    pub artists: Vec<Known>,
    /// 1990 for the nineties, the most played first.
    pub decades: Vec<i32>,
    /// `morning`, `afternoon`, `night` or `late`, when most of the listening is then.
    pub part: Option<String>,
    /// An artist who came into the history lately.
    pub new_artist: Option<Known>,
    pub plays: i64,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Known {
    pub id: Option<String>,
    pub name: String,
    pub plays: i64,
    /// The cover of their most heard song.
    pub thumbnail: Option<String>,
}

impl From<TopArtist> for Known {
    fn from(a: TopArtist) -> Self {
        Self { id: a.id, name: a.name, plays: a.plays, thumbnail: a.thumbnail }
    }
}

/// `artists`, `styles` and `day` as the page shows them, so that both say the same.
pub fn read(
    db: &Db,
    artists: &[ArtistRow],
    styles: &[Share],
    day: &[Share],
    now: i64,
) -> Option<Summary> {
    let rows = db.listened_songs(0, now + 1);
    let songs: Vec<_> =
        stats::parse(rows).into_iter().filter(|(s, _)| stats::is_song(&s.song)).collect();
    let plays = songs.iter().map(|(s, _)| s.plays).sum();
    if plays < MIN_PLAYS {
        return None;
    }
    let began = songs.iter().map(|(_, first)| *first).min().unwrap_or(now);

    // What was forgotten, hidden or asked for less is not said to be a favourite.
    let welcome: HashSet<String> =
        artists.iter().filter(|a| !a.less).filter_map(|a| name_key(Some(&a.name))).collect();
    let first_heard = first_heard(&songs);
    let years = years(&songs);
    let mut top = stats::rank_artists(songs.into_iter().map(|(s, _)| s));
    top.retain(|a| name_key(Some(&a.name)).is_some_and(|k| welcome.contains(&k)));

    let is_new = |a: &TopArtist| {
        let first = first_heard.get(&a.name.to_lowercase());
        a.plays >= NEW_PLAYS && first.is_some_and(|at| *at >= now - NEW_DAYS * DAY)
    };
    let new_at = (began <= now - HISTORY_DAYS * DAY)
        .then(|| top.iter().skip(ARTISTS).position(is_new))
        .flatten();
    let new_artist = new_at.map(|i| top.remove(ARTISTS + i).into());
    top.truncate(ARTISTS);

    let focus = focus(styles);
    let said = match focus {
        Some(Focus::One) => 1,
        Some(Focus::Two) => 2,
        _ => 3,
    };
    Some(Summary {
        focus,
        styles: styles.iter().take(said).map(|s| s.name.clone()).collect(),
        artists: top.into_iter().map(Known::from).collect(),
        decades: decades(&years),
        part: day
            .iter()
            .max_by_key(|p| p.percent)
            .filter(|p| p.percent >= USUAL_PART)
            .map(|p| p.name.clone()),
        new_artist,
        plays,
    })
}

fn focus(styles: &[Share]) -> Option<Focus> {
    let (first, rest) = styles.split_first()?;
    Some(match rest.first() {
        None => Focus::One,
        _ if first.percent >= MOSTLY_ONE => Focus::One,
        Some(second) if rest.len() == 1 || first.percent + second.percent >= MOSTLY_TWO => {
            Focus::Two
        }
        _ => Focus::Many,
    })
}

/// By the artist's name in lower case.
fn first_heard(songs: &[(stats::TopSong, i64)]) -> HashMap<String, i64> {
    let mut out: HashMap<String, i64> = HashMap::new();
    for (song, first) in songs {
        for (_, name) in stats::credits(&song.song) {
            let at = out.entry(name.to_lowercase()).or_insert(*first);
            *at = (*at).min(*first);
        }
    }
    out
}

/// The years of the most played songs that have one.
fn years(songs: &[(stats::TopSong, i64)]) -> Vec<i32> {
    let mut most: Vec<_> = songs.iter().map(|(s, _)| s).collect();
    most.sort_by_key(|s| std::cmp::Reverse(s.plays));
    let year = |s: &&stats::TopSong| s.song.year.as_deref()?.parse().ok();
    most.iter().take(TOP_SONGS).filter_map(year).collect()
}

fn decades(years: &[i32]) -> Vec<i32> {
    let mut count: HashMap<i32, usize> = HashMap::new();
    for year in years.iter().filter(|y| (1900..2100).contains(*y)) {
        *count.entry(year / 10 * 10).or_default() += 1;
    }
    if count.values().sum::<usize>() < MIN_DATED {
        return Vec::new();
    }
    let mut most: Vec<(i32, usize)> = count.into_iter().collect();
    most.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.cmp(&a.0)));
    most.into_iter().take(DECADES).map(|(decade, _)| decade).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use innertube::SongItem;

    const NOW: i64 = 1_766_000_000;

    fn heard(db: &Db, id: &str, artist: &str, year: &str, times: i64, days_ago: i64) {
        let item = SongItem {
            video_id: id.into(),
            title: format!("Song {id}"),
            artists: artist.into(),
            year: Some(year.into()),
            duration: Some("3:20".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&item).unwrap();
        for i in 0..times {
            db.record_listen(id, &json, NOW - days_ago * DAY + i * 300, 200);
        }
    }

    fn share(name: &str, percent: u32) -> Share {
        Share { name: name.into(), percent }
    }

    fn row(name: &str, less: bool) -> ArtistRow {
        ArtistRow { id: None, name: name.into(), pinned: false, less }
    }

    fn db() -> Db {
        Db::open(std::path::Path::new(":memory:")).unwrap()
    }

    #[test]
    fn it_tells_who_when_and_what_is_new() {
        let db = db();
        for (i, artist) in ["Barak", "Marcos Witt", "Lilly Goodman"].iter().enumerate() {
            heard(&db, &format!("a{i}"), artist, "1998", 9 - i as i64, 100);
            heard(&db, &format!("b{i}"), artist, "2004", 2, 90);
        }
        heard(&db, "n", "Miel San Marcos", "2024", 4, 10);
        heard(&db, "x", "Unwanted", "2024", 30, 100);
        let rows = [
            row("Barak", false),
            row("Marcos Witt", false),
            row("Lilly Goodman", false),
            row("Miel San Marcos", false),
            row("Unwanted", true),
        ];
        let day = [share("morning", 30), share("night", 70)];
        let said = read(&db, &rows, &[share("Pop", 80), share("Rock", 20)], &day, NOW).unwrap();
        let names: Vec<_> = said.artists.iter().map(|a| (a.name.as_str(), a.plays)).collect();
        assert_eq!(names, [("Barak", 11), ("Marcos Witt", 10), ("Lilly Goodman", 9)]);
        assert_eq!(said.new_artist.unwrap().name, "Miel San Marcos");
        assert_eq!((said.focus, said.styles), (Some(Focus::One), vec!["Pop".to_owned()]));
        assert_eq!(said.part.as_deref(), Some("night"));
        assert_eq!(said.decades, [2000, 1990]);
    }

    #[test]
    fn a_few_plays_say_nothing() {
        let db = db();
        heard(&db, "a", "Barak", "1998", 9, 1);
        assert_eq!(read(&db, &[row("Barak", false)], &[], &[], NOW), None);
        heard(&db, "b", "Barak", "1998", 1, 1);
        let said = read(&db, &[row("Barak", false)], &[], &[], NOW).unwrap();
        assert!(said.focus.is_none() && said.decades.is_empty() && said.new_artist.is_none());
    }

    #[test]
    fn one_style_two_or_a_bit_of_everything() {
        let of = |p: &[u32]| focus(&p.iter().map(|p| share("s", *p)).collect::<Vec<_>>());
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[100]), Some(Focus::One));
        assert_eq!(of(&[45, 30, 25]), Some(Focus::Two));
        assert_eq!(of(&[55, 45]), Some(Focus::Two));
        assert_eq!(of(&[40, 25, 20]), Some(Focus::Many));
    }

    #[test]
    fn the_decade_needs_a_few_songs_with_a_year() {
        assert!(decades(&[1990; 4]).is_empty());
        assert_eq!(decades(&[1991, 1995, 1999, 2004, 2001, 2011, 1890]), [1990, 2000]);
    }
}
