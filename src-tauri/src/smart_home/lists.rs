//! The lists of new music: one for the week, one for the day, and the mix of what the listener
//! already loves. The first two are built from what YouTube plays after their songs.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use aura_reco::discovery_plan::{self, song_key};
use aura_reco::request::focus::artist_variants;
use aura_reco::suggestion_fit::{self, Profile};
use aura_reco::taste_mix::{plan, Candidate};
use aura_reco::types::{Song, HOUR_MS};
use aura_reco::{artist_taste_edits, calendar, taste_seeds};
use futures_util::future::join_all;
use innertube::{BrowseItem, SongItem};
use tauri::State;

use super::{is_youtube_song, keep, kept, seed_fit, Kept, Reach, Shelf};
use crate::db::Db;
use crate::smart_queue::home::{about, Listener};
use crate::state::AppState;
use crate::{ai_music, taste};

/// Fewer than this and last week's list, or yesterday's, stays.
const MIN_SONGS: usize = 10;
const DAILY_SONGS: usize = 20;
const DAILY_STALE_MS: i64 = 20 * HOUR_MS;
/// After a try that found too little.
const RETRY_MS: i64 = 3 * HOUR_MS;
const SECOND_HOP: usize = 4;
const AI_WAIT: Duration = Duration::from_secs(20);

const WEEKLY: &str = "weekly";
const DAILY: &str = "daily";
/// The songs of the last weekly lists, so they don't come back.
const WEEKLY_HISTORY: &str = "weekly_history";
const HISTORY: &str = "songs";

const MIX_SERVED: &str = "taste_mix_served";
const MIX_LIBRARY: usize = 400;
const MIX_PLAYED: usize = 150;

/// The two lists share their seeds, and each is made by one visit to Home at a time.
static MAKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The kept list, or a new one when `stale` says so. A list that can't be made keeps the last.
async fn renewed<F: std::future::Future<Output = Option<Vec<BrowseItem>>>>(
    from: &Reach,
    me: &Listener,
    id: &str,
    stamp: String,
    stale: impl Fn(&Kept) -> bool,
    make: impl FnOnce() -> F,
) -> Vec<Shelf> {
    let _one = MAKING.lock().await;
    let mut list = kept(&from.db, id);
    let now = me.clock.now_ms;
    if !stale(&list) || (0..RETRY_MS).contains(&(now - list.tried_ms)) {
        return list.shelves;
    }
    // `None`: YouTube did not answer, which is no reason to wait for the next try.
    let Some(songs) = make().await else { return list.shelves };
    list.tried_ms = now;
    if songs.len() >= MIN_SONGS || (list.shelves.is_empty() && !songs.is_empty()) {
        list.stamp = stamp;
        list.at_ms = now;
        list.shelves = vec![Shelf { id: id.into(), items: songs, ..Shelf::default() }];
    }
    keep(&from.db, id, &list);
    list.shelves
}

/// Thirty songs never heard, half of them or more by new artists. A new list each Monday.
pub async fn weekly(from: &Reach, me: &Listener) -> Vec<Shelf> {
    let day = me.clock.day_of(me.clock.now_ms);
    let monday = (day - calendar::weekday(day)).to_string();
    let stale = |k: &Kept| k.stamp != monday;
    let songs = renewed(from, me, WEEKLY, monday.clone(), stale, || new_week(from, me));
    songs.await
}

pub async fn daily(from: &Reach, me: &Listener) -> Vec<Shelf> {
    let stale = |k: &Kept| !(0..DAILY_STALE_MS).contains(&(me.clock.now_ms - k.at_ms));
    renewed(from, me, DAILY, String::new(), stale, || new_day(from, me)).await
}

fn seeds(db: &Db, me: &Listener) -> Vec<Song> {
    let edits = taste::edits(db);
    let liked: Vec<Song> = taste::likes(db)
        .iter()
        .map(|l| Song { saved_at_ms: Some(l.at_ms), ..taste::song_of(&l.song) })
        .collect();
    let mut seeds =
        taste_seeds::seeds(me.plays(), &liked, &me.disliked, &edits, me.clock.now_ms);
    seeds.retain(|s| is_youtube_song(&s.id));
    seeds
}

/// Everything the listener has: what they played, liked or saved.
fn known(db: &Db) -> HashSet<String> {
    let mut ids: HashSet<String> = db.last_played(0).into_iter().map(|(id, _)| id).collect();
    ids.extend(db.liked_ids());
    ids.extend(db.playlist_memberships().into_keys());
    ids
}

