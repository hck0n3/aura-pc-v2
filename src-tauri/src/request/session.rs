//! A request from the moment it is sent: the first songs play at once, the rest arrive behind them,
//! and the result can be adjusted, saved or swapped for another option.
//! `MusicRequestViewModel` in Aura for Android.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use aura_reco::request::artist::Lock;
use aura_reco::request::focus::{self, Focus, Reason};
use aura_reco::request::karaoke;
use aura_reco::request::song::{Artist, Song};
use aura_reco::request::understood::Understood;
use aura_reco::request::{intent, length, live, named, personal, refine, type_ahead, words};
use aura_reco::style_continuity::Target;
use futures_util::FutureExt;
use innertube::{BrowseItem, SongItem};
use serde::Serialize;
use tauri::Emitter;
use tokio::time::{timeout, Duration};

use super::listener::{Taste, Who};
use super::produce::{artist_songs, more_like, produce, recents, Ctx, Produced};
use super::targets::{self, Aim};
use super::youtube::{song_of, YouTube};
use crate::commands::playlist_row;
use crate::db::{now_secs, Db};
use crate::lookup;
use crate::state::AppState;

/// Sent with the whole [`View`] on every change.
const EVENT: &str = "music-request";
/// Longer than every step of a search together.
const LONGEST: Duration = Duration::from_secs(60);
const FIRST_SONGS: usize = 8;
const SONGS: usize = 25;
const MAX_HISTORY: usize = 6;
const MAX_SAVED_NAME: usize = 60;
const OPTION_SONGS: usize = 15;
const OPTION_GOOD_ENOUGH: usize = 10;
const MIN_OPTION: usize = 3;
const MAX_OPTION_ATTEMPTS: usize = 3;
const OPTION_SEEDS: usize = 3;
const SUGGESTIONS: usize = 5;
/// How long a dictated request waits for its names to be looked up.
const HEARD_WAIT: Duration = Duration::from_millis(2_500);
/// Covers shown while a search goes on.
const SEEN: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    /// `done` of `total` songs, known only while the AI's answer is looked up.
    Working { done: usize, total: usize },
    /// Nothing answered the request.
    Empty,
    /// YouTube Music did not answer.
    Unreachable,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Other {
    #[default]
    NotAsked,
    Loading,
    Empty,
    #[serde(rename_all = "camelCase")]
    Ready {
        songs: Vec<SongItem>,
        saved: bool,
        source_id: String,
    },
}

/// The latest request that found music.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    title: String,
    songs: Vec<SongItem>,
    source_id: String,
    /// More songs are on their way.
    filling: bool,
    saved: bool,
    focus: Focus,
    /// Too few songs fit the focus.
    relaxed: bool,
    /// The focus chosen by the person, which the words of the request may overrule (`fixed_focus`).
    chip: Focus,
    fixed_focus: bool,
    /// The request as it was understood after a follow-up, and the words that led to it.
    typed: String,
    said: String,
    understood: Option<Understood>,
    reasons: HashMap<String, Reason>,
    one_artist: bool,
    /// "More upbeat" would change this request.
    offers_mood: bool,
    other: Other,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    phase: Phase,
    /// While it works: music it has come across, not all of which it will play.
    seen: Vec<SongItem>,
    found: Option<Found>,
    history: VecDeque<String>,
}

/// What a request keeps to go on with: more songs, or another option.
struct Request {
    prompt: String,
    source_id: String,
    focus: Focus,
    total: usize,
    year: i32,
    who: Who,
    youtube: YouTube,
    lock: Option<Lock>,
    seed: Option<String>,
}

#[derive(Default)]
struct Run {
    view: View,
    request: Option<Arc<Request>>,
    /// The search under way; one that is not the latest any more changes nothing.
    turn: u64,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
    /// What was playing stopped for this search.
    silenced: bool,
    /// The song that went on playing when its list was replaced, by the new list's id.
    kept: Option<(String, Song)>,
    option_attempts: usize,
}

static RUN: LazyLock<Mutex<Run>> = LazyLock::new(Mutex::default);

fn run() -> MutexGuard<'static, Run> {
    RUN.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn view() -> View {
    run().view.clone()
}

/// Change the result on screen, if it is still this one's, and tell the UI.
fn update(state: &AppState, source_id: &str, change: impl FnOnce(&mut Found)) {
    {
        let mut run = run();
        match run.view.found.as_mut().filter(|f| f.source_id == source_id) {
            Some(found) => change(found),
            None => return,
        }
    }
    tell(state);
}

