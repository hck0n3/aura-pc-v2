//! Which songs were made with AI: Aura's own list of channels, and what YouTube itself says of a song,
//! asked once every two weeks and kept.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use aura_reco::ai_music::{decode, encode, Knowledge, Note, Own, Track, MAX_ASKED, MAX_NOTES};
use aura_reco::request::song::Song;
use aura_reco::types::{Artist, DAY_MS};
use futures_util::StreamExt;
use innertube::{Clients, InnerTube, SongItem};
use tokio::sync::Notify;
use tokio::time::{timeout, Duration, Instant};

use super::youtube::{song_of, YouTube};
use crate::db::Db;
use crate::music_facts::now_ms;

const NOTES: &str = "ai_music_notes";
const AT_ONCE: usize = 30;
/// So many failures in a row mean YouTube is not answering: leave it alone for a while.
const PAUSE: Duration = Duration::from_secs(60);

static LISTED: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    include_str!("../../assets/ai_artists.txt").lines().filter(|l| !l.trim().is_empty()).collect()
});
/// The songs being asked about now, and the sound of each answer.
static ASKING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);
static ANSWERED: Notify = Notify::const_new();
static PAUSED_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

fn asking() -> MutexGuard<'static, HashSet<String>> {
    ASKING.lock().unwrap_or_else(|e| e.into_inner())
}

fn artists(song: &Song) -> Vec<Artist> {
    song.artists.iter().map(|a| Artist { id: a.id.clone(), name: a.name.clone() }).collect()
}

/// What is known now, without asking anyone.
pub fn known(db: &Db) -> Knowledge<'static> {
    let notes = db.reco(NOTES).into_iter().filter_map(|(id, row)| Some((id, decode(&row)?)));
    let followed = crate::taste::followed(db).into_iter().map(|f| f.artist);
    let kept: Vec<Artist> = db
        .kept_songs()
        .iter()
        .filter_map(|json| serde_json::from_str::<SongItem>(json).ok())
        .flat_map(|item| artists(&song_of(&item)))
        .chain(followed)
        .collect();
    Knowledge::new(&LISTED, notes.collect(), Own::new(&kept))
}

pub fn is_ai(known: &Knowledge, song: &Song) -> bool {
    known.is_ai(&Track { id: &song.id, artists: &artists(song) })
}

pub fn is_answered(known: &Knowledge, song: &Song) -> bool {
    known.is_answered(&Track { id: &song.id, artists: &artists(song) })
}

/// Asks YouTube about the songs nothing is known of, and waits up to `wait` for the answers. What
/// arrives later is kept all the same.
pub async fn learn(youtube: &YouTube, songs: &[Song], wait: Duration) {
    let paused = *PAUSED_UNTIL.lock().unwrap_or_else(|e| e.into_inner());
    if songs.is_empty() || paused.is_some_and(|until| Instant::now() < until) {
        return;
    }
    let today = now_ms() / DAY_MS;
    let known = known(&youtube.db);
    let mut wanted = HashSet::new();
    let ask: Vec<Song> = songs
        .iter()
        .filter(|s| known.worth_asking(&Track { id: &s.id, artists: &artists(s) }, today))
        .filter(|s| wanted.insert(s.id.clone()))
        .take(MAX_ASKED)
        .filter(|s| asking().insert(s.id.clone()))
        .cloned()
        .collect();
    if !ask.is_empty() {
        let (it, clients, db) = (youtube.it.clone(), youtube.clients.clone(), youtube.db.clone());
        tokio::spawn(ask_all(it, clients, db, ask, today));
    }
    let answered = async {
        loop {
            let one_more = ANSWERED.notified();
            if asking().is_disjoint(&wanted) {
                return;
            }
            one_more.await;
        }
    };
    let _ = timeout(wait, answered).await;
}

async fn ask_all(it: InnerTube, clients: Clients, db: Arc<Db>, songs: Vec<Song>, today: i64) {
    let ids: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();
    let mut failures = 0;
    if let Some(web) = clients.get("WEB") {
        let mut answers = futures_util::stream::iter(songs)
            .map(|song| {
                let it = it.clone();
                async move { (it.made_with_ai(web, &song.id).await.ok().flatten(), song) }
            })
            .buffer_unordered(AT_ONCE);
        while let Some((ai, song)) = answers.next().await {
            if let Some(ai) = ai {
                failures = 0;
                let artist_id = song.artists.first().and_then(|a| a.id.clone());
                let note = encode(&Note { ai, day: today, artist_id });
                db.reco_put(NOTES, &[(song.id.clone(), note)]);
            } else {
                failures += 1;
                if failures >= AT_ONCE {
                    let until = Some(Instant::now() + PAUSE);
                    *PAUSED_UNTIL.lock().unwrap_or_else(|e| e.into_inner()) = until;
                    break;
                }
            }
            asking().remove(&song.id);
            ANSWERED.notify_waiters();
        }
    }
    {
        let mut asking = asking();
        ids.iter().for_each(|id| {
            asking.remove(id);
        });
    }
    ANSWERED.notify_waiters();
    trim(&db);
}

/// The songs of `songs` that are not made with AI. `spare` are never left out.
pub async fn without(
    youtube: &YouTube,
    songs: Vec<Song>,
    wait: Duration,
    spare: impl Fn(&Song) -> bool,
) -> Vec<Song> {
    learn(youtube, &songs, wait).await;
    let known = known(&youtube.db);
    songs.into_iter().filter(|s| spare(s) || !is_ai(&known, s)).collect()
}

fn trim(db: &Db) {
    if db.reco(NOTES).len() <= MAX_NOTES {
        return;
    }
    db.reco_edit(NOTES, |rows| {
        let day = |row: &String| decode(row).map_or(0, |n| n.day);
        let mut days: HashMap<i64, Vec<String>> = HashMap::new();
        for (id, row) in rows.iter() {
            days.entry(day(row)).or_default().push(id.clone());
        }
        let mut oldest: Vec<_> = days.into_iter().collect();
        oldest.sort_unstable();
        let extra = rows.len() - MAX_NOTES;
        for id in oldest.into_iter().flat_map(|(_, ids)| ids).take(extra) {
            rows.remove(&id);
        }
    });
}
