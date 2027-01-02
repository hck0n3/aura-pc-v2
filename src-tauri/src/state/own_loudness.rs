//! How loud the user's own songs are, for the ones that do not say: YouTube tells it of its songs, and
//! a file only when it carries a ReplayGain tag. Without it they would play louder than the rest.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::AppState;
use crate::db::Db;
use crate::orchestrator::PlaybackData;

/// Somebody may be waiting for the song to start. What takes longer is there the next time.
const PATIENCE: Duration = Duration::from_millis(1_200);

impl Db {
    /// `bytes`: of the file about to be played, when it is one.
    fn heard_loudness(&self, id: &str, bytes: Option<i64>) -> Option<f64> {
        let sql =
            "SELECT loudness FROM heard_loudness WHERE video_id = ?1 AND bytes = ifnull(?2, bytes)";
        self.conn().query_row(sql, rusqlite::params![id, bytes], |r| r.get(0)).ok()
    }

    fn keep_heard_loudness(&self, id: &str, bytes: i64, loudness: f64) {
        let sql =
            "INSERT OR REPLACE INTO heard_loudness(video_id, bytes, loudness) VALUES(?1, ?2, ?3)";
        let _ = self.conn().execute(sql, rusqlite::params![id, bytes, loudness]);
    }
}

impl AppState {
    /// The same song, knowing how loud it is when that can be known. One that is still coming down
    /// from a cloud is not read for it: once it is whole on this computer it is a file like the others.
    pub(super) async fn own_loudness(&self, data: PlaybackData, secs: i64) -> PlaybackData {
        if data.loudness_db.is_some() {
            return data;
        }
        let id = data.video_id.clone();
        // A show or a station is not a song among others.
        if data.live
            || crate::podcast::is_url_id(&id)
            || crate::discover::live_radio::is_station(&id)
        {
            return PlaybackData { loudness_db: Some(0.0), ..data };
        }
        let bytes = std::fs::metadata(&data.stream_url).ok().filter(|m| m.is_file());
        let bytes = bytes.map(|m| m.len() as i64);
        let mut heard = self.db.heard_loudness(&id, bytes);
        if let Some(bytes) = bytes.filter(|_| heard.is_none() && secs > 0 && self.levels_volume()) {
            let (db, path) = (self.db.clone(), data.stream_url.clone());
            let listening = tokio::task::spawn_blocking(move || {
                let lufs = player::loudness::listen(&path, &scratch(), secs as f64);
                // One that cannot be heard is not tried again every time.
                let loudness = lufs.map_or(super::USUAL_LOUDNESS, |lufs| lufs + 14.0);
                db.keep_heard_loudness(&id, bytes, loudness);
                loudness
            });
            heard = tokio::time::timeout(PATIENCE, listening).await.ok().and_then(|h| h.ok());
        }
        PlaybackData { loudness_db: heard, ..data }
    }
}

/// Its own every time: the same song can be asked for twice at once.
fn scratch() -> std::path::PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("aura-loud-{}-{n}.pcm", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_heard_is_kept() {
        let path = std::env::temp_dir().join("aura-heard-loudness-test.sqlite");
        std::fs::remove_file(&path).ok();
        let db = Db::open(&path).unwrap();
        assert_eq!(db.heard_loudness("a", None), None);
        db.keep_heard_loudness("a", 10, 5.5);
        db.keep_heard_loudness("a", 20, 6.0);
        assert_eq!(db.heard_loudness("a", Some(20)), Some(6.0));
        assert_eq!(db.heard_loudness("a", None), Some(6.0), "while it comes from a cloud");
        assert_eq!(db.heard_loudness("a", Some(10)), None, "another file in its place");
        drop(db);
        std::fs::remove_file(&path).ok();
    }
}
