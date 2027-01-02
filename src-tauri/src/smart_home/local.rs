//! The shelves made from this computer's own history.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use aura_reco::day_mix::{self, Label, Part};
use aura_reco::hour_taste::MIN_SONGS;
use aura_reco::time_capsule::{self, FETCH, ONE_YEAR_MIN, SIZE, YEAR_MIN};
use aura_reco::types::DAY_MS;
use aura_reco::{calendar, music_style, on_repeat};
use innertube::BrowseItem;

use super::Shelf;
use crate::db::Db;
use crate::smart_queue::home::{about, Listener};
use crate::taste;

const FORGOTTEN: usize = 20;
/// The songs of the last month, and those of the library, a mix of one style is made from.
const STYLE_PLAYED: usize = 100;
const STYLE_LIBRARY: usize = 400;

pub fn shelves(db: &Db, me: &Listener) -> Vec<Shelf> {
    let forgotten = forgotten(me);
    let year = time_capsule::last_year(me.clock);
    [
        shelf("on_repeat", None, on_repeat(me)),
        day_mix(me, &forgotten),
        style_mix(db, me),
        shelf(
            "one_year_ago",
            None,
            capsule(me, time_capsule::one_year_ago(me.clock), ONE_YEAR_MIN),
        ),
        shelf("last_year", Some(year.0.to_string()), capsule(me, year.1, YEAR_MIN)),
        shelf("forgotten", None, forgotten),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn shelf(id: &str, name: Option<String>, items: Vec<BrowseItem>) -> Option<Shelf> {
    (!items.is_empty()).then(|| Shelf { id: id.into(), name, items, label: None })
}

fn cards(me: &Listener, ids: impl IntoIterator<Item = String>) -> Vec<BrowseItem> {
    ids.into_iter().filter_map(|id| me.heard(&id)).filter(|c| !me.hides(c)).collect()
}

fn most_played(me: &Listener, when: Range<i64>, limit: usize) -> Vec<BrowseItem> {
    cards(me, time_capsule::most_played(me.plays(), when, limit).into_iter().map(|s| s.id))
}

fn on_repeat(me: &Listener) -> Vec<BrowseItem> {
    let since = me.clock.now_ms - on_repeat::DAYS * DAY_MS;
    let month = me.plays().partition_point(|p| p.at_ms >= since);
    let mut songs = cards(me, on_repeat::rank(&me.plays()[..month], me.clock.now_ms));
    songs.truncate(on_repeat::SIZE);
    songs
}

fn forgotten(me: &Listener) -> Vec<BrowseItem> {
    let songs = time_capsule::forgotten(me.plays(), me.clock.now_ms, FETCH);
    let mut songs = me.rank(cards(me, songs.into_iter().map(|s| s.id)));
    songs.truncate(FORGOTTEN);
    songs
}

fn capsule(me: &Listener, when: Range<i64>, min: usize) -> Vec<BrowseItem> {
    let mut songs = most_played(me, when, FETCH);
    songs.truncate(SIZE);
    time_capsule::shelf(songs, min)
}

/// What is usually heard on this day of the week at this part of the day, or at this hour.
fn day_mix(me: &Listener, forgotten: &[BrowseItem]) -> Option<Shelf> {
    let (clock, now) = (me.clock, me.clock.now_ms);
    let day = clock.day_of(now);
    let part = Part::of(clock.hour());
    // Played now and then these two weeks: neither the favourites nor the forgotten.
    let mut pool: Vec<BrowseItem> = forgotten.to_vec();
    pool.extend(most_played(me, now - 14 * DAY_MS..i64::MAX, 20).into_iter().skip(5));

    let of_day = cards(me, day_mix::of_this_day(me.plays(), clock));
    let own_day = of_day.len() >= MIN_SONGS;
    let own = if own_day { of_day } else { cards(me, day_mix::of_this_hour(me.plays(), clock)) };
    let seed = (day * 10 + part as i64) as u64;
    let songs = day_mix::mix(&own, &pool, seed, |c| &c.id)?;
    if !own_day {
        return shelf("part_mix", Some(part.key().into()), songs);
    }
    let (mut label, songs) = day_mix::named(&songs, &me.facts, about, |id| me.slow(id));
    label.style = label.style.map(|id| music_style::display_name(&id));
    let name = format!("{}:{}", calendar::weekday(day), part.key());
    let label = Some(label).filter(|l| *l != Label::default());
    Some(Shelf { id: "day_mix".into(), name: Some(name), label, items: songs })
}

/// A mix of the listener's favourite style.
fn style_mix(db: &Db, me: &Listener) -> Option<Shelf> {
    const SONGS: usize = 12;
    let month = me.clock.now_ms - 30 * DAY_MS;
    let mut songs = most_played(me, month..i64::MAX, STYLE_PLAYED);
    songs.extend(taste::likes(db).into_iter().take(STYLE_LIBRARY).map(|l| l.song.into()));
    let mut seen = HashSet::new();
    songs.retain(|c| !me.just_heard.contains(&c.id) && !me.hides(c) && seen.insert(c.id.clone()));
    let songs = on_repeat::rest(songs, &me.tired, |c| &c.id);
    let mut by_style: HashMap<String, Vec<BrowseItem>> = HashMap::new();
    for card in songs {
        let names = about(&card).artist_names();
        let style = names
            .iter()
            .find_map(|n| me.facts.genres.get(&n.to_lowercase()).filter(|g| !g.trim().is_empty()));
        if let Some(style) = style {
            by_style.entry(style.clone()).or_default().push(card);
        }
    }
    let worth = |songs: &[BrowseItem]| songs.iter().map(|c| me.score(c).max(0.0)).sum::<f64>();
    let (style, songs) = by_style
        .into_iter()
        .filter(|(_, songs)| songs.len() >= MIN_SONGS)
        .max_by(|a, b| worth(&a.1).total_cmp(&worth(&b.1)).then(b.0.cmp(&a.0)))?;
    let mut songs = me.rank(songs);
    songs.truncate(SONGS);
    shelf("style_mix", Some(style), songs)
}
