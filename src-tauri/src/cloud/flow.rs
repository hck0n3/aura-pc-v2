//! One reading of a cloud song for everyone who reads it: the player, the one that measures its
//! tempo, a retry. What came is kept on disk, so no byte is asked for twice, and the whole song
//! plays the next time as a file of this computer.
//!
//! A cloud takes seconds to answer now and then, and drops answers half way. So a request is asked
//! again beside itself when it is slow to begin, and goes on from where it was when it breaks.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime};

use futures_util::future::{select_ok, BoxFuture};
use futures_util::StreamExt;
use hyper::body::Bytes;
use tokio::sync::watch;

use super::rclone::{direct, RcError};
use super::Opened;

/// An answer this late is asked for a second time, and whichever comes first is used.
const SLOW: Duration = Duration::from_secs(4);
/// Nothing at all for this long is a broken connection.
const DEAD: Duration = Duration::from_secs(12);
const TRIES: u32 = 4;
/// How far ahead of the listener a song is brought.
const AHEAD: u64 = 48 * 1024 * 1024;
/// With less than this ahead, the next of it is asked for.
const LOW: u64 = 8 * 1024 * 1024;
/// What is brought of a song nobody has begun to read.
const TASTE: u64 = 3 * 1024 * 1024;
/// A place this close ahead of what is coming is waited for, not asked for.
const NEAR: u64 = 1024 * 1024;
/// A seek hangs up and calls again: that is not leaving.
const LEFT: Duration = Duration::from_secs(15);
const PIECE: u64 = 256 * 1024;
/// How much of the disk the songs already heard may take. The oldest go first.
const ROOM: u64 = 1024 * 1024 * 1024;

type Open = Box<dyn Fn() -> BoxFuture<'static, Result<Opened, &'static str>> + Send + Sync>;

#[derive(Default)]
struct State {
    total: Option<u64>,
    content_type: Option<String>,
    /// What is on disk, as `from..to`, in order and never touching.
    have: Vec<(u64, u64)>,
    /// The requests under way, by number, and how far each is.
    coming: HashMap<u64, u64>,
    /// Where each reader is.
    readers: HashMap<u64, u64>,
    /// The last place anyone read, and when.
    last: Option<(u64, Instant)>,
    failed: Option<&'static str>,
    number: u64,
}

impl State {
    /// The first byte from `at` on that is not here.
    fn here_to(&self, at: u64) -> u64 {
        self.have.iter().find(|(from, to)| (*from..*to).contains(&at)).map_or(at, |(_, to)| *to)
    }

    fn add(&mut self, from: u64, to: u64) {
        let (mut from, mut to) = (from, to);
        self.have.retain(|&(a, b)| {
            let apart = b < from || a > to;
            if !apart {
                (from, to) = (from.min(a), to.max(b));
            }
            apart
        });
        let at = self.have.partition_point(|(a, _)| *a < from);
        self.have.insert(at, (from, to));
    }

    fn whole(&self) -> bool {
        self.total.is_some_and(|t| t > 0 && self.have == [(0, t)])
    }

    /// Whether anyone is served by going on from `at`.
    fn wanted(&self, at: u64) -> bool {
        let near = |pos: u64| at >= pos && at - pos < AHEAD;
        match self.last {
            None => at < TASTE,
            Some((pos, when)) => {
                self.readers.values().any(|p| near(*p)) || (near(pos) && when.elapsed() < LEFT)
            }
        }
    }

    fn next_number(&mut self) -> u64 {
        self.number += 1;
        self.number
    }
}

pub struct Flow {
    open: Open,
    /// The name it gets once it is whole. Until then it is `.part`, and goes with the flow.
    out: PathBuf,
    disk: File,
    state: Mutex<State>,
    changed: watch::Sender<()>,
}

fn part_of(out: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", out.to_string_lossy()))
}

impl Drop for Flow {
    fn drop(&mut self) {
        if !self.lock().whole() {
            let _ = std::fs::remove_file(part_of(&self.out));
        }
    }
}

