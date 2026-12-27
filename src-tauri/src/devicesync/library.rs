//! The library kept equal between the user's devices, through the room and not through a YouTube
//! account: the port of Android's `LibrarySync.kt` and `LibrarySyncAdapter.kt`.
//!
//! The ledger (SQLite) remembers what this computer last agreed on. A change here shows up as a
//! difference between the library and the ledger, and goes out as registers; the room announces
//! what the others changed and this computer pulls it. The same two steps run on every connection,
//! so nothing is lost while it was off.
//!
//! A change is dated when it is seen being made, connected or not, so it competes fairly with what
//! the others did meanwhile. A difference that was already there when this started watching has no
//! date: the room decides first, and only what is still different goes out.
//!
//! What arrives here is never sent on to a YouTube account. The log carries counts only.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use aura_reco::dislikes::Kind;
use innertube::SongItem;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use super::registers::{self as reg, Facts, Key, Ledger, PlaylistIds, Reg, Row, SongMeta, Targets};
use super::{host, now_ms};
use crate::db::Db;
use crate::taste;

mod shuffle;

const BATCH: usize = 200;
/// The oldest server that keeps a library.
const MIN_SERVER_LIB: i64 = 2;
/// How many of the latest listens are offered; older ones went out when they were new.
const LISTENS: i64 = 300;
const SETTLE: Duration = Duration::from_millis(800);
const PULL_TIMEOUT: Duration = Duration::from_secs(12);
/// The server's clock minus this computer's, for changes made before the first connection.
const CLOCK: &str = "device_sync_clock";

pub enum Event {
    /// The room this computer is paired with, or `None` for none or with the library switched off.
    Room(Option<String>),
    Connected {
        lib: i64,
        clock: i64,
    },
    Disconnected,
    Message(Value),
    /// Something in the library may have changed here.
    Changed,
    /// A song counted as heard in a shuffled list here.
    Heard(Value),
    /// The user's answer to the removals held back.
    Resolve {
        apply: bool,
    },
}

/// Where a like or a dislike from another device goes. Each call has written it by the time it
/// returns: the library is read again right after, and must not look changed.
pub trait Taste: Send + Sync {
    fn like(&self, song: SongItem, at_ms: i64, on: bool);
    fn dislike(&self, kind: Kind, id: &str, on: bool);
    fn follow(&self, channel: &str, name: &str, on: bool);
    fn album(&self, id: &str, title: &str, cover: &str, on: bool);
}

/// What the sync tells the engine.
pub enum Out {
    Send(Value),
    Status(Value),
    /// Another device changed what this one shows.
    Applied,
    /// Another device moved the shuffle of a list on.
    ShuffleMoved,
}

pub struct Library {
    db: Arc<Db>,
    taste: Arc<dyn Taste>,
    out: Box<dyn Fn(Out) + Send + Sync>,
    room: Option<String>,
    ledger: Ledger,
    since: i64,
    connected: bool,
    caught_up: bool,
    pulling: bool,
    pull_again: bool,
    clock: i64,
    /// Differences that were already here when this started watching (see the module's comment).
    unseen: HashSet<String>,
    in_flight: VecDeque<Vec<Reg>>,
    /// Turned down by a full room: offered again on the next connection.
    refused: HashSet<String>,
    state: &'static str,
    synced_at: i64,
    /// The room was asked for its shuffle memory and has not answered.
    shuffle_asked: bool,
}

impl Library {
    pub fn new(
        db: Arc<Db>,
        taste: Arc<dyn Taste>,
        out: impl Fn(Out) + Send + Sync + 'static,
    ) -> Self {
        let clock = db.get_setting(CLOCK).and_then(|s| s.parse().ok()).unwrap_or(0);
        Self {
            db,
            taste,
            out: Box::new(out),
            room: None,
            ledger: Ledger::new(),
            since: 0,
            connected: false,
            caught_up: false,
            pulling: false,
            pull_again: false,
            clock,
            unseen: HashSet::new(),
            in_flight: VecDeque::new(),
            refused: HashSet::new(),
            state: "off",
            synced_at: 0,
            shuffle_asked: false,
        }
    }

    pub async fn run(mut self, mut rx: UnboundedReceiver<Event>) {
        let far = Duration::from_secs(365 * 24 * 3600);
        let (diff, answer) = (tokio::time::sleep(far), tokio::time::sleep(far));
        tokio::pin!(diff, answer);
        loop {
            tokio::select! {
                ev = rx.recv() => {
                    let Some(ev) = ev else { return };
                    if matches!(ev, Event::Changed) {
                        diff.as_mut().reset(tokio::time::Instant::now() + SETTLE);
                        continue;
                    }
                    let was_pulling = self.pulling;
                    if let Err(e) = self.handle(ev) {
                        tracing::warn!(error = %e, "library sync: could not read or write");
                        self.state = "failed";
                    }
                    if self.pulling && !was_pulling {
                        answer.as_mut().reset(tokio::time::Instant::now() + PULL_TIMEOUT);
                    }
                }
                () = &mut diff => {
                    diff.as_mut().reset(tokio::time::Instant::now() + far);
                    if let Err(e) = self.look() {
                        tracing::warn!(error = %e, "library sync: could not read or write");
                    }
                }
                () = &mut answer => {
                    answer.as_mut().reset(tokio::time::Instant::now() + far);
                    // A lost answer must not block every later pull.
                    if std::mem::take(&mut self.pulling) && !self.caught_up {
                        self.state = "failed";
                    }
                }
            }
            self.publish();
        }
    }

    fn now(&self) -> i64 {
        now_ms() + self.clock
    }

    fn publish(&self) {
        let items = || self.ledger.values().filter(|r| reg::is_item(&r.key));
        (self.out)(Out::Status(json!({
            "state": self.state,
            "known": items().filter(|r| r.value != reg::OFF && !r.parked).count(),
            "pending": self.ledger.values().filter(|r| r.pending).count(),
            "held": items().filter(|r| r.held()).count(),
            "at": self.synced_at,
        })));
    }

    pub(super) fn handle(&mut self, ev: Event) -> rusqlite::Result<()> {
        match ev {
            Event::Room(room) => self.enter(room)?,
            Event::Connected { lib, clock } => {
                self.clock = clock;
                self.db.set_setting(CLOCK, &clock.to_string());
                self.connected = true;
                self.caught_up = false;
                self.pulling = false;
                self.in_flight.clear();
                self.refused.clear();
                if self.room.is_some() {
                    self.ask_shuffle();
                    if lib < MIN_SERVER_LIB {
                        self.state = "outdated";
                    } else {
                        self.pull();
                    }
                }
            }
            Event::Disconnected => {
                self.connected = false;
                self.caught_up = false;
                self.pulling = false;
                if self.room.is_some() {
                    self.state = "waiting";
                }
            }
            Event::Message(m) if self.room.is_some() && self.connected => {
                match m["t"].as_str().unwrap_or_default() {
                    "lib_state" => self.state_page(&m)?,
                    "lib_ops" => self.pull(),
                    "lib_ack" => self.ack(&m)?,
                    "shuffle" | "shuffle_full" => self.shuffle_message(&m)?,
                    _ => {}
                }
            }
            Event::Message(_) => {}
            Event::Changed => self.look()?,
            Event::Heard(change) => self.shuffle_heard(&change),
            Event::Resolve { apply } => self.resolve(apply)?,
        }
        Ok(())
    }

