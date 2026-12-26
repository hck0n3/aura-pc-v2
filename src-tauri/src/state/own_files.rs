//! What the queue has of the user's own songs, kept true while their files are read and moved.

use std::collections::HashMap;
use std::sync::Arc;

use innertube::SongItem;
use tauri::Emitter;

use super::AppState;
use crate::local::SONG_PREFIX;

impl AppState {
    /// These files are called otherwise now: `(old, new)` paths or cloud ids.
    pub async fn own_moved(&self, moved: Vec<(String, String)>) {
        if moved.is_empty() {
            return;
        }
        tracing::info!(songs = moved.len(), "own music: files that moved keep what was theirs");
        let id = |p: String| format!("{SONG_PREFIX}{p}");
        let moved: HashMap<String, String> =
            moved.into_iter().map(|(old, new)| (id(old), id(new))).collect();
        let mut touched = false;
        {
            let mut q = self.queue.lock().await;
            let q = &mut *q;
            let current = q.current;
            for (i, row) in q.items.iter_mut().enumerate() {
                // The one playing keeps the name it was opened by.
                if let Some(new) = moved.get(&row.video_id).filter(|_| i != current) {
                    row.video_id = new.clone();
                    touched = true;
                }
            }
            for row in q.shuffle_orig.iter_mut().flatten() {
                if let Some(new) = moved.get(&row.video_id) {
                    row.video_id = new.clone();
                }
            }
        }
        if touched {
            self.emit_queue().await;
            self.persist_queue().await;
        }
        let _ = self.app.emit("own-moved", moved);
    }

    /// A song that was queued by its file name was read: the queue says what it is.
    pub async fn own_song_read(self: &Arc<Self>, path: &str) {
        let Some(track) = self.db.own_track(path) else { return };
        let read = crate::local::to_song(&track);
        let current = {
            let mut q = self.queue.lock().await;
            let q = &mut *q;
            for row in q.items.iter_mut().chain(q.shuffle_orig.iter_mut().flatten()) {
                if row.video_id == read.video_id {
                    *row = SongItem {
                        title: read.title.clone(),
                        artists: read.artists.clone(),
                        artist_id: read.artist_id.clone(),
                        album: read.album.clone(),
                        thumbnail: read.thumbnail.clone().or_else(|| row.thumbnail.take()),
                        duration: read.duration.clone().or_else(|| row.duration.take()),
                        ..std::mem::take(row)
                    };
                }
            }
            let playing = q.items.get(q.current).filter(|i| i.video_id == read.video_id);
            playing.cloned().map(|i| (i, q.current_client.clone().unwrap_or_default(), q.live))
        };
        let Some((item, client, live)) = current else { return };
        let _ = self.app.emit("now-playing", self.now_playing_json(&item, &client, live));
        self.media_show(&item);
        crate::windowtitle::apply(&self.app, Some(&item));
        self.emit_queue().await;
        self.persist_queue().await;
    }

    /// A cloud song began: what is not known of it yet is read now, not when its turn comes.
    pub(super) fn read_own_playing(self: &Arc<Self>, video_id: &str) {
        let Some(id) = crate::local::song_path(video_id) else { return };
        let unread = |t: crate::db::CloudTrack| !t.tagged || t.track.facts.gain.is_none();
        if self.db.cloud_track(id).is_some_and(unread) {
            tauri::async_runtime::spawn(crate::cloud::read_now(self.clone(), id.to_owned()));
        }
    }
}