impl Flow {
    fn new(out: PathBuf, open: Open) -> io::Result<Arc<Self>> {
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut how = File::options();
        let disk = how.read(true).write(true).create(true).truncate(true).open(part_of(&out))?;
        let (changed, state) = (watch::Sender::new(()), Mutex::default());
        Ok(Arc::new(Flow { open, out, disk, state, changed }))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Its length and its type, once its first bytes are here.
    pub async fn ready(self: &Arc<Self>) -> Result<(u64, Option<String>), &'static str> {
        let mut changed = self.changed.subscribe();
        self.bring(0);
        loop {
            {
                let s = self.lock();
                if let (Some(total), true) = (s.total, s.here_to(0) > 0) {
                    return Ok((total, s.content_type.clone()));
                }
                if let Some(code) = s.failed {
                    return Err(code);
                }
            }
            let _ = changed.changed().await;
        }
    }

    pub fn reader(self: &Arc<Self>) -> Reader {
        let number = self.lock().next_number();
        Reader { flow: self.clone(), number }
    }

    /// See to it that what is missing after `pos` is on its way.
    fn bring(self: &Arc<Self>, pos: u64) {
        let mut s = self.lock();
        let gap = s.here_to(pos);
        let over = s.total.is_some_and(|t| gap >= t);
        let near = |at: &u64| *at <= gap && gap - at <= NEAR;
        if over || gap - pos >= LOW || s.coming.values().any(near) {
            return;
        }
        let number = s.next_number();
        s.failed = None;
        s.coming.insert(number, gap);
        tauri::async_runtime::spawn(self.clone().fetch(number, gap));
    }

    async fn fetch(self: Arc<Self>, number: u64, from: u64) {
        let began = Instant::now();
        let (mut at, mut tries) = (from, 0);
        let failed = loop {
            let before = at;
            let Err(code) = self.pour(number, &mut at).await else { break None };
            tries = if at > before { 1 } else { tries + 1 };
            if tries >= TRIES || matches!(code, "missing" | "reconnect") {
                break Some(code);
            }
            tracing::info!(code, tries, "cloud: asking for the song again");
            tokio::time::sleep(Duration::from_millis(250) * 2u32.pow(tries)).await;
        };
        let whole = {
            let mut s = self.lock();
            s.coming.remove(&number);
            s.failed = failed;
            s.whole()
        };
        tracing::debug!(
            from,
            bytes = at - from,
            ms = began.elapsed().as_millis() as u64,
            failed,
            whole,
            "cloud: brought"
        );
        if whole {
            self.keep();
        }
        self.changed.send_replace(());
    }

    /// One request from `at` on, for as long as it is of use to someone.
    async fn pour(&self, number: u64, at: &mut u64) -> Result<(), &'static str> {
        let (answer, _open) = self.answer(*at).await?;
        let header = |name: &str| Some(answer.headers().get(name)?.to_str().ok()?.to_owned());
        let range = header("content-range").ok_or("other")?;
        let total = range.rsplit('/').next().and_then(|t| t.parse().ok()).ok_or("other")?;
        {
            let mut s = self.lock();
            // Another file under the same name, since the first of it came.
            if s.total.is_some_and(|t| t != total) || total == 0 {
                return Err("other");
            }
            s.total = Some(total);
            s.content_type = s.content_type.take().or_else(|| header("content-type"));
        }
        let mut body = answer.bytes_stream();
        while *at < total {
            let next = tokio::time::timeout(DEAD, body.next()).await.map_err(|_| "offline")?;
            let bytes = next.and_then(Result::ok).ok_or("offline")?;
            write_at(&self.disk, &bytes, *at).map_err(|_| "other")?;
            let to = *at + bytes.len() as u64;
            let go_on = {
                let mut s = self.lock();
                s.add(*at, to);
                s.coming.insert(number, to);
                // The next of it can be here already, from before a seek.
                s.here_to(to) == to && s.wanted(to)
            };
            *at = to;
            self.changed.send_replace(());
            if !go_on {
                break;
            }
        }
        Ok(())
    }

    async fn answer(&self, at: u64) -> Result<(reqwest::Response, Opened), &'static str> {
        let mut one = Box::pin(self.ask(at));
        if let Ok(answer) = tokio::time::timeout(SLOW, &mut one).await {
            return answer;
        }
        tracing::info!("cloud: slow to answer, asking twice");
        let both = select_ok([one, Box::pin(self.ask(at))]);
        let answer = tokio::time::timeout(DEAD, both).await.map_err(|_| "offline")?;
        answer.map(|(answer, _)| answer)
    }

    async fn ask(&self, at: u64) -> Result<(reqwest::Response, Opened), &'static str> {
        let open = (self.open)().await?;
        let answer = direct()
            .get(&open.url)
            .header("authorization", &open.authorization)
            .header("range", format!("bytes={at}-"))
            .send()
            .await
            .map_err(|_| "other")?;
        Ok((checked(answer).await?, open))
    }

    fn keep(&self) {
        if std::fs::rename(part_of(&self.out), &self.out).is_ok() {
            if let Some(dir) = self.out.parent() {
                trim(dir, ROOM);
            }
        }
    }
}

