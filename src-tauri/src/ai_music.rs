//! Which songs were made with AI, so the smart queue leaves them out. Two sources: a list of
//! artists known for it, and the note YouTube itself puts on a song. The host side of Android's
//! `AiMusic`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use aura_reco::types::{key, Artist, Song, DAY_MS};
use innertube::{Clients, InnerTube};

use crate::db::Db;
use crate::music_facts::now_ms;
use crate::taste;

const NOTES: &str = "ai_music_notes";
const CLEAN_DAYS: i64 = 14;
const MAX_NOTES: usize = 6_000;
const ARTIST_MIN_MARKED: usize = 3;
const MAX_ASKED: usize = 60;
const PARALLEL: usize = 30;
const PAUSE_AFTER_FAILURES_MS: i64 = 60_000;

/// How long a batch waits for the answers.
pub const WAIT: Duration = Duration::from_millis(2_500);
/// The same, for the songs behind one that was just chosen.
pub const START_WAIT: Duration = Duration::from_millis(800);

static LISTED: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    include_str!("../assets/ai_artists.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
});
static FAILURES: AtomicUsize = AtomicUsize::new(0);
static PAUSED_UNTIL: AtomicI64 = AtomicI64::new(0);

/// What YouTube said about one song.
#[derive(Debug, Clone, PartialEq)]
struct Note {
    ai: bool,
    artist_id: Option<String>,
    day: i64,
}

impl Note {
    fn encode(&self) -> String {
        let artist = self.artist_id.as_deref().unwrap_or_default();
        format!("{} {} {artist}", u8::from(self.ai), self.day).trim_end().to_owned()
    }

    fn decode(row: &str) -> Option<Self> {
        let mut parts = row.split(' ');
        let ai = parts.next()? == "1";
        let day = parts.next()?.parse().ok()?;
        Some(Self { ai, day, artist_id: parts.next().map(str::to_owned) })
    }
}

/// Everything known at one moment.
#[derive(Default)]
struct Knowledge {
    notes: HashMap<String, Note>,
    learned: HashSet<String>,
    own_ids: HashSet<String>,
    own_names: HashSet<String>,
}

impl Knowledge {
    fn read(db: &Db) -> Self {
        let notes: HashMap<String, Note> = db
            .reco(NOTES)
            .into_iter()
            .filter_map(|(id, v)| Some((id, Note::decode(&v)?)))
            .collect();
        let mut seen: HashMap<&str, (usize, usize)> = HashMap::new();
        for note in notes.values() {
            if let Some(artist) = &note.artist_id {
                let (marked, all) = seen.entry(artist).or_default();
                *marked += usize::from(note.ai);
                *all += 1;
            }
        }
        let learned = seen
            .into_iter()
            .filter(|(_, (marked, all))| *marked >= ARTIST_MIN_MARKED && marked * 2 > *all)
            .map(|(artist, _)| artist.to_owned())
            .collect();
        let (own_ids, own_names) = taste::own_artists(db);
        Self { notes, learned, own_ids, own_names }
    }

    /// The listener follows or likes them: whatever they are, they stay.
    fn is_own(&self, artist: &Artist) -> bool {
        match artist.id.as_deref().filter(|id| !id.trim().is_empty()) {
            Some(id) => self.own_ids.contains(id),
            None => self.own_names.contains(&key(&artist.name)),
        }
    }

    fn spares(&self, song: &Song) -> bool {
        song.artists.iter().any(|a| self.is_own(a))
    }

    fn is_ai(&self, song: &Song) -> bool {
        let artist = song.artists.first().and_then(|a| a.id.as_deref());
        !self.spares(song)
            && (self.notes.get(&song.id).is_some_and(|n| n.ai)
                || artist.is_some_and(|id| LISTED.contains(id) || self.learned.contains(id)))
    }

    fn worth_asking<'a>(&self, songs: &'a [Song], today: i64) -> Vec<&'a Song> {
        let mut seen = HashSet::new();
        let fresh = |n: &Note| (0..CLEAN_DAYS).contains(&(today - n.day));
        songs
            .iter()
            .filter(|s| {
                s.id.len() == 11
                    && !self.is_ai(s)
                    && !self.spares(s)
                    && !self.notes.get(&s.id).is_some_and(fresh)
                    && seen.insert(s.id.as_str())
            })
            .take(MAX_ASKED)
            .collect()
    }
}

