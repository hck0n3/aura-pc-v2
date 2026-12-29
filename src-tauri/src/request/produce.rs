//! From a request in plain words to the songs that answer it. The same steps, order and time limits
//! as `AiPlaylistGenerator` in Aura for Android.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};

use aura_reco::ai_music::asked_for;
use aura_reco::genre_lane::{is_christian_genre, lookup_genre};
use aura_reco::request::ai_playlist::{self, Playlist, Track};
use aura_reco::request::artist::{admits, artist_matches, solo_primary_match, Lock};
use aura_reco::request::constraints::extract_solo_artist;
use aura_reco::request::intent::{self, Intent};
use aura_reco::request::recents::Recents;
use aura_reco::request::song::Song;
use aura_reco::request::style_gate::{judge, judge_with_fallback, Check, Popularity};
use aura_reco::request::{instrumental, karaoke as karaoke_rules, live, moods, personal, query};
use aura_reco::style_continuity::Said;
use futures_util::StreamExt;
use rand::seq::SliceRandom;
use tokio::time::{timeout, Duration, Instant};

use super::listener::{most_heard, Taste};
use super::search::{self, gate_knowledge, GATE_WAIT, POOL};
use super::youtube::YouTube;
use super::{ai, ai_music, karaoke};
use crate::music_facts::now_ms;

pub const MAX_NAME: usize = 40;
const SEARCH_BUDGET: Duration = Duration::from_secs(20);
const AI_HEAD_START: Duration = Duration::from_secs(3);
const AI_LEASH: Duration = Duration::from_secs(25);
const AI_SPARE_SONGS: usize = 2;
const AI_LOOKUPS: usize = 4;
/// The time a second question to the AI needs to be worth asking.
const MIN_TOP_UP: Duration = Duration::from_secs(8);
const EXTRA_SOURCE_BUDGET: Duration = Duration::from_secs(6);
const TOP_ARTISTS: usize = 6;

/// What was handed out lately, so two requests in a row are not the same songs.
static RECENTS: LazyLock<Mutex<Recents>> = LazyLock::new(Mutex::default);

pub fn recents() -> MutexGuard<'static, Recents> {
    RECENTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What every step of a request needs.
pub struct Ctx<'a> {
    pub youtube: &'a YouTube,
    pub taste: &'a Taste,
    pub year: i32,
    /// Told of each song of the AI's answer as it is found.
    pub on_found: &'a (dyn Fn() + Sync),
}

impl Ctx<'_> {
    pub fn is_recent(&self, id: &str) -> bool {
        recents().is_recent(id, now_ms())
    }

    pub fn mark_served(&self, songs: &[Song]) {
        recents().mark_served(songs.iter().map(|s| s.id.as_str()), now_ms());
    }
}

#[derive(Debug, Clone, Default)]
pub struct Produced {
    pub name: String,
    pub songs: Vec<Song>,
    pub from_ai: bool,
    pub karaoke: Option<karaoke_rules::Kind>,
    /// Every song is this artist's, and the queue goes on with them.
    pub lock: Option<Lock>,
    /// The first is the very song asked for, whatever else is chosen.
    pub pinned: bool,
    /// And nothing but that song was asked for.
    pub named: bool,
    /// The artist "discover" started from, to go on from the same one.
    pub discover_seed: Option<String>,
}

fn short_name(prompt: &str) -> String {
    prompt.trim().chars().take(MAX_NAME).collect()
}

/// `locked` and `seed` are the ones of the request being continued.
pub async fn produce(
    ctx: &Ctx<'_>,
    asked: &str,
    count: usize,
    locked: Option<&str>,
    seed: Option<&str>,
) -> Option<Produced> {
    let live_pref = live::preference(asked);
    let prompt = live::search_prompt(asked);
    let intent = intent::parse(&prompt, ctx.year);
    if let Some(ask) = karaoke_rules::parse(&prompt, ctx.year) {
        let found = timeout(SEARCH_BUDGET, karaoke::search(ctx, &ask, count.max(1))).await;
        let found = without_disliked(ctx, found.ok().flatten()?);
        tracing::info!(songs = found.as_ref().map_or(0, |p| p.songs.len()), "request: karaoke");
        return found;
    }
    let solo = extract_solo_artist(&intent.clean_prompt).or(locked.map(String::from));
    let started = Instant::now();
    let mut found = match personal::parse(&prompt, ctx.year) {
        Some(kind) => from_history(ctx, kind, &prompt, count, &intent, seed).await,
        None => race(ctx, &prompt, count, solo.as_deref(), &intent).await,
    }?;
    if found.from_ai {
        found.songs = checked_ai(ctx, &prompt, &intent, found.songs, solo.is_some(), count).await;
    }
    let first = found.songs.first().map(|s| s.id.clone());
    found.songs = live::apply(live_pref, instrumental::filter(&prompt, found.songs));
    let mut found = without_disliked(ctx, found);
    if let Some(found) = &mut found {
        found.pinned &= found.songs.first().map(|s| &s.id) == first.as_ref();
    }
    tracing::info!(
        songs = found.as_ref().map_or(0, |p| p.songs.len()),
        ms = started.elapsed().as_millis() as u64,
        "request: done"
    );
    found
}