fn tell(state: &AppState) {
    let _ = state.app.emit(EVENT, view());
}

fn songs_of(items: &[SongItem]) -> Vec<Song> {
    items.iter().map(song_of).collect()
}

/// `items` without another copy of the song playing.
pub fn others(playing: &SongItem, items: &[SongItem]) -> Vec<SongItem> {
    let left = focus::distinct_from(&[song_of(playing)], songs_of(items));
    let left: HashSet<String> = left.into_iter().map(|s| s.id).collect();
    items.iter().filter(|i| left.contains(&i.video_id)).cloned().collect()
}

impl Request {
    fn select(&self, songs: &[Song]) -> (Vec<Song>, bool) {
        focus::select(self.focus, songs, &self.who, self.lock.is_some())
    }

    fn reasons(&self, songs: &[Song]) -> HashMap<String, Reason> {
        let why = |s: &Song| focus::reason(s, &self.who, self.lock.is_some(), true);
        songs.iter().filter_map(|s| Some((s.id.clone(), why(s)?))).collect()
    }

    fn ctx<'a>(&'a self, on_found: &'a (dyn Fn() + Sync)) -> Ctx<'a> {
        Ctx { youtube: &self.youtube, taste: &self.who.taste, year: self.year, on_found }
    }

    /// Nothing outside the focus, not even to fill the list.
    fn strict(&self) -> bool {
        self.lock.is_some() && self.focus != Focus::All
    }

    /// More songs for the same request.
    async fn more(&self, count: usize) -> Vec<Song> {
        let only = self.lock.as_ref().map(|l| l.name.as_str());
        let count = focus::candidates_for(self.focus, count);
        let ctx = self.ctx(&|| {});
        let found = produce(&ctx, &self.prompt, count, only, self.seed.as_deref()).await;
        found.map(|p| p.songs).unwrap_or_default()
    }
}

/// What was asked, once read together with the request before it.
struct Asked {
    said: String,
    typed: String,
    chip: Focus,
    /// The request whose list this one takes the place of.
    replaces: Option<String>,
    year: i32,
    turn: u64,
}

pub async fn ask(state: &Arc<AppState>, said: &str, chip: Focus) {
    let said = said.trim().to_string();
    if said.is_empty() {
        return;
    }
    let playing = state.playing_from().await;
    let artist = playing.as_ref().and_then(|(s, _)| song_of(s).primary().map(String::from));
    let year = state.db.this_year();
    let asked = {
        let mut run = run();
        if matches!(run.view.phase, Phase::Working { .. }) {
            return;
        }
        let last = run.view.found.as_ref();
        let refined = refine::combine(
            last.map(|l| l.typed.as_str()),
            &said,
            artist.as_deref(),
            last.is_some_and(|l| l.one_artist),
            year,
        );
        let goes_on = refined.is_some();
        let typed = refined.unwrap_or_else(|| said.clone());
        let replaces = last.filter(|l| goes_on || (l.typed == typed && l.chip != chip));
        let replaces = replaces.map(|l| l.source_id.clone());
        run.turn += 1;
        run.view.phase = Phase::Working { done: 0, total: 0 };
        run.view.seen.clear();
        Asked { said, typed, chip, replaces, year, turn: run.turn }
    };
    // What plays stops until the music asked for starts, unless that music will follow it.
    let source = playing.and_then(|(_, source)| source);
    let follows = asked.replaces.as_deref().zip(source.as_deref());
    if !follows.is_some_and(|(old, source)| targets::is_of(source, old)) && state.silence() {
        run().silenced = true;
    }
    tell(state);
    let turn = asked.turn;
    let me = state.clone();
    let task = tauri::async_runtime::spawn(async move {
        // The page waits for this to end, so it always does: late, or with a bug, too.
        let looking = AssertUnwindSafe(search(&me, &asked)).catch_unwind();
        let ended = match timeout(LONGEST, looking).await {
            Ok(Ok(ended)) => ended,
            Ok(Err(_)) => {
                tracing::error!("request: the search broke");
                Err(Phase::Empty)
            }
            Err(_) => {
                tracing::warn!("request: the search took too long");
                Err(Phase::Unreachable)
            }
        };
        if let Err(why) = ended {
            stop(&me, Some(asked.turn), why);
        }
    });
    let mut run = run();
    if run.turn == turn {
        run.task = Some(task);
    } else {
        task.abort();
    }
}

