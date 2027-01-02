//! The endless queue: what plays after the last song the listener chose. The rules live in
//! `aura-reco`; this finds the candidates on YouTube, puts them through the rules in the order
//! Android does, and learns from what is heard. It knows nothing of the player: [`crate::state`]
//! tells it what is in the queue and lands what it gives back.
//!
//! [`hunt`] decides where to look, [`sources`] asks YouTube, [`own`] adds Aura's own finds, [`gate`]
//! keeps the style, the language and the faith of the seed, [`rank`] puts the taste on top, and
//! [`learn`] takes note of each song that ends.

mod dj;
mod gate;
pub mod home;
mod hunt;
mod learn;
mod own;
mod rank;
mod sources;
mod steer;
pub mod tempo;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use aura_reco::affinity_engine::TasteProfile;
use aura_reco::context_profile::Profile;
use aura_reco::exact_style::{Context, Session};
use aura_reco::queue_model::Features;
use aura_reco::ranking::{Focus, Reason};
use aura_reco::request::artist::Lock as ArtistLock;
use aura_reco::skip_memory::SessionSkips;
use aura_reco::song_map::SongMap;
use aura_reco::style_continuity::Target;
use aura_reco::types::{Play, Song};
use aura_reco::{no_repeat_key, queue_outcomes, song_map};
use innertube::models::browse::ArtistPage;
use innertube::models::metadata::SongItem;
use innertube::{Clients, InnerTube, YouTubeClient};
use tokio::sync::mpsc::UnboundedSender;

use crate::db::Db;
use crate::music_facts::{self, now_ms};
use crate::taste::{self, song_of};

pub use learn::{Ended, How};
use rank::Baseline;
pub use steer::{Chip, Mood, Steering};

pub const FOCUS_SETTING: &str = "queue_focus";
/// Songs Aura added left ahead when it looks for more.
pub const RESERVE: usize = aura_reco::artist_spacing::SMART_RESERVE;

const GRAPH: &str = "song_graph";
const MAP: &str = "song_map";
const NO_REPEAT: &str = "no_repeat";
const PLAYED_IN: &str = "continuation_played";

const CACHE: Duration = Duration::from_secs(5 * 60);
/// Songs served that are remembered between launches.
const NO_REPEAT_LIMIT: usize = 4_000;
const PLAYED_IN_LIMIT: usize = 8_000;
const HISTORY: usize = 20_000;
const GRAPH_ANCHORS: usize = 20;
const GRAPH_RELATED: usize = 20;
/// A longer list of songs is studied by its first ones.
const MAX_POOL: usize = 1_000;
/// Finding nothing for a song is remembered this long.
const EMPTY_MEMORY: Duration = Duration::from_secs(180);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a queue started from.
#[derive(Default)]
pub struct Origin {
    /// The one song a radio is about.
    pub anchor: Option<SongItem>,
    /// The album or list that is being continued.
    pub pool: Vec<SongItem>,
    pub title: Option<String>,
    /// The list's id, so it does not bring the same songs the next time it ends.
    pub context_id: Option<String>,
    /// What a music request asked for.
    pub wanted: Wanted,
}

/// What a music request holds its queue to.
#[derive(Default)]
pub struct Wanted {
    pub style: Option<Target>,
    pub artist: Option<ArtistLock>,
    /// No karaoke, sped up or slowed versions at all.
    pub originals_only: bool,
}

/// The queue at the moment more songs are asked for.
#[derive(Clone)]
pub struct View {
    pub items: Vec<SongItem>,
    pub at: usize,
    /// The music has stopped, waiting for this.
    pub parked: bool,
    /// Asked for well before the end: it may give up instead of settling for less.
    pub reserve: bool,
    pub shuffled: bool,
}

impl View {
    fn current(&self) -> &SongItem {
        &self.items[self.at]
    }
}

/// What a hunt brought.
#[derive(Default)]
pub struct Found {
    pub songs: Vec<SongItem>,
    /// The queue's own style ran out and other styles came in. Told once per queue.
    pub left_the_style: bool,
    /// The mood the songs are of, which the queue takes its name from.
    pub title: Option<String>,
}

pub enum Event {
    /// More is known about the artists now: some queued songs may have to leave.
    Refit(Arc<QueueMemory>),
    /// Skips or a change of taste: the queue should be put in order again.
    Reorder,
    /// What the queue follows is told differently now.
    Steering,
}