fn without_disliked(ctx: &Ctx<'_>, mut found: Produced) -> Option<Produced> {
    found.songs.retain(|s| !ctx.taste.hides(s));
    (!found.songs.is_empty()).then_some(found)
}

/// "Lo que más escucho" and "descúbreme música".
async fn from_history(
    ctx: &Ctx<'_>,
    kind: personal::Kind,
    prompt: &str,
    count: usize,
    intent: &Intent,
    seed: Option<&str>,
) -> Option<Produced> {
    let heard = most_heard(&ctx.youtube.db);
    let mut drawn = None;
    let songs = match kind {
        personal::Kind::MostPlayed => {
            let top = heard.into_iter().map(|(item, _)| item).take(POOL + count).collect();
            let top = instrumental::filter(prompt, ctx.youtube.keep(top));
            let fresh: Vec<Song> = top.iter().filter(|s| !ctx.is_recent(&s.id)).cloned().collect();
            let mut songs = if fresh.is_empty() { top } else { fresh };
            songs.truncate(count);
            ctx.mark_served(&songs);
            songs
        }
        personal::Kind::Discover => {
            let seed = match seed {
                Some(seed) => seed.to_string(),
                None => favourite_artists(&heard).choose(&mut rand::thread_rng())?.clone(),
            };
            let like = Intent {
                like_artist: Some(seed.clone()),
                clean_prompt: String::new(),
                ..intent.clone()
            };
            drawn = Some(seed);
            let found = search::search(ctx, prompt, None, count, &like);
            timeout(SEARCH_BUDGET, found).await.map(|o| o.songs).unwrap_or_default()
        }
    };
    let name = short_name(prompt);
    (!songs.is_empty()).then(|| Produced {
        name,
        songs,
        discover_seed: drawn,
        ..Default::default()
    })
}

fn favourite_artists(heard: &[(innertube::SongItem, i64)]) -> Vec<String> {
    let mut artists: Vec<(String, i64)> = Vec::new();
    for (item, secs) in heard {
        for artist in super::youtube::song_of(item).artists {
            match artists.iter_mut().find(|(name, _)| *name == artist.name) {
                Some((_, all)) => *all += secs,
                None => artists.push((artist.name, *secs)),
            }
        }
    }
    artists.sort_by_key(|(_, secs)| std::cmp::Reverse(*secs));
    artists.into_iter().map(|(name, _)| name).take(TOP_ARTISTS).collect()
}

