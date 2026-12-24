//! A store's list, opened as fast as Aura on Android opens it (`ArtistListResolver`): each song
//! shows as soon as it is found on YouTube Music, the search runs ahead of what is on screen, and
//! what was found is kept on disk, so the list opened again shows whole at once.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use futures_util::StreamExt;
use innertube::SongItem;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::time::{Duration, Instant};

use crate::build::song_query;
use crate::engine::Engine;
use crate::kept::{now, DAY};
use crate::memory::Memory;
use crate::release::{distinct, Track};
use crate::web::Web;
use crate::youtube::Catalog;

/// Songs of each list looked for before anyone opens it (`PRELOAD_TRACKS`).
pub const FIRST: usize = 10;
/// How far past the last page asked for a list that is open is searched.
const AHEAD: usize = 60;
/// Searches at a time for the lists that are open, all together, and for those being prepared
/// (`BACKGROUND_SEARCHES`).
const OPEN_SEARCHES: usize = 6;
const QUIET_SEARCHES: usize = 3;
/// Songs a queue takes at a time.
const PAGE: usize = 20;
/// How long searches are left alone after YouTube refused one.
const REFUSED_FOR: Duration = Duration::from_secs(10 * 60);
/// Found songs between two writes of a list.
const WRITE_EVERY: usize = 20;
/// Lists kept on disk; the longest unopened goes first.
const MAX_FILES: usize = 200;
/// Raised when what is written changes meaning: an older file is then read as none.
const VERSION: u32 = 1;

/// How much of a page to wait for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The first song that can be shown: a page on screen asks again right away.
    First,
    /// A page of tracks, for a queue that counts its pages.
    Page,
}

/// The searches going on for one list: how far to go, and a tick for each answer.
struct Going {
    upto: usize,
    heard: watch::Sender<u64>,
}

/// The lists being searched, and the turns their searches take.
pub struct Searches {
    going: Arc<Mutex<HashMap<String, Going>>>,
    open: tokio::sync::Semaphore,
    quiet: tokio::sync::Semaphore,
    /// When YouTube last refused a search.
    refused: Mutex<Option<Instant>>,
}