/// Why and how one song was chosen, kept until it ends.
#[derive(Debug, Clone)]
struct Lift {
    reason: Reason,
    flags: u32,
    features: Features,
    batch: i64,
    position: usize,
    /// A coin decided whether the model took part.
    model_drawn: bool,
    model_on: bool,
}

/// A radio's page already read, and how to get the next one.
#[derive(Clone)]
struct RadioCursor {
    seed: String,
    playlist: String,
    token: Option<String>,
}

/// Where a search for lists of one style is.
#[derive(Default)]
struct FillCursor {
    lists_for: Option<String>,
    lists: VecDeque<String>,
    lists_found: bool,
    unread: VecDeque<Vec<SongItem>>,
    listed: HashSet<String>,
    search_for: Option<String>,
    search_token: Option<String>,
}

#[derive(Default)]
struct QueueState {
    session: Session,
    skips: SessionSkips,
    added: HashSet<String>,
    lifts: HashMap<String, Lift>,
    /// Queued songs already moved down because their artist was skipped.
    demoted: HashSet<String>,
    seeds_used: Vec<String>,
    /// YouTube's id for the listener's own files.
    twins: HashMap<String, Option<String>>,
    style_fill: FillCursor,
    continuation: FillCursor,
    lane_pool: VecDeque<SongItem>,
    lane_requests: usize,
    lane_read: HashSet<String>,
    seed_page: Option<(String, Arc<ArtistPage>)>,
    studied: bool,
    study_awaited: bool,
    radio: Option<RadioCursor>,
    fallback_landed: bool,
    continuation_level: Option<u8>,
    style_hold_spent: bool,
    empty_for: Option<(String, Instant)>,
    told_style_left: bool,
    /// The singer's own songs, right after the one that was chosen: a change of taste does not move
    /// them.
    in_place: HashSet<String>,
    /// Songs already put in order to go well with each other, which happens once.
    matched: HashSet<String>,
    /// The radio chosen under the queue. `None`: what is related to the song playing.
    chip: Option<Chip>,
    /// The batches now are not about what the queue started from, but about a mood or a radio.
    off_context: bool,
    /// Times the listener had it made again for another faith.
    rebuilds: u32,
    preview_studied: bool,
}

/// Everything remembered about one queue, from its first song until another replaces it.
pub struct QueueMemory {
    context: Mutex<Context>,
    pool_items: Mutex<Arc<Vec<SongItem>>>,
    context_id: Option<String>,
    wanted: Wanted,
    profile: Mutex<Option<Arc<Profile>>>,
    state: Mutex<QueueState>,
    /// One hunt at a time.
    hunting: tokio::sync::Mutex<()>,
    study: tokio::sync::watch::Sender<bool>,
    replaced: AtomicBool,
}