/// What plays after a song, and with `related` what its Related tab shows. Never made with AI.
/// `None` when YouTube did not answer.
async fn after(from: &Reach, seed: &str, related: bool) -> Option<Vec<BrowseItem>> {
    let client = from.client()?;
    let radio = format!("RDAMVM{seed}");
    let mut songs = from.it.next(client, Some(seed), Some(&radio)).await.ok()?.items;
    if related {
        songs.extend(from.it.related_songs(client, seed).await.unwrap_or_default());
    }
    let mut seen = HashSet::new();
    songs.retain(|s| is_youtube_song(&s.video_id) && seen.insert(s.video_id.clone()));
    let asked: Vec<Song> = songs.iter().map(taste::song_of).collect();
    let ai =
        ai_music::made_with_ai(&from.db, &from.it, &from.clients, &[], &asked, AI_WAIT).await;
    songs.retain(|s| !ai.contains(&s.video_id));
    Some(songs.into_iter().map(BrowseItem::from).collect())
}

/// The songs found so far, one of each seed in turn, and those that didn't fit their seed.
#[derive(Default)]
struct Pool {
    songs: Vec<BrowseItem>,
    ids: HashSet<String>,
    dropped: Vec<(BrowseItem, Profile)>,
}

impl Pool {
    fn offer(&mut self, me: &Listener, lists: Vec<(Profile, Vec<BrowseItem>)>) {
        let longest = lists.iter().map(|(_, l)| l.len()).max().unwrap_or(0);
        for i in 0..longest {
            for (fit, songs) in &lists {
                let Some(card) = songs.get(i).filter(|c| !me.hides(c)) else { continue };
                if !suggestion_fit::fits(fit, &me.facts, &about(card)) {
                    if !self.dropped.iter().any(|(c, _)| c.id == card.id) {
                        self.dropped.push((card.clone(), fit.clone()));
                    }
                } else if self.ids.insert(card.id.clone()) {
                    self.songs.push(card.clone());
                }
            }
        }
    }

    /// What was left out only because of its language.
    fn another_language(&self, me: &Listener) -> Vec<BrowseItem> {
        self.dropped
            .iter()
            .filter(|(c, fit)| {
                !self.ids.contains(&c.id)
                    && suggestion_fit::fits(&fit.without_language(), &me.facts, &about(c))
            })
            .map(|(c, _)| c.clone())
            .collect()
    }
}

/// What plays after each of the seeds, with what it has to fit.
async fn from_seeds(
    from: &Reach,
    me: &Listener,
    seeds: &[Song],
    taste: &Profile,
    related: bool,
) -> Option<Vec<(Profile, Vec<BrowseItem>)>> {
    let asked = taste_seeds::asked(seeds.to_vec(), &mut rand::thread_rng());
    let found = join_all(asked.iter().map(|s| after(from, &s.id, related))).await;
    if found.iter().all(Option::is_none) {
        return None;
    }
    let lists = asked.iter().zip(found);
    Some(lists.map(|(s, l)| (seed_fit(me, s, taste), l.unwrap_or_default())).collect())
}

async fn new_week(from: &Reach, me: &Listener) -> Option<Vec<BrowseItem>> {
    let db = &from.db;
    let seeds = seeds(db, me);
    if seeds.is_empty() {
        return None;
    }
    let history = db.reco_get(WEEKLY_HISTORY, HISTORY).unwrap_or_default();
    let mut ids = known(db);
    ids.extend(discovery_plan::history_ids(&history));
    let keys: HashSet<String> = me.plays().iter().map(|p| song_key(&p.song)).collect();
    let edits = taste::edits(db);
    let forgotten: HashSet<String> = edits
        .forgotten
        .iter()
        .filter_map(|e| artist_taste_edits::name_key(Some(&e.name)))
        .collect();
    let is_known = |name: &str| {
        artist_variants(name).iter().any(|n| {
            me.taste.has_heard_artist(n)
                || artist_taste_edits::name_key(Some(n)).is_some_and(|k| forgotten.contains(&k))
        })
    };
    let choose = |songs: &[BrowseItem]| -> Vec<BrowseItem> {
        let candidates: Vec<Song> = songs.iter().map(about).collect();
        let kept = discovery_plan::weekly(&candidates, &ids, &keys, is_known);
        kept.into_iter().map(|i| songs[i].clone()).collect()
    };

    let taste = suggestion_fit::of_taste(&me.facts, &seeds);
    let mut pool = Pool::default();
    pool.offer(me, from_seeds(from, me, &seeds, &taste, true).await?);
    let mut chosen = choose(&pool.songs);
    if chosen.len() < discovery_plan::WEEKLY {
        let is_new = |c: &&BrowseItem| !about(c).artists.iter().any(|a| is_known(&a.name));
        let hop: Vec<&BrowseItem> = chosen.iter().filter(is_new).take(SECOND_HOP).collect();
        let found = join_all(hop.iter().map(|c| after(from, &c.id, true))).await;
        pool.offer(me, found.into_iter().flatten().map(|l| (taste.clone(), l)).collect());
        chosen = choose(&pool.songs);
    }
    if chosen.len() < MIN_SONGS {
        let more = pool.another_language(me);
        pool.songs.extend(more);
        chosen = choose(&pool.songs);
    }
    if chosen.len() >= MIN_SONGS {
        let batch: Vec<String> = chosen.iter().map(|c| c.id.clone()).collect();
        let history = discovery_plan::push_history(&history, &batch);
        db.reco_put(WEEKLY_HISTORY, &[(HISTORY.into(), history)]);
    }
    Some(chosen)
}