/// An answer that has the file. What rclone says of a failure is its own words, in JSON.
pub async fn checked(answer: reqwest::Response) -> Result<reqwest::Response, &'static str> {
    if answer.status().is_success() {
        return Ok(answer);
    }
    if answer.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("missing");
    }
    let said = answer.text().await.unwrap_or_default();
    Err(super::login::classify(&RcError { said }))
}

pub struct Reader {
    flow: Arc<Flow>,
    number: u64,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.flow.lock().readers.remove(&self.number);
    }
}

impl Reader {
    /// The bytes from `pos` on, as many as are here, and none past `end`.
    pub async fn read(&self, pos: u64, end: u64) -> io::Result<Bytes> {
        let flow = &self.flow;
        let mut changed = flow.changed.subscribe();
        {
            let mut s = flow.lock();
            s.readers.insert(self.number, pos);
            s.last = Some((pos, Instant::now()));
        }
        flow.bring(pos);
        loop {
            let to = {
                let s = flow.lock();
                let to = s.here_to(pos).min(end + 1).min(pos + PIECE);
                if let Some(code) = s.failed.filter(|_| to == pos) {
                    return Err(io::Error::other(code));
                }
                to
            };
            if to > pos {
                let mut bytes = vec![0; (to - pos) as usize];
                read_at(&flow.disk, &mut bytes, pos)?;
                return Ok(bytes.into());
            }
            // The request it was waiting for can have ended short of here.
            flow.bring(pos);
            super::index::make_way();
            let _ = changed.changed().await;
        }
    }
}

#[cfg(unix)]
fn write_at(f: &File, bytes: &[u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, bytes, at)
}

#[cfg(unix)]
fn read_at(f: &File, bytes: &mut [u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, bytes, at)
}

#[cfg(windows)]
fn write_at(f: &File, mut bytes: &[u8], mut at: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !bytes.is_empty() {
        let n = f.seek_write(bytes, at)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        (bytes, at) = (&bytes[n..], at + n as u64);
    }
    Ok(())
}

#[cfg(windows)]
fn read_at(f: &File, bytes: &mut [u8], at: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut got = 0;
    while got < bytes.len() {
        let n = f.seek_read(&mut bytes[got..], at + got as u64)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        got += n;
    }
    Ok(())
}

// --- the songs already heard ---------------------------------------------------------------------

/// The one of the file `out`, begun if nobody is reading it.
pub fn of(out: &Path, open: Open) -> io::Result<Arc<Flow>> {
    static FLOWS: Mutex<Option<HashMap<PathBuf, Weak<Flow>>>> = Mutex::new(None);
    let mut flows = FLOWS.lock().unwrap_or_else(|e| e.into_inner());
    let flows = flows.get_or_insert_default();
    flows.retain(|_, f| f.strong_count() > 0);
    if let Some(flow) = flows.get(out).and_then(Weak::upgrade) {
        return Ok(flow);
    }
    let flow = Flow::new(out.to_owned(), open)?;
    flows.insert(out.to_owned(), Arc::downgrade(&flow));
    Ok(flow)
}

/// Whether the whole of it is on disk. Being asked for makes it the last to go.
pub fn is_kept(out: &Path) -> bool {
    let kept = out.is_file();
    if kept {
        let now = |f: File| f.set_modified(SystemTime::now());
        let _ = File::options().append(true).open(out).and_then(now);
    }
    kept
}

