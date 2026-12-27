//! This computer as one more of the user's Aura devices: the port of Android's `DeviceSyncEngine`.
//!
//! The devices meet in a room on Aura's sync Worker (`docs/worker/sync` in the Android repo), named
//! by the hash of a secret only they know: the user's licence, or a code. From there each one sees
//! what the others play, controls them, brings the music over or sends it away.
//!
//! One task owns all the state ([`Engine`]) and handles one event at a time, so a report, an order
//! and a click can never interleave. The rest of the app talks to it through the free functions at
//! the top of this file, which are cheap no-ops while nothing is paired.
//!
//! The room only gets song ids, titles, artists and cover URLs, and device names. Logs carry counts
//! and kinds, never a code, a title or a room.

pub mod code;
pub mod host;
pub mod library;
pub mod now;
pub mod registers;
#[cfg(test)]
mod room_tests;

pub use host::travels;
pub use library::new_playlist_id;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use now::{NowItem, NowState, Situation};

/// Aura's own sync Worker, the one every phone uses.
pub const DEFAULT_SERVER: &str = "https://aura-sync.toberto4000.workers.dev";

const TICK: Duration = Duration::from_secs(4);
const HEARTBEAT_MS: i64 = 20_000;
const PING: Duration = Duration::from_secs(25);
/// Nothing at all from the room for this long (it answers every ping): the link is dead.
const LINK_DEAD: Duration = Duration::from_secs(60);
/// A burst of changes (a new track moves the queue, the state and the length) is one report.
const POKE_SETTLE: Duration = Duration::from_millis(80);
/// The report that answers an order goes out once the player has settled.
const RESPOND_AFTER_ORDER: Duration = Duration::from_millis(600);
const TAKE_FALLBACK: Duration = Duration::from_millis(2_500);
/// A hand-over older than this is not a request to start playing now.
const TAKE_MAX_AGE_MS: i64 = 30_000;
const GAVE_AWAY_MS: i64 = 10_000;
/// A track taken over needs its stream resolved before it sounds; meanwhile the bar is this one's.
const TAKE_SETTLE_MS: i64 = 15_000;
/// How long the other device stays on screen through a dropped link.
const LINK_DROP_HOLD_MS: i64 = 10_000;
const QUEUE_CHUNK: usize = now::WINDOW_BEHIND + now::WINDOW_AHEAD + 1;

type Boxed<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// The player the engine reports on and gives orders to. A trait so the tests can put two engines
/// in a real room without a sound card or a window.
pub trait Host: Send + Sync + 'static {
    /// What this computer has loaded, or `None` for nothing. `ahead`/`max_chars` bound the window.
    fn now(&self, ahead: usize, max_chars: usize) -> Boxed<Option<NowState>>;
    /// Carry out an order here. Never routed back out to another device.
    fn run(&self, order: Order) -> Boxed<()>;
    /// Play `state` here, from `position_ms`.
    fn take(&self, state: NowState, position_ms: i64) -> Boxed<()>;
    fn config(&self) -> Config;
    fn save_device_id(&self, id: &str);
    /// The whole picture for the UI, whenever it changed.
    fn publish(&self, status: Value);
    fn notice(&self, notice: Notice);
    /// Another device changed the playlists or the history here.
    fn library_applied(&self);
    /// Another device moved the shuffle of a list on.
    fn shuffle_moved(&self);
    fn connect(&self, url: String) -> Boxed<Result<Socket, String>>;
}

pub trait Wire: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Wire for T {}
pub type Socket = WebSocketStream<Box<dyn Wire>>;

/// What the settings say.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Config {
    pub server: String,
    pub code: String,
    /// Pair by the licence when there is no code.
    pub auto: bool,
    pub handoff: bool,
    /// Keep the playlists and the history equal on every device.
    pub library: bool,
    pub name: String,
    pub device_id: String,
    /// The licence's key and purchase email.
    pub licence: Option<(String, String)>,
    /// The Google account signed in here. A licence can be shared by a family; a library can't.
    pub account: Option<String>,
}

impl Config {
    /// The room, and how this computer got to it. A typed code wins over the licence.
    fn room(&self) -> Option<(String, &'static str)> {
        if let Some(c) = code::normalize(&self.code) {
            return Some((code::group_id(&c), "code"));
        }
        let (key, email) = self.licence.as_ref().filter(|_| self.auto)?;
        let account = self.account.as_deref()?;
        Some((code::auto_group_id(key, email, account)?, "license"))
    }

    fn url(&self) -> Option<(String, &'static str)> {
        let (group, by) = self.room()?;
        let server = if self.server.trim().is_empty() { DEFAULT_SERVER } else { &self.server };
        Some((code::room_url(server, &group)?, by))
    }
}

/// Something to tell the user once. The UI words it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Notice {
    NoLink,
    NotConnected,
    NoAnswer { device: String },
    QueueNotSent { device: String },
    QueueSent { next: bool },
    TakeRefused,
    NothingPlaying,
    LocalFile,
}

