//! Two engines in one room. By default the room is the small one below; with
//! `AURA_SYNC_TEST_SERVER=http://…` they meet in a real sync Worker (`docs/worker/sync` in the
//! Android repo, run under Miniflare or `wrangler dev`), which is what the protocol is checked
//! against.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::net::TcpListener;

use super::*;

/// The Worker's behaviour that matters here: who is in, the last thing each one played, and orders
/// passed on as they are.
async fn fake_room() -> String {
    #[derive(Default)]
    struct Room {
        members: HashMap<String, (Value, UnboundedSender<String>)>,
        nows: HashMap<String, Value>,
        library: Vec<Value>,
    }
    impl Room {
        fn devices(&self) -> Vec<Value> {
            self.members.values().map(|(d, _)| d.clone()).collect()
        }
        fn others(&self, me: &str, body: &Value) {
            for (id, (_, tx)) in &self.members {
                if id != me {
                    let _ = tx.send(body.to_string());
                }
            }
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let room = Arc::new(Mutex::new(Room::default()));
    tokio::spawn(async move {
        while let Ok((io, _)) = listener.accept().await {
            let room = room.clone();
            tokio::spawn(async move {
                let Ok(ws) = tokio_tungstenite::accept_async(io).await else { return };
                let (mut sink, mut stream) = ws.split();
                let (tx, mut rx) = unbounded_channel::<String>();
                tokio::spawn(async move {
                    while let Some(m) = rx.recv().await {
                        let _ = sink.send(Message::text(m)).await;
                    }
                });
                let (mut me, mut name) = (String::new(), Value::Null);
                while let Some(Ok(Message::Text(text))) = stream.next().await {
                    let m: Value = serde_json::from_str(text.as_str()).unwrap();
                    let mut room = room.lock().unwrap();
                    match m["t"].as_str().unwrap() {
                        "hello" => {
                            me = m["device"]["id"].as_str().unwrap().to_owned();
                            name = m["device"]["name"].clone();
                            room.members.insert(me.clone(), (m["device"].clone(), tx.clone()));
                            let nows: Vec<_> = room.nows.values().cloned().collect();
                            let hello = json!({
                                "t": "hello_ok", "devices": room.devices(), "nows": nows,
                                "serverTime": now_ms(), "lib": 3,
                            });
                            let _ = tx.send(hello.to_string());
                            let list = json!({ "t": "devices", "devices": room.devices() });
                            room.others(&me, &list);
                        }
                        "now" => {
                            let mut state = m["state"].clone();
                            state["deviceId"] = json!(me);
                            state["deviceName"] = name.clone();
                            state["at"] = json!(now_ms());
                            room.nows.insert(me.clone(), state.clone());
                            room.others(&me, &json!({ "t": "now", "state": state }));
                        }
                        "cmd" => {
                            let to = room.members.get(m["to"].as_str().unwrap());
                            let sent = to.is_some_and(|(_, to)| {
                                to.send(
                                    json!({
                                        "t": "cmd", "from": me, "fromName": name,
                                        "cmd": m["cmd"], "args": m["args"],
                                    })
                                    .to_string(),
                                )
                                .is_ok()
                            });
                            let t = if sent { "cmd_ok" } else { "cmd_fail" };
                            let _ = tx.send(json!({ "t": t, "cmd": m["cmd"] }).to_string());
                        }
                        "shuffle_get" => {
                            let full = json!({ "t": "shuffle_full", "items": [] });
                            let _ = tx.send(full.to_string());
                        }
                        "shuffle" => room.others(&me, &m),
                        "lib_push" => {
                            let ops = m["ops"].as_array().unwrap();
                            room.library.extend(ops.iter().cloned());
                            let ids: Vec<_> = ops.iter().map(|o| o[3].clone()).collect();
                            let seq = room.library.len();
                            let _ = tx.send(json!({ "t": "lib_ack", "ids": ids }).to_string());
                            room.others(&me, &json!({ "t": "lib_ops", "seq": seq }));
                        }
                        "lib_pull" => {
                            let since = m["since"].as_u64().unwrap() as usize;
                            let to = room.library.len().min(since + 100);
                            let page = json!({
                                "t": "lib_state", "items": &room.library[since..to],
                                "seq": to, "more": to < room.library.len(),
                            });
                            let _ = tx.send(page.to_string());
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    format!("http://{addr}")
}

/// A player with no sound: the state an engine reads and the orders it was given.
struct FakeHost {
    config: Config,
    player: Mutex<Player>,
    events: OnceLock<UnboundedSender<Event>>,
    status: Mutex<Value>,
    notices: Mutex<Vec<Notice>>,
    db: Arc<crate::db::Db>,
}

#[derive(Default)]
struct Player {
    items: Vec<NowItem>,
    index: usize,
    position_ms: i64,
    since: i64,
    playing: bool,
    volume: i64,
    shuffle: bool,
    rated: Vec<String>,
}

impl Player {
    fn position(&self) -> i64 {
        self.position_ms + if self.playing { now_ms() - self.since } else { 0 }
    }
    fn at(&mut self, index: usize, position_ms: i64, playing: bool) {
        (self.index, self.position_ms, self.playing) = (index, position_ms, playing);
        self.since = now_ms();
    }
}

impl Host for FakeHost {
    fn now(&self, ahead: usize, max_chars: usize) -> Boxed<Option<NowState>> {
        let p = self.player.lock().unwrap();
        let state = (!p.items.is_empty()).then(|| {
            let (items, index, more) = now::window(&p.items, p.index, ahead, max_chars);
            NowState {
                items,
                index,
                more,
                position_ms: p.position(),
                duration_ms: 200_000,
                playing: p.playing,
                volume: Some(p.volume),
                shuffle: Some(p.shuffle),
                ..NowState::default()
            }
        });
        Box::pin(async move { state })
    }

    fn run(&self, order: Order) -> Boxed<()> {
        let mut p = self.player.lock().unwrap();
        let (i, at) = (p.index, p.position());
        match order {
            Order::Play => p.at(i, at, true),
            Order::Pause => p.at(i, at, false),
            Order::Next => p.at(i + 1, 0, true),
            Order::Prev => p.at(i.saturating_sub(1), 0, true),
            Order::Seek { ms } => {
                let playing = p.playing;
                p.at(i, ms, playing)
            }
            Order::Shuffle { on } => p.shuffle = on.unwrap(),
            Order::Volume { level } => p.volume = level,
            Order::PlayItem { id } => {
                let i = p.items.iter().position(|x| x.id == id).unwrap();
                p.at(i, 0, true)
            }
            Order::Like { id } | Order::Dislike { id } => p.rated.push(id),
            Order::Queue { items, next } => {
                let at = if next { i + 1 } else { p.items.len() };
                p.items.splice(at..at, items);
            }
            other => panic!("not an order from another device: {other:?}"),
        }
        drop(p);
        self.poke();
        Box::pin(async {})
    }

    fn take(&self, state: NowState, position_ms: i64) -> Boxed<()> {
        let mut p = self.player.lock().unwrap();
        p.items = state.items;
        p.at(state.index, position_ms, true);
        drop(p);
        self.poke();
        Box::pin(async {})
    }

    fn config(&self) -> Config {
        self.config.clone()
    }
    fn save_device_id(&self, _: &str) {}
    fn publish(&self, status: Value) {
        *self.status.lock().unwrap() = status;
    }
    fn notice(&self, notice: Notice) {
        self.notices.lock().unwrap().push(notice);
    }
    fn library_applied(&self) {}
    fn shuffle_moved(&self) {}
    fn connect(&self, url: String) -> Boxed<Result<Socket, String>> {
        Box::pin(host::connect(url))
    }
}

impl FakeHost {
    fn poke(&self) {
        let _ = self.events.get().unwrap().send(Event::Poke);
    }
    fn tell(&self, ev: Event) {
        let _ = self.events.get().unwrap().send(ev);
    }
    fn play(&self, ids: &[&str], index: usize, position_ms: i64) {
        USER_START.store(now_ms(), Ordering::Relaxed);
        let mut p = self.player.lock().unwrap();
        p.items = ids.iter().map(|i| item(i)).collect();
        p.volume = 700;
        p.at(index, position_ms, true);
        drop(p);
        self.poke();
    }
    fn playing(&self) -> Option<String> {
        let p = self.player.lock().unwrap();
        p.playing.then(|| p.items[p.index].id.clone())
    }
    fn remote(&self) -> Value {
        self.status.lock().unwrap()["remote"].clone()
    }
}

fn item(id: &str) -> NowItem {
    NowItem {
        id: id.into(),
        title: format!("Title {id}"),
        artist: "Someone".into(),
        cover: "".into(),
    }
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..400 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never happened: {what}");
}

/// The room's address and a code no other run uses.
async fn meeting() -> (String, String) {
    let server = match std::env::var("AURA_SYNC_TEST_SERVER") {
        Ok(s) => s,
        Err(_) => fake_room().await,
    };
    (server, code::generate())
}

async fn device((server, code): &(String, String), name: &str) -> Arc<FakeHost> {
    let host = Arc::new(FakeHost {
        config: Config {
            server: server.clone(),
            code: code.clone(),
            handoff: true,
            library: true,
            name: name.into(),
            device_id: new_device_id(),
            ..Config::default()
        },
        player: Mutex::default(),
        events: OnceLock::new(),
        status: Mutex::default(),
        notices: Mutex::default(),
        db: Arc::new(crate::db::Db::open(std::path::Path::new(":memory:")).unwrap()),
    });
    let (tx, rx) = unbounded_channel();
    let _ = host.events.set(tx.clone());
    let library = spawn_library(host.db.clone(), host.db.clone(), tx.clone());
    tokio::spawn(Engine::new(host.clone(), tx, library, |_, _| {}).run(rx));
    host.tell(Event::Refresh);
    until("connected", || host.status.lock().unwrap()["connection"] == "connected").await;
    host
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_library_goes_through_the_same_link() {
    let room = meeting().await;
    let pc = device(&room, "PC").await;
    let phone = device(&room, "Phone").await;
    let list = pc.db.create_local_playlist("Lista", 1).unwrap();
    // More than one batch, so the pushes and their answers interleave.
    let songs: Vec<_> = (0..250)
        .map(|i| {
            let id = format!("s{i:03}");
            let song = innertube::SongItem { video_id: id.clone(), ..Default::default() };
            (id, serde_json::to_string(&song).unwrap())
        })
        .collect();
    pc.db.add_local_playlist_tracks(list, &songs, 1).unwrap();
    pc.tell(Event::LibraryChanged);
    let arrived = || {
        let there = phone.db.local_playlists();
        there.first().map_or(0, |p| phone.db.local_playlist_tracks(p.id).len())
    };
    until("the whole list is there", || arrived() == 250).await;
    let there = phone.db.local_playlists()[0].id;
    let row = phone.db.local_playlist_tracks(there)[0].0;
    phone.db.remove_local_playlist_tracks(there, &[row], 2).unwrap();
    phone.db.edit_local_playlist(there, Some("Otra"), None, 2).unwrap();
    phone.tell(Event::LibraryChanged);
    until("the changes come back", || {
        let p = pc.db.local_playlist(list).unwrap();
        p.title == "Otra" && p.count == 249
    })
    .await;
    let settled = |h: &FakeHost| h.status.lock().unwrap()["library"]["pending"] == 0;
    until("nothing left to send", || settled(&pc) && settled(&phone)).await;

    // Likes and the shuffle's memory go through the real server's rules too.
    let item = innertube::SongItem { video_id: "liked".into(), ..Default::default() };
    crate::taste::like(&pc.db, &item, 1);
    pc.tell(Event::LibraryChanged);
    until("the like arrives", || phone.db.liked_ids().contains("liked")).await;
    let heard = json!({ "ctx": "OL:PLx", "epoch": 1, "add": ["s001"], "last": "s001" });
    pc.tell(Event::ShuffleHeard(heard));
    until("the heard song arrives", || phone.db.shuffle_lap("OL:PLx").ids == ["s001"]).await;
}

// One test, in order: `USER_START` is the process's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_devices_share_the_music() {
    let room = meeting().await;
    let pc = device(&room, "PC").await;
    let phone = device(&room, "Phone").await;
    until("both listed", || pc.status.lock().unwrap()["devices"].as_array().unwrap().len() == 2)
        .await;

    // What one plays, the other one shows.
    phone.play(&["a", "b", "c"], 0, 30_000);
    until("shown", || pc.remote()["playing"] == true).await;
    let shown = pc.remote();
    assert_eq!(shown["deviceName"], "Phone");
    assert_eq!(shown["items"][0]["t"], "Title a");
    assert_eq!(shown["volume"], 700);
    let position = now_ms() - shown["startedAt"].as_i64().unwrap();
    assert!((30_000..34_000).contains(&position), "{position}");

    // And controls.
    pc.tell(Event::Order(Order::Pause));
    until("paused", || phone.playing().is_none()).await;
    until("pause reported", || pc.remote()["playing"] == false).await;
    pc.tell(Event::Order(Order::Toggle));
    until("resumed", || phone.playing().is_some()).await;
    pc.tell(Event::Order(Order::Next));
    until("skipped", || phone.playing().as_deref() == Some("b")).await;
    pc.tell(Event::Order(Order::PlayItem { id: "c".into() }));
    until("picked", || phone.playing().as_deref() == Some("c")).await;
    pc.tell(Event::Order(Order::Seek { ms: 90_000 }));
    until("sought", || phone.player.lock().unwrap().position() >= 90_000).await;
    pc.tell(Event::Order(Order::Volume { level: 250 }));
    until("volume", || phone.player.lock().unwrap().volume == 250).await;
    pc.tell(Event::Order(Order::Shuffle { on: None }));
    until("shuffled", || phone.player.lock().unwrap().shuffle).await;
    pc.tell(Event::Order(Order::Like { id: "c".into() }));
    until("liked", || phone.player.lock().unwrap().rated == ["c"]).await;

    // A long list goes in chunks and arrives whole and in order.
    let added: Vec<_> = (0..150).map(|i| item(&format!("n{i}"))).collect();
    pc.tell(Event::Order(Order::Queue { items: added, next: false }));
    until("queued", || phone.player.lock().unwrap().items.len() == 153).await;
    assert_eq!(phone.player.lock().unwrap().items[152].id, "n149");
    until("told", || pc.notices.lock().unwrap().contains(&Notice::QueueSent { next: false })).await;

    // "Continue here": it moves, from where it was.
    let phone_id = phone.config.device_id.clone();
    pc.tell(Event::TakeFrom(phone_id.clone()));
    until("moved here", || pc.playing().as_deref() == Some("c")).await;
    assert!(pc.player.lock().unwrap().position() >= 90_000);
    until("stopped there", || phone.playing().is_none()).await;
    until("the phone shows the computer", || phone.remote()["deviceName"] == "PC").await;
    assert!(pc.remote().is_null());

    // And back.
    pc.tell(Event::SendTo(phone_id));
    until("moved there", || phone.playing().as_deref() == Some("c")).await;
    until("stopped here", || pc.playing().is_none()).await;
    until("the computer shows the phone", || pc.remote()["deviceName"] == "Phone").await;

    // Starting a queue while the phone is in charge plays it on the phone.
    pc.tell(Event::Order(Order::Start {
        items: vec![item("x"), item("y")],
        index: 1,
        position_ms: 0,
        context_id: None,
        more: false,
    }));
    until("started there", || phone.playing().as_deref() == Some("y")).await;
    assert_eq!(pc.playing(), None);
    // Both engines share `USER_START` here: until the phone's has noted its own start, it could take
    // the press below for itself.
    until("told of the new song", || pc.remote()["items"][1]["t"] == "Title y").await;

    // The user presses play on the computer itself: the phone gives way.
    pc.play(&["z"], 0, 0);
    until("the phone paused", || phone.playing().is_none()).await;
    assert_eq!(pc.playing().as_deref(), Some("z"));
}