impl QueueMemory {
    fn state(&self) -> MutexGuard<'_, QueueState> {
        lock(&self.state)
    }

    fn context(&self) -> Context {
        lock(&self.context).clone()
    }

    /// Who sings the song the queue started from, once its radio says it better than its card did.
    pub fn credit(&self, seed: &SongItem) {
        if let Some(anchor) = lock(&self.context).anchor.as_mut().filter(|a| a.id == seed.video_id)
        {
            *anchor = song_of(seed);
        }
    }

    fn pool(&self) -> Arc<Vec<SongItem>> {
        lock(&self.pool_items).clone()
    }

    /// What the list is made of, while the queue is about it.
    fn profile(&self) -> Option<Arc<Profile>> {
        let profile = lock(&self.profile).clone();
        profile.filter(|p| p.active() && !self.state().off_context)
    }

    fn collection(&self) -> bool {
        !lock(&self.pool_items).is_empty()
    }

    /// The rest of a long list arrived: the queue is about all of it.
    pub fn grow(&self, mut pool: Vec<SongItem>) {
        pool.truncate(MAX_POOL);
        let mut known = lock(&self.pool_items);
        if !known.is_empty() && pool.len() > known.len() && self.state().added.is_empty() {
            lock(&self.context).pool = pool.iter().map(song_of).collect();
            *known = Arc::new(pool);
        }
    }

    /// These were Aura's in a queue that is being picked up again.
    pub fn were_smart(&self, ids: impl IntoIterator<Item = String>) {
        self.state().added.extend(ids);
    }

    pub fn is_replaced(&self) -> bool {
        self.replaced.load(Ordering::SeqCst)
    }

    /// One hunt at a time. Look at the queue again once it is yours.
    pub async fn turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.hunting.lock().await
    }

    /// Whether Aura chose this song, and not the listener.
    pub fn is_smart(&self, id: &str) -> bool {
        let st = self.state();
        st.added.contains(id) || st.session.gated.contains(id)
    }

    /// Whether this is one of the seed singer's own songs, which go before the rest of the radio.
    pub fn goes_first(&self, id: &str) -> bool {
        let st = self.state();
        st.chip.is_none() && st.in_place.contains(id)
    }

    /// Whether this song can still trade places with its neighbours to go well with them.
    pub fn can_match(&self, id: &str) -> bool {
        self.is_smart(id) && !self.goes_first(id) && !self.state().matched.contains(id)
    }

    pub fn matched(&self, ids: &[String]) {
        self.state().matched.extend(ids.iter().cloned());
    }

    /// The listener put this song where it is: it is theirs from now on.
    pub fn is_mine_now(&self, id: &str) {
        let mut st = self.state();
        st.added.remove(id);
        st.session.gated.remove(id);
        st.lifts.remove(id);
    }

    /// The radio has another page to give.
    pub fn has_next_page(&self) -> bool {
        self.state().radio.as_ref().is_some_and(|r| r.token.is_some())
    }

    /// Why Aura chose each song.
    pub fn reasons(&self) -> HashMap<String, Reason> {
        self.state().lifts.iter().map(|(id, l)| (id.clone(), l.reason.clone())).collect()
    }

    fn is_seed_artist(&self, song: &Song) -> bool {
        let cx = lock(&self.context);
        let Some(seed) = cx.anchor.as_ref().filter(|_| cx.pool.is_empty()) else { return false };
        match (seed.artists.first(), song.artists.first()) {
            (Some(a), Some(b)) => {
                (a.id.is_some() && a.id == b.id)
                    || a.name.trim().to_lowercase() == b.name.trim().to_lowercase()
            }
            _ => false,
        }
    }
}

/// The listener's past, read once in a while.
struct Past {
    plays: Vec<Play>,
    ids: HashSet<String>,
    keys: HashSet<String>,
    outcomes: HashMap<String, f64>,
    hour_artists: HashSet<String>,
    co_related: HashMap<String, i32>,
    map: Option<SongMap>,
}

struct Cached<T>(Option<(Instant, Arc<T>)>);

impl<T> Cached<T> {
    fn get(&self) -> Option<Arc<T>> {
        self.0.as_ref().filter(|(at, _)| at.elapsed() < CACHE).map(|(_, v)| v.clone())
    }
}

/// Songs this run of the app has already given or played.
#[derive(Default)]
struct Served {
    ids: HashSet<String>,
    keys: HashSet<String>,
}

impl Served {
    fn add(&mut self, song: &Song) {
        self.ids.insert(song.id.clone());
        self.keys.insert(no_repeat_key::queue_of(&song.title, song.primary()));
        self.keys.insert(no_repeat_key::version_of(&song.title, song.primary()));
    }
}

/// Everything that counts as heard, at one moment.
struct Heard {
    past: Arc<Past>,
    served: Served,
    /// Discovering: a live version of a known song is another song.
    versions_apart: bool,
}

impl Heard {
    /// What two uploads of one song share.
    fn key(&self, song: &Song) -> String {
        let key =
            if self.versions_apart { no_repeat_key::version_of } else { no_repeat_key::queue_of };
        key(&song.title, song.primary())
    }

    fn has(&self, song: &Song) -> bool {
        let key = self.key(song);
        self.past.ids.contains(&song.id)
            || self.served.ids.contains(&song.id)
            || self.past.keys.contains(&key)
            || self.served.keys.contains(&key)
    }
}