/// What can be asked of whichever player is in charge.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Order {
    Play,
    Pause,
    Toggle,
    Next,
    Prev,
    Seek {
        ms: i64,
    },
    SeekBy {
        ms: i64,
    },
    /// `None` flips it.
    Shuffle {
        on: Option<bool>,
    },
    /// 0..=1000.
    Volume {
        level: i64,
    },
    VolumeBy {
        delta: i64,
    },
    PlayItem {
        id: String,
    },
    Like {
        id: String,
    },
    Dislike {
        id: String,
    },
    #[serde(skip)]
    Queue {
        items: Vec<NowItem>,
        next: bool,
    },
    /// A queue started here while another device is in charge: that one plays it.
    #[serde(skip)]
    Start {
        items: Vec<NowItem>,
        index: usize,
        position_ms: i64,
        context_id: Option<String>,
        /// Its list goes on after these.
        more: bool,
    },
}

enum Event {
    Refresh,
    Poke,
    Tick,
    /// A report owed after an order.
    Report,
    Opened {
        link: u64,
        out: UnboundedSender<Message>,
    },
    Closed {
        link: u64,
        replaced: bool,
    },
    Message {
        link: u64,
        body: Value,
    },
    Order(Order),
    TakeFrom(String),
    TakeUnanswered(u64),
    SendTo(String),
    AnswerDue {
        device: String,
        reported_at: i64,
    },
    QueueUnconfirmed(u64),
    LibraryChanged,
    ShuffleHeard(Value),
    ResolveHeld {
        apply: bool,
    },
    Library(library::Out),
}

// ── the door for the rest of the app ─────────────────────────────────────────────────────────────

static EVENTS: OnceLock<UnboundedSender<Event>> = OnceLock::new();
/// Another device is on screen and in charge.
static REMOTE: AtomicBool = AtomicBool::new(false);
static USER_START: AtomicI64 = AtomicI64::new(0);
static LAST_STATUS: Mutex<Option<Value>> = Mutex::new(None);

fn emit(ev: Event) {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.send(ev);
    }
}

/// Something the other devices show (track, play state, queue, volume) may have changed here.
pub fn poke() {
    emit(Event::Poke);
}

/// The pairing or its settings changed.
pub fn refresh() {
    emit(Event::Refresh);
}

/// While another device is in charge, send it `order` and return true: the caller then leaves its
/// own player alone.
pub fn redirect(order: Order) -> bool {
    let remote = REMOTE.load(Ordering::Relaxed);
    if remote {
        emit(Event::Order(order));
    }
    remote
}

/// What the no-repeat shuffle announces (state/shuffle.rs).
const SHUFFLE_CHANGED: &str = "shuffle-memory-changed";

/// The playlists, the likes or the history changed here (db.rs, taste.rs).
pub fn library_changed() {
    emit(Event::LibraryChanged);
}

/// Apply the removals held back, or give those things back to the other devices.
pub fn resolve_held(apply: bool) {
    emit(Event::ResolveHeld { apply });
}

/// Another device is being shown: nothing may start sounding here on its own.
pub fn remote_in_charge() -> bool {
    REMOTE.load(Ordering::Relaxed)
}

/// The user asked this computer to play. Only that silences another device.
pub fn note_user_start() {
    USER_START.store(now_ms(), Ordering::Relaxed);
}

pub fn take_from(device: String) {
    emit(Event::TakeFrom(device));
}

pub fn send_to(device: String) {
    emit(Event::SendTo(device));
}

/// What the UI was last told, for a window that opens later.
pub fn status() -> Value {
    LAST_STATUS.lock().unwrap().clone().unwrap_or(Value::Null)
}

/// Start the engine for the life of the app.
pub fn spawn(state: std::sync::Arc<crate::state::AppState>) {
    let app = state.app.clone();
    let db = state.db.clone();
    state.app.listen(SHUFFLE_CHANGED, |e| {
        // The `remote` ones are this module's own, for the pages on screen.
        match serde_json::from_str::<Value>(e.payload()) {
            Ok(change) if change["remote"] != true => emit(Event::ShuffleHeard(change)),
            _ => {}
        }
    });
    let host = std::sync::Arc::new(host::AppHost(state));
    let (tx, rx) = unbounded_channel();
    if EVENTS.set(tx.clone()).is_err() {
        return;
    }
    let library = spawn_library(db, host.clone(), tx.clone());
    let engine = Engine::new(host, tx, library, |remote, status| {
        REMOTE.store(remote, Ordering::Relaxed);
        *LAST_STATUS.lock().unwrap() = Some(status);
    });
    tauri::async_runtime::spawn(engine.run(rx));
    refresh();
    // The license (license.rs) says so when a phone paired this computer or the key changed.
    use tauri::Listener;
    app.listen_any("device-sync-refresh", |_| refresh());
    // The room of a license is also the account's.
    app.listen_any("auth-changed", |_| refresh());
}

