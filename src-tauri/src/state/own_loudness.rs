//! How loud the user's own songs are, for the ones that do not say: YouTube tells it of its songs, and
//! a file only when it carries a ReplayGain tag. Without it they would play louder than the rest.

use std::time::Duration;

use super::AppState;
use crate::db::Db;
use crate::orchestrator::PlaybackData;

/// Until a song was listened to it is taken for one of the usual ones, as `loudnessDb` counts.
const USUAL: f64 = 4.0;
/// Somebody may be waiting for the song to start. What takes longer is there the next time.
const PATIENCE: Duration = Duration::from_millis(1_200);

impl Db {
    fn heard_loudness(&self, id: &str) -> Option<f64> {
        let sql = "SELECT loudness FROM heard_loudness WHERE video_id = ?1";
        self.0.lock().unwrap().query_row(sql, [id], |r| r.get(0)).ok()
    }

    fn keep_heard_loudness(&self, id: &str, loudness: f64) {
        let sql = "INSERT OR REPLACE INTO heard_loudness(video_id, loudness) VALUES(?1, ?2)";
        let _ = self.0.lock().unwrap().execute(sql, rusqlite::params![id, loudness]);
    }
}

impl AppState {
    /// The same song, knowing how loud it is. One that is still coming down from a cloud is not read
    /// for it: once it is whole on this computer it is a file like the others.
    pub(super) async fn own_loudness(&self, data: PlaybackData, secs: i64) -> PlaybackData {
        if data.loudness_db.is_some() || !self.levels_volume() {
            return data;
        }
        let id = data.video_id.clone();
        if let Some(heard) = self.db.heard_loudness(&id) {
            return PlaybackData { loudness_db: Some(heard), ..data };
        }
        let mut heard = None;
        if data.stream_client == "local" && secs > 0 {
            let (db, path) = (self.db.clone(), data.stream_url.clone());
            let listening = tokio::task::spawn_blocking(move || {
                let scratch = scratch_of(&id);
                let lufs = player::loudness::listen(&path, &scratch, secs as f64)?;
                let loudness = lufs + 14.0;
                db.keep_heard_loudness(&id, loudness);
                Some(loudness)
            });
            heard =
                tokio::time::timeout(PATIENCE, listening).await.ok().and_then(|h| h.ok()).flatten();
        }
        PlaybackData { loudness_db: Some(heard.unwrap_or(USUAL)), ..data }
    }
}

/// Its own for every song: the next one can be listened to while this one still is.
fn scratch_of(id: &str) -> std::path::PathBuf {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    std::env::temp_dir().join(format!("aura-loud-{}-{:x}.pcm", std::process::id(), hasher.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_heard_is_kept() {
        let path = std::env::temp_dir().join("aura-heard-loudness-test.sqlite");
        std::fs::remove_file(&path).ok();
        let db = Db::open(&path).unwrap();
        assert_eq!(db.heard_loudness("a"), None);
        db.keep_heard_loudness("a", 5.5);
        db.keep_heard_loudness("a", 6.0);
        assert_eq!(db.heard_loudness("a"), Some(6.0));
        drop(db);
        std::fs::remove_file(&path).ok();
    }
}
