//! The shelves YouTube has to be asked for: what is related to the listener's own songs, artists
//! and albums, and the lists of this time of the year.

use std::collections::{HashMap, HashSet};

use aura_reco::seasonal_shelf::{self, LISTENING_DAYS, SHOWN};
use aura_reco::types::{Play, Song, DAY_MS};
use aura_reco::{on_repeat, taste_seeds, time_capsule};
use futures_util::future::join_all;
use innertube::BrowseItem;
use rand::seq::SliceRandom;
use rand::Rng;

use super::{fits, is_youtube_song, keep, kept, seed_fit, taste_fit, Kept, Reach, Shelf};
use crate::smart_queue::home::Listener;
use crate::taste;

const MIX_SONGS: usize = 5;
const SIMILAR_WINDOW_DAYS: i64 = 14;
/// Android shows six, five and three; a page this wide says enough with half.
const SIMILAR_ARTISTS: usize = 3;
const SIMILAR_SONGS: usize = 2;
const SIMILAR_ALBUMS: usize = 1;

/// Who the shelves are for: another account gets its own.
fn account(from: &Reach) -> String {
    from.db.get_setting("active_account").unwrap_or_default()
}

/// What is kept of a group while it is of the same day and account; otherwise it is made again.
/// Nothing found keeps what there was: without a connection yesterday's shelves are still good.
async fn once_a_day<F: std::future::Future<Output = Vec<Shelf>>>(
    from: &Reach,
    me: &Listener,
    group: &str,
    for_whom: &str,
    make: impl FnOnce() -> F,
) -> Vec<Shelf> {
    let day = me.clock.day_of(me.clock.now_ms);
    let stamp = format!("{day}:{}:{for_whom}", account(from));
    let old = kept(&from.db, group);
    if old.stamp == stamp {
        return old.shelves;
    }
    let shelves = make().await;
    if shelves.is_empty() {
        let same = old.stamp.split_once(':').map(|p| p.1) == stamp.split_once(':').map(|p| p.1);
        return if same { old.shelves } else { Vec::new() };
    }
    let now = me.clock.now_ms;
    let new = Kept { stamp, at_ms: now, tried_ms: now, shelves };
    keep(&from.db, group, &new);
    new.shelves
}

// --- the day's mixes -------------------------------------------------------------------------

/// Up to three mixes, each from songs related to one of the listener's favourites.
pub async fn daily_mixes(from: &Reach, me: &Listener) -> Vec<Shelf> {
    once_a_day(from, me, "mixes", "", || async {
        let mut pool: Vec<Song> =
            taste::likes(&from.db).iter().map(|l| taste::song_of(&l.song)).collect();
        if pool.is_empty() {
            pool = time_capsule::most_played(me.plays(), 0..i64::MAX, taste_seeds::PER_SOURCE);
        }
        pool.retain(|s| is_youtube_song(&s.id));
        let day = me.clock.day_of(me.clock.now_ms);
        let seeds = taste_seeds::of_the_day(&best_first(me, pool), day);
        let taste = taste_fit(me);
        let mixes = join_all(seeds.iter().map(|seed| mix_of(from, me, seed, &taste))).await;
        let mut seen = HashSet::new();
        mixes
            .into_iter()
            .map(|mut songs| {
                songs.retain(|c| seen.insert(c.id.clone()));
                songs
            })
            .filter(|songs| !songs.is_empty())
            .enumerate()
            .map(|(i, items)| Shelf {
                id: "daily_mix".into(),
                name: Some((i + 1).to_string()),
                items,
                label: None,
            })
            .collect()
    })
    .await
}

fn best_first(me: &Listener, songs: Vec<Song>) -> Vec<Song> {
    let mut scored: Vec<(f64, Song)> = songs
        .into_iter()
        .map(|s| (me.taste.score(&s) - me.taste.soft_penalty(Some(&s.id), &s.artists), s))
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().map(|(_, s)| s).collect()
}

