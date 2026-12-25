//! "My taste": what Aura learned from what was played and liked, and the listener's corrections to
//! it. Read when the page opens and after each correction; nothing runs while it is closed.

use std::collections::{HashMap, HashSet};

use aura_reco::artist_taste_edits::{name_key, Edits, MAX_PINS};
use aura_reco::dislikes::{soft_artist_key, Disliked, Kind};
use aura_reco::exact_style::Facts;
use aura_reco::types::Artist;
use aura_reco::{genre_lane, music_style, style_continuity};
use serde::{Deserialize, Serialize};

use super::taste_summary::{self, Summary};
use crate::db::Db;
use crate::{music_facts, taste};

const MAX_ARTISTS: usize = 15;
/// The most played artists looked at.
const CANDIDATES: usize = 60;
const MAX_STYLES: usize = 6;
/// A share of three plays says nothing.
const MIN_HOUR_PLAYS: usize = 10;
/// The hours are those of the last weeks.
const HOUR_DAYS: i64 = 28;
const PLAYS: usize = 3000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistRow {
    pub id: Option<String>,
    pub name: String,
    pub pinned: bool,
    pub less: bool,
}

#[derive(Debug, Serialize)]
pub struct Share {
    pub name: String,
    pub percent: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MyTaste {
    pub artists: Vec<ArtistRow>,
    pub styles: Vec<Share>,
    /// Morning, afternoon, night and late night; none while there are too few plays.
    pub day: Vec<Share>,
    pub max_pins: usize,
    /// The same in a few sentences; none while there are too few plays.
    pub summary: Option<Summary>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Correction {
    Pin,
    Unpin,
    Less,
    /// Takes "less" back.
    Enough,
    Forget,
}

pub fn read(db: &Db) -> MyTaste {
    let mut edits = taste::edits(db);
    let profile = taste::profile(db);
    let disliked = taste::dislikes(db);
    // A pin on an artist hidden elsewhere means nothing: it shouldn't take one of the places.
    let before = edits.pins.len();
    edits.pins.retain(|p| {
        let hidden = p.id.as_ref().is_some_and(|id| disliked.artists.contains(id));
        !hidden && profile.artist_weight(&p.name) > 0.0
    });
    if edits.pins.len() < before {
        taste::set_edits(db, &edits);
    }

    let plays = taste::plays(db, PLAYS);
    let candidates = candidates(&plays, &taste::likes(db), &edits);
    let weighed: Vec<(Artist, f64)> = candidates
        .into_iter()
        .filter(|a| a.id.as_ref().is_none_or(|id| !disliked.artists.contains(id)))
        .map(|a| {
            let weight = profile.artist_weight(&a.name);
            (a, weight)
        })
        .collect();

    let facts = Facts {
        genres: music_facts::genres(db),
        styles: music_facts::artist_styles(db),
        tagged: music_facts::tagged_styles(db),
        ..Facts::default()
    };
    let style = |name: &str| {
        let genre = genre_lane::lookup_genre(&facts.genres, Some(name));
        let learned = facts.artist_style(Some(name));
        style_continuity::track_style(None, learned.as_deref(), genre)
            .or_else(|| music_style::learned_from_genre(genre))
    };
    let mut by_style: HashMap<String, f64> = HashMap::new();
    for (artist, weight) in weighed.iter().filter(|(_, w)| *w > 0.0) {
        if let Some(style) = style(&artist.name) {
            *by_style.entry(style).or_default() += weight;
        }
    }
    let mut by_style: Vec<(String, f64)> = by_style.into_iter().collect();
    by_style.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut styles = shares(by_style);
    styles.retain(|s| s.percent > 0);
    styles.truncate(MAX_STYLES);
    for style in &mut styles {
        style.name = music_style::display_name(&style.name);
    }

    let clock = taste::clock(db);
    let since = clock.now_ms - HOUR_DAYS * 86_400_000;
    let hours: Vec<i64> =
        plays.iter().filter(|p| p.at_ms >= since).map(|p| clock.hour_of(p.at_ms)).collect();
    let artists = rows(weighed, &edits, &disliked);
    let day = day(&hours);
    let summary = taste_summary::read(db, &artists, &styles, &day, clock.now_ms / 1000);
    MyTaste { artists, styles, day, max_pins: MAX_PINS, summary }
}

/// The artists played most, then the ones liked, then the pinned: each once.
fn candidates(
    plays: &[aura_reco::types::Play],
    likes: &[taste::Like],
    edits: &Edits,
) -> Vec<Artist> {
    let mut count: HashMap<String, (usize, Artist)> = HashMap::new();
    let liked: Vec<_> = likes.iter().map(|l| taste::song_of(&l.song)).collect();
    let songs = plays.iter().map(|p| &p.song).chain(&liked);
    for artist in songs.filter_map(|s| s.artists.first()) {
        let Some(key) = name_key(Some(&artist.name)) else { continue };
        let row = count.entry(key).or_insert_with(|| (0, artist.clone()));
        row.0 += 1;
        if row.1.id.is_none() {
            row.1.id.clone_from(&artist.id);
        }
    }
    let mut most: Vec<_> = count.into_iter().collect();
    most.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
    most.truncate(CANDIDATES);
    let mut out: Vec<Artist> = most.into_iter().map(|(_, (_, artist))| artist).collect();
    for pin in &edits.pins {
        if !out.iter().any(|a| pin.matches(a.id.as_deref(), Some(&a.name))) {
            out.push(Artist { id: pin.id.clone(), name: pin.name.clone() });
        }
    }
    out
}

fn rows(mut weighed: Vec<(Artist, f64)>, edits: &Edits, disliked: &Disliked) -> Vec<ArtistRow> {
    let pinned = |a: &Artist| edits.is_pinned(a.id.as_deref(), Some(&a.name));
    weighed.retain(|(a, w)| *w > 0.0 || pinned(a));
    weighed.sort_by(|(a, x), (b, y)| {
        pinned(b).cmp(&pinned(a)).then(y.total_cmp(x)).then_with(|| a.name.cmp(&b.name))
    });
    let pins = weighed.iter().filter(|(a, _)| pinned(a)).count();
    weighed.truncate(MAX_ARTISTS.max(pins));
    weighed
        .into_iter()
        .map(|(a, _)| ArtistRow {
            pinned: pinned(&a),
            less: disliked.softened(None, std::slice::from_ref(&a)),
            id: a.id,
            name: a.name,
        })
        .collect()
}

fn day(hours: &[i64]) -> Vec<Share> {
    if hours.len() < MIN_HOUR_PLAYS {
        return Vec::new();
    }
    let mut parts = [("morning", 0.0), ("afternoon", 0.0), ("night", 0.0), ("late", 0.0)];
    for hour in hours {
        let part = match hour.rem_euclid(24) {
            5..=11 => 0,
            12..=18 => 1,
            19..=23 => 2,
            _ => 3,
        };
        parts[part].1 += 1.0;
    }
    shares(parts.map(|(name, n)| (name.to_owned(), n)).to_vec())
}

/// Whole percents that add up to a hundred.
fn shares(values: Vec<(String, f64)>) -> Vec<Share> {
    let total: f64 = values.iter().map(|(_, v)| v).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let exact: Vec<f64> = values.iter().map(|(_, v)| v * 100.0 / total).collect();
    let mut whole: Vec<u32> = exact.iter().map(|v| *v as u32).collect();
    let mut order: Vec<usize> = (0..exact.len()).collect();
    order.sort_by(|a, b| exact[*b].fract().total_cmp(&exact[*a].fract()));
    let left = 100 - whole.iter().sum::<u32>();
    for i in order.into_iter().take(left as usize) {
        whole[i] += 1;
    }
    values.into_iter().zip(whole).map(|((name, _), percent)| Share { name, percent }).collect()
}

/// `false` when there is no room for another pin.
pub fn correct(db: &Db, id: Option<&str>, name: &str, correction: Correction) -> bool {
    let now = music_facts::now_ms();
    let edits = taste::edits(db);
    match correction {
        Correction::Pin => {
            let Some(edits) = edits.pinned(id, name, now) else { return false };
            taste::set_edits(db, &edits);
            // Wanted and less wanted at once makes no sense.
            soften(db, id, name, false);
        }
        Correction::Unpin => taste::set_edits(db, &edits.unpinned(id, name)),
        Correction::Less => {
            taste::set_edits(db, &edits.unpinned(id, name));
            soften(db, id, name, true);
        }
        Correction::Enough => soften(db, id, name, false),
        Correction::Forget => {
            taste::set_edits(db, &edits.forgot(id, name, now));
            db.reco_edit(crate::search_memory::STORE, |rows| {
                aura_reco::search_memory::forget_artist(rows, name);
            });
        }
    }
    true
}

fn soften(db: &Db, id: Option<&str>, name: &str, on: bool) {
    let keys: HashSet<String> =
        [soft_artist_key(id, Some(name)), soft_artist_key(None, Some(name))]
            .into_iter()
            .flatten()
            .collect();
    if on {
        if let Some(key) = soft_artist_key(id, Some(name)) {
            let called = taste::HiddenName { title: name.to_owned(), ..Default::default() };
            taste::remember_name(db, Kind::SoftArtist, &key, &called);
            taste::edit_dislikes(db, |d| d.add(Kind::SoftArtist, &key));
        }
    } else if keys.iter().any(|k| taste::dislikes(db).soft_artists.contains(k)) {
        taste::edit_dislikes(db, |d| {
            for key in &keys {
                d.remove(Kind::SoftArtist, key);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use innertube::SongItem;

    fn heard(db: &Db, id: &str, artist: (&str, &str), times: i64) {
        let item = SongItem {
            video_id: id.into(),
            title: format!("Song {id}"),
            artists: artist.1.into(),
            artist_id: Some(artist.0.into()),
            duration: Some("3:20".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&item).unwrap();
        for i in 0..times {
            db.record_listen(id, &json, crate::db::now_secs() - i * 7200, 200);
        }
    }

    fn names(taste: &MyTaste) -> Vec<&str> {
        taste.artists.iter().map(|a| a.name.as_str()).collect()
    }

    #[test]
    fn the_listener_corrects_what_was_learned() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        heard(&db, "a", ("UC1", "Barak"), 9);
        heard(&db, "b", ("UC2", "Miel San Marcos"), 4);
        let taste = read(&db);
        assert_eq!(names(&taste), ["Barak", "Miel San Marcos"]);
        assert_eq!(taste.day.iter().map(|s| s.percent).sum::<u32>(), 100);

        assert!(correct(&db, Some("UC2"), "Miel San Marcos", Correction::Pin));
        let pinned = read(&db);
        assert_eq!(names(&pinned)[0], "Miel San Marcos");
        assert!(pinned.artists[0].pinned);

        assert!(correct(&db, Some("UC2"), "Miel San Marcos", Correction::Less));
        let row = |t: MyTaste| t.artists.into_iter().find(|a| a.name == "Miel San Marcos");
        assert!(row(read(&db)).is_none_or(|a| a.less && !a.pinned));
        correct(&db, Some("UC2"), "Miel San Marcos", Correction::Enough);
        assert!(!row(read(&db)).unwrap().less);

        correct(&db, Some("UC1"), "Barak", Correction::Forget);
        assert_eq!(names(&read(&db)), ["Miel San Marcos"]);
    }

    #[test]
    fn percents_add_up_to_a_hundred() {
        let three = shares(["a", "b", "c"].map(|n| (n.to_owned(), 1.0)).to_vec());
        assert_eq!(three.iter().map(|s| s.percent).collect::<Vec<_>>(), [34, 33, 33]);
        assert!(day(&[1; 9]).is_empty());
    }
}