/// End the search without music, and give back what was playing. `turn`: only if it is that one.
fn stop(state: &AppState, turn: Option<u64>, phase: Phase) {
    {
        let mut run = run();
        let working = matches!(run.view.phase, Phase::Working { .. });
        if turn.is_some_and(|t| t != run.turn || !working) {
            return;
        }
        run.turn += 1;
        run.view.phase = phase;
        if let Some(task) = run.task.take().filter(|_| turn.is_none()) {
            task.abort();
        }
        if std::mem::take(&mut run.silenced) {
            let _ = state.player.play();
        }
    }
    tell(state);
}

pub fn cancel(state: &AppState) {
    stop(state, None, Phase::Idle);
}

/// The error is the phase that tells why there is no music.
async fn search(state: &Arc<AppState>, asked: &Asked) -> Result<(), Phase> {
    let prompt = words::normalize(&asked.typed, asked.year);
    let personal = personal::parse(&prompt, asked.year);
    let focus = match personal {
        Some(personal::Kind::Discover) => Focus::Discover,
        Some(personal::Kind::MostPlayed) => Focus::All,
        None => asked.chip,
    };
    let db = state.db.clone();
    let who = tokio::task::spawn_blocking(move || Who::read(&db, focus)).await;
    let who = who.map_err(|_| Phase::Empty)?;
    let intent = intent::parse(&prompt, asked.year);
    let total = intent.count.map_or(SONGS, |n| n.clamp(5, 100) as usize);
    let mut youtube = YouTube::of(state);
    youtube.long_too = length::wants_long(&prompt);
    let (me, turn) = (state.clone(), asked.turn);
    youtube.on_rows = Some(Box::new(move |rows| {
        let news = {
            let mut run = run();
            let working = matches!(run.view.phase, Phase::Working { .. });
            working && run.turn == turn && show(&mut run.view.seen, rows)
        };
        if news {
            tell(&me);
        }
    }));
    let mut request = Request {
        prompt,
        source_id: targets::new_context(),
        focus,
        total,
        year: asked.year,
        who,
        youtube,
        lock: None,
        seed: None,
    };
    let first = FIRST_SONGS.min(total);
    let count = focus::candidates_for(focus, first);
    let done = AtomicUsize::new(0);
    let on_found = || {
        let done = (done.fetch_add(1, Ordering::Relaxed) + 1).min(count);
        {
            let mut run = run();
            if run.turn != asked.turn {
                return;
            }
            run.view.phase = Phase::Working { done, total: count };
        }
        tell(state);
    };
    let found = produce(&request.ctx(&on_found), &request.prompt, count, None, None).await;
    let Some(found) = found else {
        let unreachable = request.youtube.refused();
        tracing::warn!(unreachable, "request: no music");
        return Err(if unreachable { Phase::Unreachable } else { Phase::Empty });
    };
    let Produced { name, songs: mut pool, karaoke, lock, discover_seed, pinned, named, .. } = found;
    let asked_song = pool.first().filter(|_| pinned).cloned();
    request.lock = lock;
    request.seed = discover_seed;
    let (mut songs, mut relaxed) = request.select(&pool);
    if let Some(lock) = request.lock.as_ref().filter(|_| request.strict()) {
        if relaxed || songs.len() < FIRST_SONGS {
            let more = artist_songs(&request.ctx(&|| {}), &request.prompt, lock).await;
            let more = focus::distinct_from(&pool, more);
            pool.extend(more);
            (songs, relaxed) = request.select(&pool);
        }
    }
    if let Some(song) = asked_song {
        songs.retain(|s| s.id != song.id);
        songs.insert(0, song);
    }
    songs.truncate(first);
    if request.lock.is_some() {
        request.ctx(&|| {}).mark_served(&songs);
    }

    let closed = karaoke == Some(karaoke::Kind::Song);
    targets::put(&request.source_id, aim_of(&intent, request.lock.clone(), named, closed));
    let items = request.youtube.items(&songs);
    let filling = songs.len() < total && !closed;
    let read = intent::parse(&live::search_prompt(&request.prompt), asked.year);
    let pref = live::preference(&request.prompt);
    let one_artist = request.lock.is_some();
    let found = Found {
        title: name.clone(),
        songs: items.clone(),
        source_id: request.source_id.clone(),
        filling,
        saved: false,
        focus,
        relaxed,
        chip: asked.chip,
        fixed_focus: personal.is_some(),
        typed: asked.typed.clone(),
        said: asked.said.clone(),
        understood: Understood::of(&read, pref, &asked.typed, intent.count.map(|_| total)),
        reasons: request.reasons(&songs),
        one_artist,
        offers_mood: refine::offers_mood(&asked.typed, one_artist, asked.year),
        other: Other::NotAsked,
    };
    let request = Arc::new(request);
    {
        let mut run = run();
        if run.turn != asked.turn {
            return Ok(());
        }
        run.view.phase = Phase::Idle;
        run.view.found = Some(found);
        remember(&mut run.view.history, &asked.typed);
        run.request = Some(request.clone());
        run.option_attempts = 0;
        run.silenced = false;
        run.task = None;
    }
    tell(state);

    let source_id = request.source_id.clone();
    let kept = match &asked.replaces {
        Some(old) => state.follow_request(old, &items, source_id.clone(), name.clone()).await,
        None => None,
    };
    match kept {
        Some(song) => run().kept = Some((source_id, song_of(&song))),
        None => {
            let me = state.clone();
            tauri::async_runtime::spawn(async move {
                me.play_tracks(items, Some(0), Some(source_id), Some(name), false, None).await;
            });
        }
    }
    if filling {
        let me = state.clone();
        tauri::async_runtime::spawn(async move {
            fill(&me, &request, songs).await;
            update(&me, &request.source_id, |f| f.filling = false);
        });
    }
    Ok(())
}