/// What a crash left half way is of no use: which bytes it has is not written down.
pub fn tidy(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if f.path().extension().is_some_and(|e| e == "part") {
            let _ = std::fs::remove_file(f.path());
        }
    }
    trim(dir, ROOM);
}

/// Forget the songs of `dir` beyond `room` bytes, the longest unheard first.
pub fn trim(dir: &Path, room: u64) {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|f| {
        let meta = f.metadata().ok()?;
        let whole = f.path().extension().is_none_or(|e| e != "part");
        whole.then(|| Some((meta.modified().ok()?, meta.len(), f.path())))?
    });
    let mut files: Vec<_> = files.collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let mut used = 0;
    for (_, size, path) in files {
        used += size;
        if used > room {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A cloud that answers `song`, and does as it is told with each request in turn.
    struct Cloud {
        song: Vec<u8>,
        asked: AtomicUsize,
        sent: AtomicU64,
        act: Box<dyn Fn(usize) -> Act + Send + Sync>,
    }

    #[derive(Clone, Copy)]
    enum Act {
        Serve,
        /// Says nothing for a minute.
        Silence,
        /// Hangs up after this many bytes.
        Cut(usize),
        Refuse(&'static str, &'static str),
    }

    async fn cloud(
        len: usize,
        act: impl Fn(usize) -> Act + Send + Sync + 'static,
    ) -> (Arc<Cloud>, Arc<Flow>) {
        let song: Vec<u8> = (0..len).map(|i| (i * 7 + i / 251) as u8).collect();
        let act = Box::new(act);
        let c = Arc::new(Cloud { song, asked: 0.into(), sent: 0.into(), act });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}/song", listener.local_addr().unwrap());
        let served = c.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let c = served.clone();
                tokio::spawn(async move {
                    let mut head = vec![0; 2048];
                    let n = s.read(&mut head).await.unwrap();
                    let head = String::from_utf8_lossy(&head[..n]).to_lowercase();
                    let from = head.split("bytes=").nth(1).unwrap().split('-').next().unwrap();
                    let from: usize = from.parse().unwrap();
                    let (mut body, act) =
                        (&c.song[from..], (c.act)(c.asked.fetch_add(1, Ordering::SeqCst)));
                    let len = c.song.len();
                    let mut say = format!(
                        "HTTP/1.1 206 OK\r\ncontent-length: {}\r\ncontent-range: bytes {from}-{}/{len}\r\nconnection: close\r\n\r\n",
                        body.len(), len - 1
                    );
                    match act {
                        Act::Serve => {}
                        Act::Silence => tokio::time::sleep(Duration::from_secs(60)).await,
                        Act::Cut(n) => body = &body[..n.min(body.len())],
                        Act::Refuse(status, why) => {
                            say = format!("HTTP/1.1 {status}\r\nconnection: close\r\n\r\n");
                            body = why.as_bytes();
                        }
                    }
                    let _ = s.write_all(say.as_bytes()).await;
                    for piece in body.chunks(64 * 1024) {
                        if s.write_all(piece).await.is_err() {
                            return;
                        }
                        c.sent.fetch_add(piece.len() as u64, Ordering::SeqCst);
                    }
                });
            }
        });
        let open = move || -> BoxFuture<'static, _> {
            let url = url.clone();
            Box::pin(async move { Ok(Opened { url, authorization: String::new(), _lease: None }) })
        };
        let dir = std::env::temp_dir().join(format!("aura-flow-{:x}", rand::random::<u64>()));
        (c, Flow::new(dir.join("song.mp3"), Box::new(open)).unwrap())
    }

    async fn read(flow: &Arc<Flow>, from: u64, end: u64) -> io::Result<Vec<u8>> {
        let (reader, mut all) = (flow.reader(), Vec::new());
        while from + (all.len() as u64) <= end {
            all.extend_from_slice(&reader.read(from + all.len() as u64, end).await?);
        }
        Ok(all)
    }

    fn done(flow: Arc<Flow>) {
        let dir = flow.out.parent().unwrap().to_owned();
        drop(flow);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_is_here_is_known_piece_by_piece() {
        let mut s = State { total: Some(100), ..State::default() };
        s.add(10, 20);
        s.add(40, 50);
        assert_eq!((s.here_to(0), s.here_to(10), s.here_to(19), s.here_to(20)), (0, 20, 20, 20));
        s.add(20, 40);
        assert_eq!(s.have, [(10, 50)]);
        s.add(0, 5);
        s.add(60, 100);
        assert_eq!(s.have, [(0, 5), (10, 50), (60, 100)]);
        assert!(!s.whole());
        s.add(3, 70);
        assert!(s.whole());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn several_readers_are_one_download() {
        let (c, flow) = cloud(5_000_000, |_| Act::Serve).await;
        assert_eq!(flow.ready().await.unwrap().0, 5_000_000);
        let (a, b, tail) = tokio::join!(
            read(&flow, 0, 4_999_999),
            read(&flow, 0, 4_999_999),
            read(&flow, 4_999_872, 4_999_999)
        );
        assert!(a.unwrap() == c.song && b.unwrap() == c.song);
        assert_eq!(tail.unwrap(), c.song[4_999_872..]);
        assert!(c.asked.load(Ordering::SeqCst) <= 2, "the song, and its far end");
        for _ in 0..100 {
            if flow.out.is_file() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(std::fs::read(&flow.out).unwrap() == c.song, "kept for the next time");
        done(flow);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_answer_is_asked_for_again() {
        let (c, flow) = cloud(200_000, |n| if n == 0 { Act::Silence } else { Act::Serve }).await;
        let began = Instant::now();
        flow.ready().await.unwrap();
        assert!(began.elapsed() < SLOW + Duration::from_secs(2));
        assert!(read(&flow, 0, 199_999).await.unwrap() == c.song);
        done(flow);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_broken_download_goes_on_from_where_it_was() {
        let (c, flow) = cloud(3_000_000, |n| match n {
            0..=2 => Act::Cut(900_000),
            _ => Act::Serve,
        })
        .await;
        assert!(read(&flow, 0, 2_999_999).await.unwrap() == c.song);
        assert_eq!(c.asked.load(Ordering::SeqCst), 4);
        assert!(c.sent.load(Ordering::SeqCst) < 3_400_000, "nothing twice");
        done(flow);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_song_that_is_gone_is_said_at_once_and_a_failure_can_be_tried_again() {
        let gone = Act::Refuse("404 Not Found", r#"{"error":"object not found"}"#);
        let (c, flow) = cloud(1000, move |_| gone).await;
        assert_eq!(flow.ready().await, Err("missing"));
        assert_eq!(c.asked.load(Ordering::SeqCst), 1);
        done(flow);

        let busy = Act::Refuse("500 Oops", r#"{"error":"something"}"#);
        let (c, flow) = cloud(1000, move |n| if n < 4 { busy } else { Act::Serve }).await;
        assert_eq!(flow.ready().await, Err("other"));
        assert_eq!(c.asked.load(Ordering::SeqCst), 4);
        assert_eq!(flow.ready().await.unwrap().0, 1000);
        done(flow);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_song_nobody_reads_is_only_begun() {
        let (c, flow) = cloud(40_000_000, |_| Act::Serve).await;
        flow.ready().await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let here = flow.lock().here_to(0);
        assert!((TASTE..TASTE + 1_000_000).contains(&here), "{here}");
        assert!(flow.lock().coming.is_empty());
        assert!(read(&flow, 0, 39_999_999).await.unwrap() == c.song, "and goes on when read");
        done(flow);
    }

    #[test]
    fn the_longest_unheard_goes_first() {
        let dir = std::env::temp_dir().join(format!("aura-trim-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        for (name, age) in [("old", 30), ("new", 10), ("half.part", 40)] {
            let f = File::create(dir.join(name)).unwrap();
            f.set_len(100).unwrap();
            f.set_modified(now - Duration::from_secs(age)).unwrap();
        }
        assert!(is_kept(&dir.join("old")) && !is_kept(&dir.join("none")));
        trim(&dir, 150);
        assert!(dir.join("old").exists() && !dir.join("new").exists());
        tidy(&dir);
        assert!(!dir.join("half.part").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