    fn enter(&mut self, room: Option<String>) -> rusqlite::Result<()> {
        if room == self.room {
            return Ok(());
        }
        self.caught_up = false;
        self.pulling = false;
        self.in_flight.clear();
        self.unseen.clear();
        self.ledger.clear();
        self.state = if room.is_some() { "waiting" } else { "off" };
        self.room = room;
        let Some(room) = &self.room else { return Ok(()) };
        (self.ledger, self.since) = self.db.sync_ledger(room)?;
        let current = self.read()?;
        self.unseen =
            reg::local_ops(&current, &self.ledger, 0).into_iter().map(|r| r.key).collect();
        if self.connected {
            self.ask_shuffle();
            self.pull();
        }
        Ok(())
    }

    fn read(&self) -> rusqlite::Result<Facts> {
        read_library(&self.db, &PlaylistIds::of(&self.ledger, []), &self.ledger)
    }

    fn store(&mut self, regs: Vec<Reg>) -> rusqlite::Result<()> {
        if let (Some(room), false) = (&self.room, regs.is_empty()) {
            self.db.sync_ledger_write(room, &regs, self.since)?;
        }
        self.ledger.extend(regs.into_iter().map(|r| (r.key.clone(), r)));
        Ok(())
    }

    /// Something changed here: date it now, and send it if the room is up to date.
    fn look(&mut self) -> rusqlite::Result<()> {
        if self.room.is_none() {
            return Ok(());
        }
        if self.caught_up {
            return self.push();
        }
        let current = self.read()?;
        let ops: Vec<Reg> = reg::local_ops(&current, &self.ledger, self.now())
            .into_iter()
            // A song's first position waits for the room: two devices that numbered the same list
            // on their own could mix their orders.
            .filter(|r| !reg::is_order(&r.key) || self.ledger.contains_key(&r.key))
            .filter(|r| !self.unseen.contains(&r.key))
            .collect();
        self.store(ops)
    }

    // ── from the room ────────────────────────────────────────────────────────────────────────────

    /// One at a time: a big push elsewhere is announced once per batch.
    fn pull(&mut self) {
        if std::mem::replace(&mut self.pulling, true) {
            self.pull_again = true;
            return;
        }
        self.pull_again = false;
        self.state = "syncing";
        (self.out)(Out::Send(json!({ "t": "lib_pull", "since": self.since })));
    }