async fn mix_of(
    from: &Reach,
    me: &Listener,
    seed: &Song,
    taste: &aura_reco::suggestion_fit::Profile,
) -> Vec<BrowseItem> {
    let Some(client) = from.client() else { return Vec::new() };
    let Ok(songs) = from.it.related_songs(client, &seed.id).await else { return Vec::new() };
    let related: Vec<BrowseItem> =
        songs.into_iter().map(BrowseItem::from).filter(|c| !me.hides(c)).collect();
    let related = on_repeat::rest(related, &me.tired, |c| &c.id);
    let fit = seed_fit(me, seed, taste);
    let fitting: Vec<BrowseItem> =
        related.iter().filter(|c| fits(me, &fit, c)).cloned().collect();
    let pick = |songs: &[BrowseItem], fresh: bool| {
        let mut seen = HashSet::from([seed.id.as_str()]);
        let mut rng = rand::thread_rng();
        let mut scored: Vec<(f64, BrowseItem)> = songs
            .iter()
            .filter(|c| !(fresh && me.just_heard.contains(&c.id)) && seen.insert(&c.id))
            .map(|c| (me.score(c) + rng.gen::<f64>() * 0.15, c.clone()))
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored.into_iter().take(MIX_SONGS).map(|(_, c)| c).collect::<Vec<_>>()
    };
    for fresh in [true, false] {
        let songs = pick(&fitting, fresh);
        if !songs.is_empty() {
            return songs;
        }
    }
    pick(&related, true)
}

// --- similar to -------------------------------------------------------------------------------

/// An artist or an album the listener played, told by the songs of theirs.
struct Seed {
    kind: &'static str,
    id: String,
    /// What the shelf is called after.
    name: String,
    about: Song,
    score: f64,
}

fn artist_of(seed: &Seed) -> Option<&str> {
    match seed.kind {
        "artist" => Some(&seed.id),
        _ => seed.about.artists.first()?.id.as_deref(),
    }
}

/// A few of the best, by different artists, others each day.
fn some_of<'a>(seeds: &[&'a Seed], count: usize, day: u64) -> Vec<&'a Seed> {
    taste_seeds::similar(seeds, day, count, |s| &s.id, |s| artist_of(s))
}

/// "Similar to…" some of what was played most in two weeks.
pub async fn similar(from: &Reach, me: &Listener) -> Vec<Shelf> {
    once_a_day(from, me, "similar", "", || async {
        let since = me.clock.now_ms - SIMILAR_WINDOW_DAYS * DAY_MS;
        let recent: Vec<&Play> = me.plays().iter().take_while(|p| p.at_ms >= since).collect();
        let day = me.clock.day_of(me.clock.now_ms) as u64;
        let edits = taste::edits(&from.db);
        let artists = artist_seeds(from, me, &recent);
        let songs = song_seeds(from, me, since);
        let albums = album_seeds(me, &recent);
        let (mut seeds, free): (Vec<&Seed>, Vec<&Seed>) =
            artists.iter().partition(|a| edits.is_pinned(Some(&a.id), Some(&a.name)));
        seeds.extend(some_of(&free, SIMILAR_ARTISTS, day));
        seeds.truncate(SIMILAR_ARTISTS);
        seeds.extend(some_of(&songs.iter().collect::<Vec<_>>(), SIMILAR_SONGS, day));
        seeds.extend(some_of(&albums.iter().collect::<Vec<_>>(), SIMILAR_ALBUMS, day));

        let found = join_all(seeds.iter().map(|seed| cards_like(from, me, seed))).await;
        let taste = taste_fit(me);
        let liked = from.db.liked_ids();
        let mut shelves: Vec<Shelf> = seeds
            .iter()
            .zip(found)
            .filter_map(|(seed, mut items)| {
                items.retain(|c| {
                    let known = me.just_heard.contains(&c.id) || liked.contains(&c.id);
                    !me.hides(c) && !(c.kind == "song" && known)
                });
                let fit = seed_fit(me, &seed.about, &taste);
                let fitting: Vec<BrowseItem> =
                    items.iter().filter(|c| fits(me, &fit, c)).cloned().collect();
                let items = if fitting.is_empty() { items } else { fitting };
                (!items.is_empty()).then(|| Shelf {
                    id: "similar".into(),
                    name: Some(seed.name.clone()),
                    items,
                    label: None,
                })
            })
            .collect();
        shelves.shuffle(&mut rand::thread_rng());
        shelves
    })
    .await
}