/// Add the first new cover of `rows`, one per lookup so that they do not all come from one search.
/// Whether there was one.
fn show(seen: &mut Vec<SongItem>, rows: &[SongItem]) -> bool {
    let cover = |s: &SongItem| s.thumbnail.clone().filter(|t| !t.is_empty());
    let known: HashSet<_> = seen.iter().filter_map(cover).collect();
    let new = rows.iter().find(|r| cover(r).is_some_and(|c| !known.contains(&c)));
    let new = new.filter(|_| seen.len() < SEEN).cloned();
    seen.extend(new.clone());
    new.is_some()
}

/// What the queue goes on with after these songs.
fn aim_of(intent: &intent::Intent, artist: Option<Lock>, named: bool, closed: bool) -> Aim {
    // A style or a "sin" in a song's name asks for nothing.
    if named {
        return Aim { style: None, artist, closed };
    }
    let style = Target {
        styles: if artist.is_some() { Default::default() } else { intent.styles.clone() },
        language: intent.language.map(String::from),
        christian: intent.christian,
        era: intent.era_range,
        excluded: intent.excluded_styles.clone(),
        secular: intent.secular,
    };
    // Only "Christian" asks for nothing a song can be held to here.
    let any = Target { christian: false, ..style.clone() } != Target::default();
    Aim { style: any.then_some(style), artist, closed }
}

/// The rest of the songs, behind the first ones.
async fn fill(state: &Arc<AppState>, request: &Request, first: Vec<Song>) {
    let missing = request.total.saturating_sub(first.len()).max(1);
    let found = request.more(missing).await;
    let mut have = first;
    have.extend(run().kept.clone().filter(|(id, _)| *id == request.source_id).map(|(_, s)| s));
    let mut pool = focus::distinct_from(&have, found);
    let one_artist = request.lock.is_some();
    if let Some(lock) = request.lock.as_ref().filter(|_| request.strict()) {
        let more = artist_songs(&request.ctx(&|| {}), &request.prompt, lock).await;
        have.extend(pool.iter().cloned());
        pool.extend(focus::distinct_from(&have, more));
    }
    let (mut songs, _) = request.select(&pool);
    if request.strict() {
        songs.retain(|s| focus::fits(request.focus, s, &request.who, one_artist));
    }
    songs.truncate(missing);
    if request.strict() {
        request.ctx(&|| {}).mark_served(&songs);
    }
    if songs.is_empty() {
        return;
    }
    let items = request.youtube.items(&songs);
    let reasons = request.reasons(&songs);
    let more = items.clone();
    update(state, &request.source_id, move |f| {
        f.songs.extend(more);
        f.reasons.extend(reasons);
    });
    state.append_to_request(&request.source_id, items).await;
}