    fn state_page(&mut self, m: &Value) -> rusqlite::Result<()> {
        if m["reset"] == true {
            // The room was emptied: everything known here is news to it.
            self.since = 0;
            self.in_flight.clear();
            let all = self.ledger.values().filter(|r| !r.held()).cloned();
            let all = all.map(|r| Reg { pending: true, ..r }).collect();
            self.store(all)?;
        }
        let incoming = m["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| Some(Reg::new(i[0].as_str()?, i[1].as_i64()?, i[2].as_str()?)));
        let mut accepted = reg::accepted_from(&self.ledger, incoming.collect());
        let before = PlaylistIds::of(&self.ledger, []);
        let mut after = PlaylistIds::of(&self.ledger, &accepted);
        let removal = |r: &Reg, after: &PlaylistIds| {
            r.value == reg::OFF
                && reg::is_item(&r.key)
                && match reg::parse(&r.key) {
                    Some(Key::Playlist(k) | Key::Member { list: k, .. }) => !after.renamed(&k),
                    k => k.is_some(),
                }
        };
        let removals = accepted.iter().filter(|r| removal(r, &after)).count();
        let known =
            self.ledger.values().filter(|r| r.value != reg::OFF && reg::is_item(&r.key)).count();
        let mut held: Vec<Reg> = Vec::new();
        if reg::brake_trips(removals, known) {
            (held, accepted) = accepted.into_iter().partition(|r| removal(r, &after));
        } else if accepted.iter().any(|r| removal(r, &after) && !self.ledger.contains_key(&r.key)) {
            // A removal of something that is here and the room never heard about is the room's
            // memory of another device, not a decision about this copy.
            let current = self.read()?;
            (held, accepted) = accepted.into_iter().partition(|r| {
                removal(r, &after)
                    && !self.ledger.contains_key(&r.key)
                    && current.contains_key(&r.key)
            });
        }
        held.iter_mut().for_each(|r| r.parked = true);
        if !held.is_empty() {
            tracing::warn!(held = held.len(), known, "library sync: removals held");
            after = PlaylistIds::of(&self.ledger, accepted.iter().chain(&held));
        }
        let done = self.apply(&accepted, &before, &after)?;
        let count = accepted.len();
        for r in &mut accepted {
            r.parked = done.contains(&r.key);
        }
        self.since = self.since.max(m["seq"].as_i64().unwrap_or(0));
        accepted.extend(held);
        self.store(accepted)?;
        if let Some(room) = &self.room {
            self.db.sync_ledger_write(room, &[], self.since)?;
        }
        tracing::info!(count, unplaced = done.len(), "library sync: pulled");
        self.pulling = false;
        let more = m["more"] == true;
        if more || self.pull_again {
            self.pull();
            if more {
                return Ok(());
            }
        }
        // What had no place when it arrived may have one now that everything is here.
        let parked: Vec<Reg> =
            self.ledger.values().filter(|r| r.parked && !r.held()).cloned().collect();
        if !parked.is_empty() {
            let ids = PlaylistIds::of(&self.ledger, []);
            let still = self.apply(&parked, &ids, &ids)?;
            let placed = parked.into_iter().filter(|r| !still.contains(&r.key));
            let placed = placed.map(|r| Reg { parked: false, ..r }).collect();
            self.store(placed)?;
        }
        // Taps an older version of this app took from the room without knowing what they were.
        let here = taste::taps(&self.db);
        let missed: Vec<Reg> = self
            .ledger
            .values()
            .filter(|r| reg::is_tap(&r.key) || r.key.starts_with("ag:"))
            .filter(|r| !here.contains_key(&r.key))
            .cloned()
            .collect();
        if !missed.is_empty() {
            // The account has long said what became of those albums: only kept, so as not to be sent.
            let (follows, albums): (Vec<Reg>, Vec<Reg>) =
                missed.into_iter().partition(|r| r.key.starts_with("fo:"));
            for r in &albums {
                taste::remember_tap(&self.db, &r.key, &r.value);
            }
            let ids = PlaylistIds::of(&self.ledger, []);
            self.apply(&follows, &ids, &ids)?;
            self.store(
                follows.into_iter().chain(albums).map(|r| Reg { parked: false, ..r }).collect(),
            )?;
        }
        self.caught_up = true;
        self.unseen.clear();
        self.synced_at = now_ms();
        if !self.pulling {
            self.state = "synced";
        }
        self.push()
    }

    /// Returns the keys that found no place here.
    fn apply(
        &self,
        regs: &[Reg],
        before: &PlaylistIds,
        after: &PlaylistIds,
    ) -> rusqlite::Result<HashSet<String>> {
        let song = |id: &str| {
            let key = format!("sg:{id}");
            let sent = regs.iter().find(|r| r.key == key).or_else(|| self.ledger.get(&key));
            sent.and_then(|r| reg::decode_song(&r.value))
        };
        let (changed, unplaced) = write_library(&self.db, &*self.taste, regs, before, after, song)?;
        if changed {
            (self.out)(Out::Applied);
        }
        Ok(unplaced)
    }

    /// Apply the removals held back, or keep the copies here and give them back to the others.
    fn resolve(&mut self, apply: bool) -> rusqlite::Result<()> {
        let held: Vec<Reg> = self.ledger.values().filter(|r| r.held()).cloned().collect();
        if held.is_empty() {
            return Ok(());
        }
        if apply {
            // As the ledger was when they arrived, so each one reaches the list it names.
            let live: Vec<Reg> = held.iter().map(|r| Reg::new(&*r.key, r.ts, reg::ON)).collect();
            let gone: Vec<Reg> = held.iter().map(|r| Reg::new(&*r.key, r.ts, reg::OFF)).collect();
            let before = PlaylistIds::of(&self.ledger, &live);
            let after = PlaylistIds::of(&self.ledger, &gone);
            self.apply(&gone, &before, &after)?;
        }
        self.store(held.into_iter().map(|r| Reg { parked: false, ..r }).collect())?;
        self.look()
    }

    // ── to the room ──────────────────────────────────────────────────────────────────────────────

    fn push(&mut self) -> rusqlite::Result<()> {
        let current = self.read()?;
        let released: Vec<Reg> = self
            .ledger
            .values()
            .filter(|r| r.parked)
            .filter(|r| {
                let here = current.get(&r.key);
                if r.held() {
                    here.is_none()
                } else {
                    here == Some(&r.value)
                }
            })
            .map(|r| Reg { parked: false, ..r.clone() })
            .collect();
        self.store(released)?;
        let fresh = reg::local_ops(&current, &self.ledger, self.now());
        self.store(fresh)?;
        let sent: HashSet<&String> = self.in_flight.iter().flatten().map(|r| &r.key).collect();
        let mut pending: Vec<Reg> = self
            .ledger
            .values()
            .filter(|r| r.pending && !sent.contains(&r.key) && !self.refused.contains(&r.key))
            .cloned()
            .collect();
        pending.sort_by(|a, b| (reg::rank(&a.key), &a.key).cmp(&(reg::rank(&b.key), &b.key)));
        for batch in pending.chunks(BATCH) {
            let ops: Vec<Value> =
                batch.iter().map(|r| json!([r.key, r.ts, r.value, r.op_id()])).collect();
            (self.out)(Out::Send(json!({ "t": "lib_push", "ops": ops })));
            self.in_flight.push_back(batch.to_vec());
        }
        if !pending.is_empty() {
            tracing::info!(count = pending.len(), "library sync: pushed");
        }
        Ok(())
    }

    fn ack(&mut self, m: &Value) -> rusqlite::Result<()> {
        let Some(batch) = self.in_flight.pop_front() else { return Ok(()) };
        // From version 3 on the room lists what it is done with; an older one settles the batch.
        let done: Option<HashSet<&str>> =
            m["ids"].as_array().map(|ids| ids.iter().filter_map(Value::as_str).collect());
        let mut settled = Vec::new();
        let mut changed_since = false;
        for sent in batch {
            if done.as_ref().is_some_and(|d| !d.contains(sent.op_id().as_str())) {
                self.refused.insert(sent.key);
                continue;
            }
            match self.ledger.get(&sent.key) {
                Some(now) if now.ts == sent.ts && now.value == sent.value => {
                    settled.push(Reg { pending: false, ..now.clone() });
                }
                Some(now) => changed_since |= now.pending,
                None => {}
            }
        }
        self.store(settled)?;
        if !self.refused.is_empty() {
            self.state = "full";
        }
        if changed_since && self.caught_up {
            self.push()?;
        }
        Ok(())
    }
}

// ── the library here ─────────────────────────────────────────────────────────────────────────────

/// The listen's second as the phone names it: the wall clock read as UTC.
const WALL: &str = "CAST(strftime('%s', played_at, 'unixepoch', 'localtime') AS INTEGER)";

const DISLIKES: [(&str, Kind); 6] = [
    ("song", Kind::Song),
    ("artist", Kind::Artist),
    ("album", Kind::Album),
    ("playlist", Kind::Playlist),
    ("softsong", Kind::SoftSong),
    ("softartist", Kind::SoftArtist),
];

/// Everything this computer has, as facts. A song's description is read only when the others have
/// not been told about it.
fn read_library(db: &Db, ids: &PlaylistIds, known: &Ledger) -> rusqlite::Result<Facts> {
    // Before the connection is held: these take it themselves.
    let (likes, disliked, taps) = (db.liked_songs(), taste::dislikes(db), taste::taps(db));
    let mut conn = db.conn();
    let tx = conn.transaction()?;
    let mut facts = Facts::new();
    let describe = |song: &str, json: &str, facts: &mut Facts| {
        let key = format!("sg:{song}");
        if known.contains_key(&key) || facts.contains_key(&key) {
            return;
        }
        if let Ok(s) = serde_json::from_str::<SongItem>(json) {
            let i = host::wire_item(&s).trimmed();
            let meta = SongMeta { title: i.title, artist: i.artist, cover: i.cover };
            facts.insert(key, reg::encode_song(&meta));
        }
    };

    for (json, _) in &likes {
        let Ok(SongItem { video_id: id, .. }) = serde_json::from_str(json) else { continue };
        if host::travels(&id) {
            facts.insert(format!("lk:{id}"), reg::ON.into());
            describe(&id, json, &mut facts);
        }
    }
    for (set, kind) in DISLIKES {
        for id in disliked.set(kind).iter().filter(|id| reg::syncable(id)) {
            facts.insert(format!("dk:{set}:{id}"), reg::ON.into());
        }
    }

    facts.extend(taps);

    // A playlist made here gets the id it will travel under the first time it is looked at.
    name_playlists(&tx)?;
    let lists: Vec<(i64, String, Row)> = tx
        .prepare(
            "SELECT p.id, p.title, s.sync_id, s.browse_id FROM local_playlists p
             JOIN devsync_playlists s ON s.local_id = p.id ORDER BY p.id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, Row { id: r.get(2)?, browse_id: r.get(3)? })))?
        .collect::<Result<_, _>>()?;
    let rows: Vec<Row> = lists.iter().map(|(_, _, r)| r.clone()).collect();
    let sources = ids.sources(&rows);
    let mut songs_of = tx.prepare(
        "SELECT video_id, song_json FROM local_playlist_tracks WHERE playlist_id = ?1
         ORDER BY pos, id",
    )?;
    for (local, title, row) in &lists {
        facts.extend(ids.link_fact(row));
        let Some(key) = sources.get(&row.id).filter(|k| reg::syncable(k)) else { continue };
        facts.insert(format!("pl:{key}"), reg::encode_name(title));
        let songs: Vec<(String, String)> = songs_of
            .query_map([local], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut order = Vec::new();
        for (song, json) in songs.iter().filter(|(s, _)| host::travels(s)) {
            facts.insert(format!("pm:{key}:{song}"), reg::ON.into());
            describe(song, json, &mut facts);
            order.push(song.clone());
        }
        facts.extend(reg::order::facts(key, &order, &ids.order_of(key)));
    }
    drop(songs_of);

    let mut listens = tx.prepare(&format!(
        "SELECT l.video_id, {WALL}, s.song_json FROM listens l
         JOIN listen_songs s ON s.video_id = l.video_id
         ORDER BY l.played_at DESC LIMIT {LISTENS}"
    ))?;
    let mut rows = listens.query([])?;
    while let Some(r) = rows.next()? {
        let (song, second, json): (String, i64, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        if host::travels(&song) {
            facts.insert(format!("hv:{song}:{second}"), reg::ON.into());
            describe(&song, &json, &mut facts);
        }
    }
    drop(rows);
    drop(listens);
    tx.commit()?;
    Ok(facts)
}

/// Writes what other devices changed. Returns whether anything here is different now, and the
/// registers that found no place.
fn write_library(
    db: &Db,
    taste: &dyn Taste,
    regs: &[Reg],
    before: &PlaylistIds,
    after: &PlaylistIds,
    song: impl Fn(&str) -> Option<SongMeta>,
) -> rusqlite::Result<(bool, HashSet<String>)> {
    let mut conn = db.conn();
    let tx = conn.transaction()?;
    let at = crate::db::now_secs();
    let mut changed = 0;
    let mut unplaced = HashSet::new();
    let song_json = |id: &str| {
        let m = song(id)?;
        let item = SongItem {
            video_id: id.to_owned(),
            title: m.title,
            artists: m.artist,
            thumbnail: Some(m.cover).filter(|c| c.starts_with("https://")),
            ..SongItem::default()
        };
        serde_json::to_string(&item).ok()
    };
    // Parents first; removals last, so a song moved between lists is never in none.
    let mut todo: Vec<(&Reg, Key)> =
        regs.iter().filter_map(|r| Some((r, reg::parse(&r.key)?))).collect();
    todo.sort_by_key(|(r, k)| match (r.value.as_str(), k) {
        (reg::OFF, Key::Playlist(_)) => 9,
        (reg::OFF, _) => 8,
        _ => reg::rank(&r.key),
    });

    let mut local: HashMap<String, i64> = HashMap::new();
    let mut rows = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT s.local_id, s.sync_id, s.browse_id FROM devsync_playlists s
             JOIN local_playlists p ON p.id = s.local_id ORDER BY p.id",
        )?;
        let mut all = stmt.query([])?;
        while let Some(r) = all.next()? {
            let row = Row { id: r.get(1)?, browse_id: r.get(2)? };
            local.insert(row.id.clone(), r.get(0)?);
            rows.push(row);
        }
    }
    let mut targets = Targets::new(rows, before, after);
    let mut reorder: Vec<String> = Vec::new();
    let mut tastes: Vec<(&Reg, Option<Kind>, String)> = Vec::new();
    let mut taps: Vec<(&Reg, Key)> = Vec::new();
    let mut linked = false;
    for (r, key) in todo {
        if reg::rank(&r.key) > 1 && !std::mem::replace(&mut linked, true) {
            link_lists(&tx, &targets, &local)?;
        }
        match key {
            Key::Playlist(k) if r.value == reg::OFF => {
                for id in targets.for_removal(&k).iter().filter_map(|id| local.get(id)) {
                    tx.execute("DELETE FROM local_playlist_tracks WHERE playlist_id = ?1", [id])?;
                    changed += tx.execute("DELETE FROM local_playlists WHERE id = ?1", [id])?;
                }
            }
            Key::Playlist(k) => {
                let Some(name) = reg::decode_name(&r.value) else { continue };
                let here = targets.rows_of(&k);
                for id in here.iter().filter_map(|id| local.get(id)) {
                    changed += tx.execute(
                        "UPDATE local_playlists SET title = ?1, updated_at = ?2
                         WHERE id = ?3 AND title <> ?1",
                        params![name, at, id],
                    )?;
                }
                if here.is_empty() && targets.for_addition(&k).is_none() {
                    let own = reg::is_own_playlist(&k);
                    let row = Row {
                        id: if own { k.clone() } else { new_playlist_id() },
                        browse_id: (!own).then(|| k.clone()),
                    };
                    tx.execute(
                        "INSERT INTO local_playlists(title, created_at, updated_at)
                         VALUES(?1, ?2, ?2)",
                        params![name, at],
                    )?;
                    let id = tx.last_insert_rowid();
                    // The name may be left over from a copy of the list that was deleted here.
                    tx.execute(
                        "INSERT OR REPLACE INTO devsync_playlists(local_id, sync_id, browse_id)
                         VALUES(?1, ?2, ?3)",
                        params![id, row.id, row.browse_id],
                    )?;
                    local.insert(row.id.clone(), id);
                    targets.add(row);
                    changed += 1;
                }
            }
            Key::Member { list, song } if r.value == reg::OFF => {
                if after.renamed(&list) {
                    continue;
                }
                for id in targets.for_removal(&list).iter().filter_map(|id| local.get(id)) {
                    changed += tx.execute(
                        "DELETE FROM local_playlist_tracks
                         WHERE playlist_id = ?1 AND video_id = ?2",
                        params![id, song],
                    )?;
                }
            }
            Key::Member { list, song } => {
                let to = targets.for_addition(&list).and_then(|id| local.get(&id).copied());
                let (Some(to), Some(json)) = (to, song_json(&song)) else {
                    unplaced.insert(r.key.clone());
                    continue;
                };
                changed += tx.execute(
                    "INSERT OR IGNORE INTO local_playlist_tracks(playlist_id, video_id, song_json,
                     added_at, pos) VALUES(?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(pos), 0) + 1
                     FROM local_playlist_tracks WHERE playlist_id = ?1))",
                    params![to, song, json, at],
                )?;
                reorder.push(list);
            }
            Key::Order { list, .. } => reorder.push(list),
            Key::Listen { song, second } => {
                let same = format!("video_id = ?1 AND {WALL} = ?2");
                if r.value == reg::OFF {
                    let sql = format!("DELETE FROM listens WHERE {same}");
                    changed += tx.execute(&sql, params![song, second])?;
                    continue;
                }
                let Some(json) = song_json(&song) else {
                    unplaced.insert(r.key.clone());
                    continue;
                };
                tx.execute(
                    "INSERT OR IGNORE INTO listen_songs(video_id, song_json) VALUES(?1, ?2)",
                    params![song, json],
                )?;
                // No seconds: it was not heard here, so the time listened stays true.
                changed += tx.execute(
                    &format!(
                        "INSERT INTO listens(video_id, played_at, secs)
                         SELECT ?1, CAST(strftime('%s', ?2, 'unixepoch', 'utc') AS INTEGER), 0
                         WHERE NOT EXISTS (SELECT 1 FROM listens WHERE {same})"
                    ),
                    params![song, second],
                )?;
            }
            Key::Song(_) | Key::Link(_) => {}
            // After the rest: they are kept by `taste`, which takes the connection itself.
            Key::Like(id) => tastes.push((r, None, id)),
            Key::Dislike { set, id } => {
                tastes.push((r, DISLIKES.iter().find(|(s, _)| *s == set).map(|d| d.1), id));
            }
            Key::Follow(_) | Key::Album(_) | Key::AlbumInfo(_) => taps.push((r, key)),
            Key::Other => {
                if r.value != reg::OFF {
                    unplaced.insert(r.key.clone());
                }
            }
        }
    }
    link_lists(&tx, &targets, &local)?;
    reorder.sort();
    reorder.dedup();
    for key in reorder {
        let positions = after.order_of(&key);
        for id in targets.rows_of(&key).iter().filter_map(|id| local.get(id)) {
            let songs: Vec<String> = tx
                .prepare(
                    "SELECT video_id FROM local_playlist_tracks WHERE playlist_id = ?1
                     ORDER BY pos, id",
                )?
                .query_map([id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let wanted = reg::order::sorted(&songs, &positions);
            if wanted != songs {
                for (pos, song) in wanted.iter().enumerate() {
                    changed += tx.execute(
                        "UPDATE local_playlist_tracks SET pos = ?1
                         WHERE playlist_id = ?2 AND video_id = ?3",
                        params![pos as i64, id, song],
                    )?;
                }
            }
        }
    }
    tx.commit()?;
    drop(conn);
    for (r, key) in taps {
        // First, so that it is not taken for a change made here.
        taste::remember_tap(db, &r.key, &r.value);
        changed += 1;
        match key {
            Key::Follow(channel) => {
                if let Some((name, on)) = reg::decode_follow(&r.value) {
                    taste.follow(&channel, &name, on);
                }
            }
            Key::Album(id) => {
                let about =
                    taste::taps(db).get(&format!("ag:{id}")).and_then(|v| reg::decode_album(v));
                let (title, cover) = about.unwrap_or_default();
                taste.album(&id, &title, &cover, r.value != reg::OFF);
            }
            _ => {}
        }
    }
    for (r, kind, id) in tastes {
        let on = r.value != reg::OFF;
        let json = song_json(&id);
        let item = json.as_deref().and_then(|j| serde_json::from_str::<SongItem>(j).ok());
        changed += 1;
        match (kind, item) {
            (None, None) if on => {
                unplaced.insert(r.key.clone());
            }
            (None, item) => {
                let item = item.unwrap_or(SongItem { video_id: id, ..SongItem::default() });
                taste.like(item, r.ts, on);
            }
            (Some(kind), item) => {
                if let Some(item) = item.filter(|_| on && kind == Kind::Song) {
                    // Never heard here, perhaps: this is all this computer will know of it.
                    let same = taste::same_song(&item.title, item.artist_names().first().copied());
                    let name = taste::HiddenName {
                        title: item.title,
                        subtitle: Some(item.artists).filter(|a| !a.is_empty()),
                        thumbnail: item.thumbnail,
                    };
                    taste::remember_name(db, kind, &id, &name);
                    taste::edit_dislikes(db, |d| d.dislike_song(&id, same));
                }
                taste.dislike(kind, &id, on);
                if kind == Kind::Artist && !on {
                    // Taken back over there: a later undo here must not bring the likes back.
                    taste::forget_drop(db, &id);
                }
            }
        }
    }
    Ok((changed > 0, unplaced))
}

/// A list another device linked to YouTube is linked here too, unless another one already is.
fn link_lists(
    tx: &rusqlite::Transaction,
    targets: &Targets,
    local: &HashMap<String, i64>,
) -> rusqlite::Result<()> {
    for (row, browse) in targets.unlinked() {
        if let Some(id) = local.get(&row) {
            tx.execute(
                "UPDATE devsync_playlists SET browse_id = ?1 WHERE local_id = ?2
                 AND NOT EXISTS (SELECT 1 FROM devsync_playlists WHERE browse_id = ?1)",
                params![browse, id],
            )?;
        }
    }
    Ok(())
}

/// Give each playlist made here the id it travels under, if it has none yet.
fn name_playlists(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let unnamed: Vec<i64> = conn
        .prepare(
            "SELECT id FROM local_playlists
             WHERE id NOT IN (SELECT local_id FROM devsync_playlists)",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in unnamed {
        conn.execute(
            "INSERT INTO devsync_playlists(local_id, sync_id) VALUES(?1, ?2)",
            params![id, new_playlist_id()],
        )?;
    }
    Ok(())
}

/// `LP` + 8 letters, how the app names a playlist of its own.
pub fn new_playlist_id() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let tail: String =
        (0..8).map(|_| rng.sample(rand::distributions::Uniform::new_inclusive('a', 'z'))).collect();
    format!("LP{tail}")
}

