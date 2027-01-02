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
/// DJ Pro, the other way of mixing. Never both: with this one on, the switch above counts as off.
pub(crate) const PRO_SETTING: &str = "dj_pro";
/// DJ Pro is only in the betas for now: a stable version does not offer it. Who had it on in a beta
/// keeps the value, and hears the DJ transition meanwhile.
pub(crate) const PRO_OFFERED: bool = beta(env!("CARGO_PKG_VERSION"));

const fn beta(version: &str) -> bool {
    let (bytes, mut i) = (version.as_bytes(), 0);
    while i < bytes.len() {
        if bytes[i] == b'-' {
            return true;
        }
        i += 1;
    }
    false
}

/// A shorter song has nothing to leave out, and is mixed as without DJ Pro.
const PRO_FROM_SECS: f64 = 120.0;
/// The effects used last, so that a restart does not repeat them.
pub(crate) const MEMORY: &str = "dj_memory";
/// The playing song, the next one, and what was playing before.
const KEPT: usize = 4;
/// A song that just loaded has the connection to itself.
const MEASURE_AFTER: Duration = Duration::from_secs(8);

/// Whether songs are mixed at all, by the DJ transition or by DJ Pro.
pub(crate) fn saved_dj(db: &Db) -> bool {
    db.is_on(SETTING) || db.is_on(PRO_SETTING)
}

pub(crate) fn saved_dj_pro(db: &Db) -> bool {
    PRO_OFFERED && db.is_on(PRO_SETTING)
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

    /// Before the player loads a song: what is known already of where to let it in, and how long it is.
    pub(super) fn dj_coming(&self, id: &str, play_url: &str, secs: Option<f64>) {
        if saved_dj_pro(&self.db) && !self.dj_songs.has(play_url) {
            let facts = self.smart.dj_facts(id);
            self.player.set_dj_track(play_url, Track { facts, secs, ..Track::default() });
        }
    }

    /// The switch moved. A song already playing is learned about now.
    pub(crate) fn apply_dj(self: &Arc<Self>) {
        let on = saved_dj(&self.db);
        self.player.set_dj_pro(saved_dj_pro(&self.db));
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
            let pro = saved_dj_pro(&me.db)
                && song.stream.expected_secs.is_none_or(|secs| secs >= PRO_FROM_SECS);
            let learns = !known.is_some_and(|f| f.pro.is_some() || !pro) && measurable(&song);
            me.dj_tell(&song, known, learns).await;
            if !learns {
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
                measure(&stream.url, &stream.headers, &scratch, &AtomicBool::new(false), pro)
            });
            match measured.await {
                Ok(Ok(facts)) => {
                    tracing::debug!(video_id = %song.item.video_id, ?facts, "measured for the mix");
                    me.smart.keep_dj_facts(&song.item.video_id, &facts);
                    me.dj_tell(&song, Some(facts), false).await;
                }
                failed => {
                    if let Ok(Err(e)) = failed {
                        tracing::debug!(error = %e, "the song could not be measured");
                    }
                    me.dj_tell(&song, known, false).await;
                }
            }
        });
    }

    /// `measuring`: more of it is going to be known soon.
    async fn dj_tell(self: &Arc<Self>, song: &Handed, facts: Option<Facts>, measuring: bool) {
        let (smart, item) = (self.smart.clone(), song.item.clone());
        // Several memories are read for it.
        let (genre, kind) =
            tokio::task::spawn_blocking(move || smart.dj_genre(&item)).await.unwrap_or_default();
        // With the volumes leveled there is nothing left to match.
        let leveled =
            self.levels_volume().then(|| self.track_gain(song.loudness_db).unwrap_or(0.0));
        let loudness_db = song.loudness_db.filter(|_| leveled.is_none());
        let secs = song.stream.expected_secs;
        let talk = !is_song(&song.item)
            || song.stream.expected_secs.is_some_and(|secs| secs > *MEASURED_SECS.end());
        let track = Track { facts, measuring, genre, kind, talk, secs, loudness_db, leveled };
        self.player.set_dj_track(&song.play_url, track);
    }
}

/// Not a broadcast nor a show, one YouTube hosts included: it can be let in already under way.
pub(super) fn is_song(item: &SongItem) -> bool {
    !item.is_episode && !is_station(&item.video_id) && !is_url_id(&item.video_id)
}

fn measurable(song: &Handed) -> bool {
    // Nor a jingle or a long mix.
    is_song(&song.item) && song.stream.expected_secs.is_none_or(|s| MEASURED_SECS.contains(&s))
}

#[cfg(test)]
mod tests {
    #[test]
    fn dj_pro_is_only_in_the_betas() {
        assert!(super::beta("1.6.1-rc.12"));
        assert!(!super::beta("1.6.1"));
    }
}