/// Look for a second list for the same request, different from the one on screen.
pub fn ask_other(state: &Arc<AppState>) {
    let request = {
        let mut run = run();
        let Some(request) = run.request.clone() else { return };
        let attempts = run.option_attempts;
        let Some(found) = run.view.found.as_mut().filter(|f| f.source_id == request.source_id)
        else {
            return;
        };
        let attempts = match found.other {
            Other::NotAsked => 0,
            Other::Empty if attempts < MAX_OPTION_ATTEMPTS => attempts,
            _ => return,
        };
        found.other = Other::Loading;
        run.option_attempts = attempts + 1;
        request
    };
    tell(state);
    let me = state.clone();
    tauri::async_runtime::spawn(async move {
        let songs = other_songs(&request).await;
        tracing::info!(songs = songs.len(), "request: another option");
        let (items, reasons) = (request.youtube.items(&songs), request.reasons(&songs));
        let source_id = targets::alternate_context(&request.source_id);
        let ready = songs.len() >= MIN_OPTION;
        if let Some(aim) = targets::get(&request.source_id).filter(|_| ready) {
            targets::put(&source_id, aim);
        }
        update(&me, &request.source_id, |f| {
            f.other = match ready {
                true => Other::Ready { songs: items, saved: false, source_id },
                false => Other::Empty,
            };
            f.reasons.extend(reasons);
        });
    });
}

async fn other_songs(request: &Request) -> Vec<Song> {
    let wanted = request.total.min(OPTION_SONGS);
    let enough = wanted.min(OPTION_GOOD_ENOUGH);
    let on_screen = || {
        let run = run();
        let found = run.view.found.as_ref().filter(|f| f.source_id == request.source_id);
        found.map(|f| songs_of(&f.songs)).unwrap_or_default()
    };
    let mut songs: Vec<Song> = Vec::new();
    let add = |songs: &mut Vec<Song>, more: Vec<Song>| {
        let mut have = on_screen();
        have.extend(songs.iter().cloned());
        let more = focus::distinct_from(&have, more);
        songs.extend(request.select(&more).0);
        songs.truncate(wanted);
    };
    for again in [false, true] {
        if again {
            // Songs served a while ago may come back; the ones on screen may not.
            let keep = on_screen().into_iter().map(|s| s.id).collect();
            recents().release_except(&keep);
        }
        let more = request.more(wanted).await;
        add(&mut songs, more);
        if songs.len() >= enough {
            return songs;
        }
    }
    let seeds: Vec<Song> = on_screen().into_iter().take(OPTION_SEEDS).collect();
    let ctx = request.ctx(&|| {});
    let more = more_like(&ctx, &request.prompt, request.lock.as_ref(), &seeds).await;
    add(&mut songs, more);
    songs
}

/// Keep the result, or its other option, as a playlist on this computer.
pub fn save(state: &AppState, other: bool) -> Result<(), String> {
    let Some(found) = view().found else { return Ok(()) };
    let (songs, saved, mark) = match found.other {
        Other::Ready { songs, saved, .. } if other => (songs, saved, " · 2"),
        _ if other => return Ok(()),
        _ => (found.songs, found.saved, ""),
    };
    if saved || songs.is_empty() {
        return Ok(());
    }
    let name = match found.title.trim() {
        "" => "Pedir música",
        title => title,
    };
    let name: String = format!("{name}{mark}").chars().take(MAX_SAVED_NAME).collect();
    keep_as_list(&state.db, &name, songs)?;
    update(state, &found.source_id, |f| match &mut f.other {
        Other::Ready { saved, .. } if other => *saved = true,
        _ => f.saved = true,
    });
    Ok(())
}

fn keep_as_list(db: &Db, name: &str, songs: Vec<SongItem>) -> Result<(), String> {
    let row = |song| {
        let song = playlist_row(song);
        Ok((song.video_id.clone(), serde_json::to_string(&song)?))
    };
    let rows: Result<Vec<_>, serde_json::Error> = songs.into_iter().map(row).collect();
    let rows = rows.map_err(|e| e.to_string())?;
    let now = now_secs();
    let list = db.create_local_playlist(name, now).map_err(|e| e.to_string())?;
    db.add_local_playlist_tracks(list, &rows, now).map_err(|e| e.to_string())?;
    Ok(())
}

/// Leave a song out of the list that will be saved. It still plays.
pub fn leave_out(state: &AppState, video_id: &str) {
    let Some(found) = view().found.filter(|f| !f.saved) else { return };
    update(state, &found.source_id, |f| f.songs.retain(|s| s.video_id != video_id));
}