/// The songs made with AI among `songs`. `chosen`: what the listener picked; when that is AI itself,
/// its artists are spared. What is still unknown is asked in the background past `wait`.
pub async fn made_with_ai(
    db: &Arc<Db>,
    it: &InnerTube,
    clients: &Clients,
    chosen: &[Song],
    songs: &[Song],
    wait: Duration,
) -> HashSet<String> {
    let all: Vec<Song> = chosen.iter().chain(songs).cloned().collect();
    let before = Knowledge::read(db);
    let today = now_ms() / DAY_MS;
    let ask: VecDeque<(String, Option<String>)> = before
        .worth_asking(&all, today)
        .into_iter()
        .map(|s| (s.id.clone(), s.artists.first().and_then(|a| a.id.clone())))
        .collect();
    let known = if ask.is_empty() || now_ms() < PAUSED_UNTIL.load(Ordering::Relaxed) {
        before
    } else {
        let (db2, it, clients) = (db.clone(), it.clone(), clients.clone());
        let asking = tokio::spawn(async move { ask_all(&db2, &it, &clients, ask, today).await });
        let _ = tokio::time::timeout(wait, asking).await;
        Knowledge::read(db)
    };
    let mut spared = HashSet::new();
    if chosen.iter().any(|s| known.is_ai(s)) {
        spared.extend(chosen.iter().flat_map(|s| &s.artists).filter_map(|a| a.id.clone()));
    }
    let is_spared =
        |s: &Song| s.artists.iter().any(|a| a.id.as_ref().is_some_and(|id| spared.contains(id)));
    songs.iter().filter(|s| known.is_ai(s) && !is_spared(s)).map(|s| s.id.clone()).collect()
}

async fn ask_all(
    db: &Db,
    it: &InnerTube,
    clients: &Clients,
    ask: VecDeque<(String, Option<String>)>,
    today: i64,
) {
    use futures_util::StreamExt;
    let Some(web) = clients.get("WEB") else { return };
    let mut answers = futures_util::stream::iter(ask)
        .map(|(id, artist_id)| async move {
            if now_ms() < PAUSED_UNTIL.load(Ordering::Relaxed) {
                return None;
            }
            match it.made_with_ai(web, &id).await {
                Ok(Some(ai)) => {
                    FAILURES.store(0, Ordering::Relaxed);
                    Some((id, Note { ai, artist_id, day: today }))
                }
                _ => {
                    if FAILURES.fetch_add(1, Ordering::Relaxed) + 1 >= PARALLEL {
                        FAILURES.store(0, Ordering::Relaxed);
                        PAUSED_UNTIL.store(now_ms() + PAUSE_AFTER_FAILURES_MS, Ordering::Relaxed);
                    }
                    None
                }
            }
        })
        .buffer_unordered(PARALLEL);
    // Written as they come: whoever stopped waiting still finds what had arrived.
    while let Some(answer) = answers.next().await {
        if let Some((id, note)) = answer {
            db.reco_put(NOTES, &[(id, note.encode())]);
        }
    }
    db.reco_edit(NOTES, |rows| {
        if rows.len() <= MAX_NOTES {
            return;
        }
        let mut by_day: Vec<(i64, String)> =
            rows.iter().map(|(id, v)| (Note::decode(v).map_or(0, |n| n.day), id.clone())).collect();
        by_day.sort();
        for (_, id) in by_day.iter().take(rows.len() - MAX_NOTES) {
            rows.remove(id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: Option<&str>) -> Song {
        Song {
            id: id.into(),
            artists: vec![Artist { id: artist.map(str::to_owned), name: "Alguien".into() }],
            ..Song::default()
        }
    }

    fn note(ai: bool) -> Note {
        Note { ai, artist_id: Some("UCx".into()), day: 20_000 }
    }

    #[test]
    fn an_artist_marked_three_times_and_mostly_is_ai() {
        let mut k = Knowledge::default();
        assert!(!k.is_ai(&song("aaaaaaaaaaa", Some("UCx"))));
        k.notes.insert("aaaaaaaaaaa".into(), note(true));
        assert!(k.is_ai(&song("aaaaaaaaaaa", Some("UCx"))));
        assert!(!k.is_ai(&song("bbbbbbbbbbb", Some("UCx"))));
        k.own_ids.insert("UCx".into());
        assert!(!k.is_ai(&song("aaaaaaaaaaa", Some("UCx"))), "the listener's own artists stay");
    }

    #[test]
    fn listed_artists_are_ai_and_notes_survive_the_disk() {
        let listed = LISTED.iter().next().unwrap();
        assert!(Knowledge::default().is_ai(&song("aaaaaaaaaaa", Some(listed))));
        for n in [note(true), Note { artist_id: None, ..note(false) }] {
            assert_eq!(Note::decode(&n.encode()), Some(n));
        }
    }

    #[test]
    fn a_song_is_not_asked_about_twice_in_two_weeks() {
        let mut k = Knowledge::default();
        let songs = [song("aaaaaaaaaaa", None), song("bbbbbbbbbbb", None)];
        assert_eq!(k.worth_asking(&songs, 20_001).len(), 2);
        k.notes.insert("aaaaaaaaaaa".into(), note(false));
        assert_eq!(k.worth_asking(&songs, 20_001).len(), 1);
        assert_eq!(k.worth_asking(&songs, 20_014).len(), 2);
    }
}