/// The search and, unless what is asked can be checked song by song, the AI a little behind it.
async fn race(
    ctx: &Ctx<'_>,
    prompt: &str,
    target: usize,
    solo: Option<&str>,
    intent: &Intent,
) -> Option<Produced> {
    let started = AtomicBool::new(false);
    let mut ai_answer: Option<Option<Produced>> = None;
    let mut ai = std::pin::pin!(async {
        tokio::time::sleep(AI_HEAD_START).await;
        started.store(true, Ordering::Relaxed);
        timeout(AI_LEASH, ask_ai(ctx, prompt, target, solo)).await.ok().flatten()
    });
    let mut looking =
        std::pin::pin!(timeout(SEARCH_BUDGET, search::search(ctx, prompt, solo, target, intent)));
    let outcome = loop {
        tokio::select! {
            outcome = &mut looking => break outcome.ok(),
            answer = &mut ai, if !intent.checkable() && ai_answer.is_none() => ai_answer = Some(answer),
        }
    };
    let lock = outcome.as_ref().and_then(|o| o.lock.clone());
    let named = outcome.as_ref().is_some_and(|o| o.named);
    let lock =
        lock.or_else(|| solo.filter(|_| !named).map(|name| Lock { name: name.into(), id: None }));
    let locked = |answer: Option<Produced>| {
        let mut p = answer?;
        p.songs.retain(|s| admits(lock.as_ref(), &s.artists));
        p.lock = lock.clone();
        (!p.songs.is_empty()).then_some(p)
    };
    if let Some(outcome) = outcome.filter(|o| !o.songs.is_empty()) {
        let parsed = query::build(prompt);
        let sure = intent.checkable()
            || parsed.decade.is_some()
            || parsed.language.is_some()
            || outcome.pinned
            || outcome.artist_locked;
        if let Some(answer) = ai_answer.filter(|_| !sure).and_then(locked) {
            return Some(answer);
        }
        return Some(Produced {
            name: short_name(prompt),
            pinned: outcome.pinned,
            named,
            songs: outcome.songs,
            lock,
            ..Produced::default()
        });
    }
    let answer = match ai_answer {
        Some(answer) => answer,
        None if started.load(Ordering::Relaxed) => ai.await,
        None => {
            let only = lock.as_ref().map(|l| l.name.as_str());
            timeout(AI_LEASH, ask_ai(ctx, prompt, target, only)).await.ok().flatten()
        }
    };
    locked(answer)
}

async fn ask_ai(
    ctx: &Ctx<'_>,
    prompt: &str,
    target: usize,
    solo: Option<&str>,
) -> Option<Produced> {
    let deadline = Instant::now() + AI_LEASH;
    let first = ask_playlist(prompt, target + AI_SPARE_SONGS, &[]).await?;
    let intent = intent::parse(prompt, ctx.year);
    let christian = moods::requires_christian_content(prompt) && !intent.secular;
    let mut songs = resolve(ctx, first.tracks, solo, target, christian).await;
    let left = deadline.saturating_duration_since(Instant::now());
    if songs.len() < target && left >= MIN_TOP_UP {
        let missing = target - songs.len();
        let titles: Vec<String> = songs.iter().map(|s| s.title.clone()).collect();
        let more = async {
            let more = ask_playlist(prompt, missing + AI_SPARE_SONGS, &titles).await?;
            Some(resolve(ctx, more.tracks, solo, missing, christian).await)
        };
        // Cut short of the leash, so running out of time does not lose the first songs.
        if let Ok(Some(more)) = timeout(left - Duration::from_secs(1), more).await {
            songs.extend(more);
        }
    }
    let mut seen = std::collections::HashSet::new();
    songs.retain(|s| seen.insert(s.id.clone()));
    songs.truncate(target);
    let name = if first.name.is_empty() { prompt } else { &first.name };
    let name = short_name(name);
    (!songs.is_empty()).then(|| Produced { name, songs, from_ai: true, ..Produced::default() })
}

async fn ask_playlist(prompt: &str, count: usize, already: &[String]) -> Option<Playlist> {
    let (system, user) = ai_playlist::messages(prompt, count, already);
    let max_tokens = (count * 80 + 512).clamp(1024, 8192) as u32;
    let years = ai_playlist::years(prompt);
    let read = |answer: &str| ai_playlist::parse(answer, count, years);
    match ai::ask_for(&system, &user, max_tokens, read).await {
        Ok(list) => Some(list),
        Err(e) => {
            tracing::warn!(error = %e, "request: no AI answer");
            None
        }
    }
}

/// The songs of the AI's answer that really exist, in its order.
async fn resolve(
    ctx: &Ctx<'_>,
    tracks: Vec<Track>,
    solo: Option<&str>,
    target: usize,
    christian: bool,
) -> Vec<Song> {
    let allowed = |t: &Track| solo.is_none_or(|solo| artist_matches(&t.artist, solo));
    let tracks = tracks.into_iter().filter(allowed);
    let faithful = |s: &Song| {
        moods::looks_christian(&s.title) || s.names().into_iter().any(moods::looks_christian_artist)
    };
    futures_util::stream::iter(tracks)
        .map(|t| async move { ctx.youtube.find(&t.title, solo.unwrap_or(&t.artist)).await })
        .buffered(AI_LOOKUPS)
        .filter_map(|song| async move {
            song.filter(|s| solo_primary_match(&s.names(), solo) && (!christian || faithful(s)))
                .inspect(|_| (ctx.on_found)())
        })
        .take(target)
        .collect()
        .await
}