impl Default for Searches {
    fn default() -> Self {
        Self {
            going: Arc::default(),
            open: tokio::sync::Semaphore::new(OPEN_SEARCHES),
            quiet: tokio::sync::Semaphore::new(QUIET_SEARCHES),
            refused: Mutex::default(),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The search of one list, claimed by whoever runs it. Dropped, the list is free again.
pub struct Job {
    id: String,
    going: Arc<Mutex<HashMap<String, Going>>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        lock(&self.going).remove(&self.id);
    }
}

impl Searches {
    /// Have list `id` searched past track `at`. `Some` when nobody is on it yet: the caller has to
    /// run it ([`Engine::search`]).
    pub fn claim(&self, id: &str, at: usize) -> Option<Job> {
        let upto = at + AHEAD;
        let mut going = lock(&self.going);
        if let Some(g) = going.get_mut(id) {
            g.upto = g.upto.max(upto);
            return None;
        }
        going.insert(id.to_owned(), Going { upto, heard: watch::Sender::new(0) });
        Some(Job { id: id.to_owned(), going: self.going.clone() })
    }

    /// Searches were refused a moment ago: another would wait for nothing and be refused too.
    pub(crate) fn refused(&self) -> bool {
        lock(&self.refused).is_some_and(|at| at.elapsed() < REFUSED_FOR)
    }

    pub(crate) fn refuse(&self) {
        tracing::warn!("lists: YouTube refuses the searches, going by the search box alone");
        *lock(&self.refused) = Some(Instant::now());
    }

    fn listen(&self, id: &str) -> Option<watch::Receiver<u64>> {
        lock(&self.going).get(id).map(|g| g.heard.subscribe())
    }

    fn tick(&self, id: &str) {
        if let Some(g) = lock(&self.going).get(id) {
            g.heard.send_modify(|n| *n += 1);
        }
    }

    fn upto(&self, id: &str) -> usize {
        lock(&self.going).get(id).map_or(0, |g| g.upto)
    }

    /// Give list `id` up, unless a page asked for more than `seen` meanwhile.
    fn finish(&self, id: &str, seen: usize) -> bool {
        let mut going = lock(&self.going);
        let done = going.get(id).is_none_or(|g| g.upto <= seen);
        if done {
            going.remove(id);
        }
        done
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct KeptList {
    version: u32,
    /// When the store was last asked.
    at: u64,
    tracks: Vec<Track>,
    /// Each track's song. An inner `None` is a track YouTube Music lacks, an outer one a track not
    /// looked for yet.
    #[serde(with = "answers")]
    songs: Vec<Option<Option<SongItem>>>,
}

/// JSON has one `null` for both: a track YouTube Music lacks is written as `false`.
mod answers {
    use innertube::SongItem;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Answer {
        Lacks(bool),
        Song(Box<SongItem>),
    }

    pub fn serialize<S: Serializer>(
        songs: &[Option<Option<SongItem>>],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_seq(songs.iter().map(|a| {
            a.as_ref().map(|a| match a {
                None => Answer::Lacks(false),
                Some(song) => Answer::Song(Box::new(song.clone())),
            })
        }))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Vec<Option<Option<SongItem>>>, D::Error> {
        let read = Vec::<Option<Answer>>::deserialize(d)?;
        Ok(read
            .into_iter()
            .map(|a| {
                a.map(|a| match a {
                    Answer::Lacks(_) => None,
                    Answer::Song(song) => Some(*song),
                })
            })
            .collect())
    }
}

/// The folder of kept lists, one file per list.
pub struct Lists<'a>(pub &'a Path);

impl Lists<'_> {
    fn file(&self, id: &str) -> Option<PathBuf> {
        let safe = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':');
        (!id.is_empty() && id.bytes().all(safe))
            .then(|| self.0.join(format!("{}.json", id.replace(':', "~"))))
    }

    fn read(&self, id: &str) -> Option<KeptList> {
        let kept: KeptList = serde_json::from_slice(&std::fs::read(self.file(id)?).ok()?).ok()?;
        (kept.version == VERSION && !kept.tracks.is_empty()).then_some(kept)
    }

    fn write(&self, id: &str, kept: &KeptList) {
        let Some(file) = self.file(id) else { return };
        let part = file.with_extension("part");
        let written = std::fs::create_dir_all(self.0)
            .and_then(|()| std::fs::write(&part, serde_json::to_vec(kept)?))
            .and_then(|()| std::fs::rename(&part, &file));
        if let Err(e) = written {
            tracing::warn!(error = %e, "could not keep a list");
        }
    }

    /// Drop the oldest files past [`MAX_FILES`].
    fn trim(&self) {
        let Ok(files) = std::fs::read_dir(self.0) else { return };
        let mut files: Vec<_> = files
            .flatten()
            .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
            .collect();
        files.sort();
        for (_, file) in files.iter().take(files.len().saturating_sub(MAX_FILES)) {
            let _ = std::fs::remove_file(file);
        }
    }
}

impl Memory {
    /// What was found before for a list's track, without asking.
    fn known(&self, track: &Track) -> Option<Option<SongItem>> {
        self.songs.get(&song_query(track, "", false))
    }

    /// The songs from track `at` on that are already found, in the list's order, and the first track
    /// that isn't.
    fn found(&self, tracks: &[Track], at: usize) -> (Vec<SongItem>, usize) {
        let known = |t: &Track| self.known(t);
        let next = (at..tracks.len()).find(|&i| known(&tracks[i]).is_none());
        let next = next.unwrap_or(tracks.len());
        let songs = tracks.get(at..next).unwrap_or_default().iter().filter_map(known).flatten();
        // Two tracks can be one song there: the earlier one has it.
        let before: HashSet<String> = tracks[..at.min(tracks.len())]
            .iter()
            .filter_map(known)
            .flatten()
            .map(|s| s.video_id)
            .collect();
        let songs = songs.filter(|s| !before.contains(&s.video_id)).collect();
        (distinct(songs, |s: &SongItem| s.video_id.clone()), next)
    }

    /// The songs of a list from track `at` on, and where the next page starts. Tracks YouTube Music
    /// lacks are left out. `None` when the store or YouTube Music did not answer.
    ///
    /// It only waits: the list has to be claimed and searched by someone.
    pub async fn list_page(
        &self,
        id: &str,
        at: usize,
        wait: Wait,
    ) -> Option<(Vec<SongItem>, Option<usize>)> {
        loop {
            // Before looking, so an answer that lands in between is not missed.
            let heard = self.searches.listen(id);
            if let Some((_, tracks)) = self.lists.get(id) {
                let (songs, next) = self.found(&tracks, at);
                let whole = next >= tracks.len();
                // An empty page would read as the end of the list.
                let enough = !songs.is_empty() && (wait == Wait::First || next >= at + PAGE);
                if whole || enough || (heard.is_none() && !songs.is_empty()) {
                    return Some((songs, (!whole).then_some(next)));
                }
            }
            // With nobody looking any more, this is all there is.
            let _ = heard?.changed().await;
        }
    }

    /// A list is being opened from its start: what the store said since it was last open counts now.
    pub fn reopen(&self, id: &str) {
        if self.renewed.get(id) == Some(true) {
            self.renewed.put(id, false);
            self.lists.forget(id);
        }
    }
}

impl<Y: Catalog, W: Web> Engine<'_, Y, W> {
    /// The tracks of list `id`, off the disk when they are there: then the store is asked again a
    /// day later at most, and what it says is for the next time the list opens.
    async fn tracks_of(&self, lists: &Lists<'_>, id: &str) -> Option<Vec<Track>> {
        if let Some(t) = self.memory.lists.get(id) {
            return Some(t.1);
        }
        if let Some(kept) = lists.read(id) {
            let fresh = now().saturating_sub(kept.at) < DAY;
            for (track, song) in kept.tracks.iter().zip(kept.songs) {
                // A song YouTube Music lacked is looked for again when the list is.
                if let Some(song) = song.filter(|s| fresh || s.is_some()) {
                    self.memory.songs.put(&song_query(track, "", false), song);
                }
            }
            self.memory.lists.put(id, (kept.at, kept.tracks.clone()));
            return Some(kept.tracks);
        }
        let tracks = self.list_tracks(id).await?;
        self.memory.lists.put(id, (now(), tracks.clone()));
        Some(tracks)
    }

    fn keep(&self, lists: &Lists<'_>, id: &str, at: u64, tracks: Vec<Track>) {
        let songs = tracks
            .iter()
            .map(|t| {
                let unsure = self.memory.unsure.get(&song_query(t, "", false)) == Some(true);
                self.memory.known(t).filter(|_| !unsure)
            })
            .collect();
        lists.write(id, &KeptList { version: VERSION, at, tracks, songs });
    }

    /// Run a claimed search: the list's tracks, then a song for each, in order, as far as the pages
    /// asked for go. Ends early when YouTube Music stops answering.
    pub async fn search(&self, lists: &Lists<'_>, job: Job) {
        let id = job.id.as_str();
        loop {
            let seen = self.memory.searches.upto(id);
            let answered = self.search_to(lists, id, None).await;
            if !answered || self.memory.searches.finish(id, seen) {
                break;
            }
        }
        let at = self.memory.lists.get(id).map(|l| l.0);
        let id = id.to_owned();
        drop(job);
        if at.is_some_and(|at| now().saturating_sub(at) >= DAY) {
            self.renew(lists, &id).await;
        }
    }

    /// Look for the first songs of `lists` before they are opened, and for the whole of the first
    /// `whole` of them (`ArtistListResolver.preload`).
    pub async fn prepare(&self, lists: &Lists<'_>, ids: &[String], whole: usize) {
        for id in ids {
            if !self.search_to(lists, id, Some(FIRST)).await {
                return;
            }
        }
        for id in ids.iter().take(whole) {
            if !self.search_to(lists, id, Some(usize::MAX)).await {
                return;
            }
        }
    }

    /// `quiet`: how far to go for a list nobody opened; `None` goes as far as its pages ask.
    /// Whether everything asked was answered.
    async fn search_to(&self, lists: &Lists<'_>, id: &str, quiet: Option<usize>) -> bool {
        let Some(tracks) = self.tracks_of(lists, id).await else { return false };
        self.memory.searches.tick(id);
        let mut at = 0;
        let next = std::iter::from_fn(|| {
            let upto = quiet.unwrap_or_else(|| self.memory.searches.upto(id)).min(tracks.len());
            let i = (at..upto).find(|&i| self.memory.known(&tracks[i]).is_none())?;
            at = i + 1;
            Some(i)
        });
        let turns = match quiet {
            Some(_) => &self.memory.searches.quiet,
            None => &self.memory.searches.open,
        };
        let parallel = if quiet.is_some() { QUIET_SEARCHES } else { OPEN_SEARCHES };
        let tracks = &tracks;
        let mut answers = futures_util::stream::iter(next)
            .map(|i| async move {
                let _turn = turns.acquire().await;
                // Once more, for an answer lost on the way.
                self.play(&tracks[i]).await.is_some() || self.play(&tracks[i]).await.is_some()
            })
            .buffer_unordered(parallel);
        let (mut found, mut lost) = (0, 0);
        let asked_at = self.memory.lists.get(id).map_or_else(now, |l| l.0);
        while let Some(answered) = answers.next().await {
            self.memory.searches.tick(id);
            if !answered {
                lost += 1;
                if lost >= parallel {
                    break;
                }
                continue;
            }
            found += 1;
            if found % WRITE_EVERY == 0 {
                self.keep(lists, id, asked_at, tracks.clone());
            }
        }
        drop(answers);
        if found > 0 {
            self.keep(lists, id, asked_at, tracks.clone());
            lists.trim();
        }
        lost == 0
    }

    /// Ask the store for a list that was shown off the disk. The rows on screen stay as they are:
    /// what changed shows the next time it opens.
    async fn renew(&self, lists: &Lists<'_>, id: &str) {
        if let Some(tracks) = self.list_tracks(id).await {
            self.keep(lists, id, now(), tracks);
            self.memory.renewed.put(id, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Item;
    use crate::web::{Answer, Request};
    use crate::youtube::AlbumRead;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Finds "T<n>" after 100 ms, save every fifth, and says nothing from `mute` on.
    #[derive(Default)]
    struct Fake {
        asked: AtomicUsize,
        mute: Option<usize>,
        /// The search box offers every even one.
        offers: bool,
    }

    impl Catalog for Fake {
        async fn songs(&self, query: &str) -> Option<Vec<SongItem>> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(100)).await;
            let n: usize = query.strip_prefix("Me T")?.parse().ok()?;
            if self.mute.is_some_and(|m| n >= m) {
                return None;
            }
            let song = SongItem {
                video_id: format!("v{n}"),
                title: format!("T{n}"),
                artists: "Me".into(),
                ..SongItem::default()
            };
            Some(if n % 5 == 4 { Vec::new() } else { vec![song] })
        }
        async fn suggested(&self, query: &str) -> Option<Vec<SongItem>> {
            let n: usize = query.strip_prefix("Me T").filter(|_| self.offers)?.parse().ok()?;
            let song = SongItem {
                video_id: format!("s{n}"),
                title: format!("T{n}"),
                artists: "Me".into(),
                ..SongItem::default()
            };
            Some(if n % 2 == 0 { vec![song] } else { Vec::new() })
        }
        async fn albums(&self, _: &str) -> Option<Vec<Item>> {
            None
        }
        async fn playlists(&self, _: &str) -> Option<Vec<Item>> {
            None
        }
        async fn many_songs(&self, _: &str) -> Option<Vec<SongItem>> {
            None
        }
        async fn videos(&self, _: &str) -> Option<Vec<SongItem>> {
            None
        }
        async fn official_videos(&self, _: &str) -> Option<Vec<(SongItem, bool)>> {
            None
        }
        async fn artists(&self, _: &str) -> Option<Vec<Item>> {
            None
        }
        async fn album(&self, _: &str) -> Option<AlbumRead> {
            None
        }
        async fn playlist(&self, _: &str) -> Option<Vec<SongItem>> {
            None
        }
        async fn grid(&self, _: &str, _: Option<&str>) -> Option<Vec<Item>> {
            None
        }
    }

    struct Offline;

    impl Web for Offline {
        async fn send(&self, _: Request) -> Option<Answer> {
            None
        }
    }

    const ID: &str = "sp:list";

    fn tracks(n: usize) -> Vec<Track> {
        (0..n)
            .map(|n| Track { title: format!("T{n}"), artists: vec!["Me".into()], ms: None })
            .collect()
    }

    fn engine<'a>(yt: &'a Fake, memory: &'a Memory) -> Engine<'a, Fake, Offline> {
        Engine { yt, web: &Offline, memory, region: "us", language: "en" }
    }

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("aura-lists-{name}-{}", std::process::id()))
    }