/// Twenty songs for today, close to what is being heard these days.
async fn new_day(from: &Reach, me: &Listener) -> Option<Vec<BrowseItem>> {
    let db = &from.db;
    let seeds = seeds(db, me);
    if seeds.is_empty() {
        return None;
    }
    let before = |group: &str| -> Vec<BrowseItem> {
        kept(db, group).shelves.into_iter().flat_map(|s| s.items).collect()
    };
    let yesterday = before(DAILY);
    let mut out: HashSet<String> = seeds.iter().map(|s| s.id.clone()).collect();
    out.extend(yesterday.iter().chain(&before(WEEKLY)).map(|c| c.id.clone()));
    let ids = known(db);
    let mut keys: HashSet<String> = me.plays().iter().map(|p| song_key(&p.song)).collect();
    keys.extend(yesterday.iter().map(|c| song_key(&about(c))));
    let is_heard = |c: &BrowseItem| ids.contains(&c.id) || keys.contains(&song_key(&about(c)));

    let taste = suggestion_fit::of_taste(&me.facts, &seeds);
    let mut lists = from_seeds(from, me, &seeds, &taste, false).await?;
    for (_, songs) in &mut lists {
        songs.retain(|c| !out.contains(&c.id));
    }
    let mut pool = Pool::default();
    pool.offer(me, lists);
    // What they asked to see less of only comes when there is nothing else.
    let fill = |chosen: Vec<BrowseItem>, mut more: Vec<BrowseItem>, limit: usize| {
        more.sort_by_key(|c| me.disliked.softened(Some(&c.id), &about(c).artists));
        discovery_plan::fill(chosen, &more, limit, about)
    };
    let (mut heard, new): (Vec<_>, Vec<_>) = pool.songs.iter().cloned().partition(&is_heard);
    let mut list = fill(Vec::new(), new, DAILY_SONGS);
    if list.len() < MIN_SONGS {
        let (known, new): (Vec<_>, Vec<_>) =
            pool.another_language(me).into_iter().partition(&is_heard);
        list = fill(list, new, DAILY_SONGS);
        heard.extend(known);
    }
    if list.len() < MIN_SONGS {
        list = fill(list, heard, MIN_SONGS);
    }
    Some(list)
}

// --- the mix of your taste ---------------------------------------------------------------------

/// Fifty of the listener's own songs, the ones that went longest without being in a mix first.
#[tauri::command]
pub async fn taste_mix(
    state: State<'_, Arc<AppState>>,
    current: Option<String>,
) -> Result<Vec<SongItem>, String> {
    let from = Reach::of(&state);
    let me = state.smart.listener().await;
    let make = move || own_mix(&from, &me, current.as_deref());
    tokio::task::spawn_blocking(make).await.map_err(|e| e.to_string())
}

fn own_mix(from: &Reach, me: &Listener, current: Option<&str>) -> Vec<SongItem> {
    let db = &from.db;
    let mut heard: HashMap<&str, i64> = HashMap::new();
    for play in me.plays() {
        *heard.entry(&play.song.id).or_default() += play.play_ms;
    }
    let mut played: Vec<(&str, i64)> = heard.iter().map(|(id, ms)| (*id, *ms)).collect();
    played.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let liked = db.liked_ids();
    let library = taste::likes(db).into_iter().take(MIX_LIBRARY).map(|l| l.song.into());
    let mut songs: HashMap<String, BrowseItem> = HashMap::new();
    let mut candidates = Vec::new();
    for card in library.chain(played.iter().take(MIX_PLAYED).filter_map(|(id, _)| me.heard(id))) {
        let skip = Some(card.id.as_str()) == current || me.hides(&card) || !from.it.may_show(&card);
        if skip || songs.contains_key(&card.id) {
            continue;
        }
        let is_liked = liked.contains(&card.id);
        let song = Song { liked: is_liked, ..about(&card) };
        candidates.push(Candidate {
            id: song.id.clone(),
            title: song.title.clone(),
            artist: song.primary().map(str::to_owned),
            affinity: me.taste.score(&song),
            liked: is_liked,
            play_ms: heard.get(card.id.as_str()).copied().unwrap_or(0),
        });
        songs.insert(card.id.clone(), card);
    }
    if candidates.len() < MIN_SONGS {
        return Vec::new();
    }
    let served: HashMap<String, i64> = db
        .reco(MIX_SERVED)
        .into_iter()
        .filter_map(|(id, at)| Some((id, at.parse().ok()?)))
        .collect();
    let plan = plan(candidates, &served, &mut rand::thread_rng());
    db.reco_edit(MIX_SERVED, |rows| {
        if plan.start_over {
            rows.clear();
        }
        rows.extend(plan.ids.iter().map(|id| (id.clone(), me.clock.now_ms.to_string())));
    });
    plan.ids.iter().filter_map(|id| songs.remove(id)).map(BrowseItem::into_song).collect()
}
