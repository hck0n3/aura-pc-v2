//! What the DJ mix needs to know of the songs around a change: how each one starts and ends, and
//! what kind of music it is. Port of `DjTrackFactsStore.kt` from Aura for Android. Nothing here
//! runs while the mix is off, and what is heard is never touched: a song is read again on the side.

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use innertube::SongItem;
use player::dj::{measure, Facts, Track};

use super::endless::{MEASURED_SECS, MEASURING};
use super::AppState;
use crate::db::Db;
use crate::discover::live_radio::is_station;
use crate::karaoke::PrepareRequest;
use crate::podcast::is_url_id;

pub(crate) const SETTING: &str = "dj_transition";
/// The effects used last, so that a restart does not repeat them.
pub(crate) const MEMORY: &str = "dj_memory";
/// The playing song, the next one, and what was playing before.
const KEPT: usize = 4;
/// A song that just loaded has the connection to itself.
const MEASURE_AFTER: Duration = Duration::from_secs(8);

/// Off unless asked for, as on Android.
pub(crate) fn saved_dj(db: &Db) -> bool {
    db.get_setting(SETTING).as_deref() == Some("true")
}

/// A song handed to the player.
#[derive(Clone)]
pub(super) struct Handed {
    item: SongItem,
    /// What the player was given, which is how it knows the song.
    play_url: String,
    stream: PrepareRequest,
    loudness_db: Option<f64>,
}

#[derive(Default)]
pub(super) struct Songs(std::sync::Mutex<VecDeque<Handed>>);

impl Songs {
    fn keep(&self, song: Handed) {
        let mut songs = self.0.lock().unwrap();
        songs.retain(|s| s.play_url != song.play_url);
        songs.truncate(KEPT - 1);
        songs.push_front(song);
    }

    /// The song the player knows by this address.
    pub(super) fn id_of(&self, play_url: &str) -> Option<String> {
        let songs = self.0.lock().unwrap();
        songs.iter().find(|s| s.play_url == play_url).map(|s| s.item.video_id.clone())
    }

    fn has(&self, play_url: &str) -> bool {
        self.0.lock().unwrap().iter().any(|s| s.play_url == play_url)
    }
}

impl AppState {
    /// The player got this song, to play now or next.
    pub(super) fn dj_handed(
        self: &Arc<Self>,
        item: &SongItem,
        play_url: &str,
        stream: &PrepareRequest,
        loudness_db: Option<f64>,
    ) {
        let song = Handed {
            item: item.clone(),
            play_url: play_url.to_owned(),
            stream: stream.clone(),
            loudness_db,
        };
        self.dj_songs.keep(song.clone());
        if saved_dj(&self.db) {
            self.dj_learn(song);
        }
    }

    /// The switch moved. A song already playing is learned about now.
    pub(crate) fn apply_dj(self: &Arc<Self>) {
        let on = saved_dj(&self.db);
        self.player.set_dj(on);
        if on {
            let songs: Vec<Handed> = self.dj_songs.0.lock().unwrap().iter().cloned().collect();
            songs.into_iter().for_each(|song| self.dj_learn(song));
        }
    }

    /// Tell the player what is known already, then measure the song if nobody has.
    fn dj_learn(self: &Arc<Self>, song: Handed) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let known = me.smart.dj_facts(&song.item.video_id);
            me.dj_tell(&song, known).await;
            if known.is_some() || !measurable(&song) {
                return;
            }
            tokio::time::sleep(MEASURE_AFTER).await;
            let _one_at_a_time = MEASURING.lock().await;
            // Skipped past, or switched off, while waiting.
            if !me.dj_songs.has(&song.play_url) || !saved_dj(&me.db) {
                return;
            }
            let stream = song.stream.clone();
            let measured = tokio::task::spawn_blocking(move || {
                let scratch = format!("aura-dj-{}.pcm", std::process::id());
                let scratch = std::env::temp_dir().join(scratch);
                measure(&stream.url, &stream.headers, &scratch, &AtomicBool::new(false))
            });
            match measured.await {
                Ok(Ok(facts)) => {
                    tracing::debug!(video_id = %song.item.video_id, ?facts, "measured for the mix");
                    me.smart.keep_dj_facts(&song.item.video_id, &facts);
                    me.dj_tell(&song, Some(facts)).await;
                }
                Ok(Err(e)) => tracing::debug!(error = %e, "the song could not be measured"),
                Err(_) => {}
            }
        });
    }

    async fn dj_tell(self: &Arc<Self>, song: &Handed, facts: Option<Facts>) {
        let (smart, item) = (self.smart.clone(), song.item.clone());
        // Several memories are read for it.
        let genre = tokio::task::spawn_blocking(move || smart.dj_genre(&item)).await;
        // With the volumes leveled there is nothing left to match.
        let leveled = self.track_gain(Some(0.0)).is_some();
        let track = Track {
            facts,
            genre: genre.unwrap_or_default(),
            loudness_db: song.loudness_db.filter(|_| !leveled),
        };
        self.player.set_dj_track(&song.play_url, track);
    }
}

fn measurable(song: &Handed) -> bool {
    let id = &song.item.video_id;
    // Not a broadcast, a jingle, a long mix or a show.
    !is_station(id)
        && !is_url_id(id)
        && song.stream.expected_secs.is_none_or(|s| MEASURED_SECS.contains(&s))
}