fn ranked(mut seeds: Vec<Seed>) -> Vec<Seed> {
    seeds.sort_by(|a, b| b.score.total_cmp(&a.score));
    seeds
}

fn artist_seeds(from: &Reach, me: &Listener, recent: &[&Play]) -> Vec<Seed> {
    const MOST_PLAYED: usize = 15;
    let mut heard: HashMap<&str, (i64, &str)> = HashMap::new();
    for play in recent {
        for artist in &play.song.artists {
            if let Some(id) = artist.id.as_deref().filter(|id| id.starts_with("UC")) {
                heard.entry(id).or_insert((0, &artist.name)).0 += play.play_ms;
            }
        }
    }
    let mut most: Vec<(&str, (i64, &str))> = heard.into_iter().collect();
    most.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(a.0.cmp(b.0)));
    let mut pool: Vec<aura_reco::types::Artist> = most
        .into_iter()
        .take(MOST_PLAYED)
        .map(|(id, (_, name))| aura_reco::types::Artist {
            id: Some(id.to_owned()),
            name: name.to_owned(),
        })
        .collect();
    let mut followed: Vec<_> = taste::followed(&from.db).into_iter().map(|f| f.artist).collect();
    followed.shuffle(&mut rand::thread_rng());
    pool.extend(followed);
    let mut seen = HashSet::new();
    let seeds = pool
        .into_iter()
        .filter_map(|artist| {
            let id = artist.id.clone().filter(|id| id.starts_with("UC"))?;
            if me.disliked.artists.contains(&id) || !seen.insert(id.clone()) {
                return None;
            }
            let name = artist.name.clone();
            let about = Song { artists: vec![artist], ..Song::default() };
            let score = me.taste.score(&about) - me.taste.soft_penalty(None, &about.artists);
            Some(Seed { kind: "artist", id, name, about, score })
        })
        .collect();
    ranked(seeds)
}

fn song_seeds(from: &Reach, me: &Listener, since: i64) -> Vec<Seed> {
    const MOST_PLAYED: usize = 15;
    let mut songs = time_capsule::most_played(me.plays(), since..i64::MAX, MOST_PLAYED);
    let mut liked: Vec<Song> =
        taste::likes(&from.db).iter().map(|l| taste::song_of(&l.song)).collect();
    liked.shuffle(&mut rand::thread_rng());
    songs.extend(liked);
    let mut seen = HashSet::new();
    let hidden = |s: &Song| {
        me.disliked.hides(s, taste::same_song(&s.title, s.primary()).as_deref())
    };
    songs.retain(|s| is_youtube_song(&s.id) && !hidden(s) && seen.insert(s.id.clone()));
    let seeds = songs
        .into_iter()
        .map(|s| Seed {
            kind: "song",
            id: s.id.clone(),
            name: s.title.clone(),
            score: me.taste.score(&s) - me.taste.soft_penalty(Some(&s.id), &s.artists),
            about: s,
        })
        .collect();
    ranked(seeds)
}

fn album_seeds(me: &Listener, recent: &[&Play]) -> Vec<Seed> {
    const MOST_PLAYED: usize = 10;
    let mut heard: HashMap<&str, (i64, &Song)> = HashMap::new();
    for play in recent {
        if let Some(id) = play.song.album_id.as_deref().filter(|id| id.starts_with("MPRE")) {
            heard.entry(id).or_insert((0, &play.song)).0 += play.play_ms;
        }
    }
    let mut most: Vec<(&str, (i64, &Song))> = heard.into_iter().collect();
    most.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(a.0.cmp(b.0)));
    let seeds = most
        .into_iter()
        .take(MOST_PLAYED)
        .filter(|(id, _)| !me.disliked.albums.contains(*id))
        .filter_map(|(id, (_, song))| {
            let title = song.album_title.clone()?;
            let names = song.artist_names();
            let score = me.taste.score_names(&names, Some(&title))
                - me.taste.soft_penalty(None, &song.artists);
            let about =
                Song { title: title.clone(), artists: song.artists.clone(), ..Song::default() };
            Some(Seed { kind: "album", id: id.to_owned(), name: title, about, score })
        })
        .collect();
    ranked(seeds)
}