pub struct SmartQueue {
    db: Arc<Db>,
    it: InnerTube,
    clients: Clients,
    events: UnboundedSender<Event>,
    current: Mutex<Option<Arc<QueueMemory>>>,
    served: Mutex<Served>,
    taste: Mutex<Cached<TasteProfile>>,
    past: Mutex<Cached<Past>>,
    /// Held while the taste or the past is read: Home asks for them from several shelves at once,
    /// and the later ones take the answer of the first.
    reading_taste: tokio::sync::Mutex<()>,
    reading_past: tokio::sync::Mutex<()>,
    own: Mutex<own::OwnState>,
    listening: Mutex<learn::Listening>,
    years: Mutex<HashMap<String, i32>>,
    unavailable: Mutex<HashSet<String>>,
    /// The taste the queue was last put in order with.
    ordered_with: Mutex<Option<Arc<Baseline>>>,
    /// The mood that is open on the Home page.
    mood: Mutex<Option<Mood>>,
    chips: tokio::sync::Mutex<Option<(String, Vec<Chip>)>>,
}

impl SmartQueue {
    pub fn new(
        db: Arc<Db>,
        it: InnerTube,
        clients: Clients,
        events: UnboundedSender<Event>,
    ) -> Arc<Self> {
        let mut served = Served::default();
        let since = no_repeat_key::history_since(now_ms());
        for (id, row) in db.reco(NO_REPEAT) {
            let mut parts = row.split('\t');
            if parts.next().and_then(|at| at.parse::<i64>().ok()).is_none_or(|at| at < since) {
                continue;
            }
            served.ids.insert(id);
            served.keys.extend(parts.map(str::to_owned));
        }
        Arc::new(Self {
            db,
            it,
            clients,
            events,
            current: Mutex::default(),
            served: Mutex::new(served),
            taste: Mutex::new(Cached(None)),
            past: Mutex::new(Cached(None)),
            reading_taste: tokio::sync::Mutex::default(),
            reading_past: tokio::sync::Mutex::default(),
            own: Mutex::default(),
            listening: Mutex::default(),
            years: Mutex::default(),
            unavailable: Mutex::default(),
            ordered_with: Mutex::default(),
            mood: Mutex::default(),
            chips: tokio::sync::Mutex::default(),
        })
    }

    fn client(&self) -> &YouTubeClient {
        self.clients.get(innertube::METADATA_CLIENT).expect("the metadata client is bundled")
    }

    /// Another queue starts. Whatever is still being looked for belongs to the one before.
    pub fn begin(&self, origin: Origin) -> Arc<QueueMemory> {
        let mut pool_items = origin.pool;
        pool_items.truncate(MAX_POOL);
        let context = Context {
            anchor: origin.anchor.as_ref().map(song_of),
            pool: pool_items.iter().map(song_of).collect(),
            title: origin.title,
            requested: origin.wanted.style.clone(),
        };
        let memory = Arc::new(QueueMemory {
            context: Mutex::new(context),
            pool_items: Mutex::new(Arc::new(pool_items)),
            context_id: origin.context_id,
            wanted: origin.wanted,
            profile: Mutex::default(),
            state: Mutex::default(),
            hunting: tokio::sync::Mutex::default(),
            study: tokio::sync::watch::Sender::new(false),
            replaced: AtomicBool::new(false),
        });
        if let Some(old) = lock(&self.current).replace(memory.clone()) {
            old.replaced.store(true, Ordering::SeqCst);
        }
        if memory.collection() {
            self.set_mood(None);
        }
        lock(&self.own).another_queue();
        memory
    }

    pub fn memory(&self) -> Option<Arc<QueueMemory>> {
        lock(&self.current).clone()
    }

    pub fn focus(&self) -> Focus {
        Focus::of(self.db.get_setting(FOCUS_SETTING).as_deref())
    }

    /// A song the player could not play is not offered again in this run.
    pub fn cannot_play(&self, id: &str) {
        lock(&self.unavailable).insert(id.to_owned());
    }

    /// A like, a dislike or a pinned artist: the taste has to be read again.
    pub fn taste_changed(&self) {
        lock(&self.taste).0 = None;
        lock(&self.past).0 = None;
        let _ = self.events.send(Event::Reorder);
    }

    /// The listener chose another [`Focus`]: what is queued follows it at once.
    pub fn focus_changed(&self) {
        let _ = self.events.send(Event::Reorder);
        let _ = self.events.send(Event::Steering);
    }