    /// Open the list from `at`, searching it if nobody is.
    async fn page(
        e: &Engine<'_, Fake, Offline>,
        dir: &Path,
        at: usize,
        wait: Wait,
    ) -> Option<(Vec<SongItem>, Option<usize>)> {
        let lists = Lists(dir);
        let job = e.memory.searches.claim(ID, at);
        let search = async {
            if let Some(job) = job {
                e.search(&lists, job).await;
            }
            std::future::pending::<()>().await;
        };
        tokio::select! {
            p = e.memory.list_page(ID, at, wait) => p,
            () = search => None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_song_shows_without_waiting_for_the_page() {
        let (yt, memory, dir) = (Fake::default(), Memory::default(), folder("first"));
        memory.lists.put(ID, (now(), tracks(30)));
        let start = tokio::time::Instant::now();
        let (songs, next) = page(&engine(&yt, &memory), &dir, 0, Wait::First).await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_millis(100));
        assert_eq!(songs[0].video_id, "v0");
        assert!(next.is_some_and(|n| n < PAGE));
        let (songs, next) = page(&engine(&yt, &memory), &dir, 0, Wait::Page).await.unwrap();
        assert!(songs.len() >= 16 && next.is_some_and(|n| n >= PAGE));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(start_paused = true)]
    async fn a_list_searched_once_opens_whole_off_the_disk() {
        let (yt, memory, dir) = (Fake::default(), Memory::default(), folder("disk"));
        memory.lists.put(ID, (now(), tracks(30)));
        let e = engine(&yt, &memory);
        e.search(&Lists(&dir), memory.searches.claim(ID, 0).unwrap()).await;
        assert_eq!(yt.asked.load(Ordering::Relaxed), 30);

        let (yt, memory) = (Fake::default(), Memory::default());
        let (songs, next) = page(&engine(&yt, &memory), &dir, 0, Wait::First).await.unwrap();
        assert_eq!((songs.len(), next), (24, None));
        assert_eq!(yt.asked.load(Ordering::Relaxed), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(start_paused = true)]
    async fn a_song_left_unanswered_is_not_taken_for_a_missing_one() {
        let yt = Fake { mute: Some(3), ..Fake::default() };
        let (memory, dir) = (Memory::default(), folder("mute"));
        memory.lists.put(ID, (now(), tracks(30)));
        let e = engine(&yt, &memory);
        let (songs, next) = page(&e, &dir, 0, Wait::Page).await.unwrap();
        assert_eq!((songs.len(), next), (3, Some(3)));
        assert!(page(&e, &dir, 3, Wait::First).await.is_none());
        let yt = Fake::default();
        assert!(page(&engine(&yt, &memory), &dir, 3, Wait::First).await.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(start_paused = true)]
    async fn refused_searches_leave_what_the_search_box_offers() {
        let yt = Fake { mute: Some(0), offers: true, ..Fake::default() };
        let (memory, dir) = (Memory::default(), folder("refused"));
        memory.lists.put(ID, (now(), tracks(30)));
        let e = engine(&yt, &memory);
        e.search(&Lists(&dir), memory.searches.claim(ID, 0).unwrap()).await;
        let (songs, next) = memory.list_page(ID, 0, Wait::First).await.unwrap();
        assert_eq!((songs.len(), next), (15, None));
        assert!(yt.asked.load(Ordering::Relaxed) <= OPEN_SEARCHES);
        // The rest is not taken for missing: the next session looks for it.
        let kept = Lists(&dir).read(ID).unwrap();
        assert_eq!(kept.songs.iter().filter(|s| s.is_none()).count(), 15);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(start_paused = true)]
    async fn preparing_a_list_finds_its_first_songs_only() {
        let (yt, memory, dir) = (Fake::default(), Memory::default(), folder("quiet"));
        memory.lists.put(ID, (now(), tracks(30)));
        engine(&yt, &memory).prepare(&Lists(&dir), &[ID.to_owned()], 0).await;
        assert_eq!(yt.asked.load(Ordering::Relaxed), FIRST);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