fn spawn_library(
    db: std::sync::Arc<crate::db::Db>,
    taste: std::sync::Arc<dyn library::Taste>,
    engine: UnboundedSender<Event>,
) -> UnboundedSender<library::Event> {
    let (tx, rx) = unbounded_channel();
    let library = library::Library::new(db, taste, move |out| {
        let _ = engine.send(Event::Library(out));
    });
    tauri::async_runtime::spawn(library.run(rx));
    tx
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn new_device_id() -> String {
    use rand::Rng;
    let abc = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rngs::OsRng;
    let tail: String = (0..19).map(|_| abc[rng.gen_range(0..abc.len())] as char).collect();
    format!("d{tail}")
}

// ── the engine ───────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
struct Device {
    id: String,
    name: String,
    kind: String,
}

/// What was asked of the other device and its report cannot show yet, so the bar does not jump back.
struct Asked {
    reported_at: i64,
    at: i64,
    playing: Option<bool>,
    position_ms: Option<i64>,
    shuffle: Option<bool>,
    volume: Option<i64>,
}

struct Published {
    signature: String,
    at: i64,
    state: NowState,
}

struct Engine<H: Host> {
    host: std::sync::Arc<H>,
    tx: UnboundedSender<Event>,
    library: UnboundedSender<library::Event>,
    library_status: Value,
    /// Tells the rest of the app whether another device is in charge, with the UI's picture.
    mirror: Box<dyn Fn(bool, Value) + Send + Sync>,
    config: Config,
    paired_by: Option<&'static str>,
    link: u64,
    link_task: Option<tokio::task::JoinHandle<()>>,
    out: Option<UnboundedSender<Message>>,
    /// Said hello and been answered.
    connected: bool,
    link_lost_at: i64,
    devices: Vec<Device>,
    nows: HashMap<String, NowState>,
    server_offset: i64,
    remote: Option<NowState>,
    asked: Option<Asked>,
    last_control_at: i64,
    last_order_here_at: i64,
    last_local_playing_at: i64,
    was_local_playing: bool,
    /// Until when this computer counts as playing although its stream is still being resolved.
    taking_until: i64,
    published: Option<Published>,
    pending_take: Option<(u64, String)>,
    take_seq: u64,
    gave_away: Option<(String, i64)>,
    chunks: now::Chunks,
    pending_queue: Option<(u64, String)>,
    poked: bool,
    last_status: Value,
}

/// Nothing has happened yet: far enough back that every «since» reads as long ago.
const NEVER: i64 = i64::MIN / 4;

impl<H: Host> Engine<H> {
    fn new(
        host: std::sync::Arc<H>,
        tx: UnboundedSender<Event>,
        library: UnboundedSender<library::Event>,
        mirror: impl Fn(bool, Value) + Send + Sync + 'static,
    ) -> Self {
        Self {
            host,
            tx,
            library,
            library_status: Value::Null,
            mirror: Box::new(mirror),
            config: Config::default(),
            paired_by: None,
            link: 0,
            link_task: None,
            out: None,
            connected: false,
            link_lost_at: NEVER,
            devices: Vec::new(),
            nows: HashMap::new(),
            server_offset: 0,
            remote: None,
            asked: None,
            last_control_at: NEVER,
            last_order_here_at: NEVER,
            last_local_playing_at: NEVER,
            was_local_playing: false,
            taking_until: NEVER,
            published: None,
            pending_take: None,
            take_seq: 0,
            gave_away: None,
            chunks: now::Chunks::default(),
            pending_queue: None,
            poked: false,
            last_status: Value::Null,
        }
    }

    async fn run(mut self, mut rx: UnboundedReceiver<Event>) {
        self.later(TICK, Event::Tick);
        while let Some(ev) = rx.recv().await {
            self.handle(ev).await;
            self.publish_status();
        }
        if let Some(t) = self.link_task.take() {
            t.abort();
        }
    }

    fn later(&self, after: Duration, ev: Event) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            let _ = tx.send(ev);
        });
    }

    fn tell_library(&self, ev: library::Event) {
        let _ = self.library.send(ev);
    }

    fn server_now(&self) -> i64 {
        now_ms() + self.server_offset
    }

    fn send(&self, body: Value) -> bool {
        self.connected
            && self.out.as_ref().is_some_and(|o| o.send(Message::text(body.to_string())).is_ok())
    }

    fn send_order(&self, to: &str, cmd: &str, args: Value) -> bool {
        self.send(json!({ "t": "cmd", "to": to, "cmd": cmd, "args": args }))
    }

    async fn handle(&mut self, ev: Event) {
        match ev {
            Event::Refresh => self.reconfigure(),
            Event::LibraryChanged => self.tell_library(library::Event::Changed),
            Event::ShuffleHeard(change) => self.tell_library(library::Event::Heard(change)),
            Event::ResolveHeld { apply } => {
                self.tell_library(library::Event::Resolve { apply });
            }
            Event::Library(library::Out::Send(m)) => {
                self.send(m);
            }
            Event::Library(library::Out::Status(s)) => self.library_status = s,
            Event::Library(library::Out::Applied) => self.host.library_applied(),
            Event::Library(library::Out::ShuffleMoved) => self.host.shuffle_moved(),
            Event::Poke => {
                if self.connected && !std::mem::replace(&mut self.poked, true) {
                    self.later(POKE_SETTLE, Event::Report);
                }
            }
            Event::Tick => {
                self.later(TICK, Event::Tick);
                self.settle(false).await;
            }
            Event::Report => {
                let owed = !std::mem::take(&mut self.poked);
                self.settle(owed).await;
            }
            Event::Opened { link, out } if link == self.link => {
                let _ = out.send(Message::text(
                    json!({
                        "t": "hello",
                        "device": {
                            "id": self.config.device_id,
                            "name": self.config.name,
                            "kind": "pc",
                        },
                    })
                    .to_string(),
                ));
                self.out = Some(out);
            }
            Event::Closed { link, replaced } if link == self.link => {
                if self.connected {
                    self.link_lost_at = now_ms();
                }
                self.connected = false;
                self.tell_library(library::Event::Disconnected);
                self.out = None;
                self.devices.clear();
                if replaced {
                    // Another machine said hello with this id: a copied profile. Taking turns in
                    // the room would never end, so this one becomes a device of its own.
                    tracing::info!(
                        "device sync: this device id is in use elsewhere, making a new one"
                    );
                    self.config.device_id = new_device_id();
                    self.host.save_device_id(&self.config.device_id);
                }
            }
            Event::Message { link, body } if link == self.link => self.message(body).await,
            Event::Opened { .. } | Event::Closed { .. } | Event::Message { .. } => {}
            Event::Order(order) => self.control(order),
            Event::TakeFrom(device) => self.take_from(device),
            Event::TakeUnanswered(seq) => self.take_unanswered(seq),
            Event::SendTo(device) => self.send_to(device).await,
            Event::AnswerDue { device, reported_at } => {
                if let Some(r) = self.remote.as_ref().filter(|r| r.device_id == device) {
                    if r.at_ms <= reported_at {
                        self.asked = None;
                        self.host.notice(Notice::NoAnswer { device: r.device_name.clone() });
                    }
                }
            }
            Event::QueueUnconfirmed(seq) => {
                if self.pending_queue.as_ref().is_some_and(|(s, _)| *s == seq) {
                    let device = self.pending_queue.take().map(|(_, d)| d).unwrap_or_default();
                    self.host.notice(Notice::QueueNotSent { device });
                }
            }
        }
    }

    // ── the link ─────────────────────────────────────────────────────────────────────────────────

    fn reconfigure(&mut self) {
        let mut config = self.host.config();
        if config.device_id.is_empty() {
            config.device_id = new_device_id();
            self.host.save_device_id(&config.device_id);
        }
        if config == self.config && self.link_task.is_some() {
            return;
        }
        self.config = config;
        if let Some(t) = self.link_task.take() {
            t.abort();
        }
        self.link += 1;
        self.connected = false;
        self.out = None;
        self.devices.clear();
        self.nows.clear();
        self.remote = None;
        self.asked = None;
        self.published = None;
        self.tell_library(library::Event::Disconnected);
        let room = self.config.room().filter(|_| self.config.library).map(|(room, _)| room);
        self.tell_library(library::Event::Room(room));
        let url = self.config.url();
        self.paired_by = url.as_ref().map(|(_, by)| *by);
        if let Some((url, by)) = url {
            tracing::info!(by, "device sync: paired, connecting");
            self.link_task =
                Some(tokio::spawn(keep_linked(self.host.clone(), self.tx.clone(), self.link, url)));
        }
    }

    async fn message(&mut self, m: Value) {
        match m["t"].as_str().unwrap_or_default() {
            "hello_ok" => {
                if let Some(t) = m["serverTime"].as_i64() {
                    self.server_offset = t - now_ms();
                }
                self.connected = true;
                self.tell_library(library::Event::Connected {
                    lib: m["lib"].as_i64().unwrap_or(0),
                    clock: self.server_offset,
                });
                self.set_devices(&m["devices"]);
                self.nows.clear();
                let listed =
                    m["nows"].as_array().cloned().unwrap_or_else(|| vec![m["now"].clone()]);
                for state in &listed {
                    self.heard(state);
                }
                tracing::info!(devices = self.devices.len(), "device sync: connected");
                self.published = None;
                self.settle(true).await;
            }
            "lib_state" | "lib_ops" | "lib_ack" | "shuffle" | "shuffle_full" => {
                self.tell_library(library::Event::Message(m))
            }
            "devices" => self.set_devices(&m["devices"]),
            "now" => {
                self.heard(&m["state"]);
                self.evaluate().await;
            }
            "cmd" => {
                let from = m["from"].as_str().unwrap_or_default().to_owned();
                let cmd = m["cmd"].as_str().unwrap_or_default().to_owned();
                self.ordered(from, &cmd, &m["args"]).await;
            }
            "cmd_fail" => {
                // A long queue order is refused once per chunk: one notice.
                if m["cmd"] == "queue" && self.pending_queue.take().is_none() {
                    return;
                }
                self.host.notice(Notice::NotConnected);
            }
            _ => {}
        }
    }

    fn set_devices(&mut self, list: &Value) {
        let text = |d: &Value, k: &str| d[k].as_str().unwrap_or_default().to_owned();
        self.devices = list
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["id"].is_string())
            .map(|d| Device { id: text(d, "id"), name: text(d, "name"), kind: text(d, "kind") })
            .collect();
    }

    fn heard(&mut self, state: &Value) {
        let Some(state) = NowState::parse(state, self.server_now()) else { return };
        let newer = self.nows.get(&state.device_id).map_or(true, |old| state.at_ms >= old.at_ms);
        if newer {
            self.nows.insert(state.device_id.clone(), state);
        }
    }

    // ── who is in charge ─────────────────────────────────────────────────────────────────────────

    /// Look at the player again: who is shown, and what the others have to be told.
    async fn settle(&mut self, force: bool) {
        self.evaluate().await;
        if self.connected {
            self.report(force).await;
        }
    }

    async fn evaluate(&mut self) {
        let now = now_ms();
        let sounding = self.host.now(0, 0).await.is_some_and(|s| s.playing);
        if sounding {
            self.taking_until = NEVER;
        }
        let local_playing = sounding || now < self.taking_until;
        if local_playing {
            self.last_local_playing_at = now;
        }
        let was_playing = std::mem::replace(&mut self.was_local_playing, local_playing);
        let started = local_playing && !was_playing;
        // Through a short drop of the link the other device stays on screen: clearing it would show
        // this computer's own old song for a second, as if the control had been lost.
        let connected = self.connected
            || (self.remote.is_some() && now - self.link_lost_at < LINK_DROP_HOLD_MS);
        let s = Situation {
            handoff: self.config.handoff,
            connected,
            local_playing,
            active: self.remote.is_some(),
            since_control_ms: now - self.last_control_at,
            since_local_played_ms: now - self.last_local_playing_at,
            server_now: self.server_now(),
        };
        let me = &self.config.device_id;
        let pick = now::pick_remote(self.nows.values(), me, s.server_now).cloned();
        if started {
            // Spent by the start it explains, so a later automatic one cannot reuse it.
            let user = USER_START.swap(0, Ordering::Relaxed);
            let since_user = now - user;
            // An order from another device explains a start only when the user did not press play
            // after it.
            let since_order =
                now - if user > self.last_order_here_at { NEVER } else { self.last_order_here_at };
            if let Some(r) = pick.as_ref() {
                if now::should_pause_other(r, me, s, since_order, since_user) {
                    self.send_order(&r.device_id, "pause", json!({}));
                }
            }
        }
        self.remote = pick.filter(|r| now::should_show(r, me, s));
        if self.remote.is_none() {
            self.asked = None;
        }
    }

    /// Tell the room what plays here, if it is news.
    async fn report(&mut self, force: bool) {
        // Showing another device's music is not playing it.
        if self.remote.is_some() {
            return;
        }
        let Some(mut state) = self.host.now(now::WINDOW_AHEAD, now::NOW_ITEMS_CHARS).await else {
            return;
        };
        let now = now_ms();
        state.at_ms = self.server_now();
        let signature = state.signature();
        let news = match &self.published {
            // A queue restored at launch says nothing until it plays.
            None if !state.playing && self.last_local_playing_at == NEVER => return,
            None => true,
            Some(p) => {
                force
                    || p.signature != signature
                    || (p.state.duration_ms <= 0 && state.duration_ms > 0)
                    || (state.playing && now - p.at >= HEARTBEAT_MS)
                    || now::jumped(
                        p.state.position_ms,
                        p.at,
                        p.state.playing,
                        state.position_ms,
                        now,
                    )
            }
        };
        if news && self.send(json!({ "t": "now", "state": state.to_wire() })) {
            self.published = Some(Published { signature, at: now, state });
        }
    }

    // ── controlling another device ───────────────────────────────────────────────────────────────

    fn control(&mut self, order: Order) {
        let Some(r) = self.remote.clone() else {
            // The remote left between the click and here: the order is this computer's.
            let host = self.host.clone();
            tokio::spawn(async move { host.run(order).await });
            return;
        };
        let now = now_ms();
        self.last_control_at = now;
        let shown = self.shown(&r);
        let mut asked = Asked {
            reported_at: r.at_ms,
            at: now,
            playing: Some(shown.playing),
            position_ms: Some(shown.position_ms),
            shuffle: shown.shuffle,
            volume: shown.volume,
        };
        let to = r.device_id.clone();
        let mut watched = false;
        let sent = match order {
            Order::Play | Order::Pause | Order::Toggle => {
                let play = match order {
                    Order::Play => true,
                    Order::Pause => false,
                    _ => !shown.playing,
                };
                asked.playing = Some(play);
                watched = true;
                self.send_order(&to, if play { "play" } else { "pause" }, json!({}))
            }
            Order::Next | Order::Prev => {
                watched = true;
                let cmd = if order == Order::Next { "next" } else { "prev" };
                self.send_order(&to, cmd, json!({}))
            }
            Order::Seek { ms } | Order::SeekBy { ms } => {
                let from =
                    if matches!(order, Order::SeekBy { .. }) { shown.position_ms } else { 0 };
                let ms = (from + ms).max(0);
                asked.position_ms = Some(ms);
                self.send_order(&to, "seek", json!({ "positionMs": ms }))
            }
            Order::Shuffle { on } => {
                let on = on.unwrap_or(!shown.shuffle.unwrap_or(false));
                asked.shuffle = Some(on);
                self.send_order(&to, "shuffle", json!({ "on": on }))
            }
            Order::Volume { level } | Order::VolumeBy { delta: level } => {
                let by = matches!(order, Order::VolumeBy { .. });
                let from = if by { shown.volume.unwrap_or(1_000) } else { 0 };
                let level = (from + level).clamp(0, 1_000);
                asked.volume = Some(level);
                self.send_order(&to, "volume", json!({ "level": level }))
            }
            Order::PlayItem { id } => {
                asked.playing = Some(true);
                watched = true;
                self.send_order(&to, "playitem", json!({ "trackId": id }))
            }
            Order::Like { id } => self.send_order(&to, "like", json!({ "trackId": id })),
            Order::Dislike { id } => self.send_order(&to, "dislike", json!({ "trackId": id })),
            Order::Queue { items, next } => self.queue_on(&r, items, next),
            Order::Start { items, index, position_ms, context_id, more } => {
                let items: Vec<NowItem> = items.into_iter().map(NowItem::trimmed).collect();
                let (items, index, cut) =
                    now::window(&items, index, now::TAKE_AHEAD, now::TAKE_ITEMS_CHARS);
                let state = NowState {
                    items,
                    index,
                    position_ms,
                    playing: true,
                    context_id,
                    more: more || cut,
                    at_ms: self.server_now(),
                    ..NowState::default()
                };
                asked.playing = Some(true);
                asked.position_ms = Some(position_ms);
                watched = true;
                self.send_order(&to, "take", json!({ "state": state.to_wire() }))
            }
        };
        if !sent {
            self.host.notice(Notice::NoLink);
            return;
        }
        if watched {
            let wait = Duration::from_millis(now::ANSWER_WAIT_MS as u64);
            self.later(wait, Event::AnswerDue { device: to, reported_at: r.at_ms });
        }
        self.asked = Some(asked);
    }

    /// Songs for the other device's queue. In chunks: the room refuses a message over its limit.
    fn queue_on(&mut self, r: &NowState, items: Vec<NowItem>, next: bool) -> bool {
        let items: Vec<NowItem> = items.into_iter().map(NowItem::trimmed).collect();
        let order = now_ms().to_string();
        let of = items.len().div_ceil(QUEUE_CHUNK);
        self.take_seq += 1;
        for (i, chunk) in items.chunks(QUEUE_CHUNK).enumerate() {
            let args = json!({ "items": chunk, "next": next, "q": order, "i": i, "of": of });
            if !self.send_order(&r.device_id, "queue", args) {
                return false;
            }
        }
        self.pending_queue = Some((self.take_seq, r.device_name.clone()));
        let wait = Duration::from_millis(now::ANSWER_WAIT_MS as u64);
        self.later(wait, Event::QueueUnconfirmed(self.take_seq));
        true
    }

    /// «Continuar aquí».
    fn take_from(&mut self, device: String) {
        if !self.send_order(&device, "handoff", json!({ "to": self.config.device_id })) {
            self.host.notice(Notice::NoLink);
            return;
        }
        self.last_control_at = NEVER;
        self.take_seq += 1;
        self.pending_take = Some((self.take_seq, device));
        self.later(TAKE_FALLBACK, Event::TakeUnanswered(self.take_seq));
    }

    /// It never answered (asleep, or killed): carry on from the last thing it said, unless that is
    /// too old to be what it plays now.
    fn take_unanswered(&mut self, seq: u64) {
        let Some((_, device)) = self.pending_take.take_if(|(s, _)| *s == seq) else { return };
        let server_now = self.server_now();
        let last = self
            .nows
            .get(&device)
            .filter(|s| !s.playing || server_now - s.at_ms <= now::FRESH_MS)
            .cloned();
        match last {
            Some(state) => {
                self.play(state);
                self.send_order(&device, "pause", json!({}));
            }
            None => {
                let name = self.devices.iter().find(|d| d.id == device).map(|d| d.name.clone());
                self.host.notice(Notice::NoAnswer { device: name.unwrap_or_default() });
            }
        }
    }

    /// What plays here, whole, for another device to carry on with. Files on this computer's disk
    /// are left out: nothing else can play them. `Err` when the current song is one.
    async fn handover(&self) -> Result<NowState, Notice> {
        let state = self.host.now(now::TAKE_AHEAD, now::TAKE_ITEMS_CHARS).await;
        let mut state = state.ok_or(Notice::NothingPlaying)?;
        let local = |i: &NowItem| !host::travels(&i.id);
        if state.current().map_or(true, local) {
            return Err(Notice::LocalFile);
        }
        let dropped = state.items[..state.index].iter().filter(|i| local(i)).count();
        state.index -= dropped;
        state.items.retain(|i| !local(i));
        state.at_ms = self.server_now();
        Ok(state)
    }

    async fn send_to(&mut self, device: String) {
        let state = match self.handover().await {
            Ok(s) => s,
            Err(n) => return self.host.notice(n),
        };
        let mut wire = state.to_wire();
        wire["playing"] = json!(true);
        if self.send_order(&device, "take", json!({ "state": wire })) {
            self.last_control_at = now_ms();
            self.give_way(device, state.playing);
        } else {
            self.host.notice(Notice::NoLink);
        }
    }

    fn give_way(&mut self, to: String, was_playing: bool) {
        self.gave_away = was_playing.then(|| (to, now_ms()));
        // Paused to make room, not by a listener who wants to stay on this song.
        self.last_local_playing_at = now_ms() - now::LOCAL_PAUSE_GRACE_MS;
        let host = self.host.clone();
        tokio::spawn(async move { host.run(Order::Pause).await });
    }

    fn play(&mut self, state: NowState) {
        self.pending_take = None;
        let position = state.estimated_position(self.server_now());
        self.taking_until = now_ms() + TAKE_SETTLE_MS;
        self.last_order_here_at = now_ms();
        self.last_control_at = NEVER;
        self.remote = None;
        self.asked = None;
        let host = self.host.clone();
        tokio::spawn(async move { host.take(state, position).await });
    }

    // ── being controlled ─────────────────────────────────────────────────────────────────────────

    async fn ordered(&mut self, from: String, cmd: &str, args: &Value) {
        let id = || args["trackId"].as_str().map(str::to_owned);
        let order = match cmd {
            "play" => Some(Order::Play),
            "pause" => Some(Order::Pause),
            "next" => Some(Order::Next),
            "prev" => Some(Order::Prev),
            "seek" => args["positionMs"].as_i64().map(|ms| Order::Seek { ms }),
            "shuffle" => args["on"].as_bool().map(|on| Order::Shuffle { on: Some(on) }),
            "volume" => args["level"].as_i64().map(|level| Order::Volume { level }),
            "playitem" => id().map(|id| Order::PlayItem { id }),
            "like" => id().map(|id| Order::Like { id }),
            "dislike" => id().map(|id| Order::Dislike { id }),
            "queue" => {
                let items = serde_json::from_value(args["items"].clone()).unwrap_or_default();
                let n = |k: &str, or: u64| args[k].as_u64().unwrap_or(or) as usize;
                let order = format!("{from}/{}", args["q"].as_str().unwrap_or_default());
                let whole = self.chunks.offer(order, n("i", 0), n("of", 1), items);
                // Unanswered while this one shows yet another device: the sender is told so.
                let Some(items) = whole.filter(|i| !i.is_empty() && self.remote.is_none()) else {
                    return;
                };
                let next = args["next"].as_bool().unwrap_or(false);
                let count = items.len();
                self.send_order(&from, "queue_ok", json!({ "n": count, "next": next }));
                Some(Order::Queue { items, next })
            }
            "queue_ok" => {
                if self.pending_queue.take().is_some() {
                    let next = args["next"].as_bool().unwrap_or(false);
                    self.host.notice(Notice::QueueSent { next });
                }
                return;
            }
            "handoff" => {
                let to = args["to"].as_str().unwrap_or(&from).to_owned();
                match self.handover().await {
                    Ok(state) if self.config.handoff => {
                        if self.send_order(&to, "take", json!({ "state": state.to_wire() })) {
                            self.give_way(to, state.playing);
                        }
                    }
                    Err(Notice::LocalFile) => {
                        self.send_order(&from, "take_no", json!({}));
                    }
                    _ => {}
                }
                return;
            }
            "take" => {
                if !self.config.handoff && self.pending_take.is_none() {
                    self.send_order(&from, "take_no", json!({}));
                    return;
                }
                let server_now = self.server_now();
                let state = NowState::parse(&args["state"], server_now);
                // An old or misrouted one must never make this computer start on its own.
                if let Some(s) = state.filter(|s| server_now - s.at_ms <= TAKE_MAX_AGE_MS) {
                    self.play(s);
                    self.later(RESPOND_AFTER_ORDER, Event::Report);
                }
                return;
            }
            "take_no" => {
                let mine = self
                    .gave_away
                    .take()
                    .is_some_and(|(to, at)| to == from && now_ms() - at < GAVE_AWAY_MS);
                self.pending_take = None;
                self.host.notice(Notice::TakeRefused);
                mine.then_some(Order::Play)
            }
            // An order of a newer app that this one does not know changes nothing here.
            _ => None,
        };
        let Some(order) = order else { return };
        tracing::info!(cmd, "device sync: order from another device");
        self.last_order_here_at = now_ms();
        if matches!(order, Order::Play | Order::PlayItem { .. }) {
            // The one that ordered it wants the music here, whatever this one was showing.
            self.taking_until = now_ms() + TAKE_SETTLE_MS;
            self.remote = None;
        }
        if order == Order::Pause {
            self.taking_until = NEVER;
        }
        let (host, tx) = (self.host.clone(), self.tx.clone());
        tokio::spawn(async move {
            host.run(order).await;
            tokio::time::sleep(RESPOND_AFTER_ORDER).await;
            let _ = tx.send(Event::Report);
        });
    }

    // ── what the UI sees ─────────────────────────────────────────────────────────────────────────

    /// `r` with what was just asked of it, until its own report says so.
    fn shown(&self, r: &NowState) -> NowState {
        let mut s = r.clone();
        s.position_ms = r.estimated_position(self.server_now());
        let now = now_ms();
        let open = self
            .asked
            .as_ref()
            .filter(|a| r.at_ms <= a.reported_at && now - a.at < now::ANSWER_WAIT_MS);
        if let Some(a) = open {
            s.playing = a.playing.unwrap_or(s.playing);
            s.shuffle = a.shuffle.or(s.shuffle);
            s.volume = a.volume.or(s.volume);
            if let Some(p) = a.position_ms {
                s.position_ms = p + if s.playing { now - a.at } else { 0 };
                if s.duration_ms > 0 {
                    s.position_ms = s.position_ms.min(s.duration_ms);
                }
            }
        }
        s
    }

    fn publish_status(&mut self) {
        let connection = match (self.paired_by, self.connected) {
            (None, _) => "off",
            (_, true) => "connected",
            (_, false) => "connecting",
        };
        let remote = self.remote.as_ref().map(|r| {
            let s = self.shown(r);
            json!({
                "deviceId": s.device_id,
                "deviceName": s.device_name,
                "items": s.items,
                "index": s.index,
                // Where the song began on this computer's clock: it stays put while it plays, so
                // an unchanged timeline is not news.
                "positionMs": if s.playing { Value::Null } else { json!(s.position_ms) },
                "startedAt": if s.playing { json!(now_ms() - s.position_ms) } else { Value::Null },
                "durationMs": s.duration_ms,
                "playing": s.playing,
                "shuffle": s.shuffle,
                "volume": s.volume,
            })
        });
        let code = code::normalize(&self.config.code);
        let status = json!({
            "connection": connection,
            "pairedBy": self.paired_by,
            "deviceId": self.config.device_id,
            "deviceName": self.config.name,
            "code": code.as_deref().map(code::pretty),
            "qr": code.as_deref().and_then(|c| license::link::qr_path(&code::pair_link(c)))
                .map(|(path, side)| json!({ "path": path, "side": side })),
            "devices": self.devices,
            "library": self.library_status,
            "remote": remote,
        });
        if same_status(&status, &self.last_status) {
            return;
        }
        self.last_status = status.clone();
        (self.mirror)(self.remote.is_some(), status.clone());
        self.host.publish(status);
    }
}