    async fn taste(&self) -> Arc<TasteProfile> {
        if let Some(known) = lock(&self.taste).get() {
            return known;
        }
        let _one_at_a_time = self.reading_taste.lock().await;
        if let Some(known) = lock(&self.taste).get() {
            return known;
        }
        let db = self.db.clone();
        let read = tokio::task::spawn_blocking(move || taste::profile(&db)).await;
        let read = Arc::new(read.unwrap_or_default());
        lock(&self.taste).0 = Some((Instant::now(), read.clone()));
        read
    }

    async fn past(self: &Arc<Self>) -> Arc<Past> {
        if let Some(known) = lock(&self.past).get() {
            return known;
        }
        let _one_at_a_time = self.reading_past.lock().await;
        if let Some(known) = lock(&self.past).get() {
            return known;
        }
        let db = self.db.clone();
        let read = tokio::task::spawn_blocking(move || Past::read(&db)).await;
        let Ok((past, liked)) = read else { return Arc::new(Past::empty()) };
        let past = Arc::new(past);
        lock(&self.past).0 = Some((Instant::now(), past.clone()));
        let me = self.clone();
        tokio::spawn(async move { me.learn_graph(liked).await });
        past
    }

    /// What YouTube puts after the listener's latest favourites.
    async fn learn_graph(&self, liked: Vec<String>) {
        let known = self.db.reco(GRAPH);
        if liked.is_empty() {
            return;
        }
        let missing: Vec<&String> = liked.iter().filter(|id| !known.contains_key(*id)).collect();
        for four in missing.chunks(4) {
            let asked = four.iter().map(|id| self.it.next(self.client(), Some(id.as_str()), None));
            let answers = futures_util::future::join_all(asked).await;
            for (anchor, answer) in four.iter().zip(answers) {
                let Ok(answer) = answer else { continue };
                let mut ids: Vec<String> = Vec::new();
                for item in answer.items {
                    if item.video_id != **anchor && !ids.contains(&item.video_id) {
                        ids.push(item.video_id);
                    }
                }
                ids.truncate(GRAPH_RELATED);
                self.db.reco_put(GRAPH, &[((*anchor).clone(), ids.join(","))]);
            }
        }
        self.db.reco_edit(GRAPH, |rows| rows.retain(|id, _| liked.contains(id)));
    }

    /// `queue`: what is in the queue counts as heard too.
    async fn heard(self: &Arc<Self>, queue: &[SongItem]) -> Heard {
        let past = self.past().await;
        let versions_apart = self.focus() == Focus::Discover;
        let mut served = {
            let s = lock(&self.served);
            Served { ids: s.ids.clone(), keys: s.keys.clone() }
        };
        queue.iter().map(song_of).for_each(|s| served.add(&s));
        Heard { past, served, versions_apart }
    }

    /// These songs are in the queue now.
    fn serve(&self, mem: &QueueMemory, songs: &[Song]) {
        let now = now_ms();
        {
            let mut served = lock(&self.served);
            songs.iter().for_each(|s| served.add(s));
        }
        let row = |s: &Song| {
            let key = no_repeat_key::queue_of(&s.title, s.primary());
            let version = no_repeat_key::version_of(&s.title, s.primary());
            (s.id.clone(), format!("{now}\t{key}\t{version}"))
        };
        self.db.reco_put(NO_REPEAT, &songs.iter().map(row).collect::<Vec<_>>());
        self.forget_oldest(NO_REPEAT, NO_REPEAT_LIMIT);
        if let Some(cx) = &mem.context_id {
            let row = |s: &Song| (format!("{cx}|{}", s.id), now.to_string());
            self.db.reco_put(PLAYED_IN, &songs.iter().map(row).collect::<Vec<_>>());
            self.forget_oldest(PLAYED_IN, PLAYED_IN_LIMIT);
        }
    }

    fn forget_oldest(&self, name: &str, limit: usize) {
        self.db.reco_edit(name, |rows| {
            if rows.len() <= limit {
                return;
            }
            let at =
                |v: &str| v.split('\t').next().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            let mut ages: Vec<(i64, String)> =
                rows.iter().map(|(k, v)| (at(v), k.clone())).collect();
            ages.sort();
            for (_, key) in ages.iter().take(rows.len() - limit) {
                rows.remove(key);
            }
        });
    }