/// The AI's songs, held to the same rules as the ones found by searching.
async fn checked_ai(
    ctx: &Ctx<'_>,
    prompt: &str,
    intent: &Intent,
    songs: Vec<Song>,
    one_artist: bool,
    target: usize,
) -> Vec<Song> {
    let mut songs = songs;
    if !one_artist && !asked_for(prompt) {
        let human = ai_music::without(ctx.youtube, songs.clone(), GATE_WAIT, |_| false).await;
        if !human.is_empty() {
            songs = human;
        }
    }
    let knowledge = gate_knowledge(ctx, &songs, GATE_WAIT).await;
    let all = songs.iter().map(|s| s.id.clone());
    let check = Check {
        intent,
        verified: &Default::default(),
        protected: &all.filter(|_| one_artist).collect(),
        knowledge: &knowledge,
        said: &Said::new(),
    };
    let kept = judge_with_fallback(&check, &songs, target).kept;
    songs.retain(|s| kept.contains(&s.id));
    songs
}

fn asks_for_a_time(intent: &Intent) -> bool {
    intent.era_range.is_some() || intent.year.is_some() || intent.era.is_some()
}

/// More songs by the one artist asked for. None when a time was asked for too, since the list of an
/// artist's songs does not say it.
pub async fn artist_songs(ctx: &Ctx<'_>, asked: &str, lock: &Lock) -> Vec<Song> {
    let intent = intent::parse(&live::search_prompt(asked), ctx.year);
    if asks_for_a_time(&intent) {
        return Vec::new();
    }
    let songs = timeout(EXTRA_SOURCE_BUDGET, ctx.youtube.catalogue(lock)).await.unwrap_or_default();
    let mut songs: Vec<Song> = songs
        .into_iter()
        .filter(|s| {
            !intent::mentions_excluded(&intent, &format!("{} {}", s.text(), s.names().join(" ")))
        })
        .collect();
    songs.sort_by_key(|s| ctx.is_recent(&s.id));
    finished(ctx, asked, songs)
}

/// For the second option, when searching again gave too little: what YouTube plays after the songs
/// already found, as long as each can be told to be what was asked.
pub async fn more_like(
    ctx: &Ctx<'_>,
    asked: &str,
    lock: Option<&Lock>,
    seeds: &[Song],
) -> Vec<Song> {
    if let Some(lock) = lock {
        return artist_songs(ctx, asked, lock).await;
    }
    let intent = intent::parse(&live::search_prompt(asked), ctx.year);
    if asks_for_a_time(&intent) {
        return Vec::new();
    }
    let found = Mutex::new(Vec::new());
    let _ = timeout(EXTRA_SOURCE_BUDGET, async {
        for seed in seeds {
            let songs = ctx.youtube.radio(&seed.id).await;
            found.lock().unwrap_or_else(|e| e.into_inner()).extend(songs);
        }
    })
    .await;
    let mut songs = found.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut seen = std::collections::HashSet::new();
    songs.retain(|s: &Song| seen.insert(s.id.clone()));
    if !asked_for(asked) {
        songs = ai_music::without(ctx.youtube, songs, GATE_WAIT, |_| false).await;
    }
    if intent.checkable() && !songs.is_empty() {
        let knowledge = gate_knowledge(ctx, &songs, GATE_WAIT).await;
        let check = Check {
            intent: &intent,
            verified: &Default::default(),
            protected: &Default::default(),
            knowledge: &knowledge,
            said: &Said::new(),
        };
        let sure = judge(&check, &songs, 1, Popularity::KnownLowOnly).confirmed;
        let faithful =
            |s: &Song| lookup_genre(&knowledge.genres, s.primary()).is_some_and(is_christian_genre);
        songs.retain(|s| sure.contains(&s.id) && (!intent.christian || faithful(s)));
    }
    finished(ctx, asked, songs)
}

fn finished(ctx: &Ctx<'_>, asked: &str, songs: Vec<Song>) -> Vec<Song> {
    let songs = live::apply(live::preference(asked), instrumental::filter(asked, songs));
    songs.into_iter().filter(|s| !ctx.taste.hides(s)).collect()
}