/// The clock reads a few milliseconds apart each time; that is not a change.
fn same_status(a: &Value, b: &Value) -> bool {
    let strip = |v: &Value| {
        let mut v = v.clone();
        let at = v["remote"]["startedAt"].as_i64();
        if v["remote"].is_object() {
            v["remote"]["startedAt"] = Value::Null;
        }
        (v, at)
    };
    let ((a, at_a), (b, at_b)) = (strip(a), strip(b));
    a == b
        && match (at_a, at_b) {
            (Some(x), Some(y)) => (x - y).abs() < 400,
            (x, y) => x == y,
        }
}

/// Hold a socket to the room open for as long as this pairing lasts.
async fn keep_linked<H: Host>(
    host: std::sync::Arc<H>,
    tx: UnboundedSender<Event>,
    link: u64,
    url: String,
) {
    let mut attempt = 0u32;
    loop {
        if let Ok(socket) = host.connect(url.clone()).await {
            let started = std::time::Instant::now();
            let replaced = pump(socket, &tx, link).await;
            if tx.send(Event::Closed { link, replaced }).is_err() {
                return;
            }
            // A room that lets us in and drops us at once is still a failure.
            if started.elapsed() > Duration::from_secs(10) || replaced {
                attempt = 0;
            }
        }
        attempt = (attempt + 1).min(5);
        tokio::time::sleep(Duration::from_secs((1u64 << attempt).min(30))).await;
    }
}

/// One connection, until it dies. True when the room gave this device's place to another machine.
async fn pump(socket: Socket, tx: &UnboundedSender<Event>, link: u64) -> bool {
    let (mut sink, mut stream) = socket.split();
    let (out, mut outgoing) = unbounded_channel::<Message>();
    let _ = tx.send(Event::Opened { link, out });
    let mut ping = tokio::time::interval(PING);
    ping.tick().await;
    let mut heard = tokio::time::Instant::now();
    loop {
        tokio::select! {
            msg = outgoing.recv() => {
                let Some(m) = msg else { return false };
                if sink.send(m).await.is_err() {
                    return false;
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > LINK_DEAD
                    || sink.send(Message::text(r#"{"t":"ping"}"#)).await.is_err()
                {
                    return false;
                }
            }
            msg = stream.next() => {
                heard = tokio::time::Instant::now();
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(body) = serde_json::from_str(text.as_str()) {
                            let _ = tx.send(Event::Message { link, body });
                        }
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let _ = sink.close().await;
                        return frame.is_some_and(|f| f.reason.as_str() == "replaced");
                    }
                    Some(Ok(_)) => {}
                    _ => return false,
                }
            }
        }
    }
}