    /// Songs this list already brought after it on another day.
    fn played_in(&self, mem: &QueueMemory) -> HashSet<String> {
        let Some(cx) = &mem.context_id else { return HashSet::new() };
        let prefix = format!("{cx}|");
        let rows = self.db.reco(PLAYED_IN).into_keys();
        rows.filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned)).collect()
    }

    fn facts(&self) -> aura_reco::exact_style::Facts {
        let mut years = lock(&self.years).clone();
        years.retain(|_, y| *y != 0);
        music_facts::all(&self.db, years)
    }

    /// The queued songs that no longer belong, now that more is known.
    pub fn no_longer_fit(&self, mem: &QueueMemory, upcoming: &[SongItem]) -> HashSet<String> {
        let own = mem.context().own_artists();
        let facts = self.facts();
        let st = mem.state();
        let smart = |s: &&SongItem| st.session.gated.contains(&s.video_id);
        let queued: Vec<Song> = upcoming.iter().filter(smart).map(song_of).collect();
        aura_reco::exact_style::no_longer_fit(&facts, &queued, &own, &st.session)
    }
}

impl Past {
    fn empty() -> Self {
        Self {
            plays: Vec::new(),
            ids: HashSet::new(),
            keys: HashSet::new(),
            outcomes: HashMap::new(),
            hour_artists: HashSet::new(),
            co_related: HashMap::new(),
            map: None,
        }
    }

    /// And the latest liked songs, whose neighbours are worth knowing.
    fn read(db: &Db) -> (Self, Vec<String>) {
        let clock = taste::clock(db);
        let edits = taste::edits(db);
        let mut plays = taste::plays(db, HISTORY);
        plays.retain(|p| {
            let by = p.song.artists.first();
            !edits.forgets(by.and_then(|a| a.id.as_deref()), by.map(|a| a.name.as_str()), p.at_ms)
        });
        let since = no_repeat_key::history_since(clock.now_ms);
        let mut heard = Served::default();
        plays.iter().filter(|p| p.at_ms >= since).for_each(|p| heard.add(&p.song));
        let youtube = |id: &String| !crate::local::is_local_song(id) && !id.starts_with("http");
        let liked: Vec<String> = taste::likes(db)
            .into_iter()
            .map(|l| l.song.video_id)
            .filter(youtube)
            .take(GRAPH_ANCHORS)
            .collect();
        let graph: HashMap<String, Vec<String>> = db
            .reco(GRAPH)
            .into_iter()
            .map(|(id, near)| (id, near.split(',').map(str::to_owned).collect()))
            .collect();
        let past = Self {
            outcomes: queue_outcomes::artist_outcomes(
                &plays[..plays.len().min(queue_outcomes::ROWS)],
                clock.now_ms,
            ),
            hour_artists: aura_reco::hour_taste::hour_artists(&plays, &edits, clock),
            co_related: aura_reco::aura_candidates::co_related(&graph, &liked),
            map: map_of(db, &plays, clock.now_ms),
            ids: heard.ids,
            keys: heard.keys,
            plays,
        };
        (past, liked)
    }
}

/// The map of which songs are heard together, drawn again once a day.
fn map_of(db: &Db, plays: &[Play], now: i64) -> Option<SongMap> {
    const AT: &str = "at";
    const SONGS: &str = "songs";
    let drawn: i64 = db.reco_get(MAP, AT).and_then(|v| v.parse().ok()).unwrap_or(0);
    if (0..song_map::TRAIN_EVERY_MS).contains(&(now - drawn)) {
        return SongMap::decode(&db.reco_get(MAP, SONGS)?);
    }
    let rows: Vec<song_map::Play> = plays
        .iter()
        .take(song_map::MAX_PLAYS)
        .map(|p| song_map::Play { song_id: p.song.id.clone(), end_ms: p.at_ms, play_ms: p.play_ms })
        .collect();
    let skips: Vec<song_map::Skip> = taste::quick_skips(db)
        .into_iter()
        .map(|s| song_map::Skip { song_id: s.song_id, at_ms: s.at_ms })
        .collect();
    let artist_of = plays
        .iter()
        .filter_map(|p| Some((p.song.id.clone(), p.song.primary()?.to_owned())))
        .collect();
    let map = song_map::train(&rows, &skips, &artist_of);
    let songs = map.as_ref().map(SongMap::encode).unwrap_or_default();
    db.reco_put(MAP, &[(AT.into(), now.to_string()), (SONGS.into(), songs)]);
    map
}
