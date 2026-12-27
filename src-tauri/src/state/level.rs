//! The user's own files at one volume: the ones that don't say how loud they are get measured as
//! they come up, the next songs of the queue included, so it is known before they are heard.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use innertube::SongItem;

use super::AppState;
use crate::karaoke::PrepareRequest;

/// How many songs behind the one playing are measured ahead.
const AHEAD: usize = 5;
/// A song that just began can still change its volume without it being noticed.
const JUST_BEGAN_SECS: f64 = 4.0;

/// One file at a time.
static MEASURING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

impl AppState {
    /// The player got this song, to play now or next.
    pub(super) fn level_learn(
        self: &Arc<Self>,
        item: &SongItem,
        stream: &PrepareRequest,
        loudness_db: Option<f64>,
    ) {
        // A tag that says so, or the volumes are left as they are.
        if self.track_gain(Some(0.0)).is_none() {
            return;
        }
        let file = PathBuf::from(&stream.upstream_url);
        let known = loudness_db.is_some() || !file.is_absolute();
        let (me, id) = (self.clone(), item.video_id.clone());
        tauri::async_runtime::spawn(async move {
            if !known {
                if let Some(level) = me.level_of(file).await {
                    me.level_known(&id, level).await;
                }
            }
            for file in me.level_ahead(&id).await {
                me.level_of(file).await;
            }
        });
    }

    async fn level_of(self: &Arc<Self>, file: PathBuf) -> Option<f64> {
        let _one_at_a_time = MEASURING.lock().await;
        let me = self.clone();
        let learnt = tokio::task::spawn_blocking(move || crate::own_level::learn(&me.db, &file));
        learnt.await.ok().flatten()
    }

    /// The files behind this song in the queue. None once another one plays.
    async fn level_ahead(&self, id: &str) -> Vec<PathBuf> {
        let q = self.queue.lock().await;
        if q.items.get(q.current).is_none_or(|i| i.video_id != id) {
            return Vec::new();
        }
        let next = q.items.iter().skip(q.current + 1).take(AHEAD);
        next.filter_map(|i| crate::local::song_path(&i.video_id))
            .filter(|path| !path.starts_with(crate::cloud::SCHEME))
            .map(PathBuf::from)
            .collect()
    }

    /// Now that it is known: for the song waiting its turn, and for one that only just began.
    async fn level_known(&self, id: &str, level: f64) {
        let mut q = self.queue.lock().await;
        let next =
            q.lookahead_loaded.and_then(|i| q.items.get(i)).is_some_and(|i| i.video_id == id);
        if next && q.lookahead_loudness_db == Some(None) {
            q.lookahead_loudness_db = Some(Some(level));
        }
        let playing = q.items.get(q.current).is_some_and(|i| i.video_id == id);
        if !playing || q.current_loudness_db.is_some() {
            return;
        }
        q.current_loudness_db = Some(level);
        drop(q);
        if f64::from_bits(self.latest_position.load(Ordering::SeqCst)) < JUST_BEGAN_SECS {
            self.reapply_gain().await;
        }
    }
}