pub fn dismiss(state: &AppState) {
    run().view.found = None;
    tell(state);
}

fn remember(history: &mut VecDeque<String>, typed: &str) {
    drop_from(history, typed);
    history.push_front(typed.trim().to_string());
    history.truncate(MAX_HISTORY);
}

fn drop_from(history: &mut VecDeque<String>, typed: &str) {
    let typed = typed.trim().to_lowercase();
    history.retain(|h| h.to_lowercase() != typed);
}

/// Take one request out of the history, or all of them.
pub fn forget(state: &AppState, typed: Option<&str>) {
    {
        let history = &mut run().view.history;
        match typed {
            Some(typed) => drop_from(history, typed),
            None => history.clear(),
        }
    }
    tell(state);
}

/// An artist or a song for the name being typed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    kind: &'static str,
    title: String,
    artists: String,
    thumbnail: Option<String>,
    /// The request with the name written in it.
    text: String,
}

/// `picked`: the request as the last suggestion left it, whose name is not looked up again.
pub async fn suggest(state: &Arc<AppState>, text: &str, picked: &str) -> Vec<Suggestion> {
    let picked = if text.starts_with(picked) { picked.len() } else { 0 };
    let names = type_ahead::candidates(text, picked);
    let Some(client) = state.clients.get(innertube::METADATA_CLIENT) else { return Vec::new() };
    if names.is_empty() {
        return Vec::new();
    }
    let db = state.db.clone();
    let Ok(taste) = tokio::task::spawn_blocking(move || Taste::read(&db)).await else {
        return Vec::new();
    };
    for name in &names {
        let mut cards = completed(state, client, &name.text).await;
        // YouTube completes "despacito de luis fonsi" to other songs of his, and the names alone to it.
        let sure = |c: &BrowseItem| named::covers(&name.text, &named_by(c));
        if !cards.iter().any(sure) {
            if let Some(words) = named::lookups(&name.text).first() {
                let mut better = completed(state, client, words).await;
                better.retain(|b| sure(b) && !cards.iter().any(|c| c.id == b.id));
                cards.splice(0..0, better);
            }
        }
        let cards = cards.into_iter().map(|c| (named_by(&c), c));
        let mut cards: Vec<_> = cards.filter(|(song, _)| !taste.hides(song)).collect();
        cards.sort_by_key(|(song, _)| !named::covers(&name.text, song));
        if let Some(at) = {
            let songs: Vec<Song> = cards.iter().map(|(song, _)| song.clone()).collect();
            named::find(&name.text, &songs, true)
        } {
            let official = cards.remove(at);
            cards.insert(0, official);
        }
        let found: Vec<Suggestion> = cards
            .into_iter()
            .take(SUGGESTIONS)
            .map(|(song, card)| {
                let artists =
                    if card.kind == "song" { song.names().join(", ") } else { String::new() };
                let full = match song.primary().filter(|_| card.kind == "song") {
                    Some(artist) => format!("{} de {artist}", card.title),
                    None => card.title.clone(),
                };
                Suggestion {
                    kind: card.kind,
                    artists,
                    thumbnail: card.thumbnail,
                    text: type_ahead::insert(text, name, &full),
                    title: card.title,
                }
            })
            .collect();
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// The artists and songs YouTube completes these words to.
async fn completed(
    state: &AppState,
    client: &innertube::YouTubeClient,
    words: &str,
) -> Vec<BrowseItem> {
    let found = lookup::while_typing(&state.it, client, &state.db, words).await;
    let mut cards = found.map(|f| f.items).unwrap_or_default();
    cards.retain(|c| matches!(c.kind, "artist" | "song"));
    cards
}

/// What was dictated, with the song or the artist it names written as YouTube has it: the recognizer
/// writes names by ear. As it was heard when nothing sounds like it, or no answer comes in time.
pub async fn heard(state: &AppState, text: &str) -> String {
    let look = async {
        let client = state.clients.get(innertube::METADATA_CLIENT)?;
        let lookups = named::lookups(text);
        let cards = lookups.iter().map(|words| completed(state, client, words));
        let cards = futures_util::future::join_all(cards).await.concat();
        named::heard(text, &cards.iter().map(named_by).collect::<Vec<_>>())
    };
    timeout(HEARD_WAIT, look).await.ok().flatten().unwrap_or_else(|| text.to_owned())
}

fn named_by(card: &BrowseItem) -> Song {
    if card.kind == "artist" {
        let artist = Artist { name: card.title.clone(), id: Some(card.id.clone()) };
        return Song { id: card.id.clone(), artists: vec![artist], ..Song::default() };
    }
    let mut song = Song { id: card.id.clone(), title: card.title.clone(), ..Song::default() };
    let linked = card.artist_runs.iter().filter(|r| r.id.is_some());
    song.artists = linked.map(|r| Artist { name: r.text.clone(), id: r.id.clone() }).collect();
    let line = card.subtitle.as_ref().filter(|line| !counts_views(line));
    if let Some(line) = line.filter(|_| song.artists.is_empty()) {
        song.artists = vec![Artist { name: line.clone(), id: None }];
    }
    song
}

/// "36K views": all a video somebody uploaded says where a song has its artists.
fn counts_views(line: &str) -> bool {
    let line = line.to_lowercase();
    line.starts_with(|c: char| c.is_ascii_digit())
        && ["view", "vista", "visualiza", "reproduc", "plays", "vues"]
            .iter()
            .any(|w| line.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_of_views_is_no_artist() {
        for line in ["36K views", "1.4M views", "36\u{a0}k vistas", "1.2 M de reproducciones"] {
            assert!(counts_views(line), "{line}");
        }
        for artist in ["50 Cent", "2 Chainz", "Luis Fonsi", "Vista Alegre"] {
            assert!(!counts_views(artist), "{artist}");
        }
    }

    fn item(id: &str, title: &str, artist: &str) -> SongItem {
        let row = serde_json::json!({ "video_id": id, "title": title, "artists": artist });
        serde_json::from_value(row).unwrap()
    }

    #[test]
    fn the_history_keeps_the_latest_once() {
        let mut history = VecDeque::new();
        for typed in ["salsa", "Rock", " SALSA ", "a", "b", "c", "d"] {
            remember(&mut history, typed);
        }
        assert_eq!(history, ["d", "c", "b", "a", "SALSA", "Rock"]);
        drop_from(&mut history, "salsa");
        assert_eq!(history.len(), 5);
    }

    #[test]
    fn the_queue_goes_on_with_what_was_asked() {
        let aim = |asked: &str, lock: Option<Lock>| {
            aim_of(&intent::parse(asked, 2026), lock, false, false)
        };
        let rock = aim("rock en español de los 80", None).style.unwrap();
        assert!(rock.styles.iter().next().is_some() && rock.era.is_some());
        assert_eq!(rock.language.as_deref(), Some("es"));
        assert_eq!(aim("algo para manejar", None).style, None);
        let queen = Lock { name: "Queen".into(), id: None };
        let queen = aim("rock de los 80", Some(queen)).style.unwrap();
        assert!(queen.styles.iter().next().is_none(), "the artist says it, not the style");
    }

    #[test]
    fn a_search_shows_each_cover_once() {
        let with = |id: &str, cover: &str| {
            let mut song = item(id, id, "x");
            song.thumbnail = Some(cover.into());
            song
        };
        let mut seen = Vec::new();
        assert!(show(&mut seen, &[item("a", "A", "x"), with("b", "1"), with("c", "2")]));
        assert!(show(&mut seen, &[with("d", "1"), with("e", "2")]));
        assert!(!show(&mut seen, &[with("f", "1")]));
        assert_eq!(seen.iter().map(|s| s.video_id.as_str()).collect::<Vec<_>>(), ["b", "e"]);
        for n in 0..20 {
            show(&mut seen, &[with("g", &format!("n{n}"))]);
        }
        assert_eq!(seen.len(), SEEN);
    }

    #[test]
    fn the_song_playing_does_not_come_again() {
        let playing = item("a", "Bohemian Rhapsody", "Queen");
        let list = [item("b", "Bohemian Rhapsody", "Queen"), item("c", "Under Pressure", "Queen")];
        let left = others(&playing, &list);
        assert_eq!(left.iter().map(|i| i.video_id.as_str()).collect::<Vec<_>>(), ["c"]);
    }

    #[test]
    fn a_saved_list_keeps_its_songs_in_order() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        keep_as_list(&db, "Rock", vec![item("b", "B", "x"), item("a", "A", "y")]).unwrap();
        let lists = db.local_playlists();
        assert_eq!(lists.len(), 1);
    }
}