async fn cards_like(from: &Reach, me: &Listener, seed: &Seed) -> Vec<BrowseItem> {
    let Some(client) = from.client() else { return Vec::new() };
    // The shelves at the foot of an artist's page are the ones about others.
    let foot = |id: String, count: usize| async move {
        let sections = from.it.artist(client, &id).await.map(|p| p.sections).unwrap_or_default();
        let skip = sections.len().saturating_sub(count);
        sections.into_iter().skip(skip).flat_map(|s| s.items).collect::<Vec<_>>()
    };
    let mut seen = HashSet::from([seed.id.clone()]);
    let mut distinct = |mut cards: Vec<BrowseItem>| {
        cards.retain(|c| from.it.may_show(c) && seen.insert(c.id.clone()));
        cards
    };
    match seed.kind {
        "artist" => {
            let mut cards = me.rank(distinct(foot(seed.id.clone(), 3).await));
            cards.truncate(12);
            cards
        }
        "song" => {
            let mut cards =
                distinct(from.it.related_cards(client, &seed.id).await.unwrap_or_default());
            cards.shuffle(&mut rand::thread_rng());
            let mut left = HashMap::from([("song", 10), ("album", 5), ("artist", 3), ("playlist", 3)]);
            cards.retain(|c| {
                let left = left.entry(c.kind).or_insert(0);
                *left -= 1;
                *left >= 0
            });
            me.rank(cards)
        }
        _ => {
            let page = from.it.album(client, &seed.id).await;
            let mut cards: Vec<BrowseItem> = page
                .ok()
                .and_then(|p| p.sections.into_iter().next())
                .map(|s| s.items)
                .unwrap_or_default();
            if let Some(artist) = artist_of(seed) {
                cards.extend(foot(artist.to_owned(), 1).await);
            }
            let mut cards = distinct(cards);
            cards.shuffle(&mut rand::thread_rng());
            cards.truncate(10);
            cards
        }
    }
}

// --- this time of the year --------------------------------------------------------------------

/// The lists of Christmas, of Holy Week, of the summer… for what this listener hears.
pub async fn seasonal(
    from: &Reach,
    me: &Listener,
    spanish: bool,
    southern: bool,
) -> Vec<Shelf> {
    let whom = format!("{}{}", if spanish { "es" } else { "en" }, if southern { "-south" } else { "" });
    once_a_day(from, me, "seasonal", &whom, || async {
        let Some(client) = from.client() else { return Vec::new() };
        let season = seasonal_shelf::season_of(me.clock.day_of(me.clock.now_ms), southern);
        let since = me.clock.now_ms - LISTENING_DAYS * DAY_MS;
        let recent: Vec<Play> =
            me.plays().iter().take_while(|p| p.at_ms >= since).cloned().collect();
        let taste = seasonal_shelf::taste_of(&me.facts, &recent);
        let queries = seasonal_shelf::queries(season, taste, spanish);
        let search = |category: &'static str| {
            let asked =
                queries.iter().map(move |q| from.it.search_cards(client, q, category));
            async move {
                let lists = join_all(asked).await.into_iter().map(Result::unwrap_or_default);
                seasonal_shelf::interleave(lists.collect(), |c: &BrowseItem| &c.id)
            }
        };
        let mut lists = search("featured_playlists").await;
        lists.retain(|c| !me.hides(c));
        if lists.len() < SHOWN {
            lists.extend(search("playlists").await);
            let mut seen = HashSet::new();
            lists.retain(|c| !me.hides(c) && seen.insert(c.id.clone()));
        }
        lists.truncate(SHOWN);
        if lists.is_empty() {
            return Vec::new();
        }
        let name = Some(season.key().to_owned());
        vec![Shelf { id: "seasonal".into(), name, items: lists, label: None }]
    })
    .await
}