pub const SCHEMA: &str = "
    -- The library sync with the user's other devices (devicesync/library.rs). The ledger is what was
    -- last agreed with each room; losing it only means agreeing again.
    CREATE TABLE IF NOT EXISTS devsync_ledger (
        room    TEXT NOT NULL,
        key     TEXT NOT NULL,
        ts      INTEGER NOT NULL,
        value   TEXT NOT NULL,
        pending INTEGER NOT NULL,
        parked  INTEGER NOT NULL,
        PRIMARY KEY (room, key)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS devsync_rooms (
        room  TEXT PRIMARY KEY,
        since INTEGER NOT NULL
    );
    -- The names a playlist on this machine has on the other devices: its own (LP + 8 letters) and
    -- the YouTube playlist it is a copy of, if any.
    CREATE TABLE IF NOT EXISTS devsync_playlists (
        local_id  INTEGER PRIMARY KEY,
        sync_id   TEXT NOT NULL UNIQUE,
        browse_id TEXT
    );
";

impl Db {
    /// What each playlist here is called on the other devices: its own id, and YouTube's if it has
    /// one there.
    pub fn playlist_names(&self) -> rusqlite::Result<HashMap<i64, (String, Option<String>)>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        name_playlists(&tx)?;
        let names = tx
            .prepare("SELECT local_id, sync_id, browse_id FROM devsync_playlists")?
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<Result<_, _>>()?;
        tx.commit()?;
        Ok(names)
    }

    fn sync_ledger(&self, room: &str) -> rusqlite::Result<(Ledger, i64)> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT key, ts, value, pending, parked FROM devsync_ledger WHERE room = ?1",
        )?;
        let ledger = stmt
            .query_map([room], |r| {
                Ok(Reg {
                    key: r.get(0)?,
                    ts: r.get(1)?,
                    value: r.get(2)?,
                    pending: r.get(3)?,
                    parked: r.get(4)?,
                })
            })?
            .map(|r| r.map(|r| (r.key.clone(), r)))
            .collect::<Result<_, _>>()?;
        let since = conn
            .query_row("SELECT since FROM devsync_rooms WHERE room = ?1", [room], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        Ok((ledger, since))
    }

    fn sync_ledger_write(&self, room: &str, regs: &[Reg], since: i64) -> rusqlite::Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO devsync_ledger(room, key, ts, value, pending, parked)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for r in regs {
                stmt.execute(params![room, r.key, r.ts, r.value, r.pending, r.parked])?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO devsync_rooms(room, since) VALUES(?1, ?2)",
            params![room, since],
        )?;
        tx.commit()
    }

    /// The copy kept here of a YouTube playlist the other devices share, if there is one.
    pub fn synced_copy(&self, playlist_id: &str) -> Option<i64> {
        let id = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
        let sql = "SELECT s.local_id FROM devsync_playlists s
             JOIN local_playlists p ON p.id = s.local_id WHERE s.browse_id IN (?1, 'VL' || ?1)";
        self.conn().query_row(sql, [id], |r| r.get(0)).optional().ok().flatten()
    }

    /// The list here that travels under `key`: its own name, or the YouTube playlist it copies.
    fn synced_list(&self, key: &str) -> Option<i64> {
        let sql = "SELECT s.local_id FROM devsync_playlists s
             JOIN local_playlists p ON p.id = s.local_id WHERE s.sync_id = ?1";
        let own = self.conn().query_row(sql, [key], |r| r.get(0)).optional().ok().flatten();
        own.or_else(|| self.synced_copy(key))
    }

    /// The name a list here has on the other devices.
    fn synced_name(&self, local: i64) -> Option<String> {
        let sql = "SELECT COALESCE(browse_id, sync_id) FROM devsync_playlists WHERE local_id = ?1";
        self.conn().query_row(sql, [local], |r| r.get(0)).optional().ok().flatten()
    }

    /// Playlists here that are copies of one the signed-in account already lists.
    pub fn synced_duplicates(&self) -> HashSet<i64> {
        let conn = self.conn();
        let sql = "SELECT local_id FROM devsync_playlists WHERE browse_id IS NOT NULL AND EXISTS
             (SELECT 1 FROM playlist_track t
              WHERE t.playlist_id IN (browse_id, 'VL' || browse_id))";
        let Ok(mut stmt) = conn.prepare(sql) else { return HashSet::new() };
        let rows = stmt.query_map([], |r| r.get(0));
        rows.map(|r| r.flatten().collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// The room's library, as `merge.js` keeps it: a log of the newest change per key.
    #[derive(Default)]
    struct Room {
        items: HashMap<String, (Reg, i64)>,
        seq: i64,
        laps: HashMap<String, (i64, Vec<Value>)>,
    }

    impl Room {
        fn answer(&mut self, m: &Value) -> Value {
            match m["t"].as_str().unwrap() {
                "lib_pull" => {
                    let since = m["since"].as_i64().unwrap();
                    let mut new: Vec<_> =
                        self.items.values().filter(|(_, s)| *s > since).cloned().collect();
                    new.sort_by_key(|(_, s)| *s);
                    let items: Vec<_> =
                        new.iter().map(|(r, _)| json!([r.key, r.ts, r.value])).collect();
                    json!({ "t": "lib_state", "items": items, "seq": self.seq, "more": false })
                }
                "lib_push" => {
                    let mut ids = Vec::new();
                    for op in m["ops"].as_array().unwrap() {
                        let r = Reg::new(
                            op[0].as_str().unwrap(),
                            op[1].as_i64().unwrap(),
                            op[2].as_str().unwrap(),
                        );
                        if reg::accepts(self.items.get(&r.key).map(|(r, _)| r), &r) {
                            self.seq += 1;
                            self.items.insert(r.key.clone(), (r, self.seq));
                        }
                        ids.push(op[3].clone());
                    }
                    json!({ "t": "lib_ack", "ids": ids })
                }
                "shuffle_get" => {
                    let items: Vec<_> = self
                        .laps
                        .iter()
                        .map(|(c, (e, ids))| json!({ "ctx": c, "epoch": e, "ids": ids }))
                        .collect();
                    json!({ "t": "shuffle_full", "items": items })
                }
                "shuffle" => {
                    let ctx = m["ctx"].as_str().unwrap().to_owned();
                    let (epoch, ids) = self.laps.entry(ctx).or_default();
                    let theirs = m["epoch"].as_i64().unwrap();
                    assert!(theirs >= *epoch);
                    if theirs > *epoch {
                        (*epoch, *ids) = (theirs, Vec::new());
                    }
                    ids.extend(m["add"].as_array().unwrap().iter().cloned());
                    json!({ "t": "shuffle_ack" })
                }
                t => panic!("{t}"),
            }
        }
    }

    impl Taste for Db {
        fn like(&self, song: SongItem, at_ms: i64, on: bool) {
            if on {
                taste::like(self, &song, at_ms);
            } else {
                self.set_liked(&song.video_id, None);
            }
        }
        fn dislike(&self, kind: Kind, id: &str, on: bool) {
            taste::edit_dislikes(self, |d| if on { d.add(kind, id) } else { d.remove(kind, id) });
        }
        fn follow(&self, channel: &str, name: &str, on: bool) {
            taste::set_followed_one(self, channel, on.then_some(name));
        }
        fn album(&self, _: &str, _: &str, _: &str, _: bool) {}
    }

    struct Pc {
        db: Arc<Db>,
        lib: Library,
        sent: Arc<Mutex<Vec<Value>>>,
    }

    fn pc() -> Pc {
        let db = Arc::new(Db::open(std::path::Path::new(":memory:")).unwrap());
        let sent = Arc::new(Mutex::new(Vec::new()));
        let to = sent.clone();
        let mut lib = Library::new(db.clone(), db.clone(), move |o| {
            if let Out::Send(m) = o {
                to.lock().unwrap().push(m);
            }
        });
        lib.handle(Event::Room(Some("room".into()))).unwrap();
        Pc { db, lib, sent }
    }

    impl Pc {
        /// Connect if it is not, and talk to the room until nobody has anything to say.
        fn sync(&mut self, room: &mut Room) {
            if self.lib.connected {
                self.lib.handle(Event::Changed).unwrap();
                self.lib.handle(Event::Message(json!({ "t": "lib_ops" }))).unwrap();
            } else {
                self.lib.handle(Event::Connected { lib: 3, clock: 0 }).unwrap();
            }
            loop {
                let out: Vec<_> = self.sent.lock().unwrap().drain(..).collect();
                if out.is_empty() {
                    break;
                }
                for m in out {
                    self.lib.handle(Event::Message(room.answer(&m))).unwrap();
                }
            }
            assert!(self.lib.ledger.values().all(|r| !r.pending), "everything acknowledged");
        }
        fn offline(&mut self) {
            self.lib.handle(Event::Disconnected).unwrap();
        }
        fn changed(&mut self) {
            self.lib.handle(Event::Changed).unwrap();
        }
        fn add(&self, list: i64, songs: &[&str]) {
            let rows: Vec<_> = songs
                .iter()
                .map(|s| {
                    let item = SongItem {
                        video_id: (*s).into(),
                        title: format!("Title {s}"),
                        ..SongItem::default()
                    };
                    ((*s).to_owned(), serde_json::to_string(&item).unwrap())
                })
                .collect();
            self.db.add_local_playlist_tracks(list, &rows, 1).unwrap();
        }
        fn remove(&self, list: i64, song: &str) {
            let row = self.rows(list).into_iter().find(|(_, s)| s.video_id == song).unwrap().0;
            self.db.remove_local_playlist_tracks(list, &[row], 1).unwrap();
        }
        fn rows(&self, list: i64) -> Vec<(i64, SongItem)> {
            let rows = self.db.local_playlist_tracks(list).into_iter();
            rows.map(|(id, json, _)| (id, serde_json::from_str(&json).unwrap())).collect()
        }
        /// `name: a b c` for every list.
        fn lists(&self) -> Vec<String> {
            let mut out: Vec<_> = self
                .db
                .local_playlists()
                .iter()
                .map(|p| {
                    let songs: Vec<_> =
                        self.rows(p.id).into_iter().map(|(_, s)| s.video_id).collect();
                    format!("{}: {}", p.title, songs.join(" "))
                })
                .collect();
            out.sort();
            out
        }
        fn id(&self, name: &str) -> i64 {
            self.db.local_playlists().iter().find(|p| p.title == name).unwrap().id
        }
    }

    #[test]
    fn playlists_travel_whole_and_both_ways() {
        let (mut a, mut b, mut room) = (pc(), pc(), Room::default());
        let l = a.db.create_local_playlist("Viaje", 1).unwrap();
        a.add(l, &["s1", "s2", "s3", "LOCAL:/x.mp3"]);
        a.sync(&mut room);
        b.sync(&mut room);
        assert_eq!(b.lists(), ["Viaje: s1 s2 s3"], "the file on disk stays home");
        assert_eq!(b.rows(b.id("Viaje"))[0].1.title, "Title s1");

        // The other one renames it, moves a song, adds one and drops one.
        let there = b.id("Viaje");
        b.db.edit_local_playlist(there, Some("Carretera"), None, 2).unwrap();
        let rows: Vec<i64> = b.rows(there).iter().map(|r| r.0).collect();
        b.db.order_local_playlist(there, &[rows[2], rows[0], rows[1]], 2).unwrap();
        b.add(there, &["s4"]);
        b.remove(there, "s2");
        b.sync(&mut room);
        a.sync(&mut room);
        assert_eq!(b.lists(), ["Carretera: s3 s1 s4"]);
        assert_eq!(a.lists(), ["Carretera: s3 LOCAL:/x.mp3 s1 s4"]);
        assert_eq!(room.items.keys().filter(|k| k.starts_with("pl:")).count(), 1);

        a.db.delete_local_playlist(l).unwrap();
        a.sync(&mut room);
        b.sync(&mut room);
        assert!(b.lists().is_empty());
    }

    #[test]
    fn a_change_made_offline_keeps_the_moment_it_was_made() {
        let (mut a, mut b, mut room) = (pc(), pc(), Room::default());
        let l = a.db.create_local_playlist("L", 1).unwrap();
        a.add(l, &["s1", "s2"]);
        a.sync(&mut room);
        b.sync(&mut room);
        // Renamed on `a` with no connection, and later on `b`: the later one wins, in any order.
        a.offline();
        a.db.edit_local_playlist(l, Some("Older"), None, 2).unwrap();
        a.changed();
        std::thread::sleep(Duration::from_millis(5));
        b.db.edit_local_playlist(b.id("L"), Some("Newer"), None, 2).unwrap();
        b.sync(&mut room);
        a.sync(&mut room);
        b.sync(&mut room);
        assert_eq!(
            (a.lists(), b.lists()),
            (vec!["Newer: s1 s2".into()], vec!["Newer: s1 s2".into()])
        );
    }

    #[test]
    fn likes_and_dislikes_travel_both_ways() {
        let (mut a, mut b, mut room) = (pc(), pc(), Room::default());
        let song = |id: &str| SongItem {
            video_id: id.into(),
            title: format!("Title {id}"),
            artists: "Someone".into(),
            ..SongItem::default()
        };
        taste::like(&a.db, &song("s1"), 1_000);
        taste::like(&a.db, &song("s2"), 2_000);
        taste::edit_dislikes(&a.db, |d| {
            d.dislike_song("bad", None);
            d.add(Kind::Artist, "UC1");
            d.add(Kind::SoftSong, "meh");
        });
        a.sync(&mut room);
        b.sync(&mut room);
        let likes: Vec<String> =
            taste::likes(&b.db).into_iter().map(|l| l.song.title).collect::<Vec<_>>();
        assert_eq!(likes.len(), 2);
        assert!(likes.contains(&"Title s1".to_owned()));
        let there = taste::dislikes(&b.db);
        assert!(there.songs.contains("bad") && there.artists.contains("UC1"));
        assert!(there.soft_songs.contains("meh"));

        b.db.set_liked("s1", None);
        taste::edit_dislikes(&b.db, |d| d.remove(Kind::Artist, "UC1"));
        b.sync(&mut room);
        a.sync(&mut room);
        assert_eq!(a.db.liked_ids(), HashSet::from(["s2".to_owned()]));
        assert!(!taste::dislikes(&a.db).artists.contains("UC1"));
    }

    #[test]
    fn a_follow_and_a_saved_album_travel_both_ways() {
        let (mut a, mut b, mut room) = (pc(), pc(), Room::default());
        a.sync(&mut room);
        b.sync(&mut room);
        taste::set_followed_one(&a.db, "UCband", Some("Band"));
        taste::note_follow(&a.db, "UCband", "Band", "", true);
        taste::note_album(&a.db, "MPREx", Some(("Record", "", "OLAK5uy_x", 9)));
        a.sync(&mut room);
        b.sync(&mut room);
        assert!(taste::follows(&b.db, "UCband"));
        assert_eq!(taste::followed(&b.db)[0].artist.name, "Band");
        assert_eq!(room.items["ab:MPREx"].0.value, "1");
        assert!(room.items["ag:MPREx"].0.value.contains("\"n\":\"9\""));

        // Read again from an account that has not caught up: nothing is sent, nothing is undone.
        taste::set_followed(&b.db, &[]);
        let seq = room.seq;
        b.sync(&mut room);
        assert_eq!(room.seq, seq);

        taste::set_followed_one(&b.db, "UCband", None);
        taste::note_follow(&b.db, "UCband", "Band", "", false);
        taste::note_album(&b.db, "MPREx", None);
        b.sync(&mut room);
        a.sync(&mut room);
        assert!(!taste::follows(&a.db, "UCband"));
        assert_eq!(room.items["ab:MPREx"].0.value, reg::OFF);
        let seq = room.seq;
        a.sync(&mut room);
        b.sync(&mut room);
        assert_eq!(room.seq, seq, "nothing bounces");

        // The account gave it back behind the ledger's back: taking it off again is still said.
        for pc in [&a, &b] {
            taste::set_followed_one(&pc.db, "UCband", Some("Band"));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
        taste::set_followed_one(&b.db, "UCband", None);
        taste::note_follow(&b.db, "UCband", "Band", "", false);
        b.sync(&mut room);
        a.sync(&mut room);
        assert!(!taste::follows(&a.db, "UCband"));
    }

    #[test]
    fn a_follow_taken_by_an_older_version_is_not_lost_nor_undone() {
        let (mut a, mut room) = (pc(), Room::default());
        room.seq = 1;
        let follow = Reg::new("fo:UCband", 5, reg::encode_follow("Band", "", true, 5));
        room.items.insert(follow.key.clone(), (follow, 1));
        a.sync(&mut room);
        // As that version left it: in the ledger and nowhere else.
        a.db.reco_edit("sync_taps", |rows| rows.clear());
        taste::set_followed_one(&a.db, "UCband", None);
        a.offline();
        a.sync(&mut room);
        assert!(taste::follows(&a.db, "UCband"));
        assert_eq!(room.items["fo:UCband"].0.ts, 5);
    }

    #[test]
    fn a_shuffled_list_goes_on_where_another_device_left_it() {
        let (mut a, mut b, mut room) = (pc(), pc(), Room::default());
        let l = a.db.create_local_playlist("L", 1).unwrap();
        a.add(l, &["s1", "s2", "s3"]);
        a.sync(&mut room);
        b.sync(&mut room);
        let here = format!("PL:LOCALPLAYLIST:{l}");
        let there = format!("PL:LOCALPLAYLIST:{}", b.id("L"));
        let heard = |d: &Pc, ctx: &str| {
            let lap = d.db.shuffle_lap(ctx);
            (lap.epoch, lap.ids)
        };
        // One while connected, one while not.
        let epoch = a.db.shuffle_mark(&here, "s1").unwrap();
        let change = json!({ "ctx": here, "epoch": epoch, "add": ["s1"], "last": "s1" });
        a.lib.handle(Event::Heard(change)).unwrap();
        a.sync(&mut room);
        a.offline();
        a.db.shuffle_mark(&here, "s2").unwrap();
        a.sync(&mut room);
        b.offline();
        b.sync(&mut room);
        assert_eq!(heard(&b, &there), (0, vec!["s1".into(), "s2".into()]));
        assert_eq!(room.laps.len(), 1);

        // The list starts over there, and so it does here.
        b.offline();
        b.db.shuffle_restart(&there).unwrap();
        b.db.shuffle_mark(&there, "s3").unwrap();
        b.sync(&mut room);
        a.offline();
        a.sync(&mut room);
        assert_eq!(heard(&a, &here), (1, vec!["s3".into()]));
    }

    #[test]
    fn a_pile_of_removals_waits_for_the_user() {
        let (mut a, mut b, mut room) = (pc(), pc(), Room::default());
        let l = a.db.create_local_playlist("L", 1).unwrap();
        let songs: Vec<String> = (0..40).map(|i| format!("s{i:02}")).collect();
        a.add(l, &songs.iter().map(String::as_str).collect::<Vec<_>>());
        a.sync(&mut room);
        b.sync(&mut room);
        a.db.delete_local_playlist(l).unwrap();
        a.sync(&mut room);
        b.sync(&mut room);
        assert_eq!(b.rows(b.id("L")).len(), 40, "held, not applied");
        b.sync(&mut room);
        assert!(room.items.values().all(|(r, _)| !r.key.starts_with("pl:") || r.value == reg::OFF));
        // Kept: it goes back to the other device.
        b.lib.handle(Event::Resolve { apply: false }).unwrap();
        b.sync(&mut room);
        a.sync(&mut room);
        assert_eq!(a.rows(a.id("L")).len(), 40);
        // Again, and this time accepted.
        a.db.delete_local_playlist(a.id("L")).unwrap();
        a.sync(&mut room);
        b.sync(&mut room);
        b.lib.handle(Event::Resolve { apply: true }).unwrap();
        assert!(b.lists().is_empty());
        b.sync(&mut room);
    }

    #[test]
    fn a_first_pairing_joins_both_libraries() {
        let (mut a, mut b, mut room) = (pc(), pc(), Room::default());
        let l = a.db.create_local_playlist("A", 1).unwrap();
        a.add(l, &["s1"]);
        let l = b.db.create_local_playlist("B", 1).unwrap();
        b.add(l, &["s2"]);
        a.sync(&mut room);
        b.sync(&mut room);
        a.sync(&mut room);
        assert_eq!(a.lists(), ["A: s1", "B: s2"]);
        assert_eq!(b.lists(), a.lists());
    }

    #[test]
    fn listens_travel_once_and_add_no_time() {
        let (mut a, mut b, mut room) = (pc(), pc(), Room::default());
        let json = serde_json::to_string(&SongItem {
            video_id: "s1".into(),
            title: "One".into(),
            ..SongItem::default()
        });
        a.db.record_listen("s1", &json.unwrap(), 1_700_000_000, 120).unwrap();
        a.sync(&mut room);
        b.sync(&mut room);
        a.sync(&mut room);
        b.sync(&mut room);
        for (d, secs) in [(&a, 120), (&b, 0)] {
            let l = d.db.listening(0, i64::MAX);
            assert_eq!(l.songs.len(), 1);
            let conn = d.db.conn();
            let row: (i64, i64) = conn
                .query_row("SELECT played_at, secs FROM listens", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(row, (1_700_000_000, secs));
        }
    }

    #[test]
    fn what_this_app_cannot_keep_is_left_alone() {
        let (mut a, mut room) = (pc(), Room::default());
        for (k, v) in [("pn:l:A:x", "{\"t\":\"x\"}"), ("pm:PLx:s1", "1")] {
            room.seq += 1;
            room.items.insert(k.into(), (Reg::new(k, 5, v), room.seq));
        }
        a.sync(&mut room);
        a.sync(&mut room);
        assert!(room.items.values().all(|(r, _)| r.ts == 5), "nothing sent back");
        // The list and the song arrive later.
        for (k, v) in [("pl:PLx", "{\"n\":\"Yt\"}"), ("sg:s1", "{\"t\":\"S\"}")] {
            room.seq += 1;
            room.items.insert(k.into(), (Reg::new(k, 6, v), room.seq));
        }
        a.sync(&mut room);
        assert_eq!(a.lists(), ["Yt: s1"]);
        assert_eq!(a.db.synced_copy("VLPLx"), Some(a.id("Yt")));
        assert_eq!(room.items["pl:PLx"].0.ts, 6);
    }
}
