//! Offline mode: the player keeps to what is on this computer. The switch is the user's; when the
//! network goes on its own nothing is switched (that is only what the pages show, in
//! `offlinepolicy.ts`), but the queue still goes on with the songs that are here.

use std::path::Path;

use crate::db::Db;
use crate::orchestrator::PlaybackData;

pub const MANUAL: &str = "offline_mode";
/// Show the downloads, and jump to them, when there is no network. On unless switched off.
pub const AUTO: &str = "auto_offline_mode";

pub fn is_on(db: &Db) -> bool {
    db.get_setting(MANUAL).as_deref() == Some("true")
}

pub fn by_itself(db: &Db) -> bool {
    db.get_setting(AUTO).as_deref() != Some("false")
}

/// A file on this computer, not one in a cloud.
pub fn on_disk(video_id: &str) -> bool {
    crate::local::song_path(video_id).is_some_and(|p| !p.starts_with(crate::cloud::SCHEME))
}

/// What plays `video_id` with no network: its file, its download, or the user's own file of it.
pub fn copy(db: &Db, video_id: &str) -> Option<PlaybackData> {
    if let Some(path) = crate::local::song_path(video_id) {
        let file = if path.starts_with(crate::cloud::SCHEME) {
            crate::local_web::nearer_copy(db, path)
                .or_else(|| crate::cloud::offline::file_of(db, path))?
        } else {
            path.to_owned()
        };
        return here(db, video_id, path, &file);
    }
    crate::downloads::offline_copy(db, video_id)
        .or_else(|| {
            db.files_of(video_id).iter().find_map(|id| {
                let kept = crate::cloud::offline::file_of(db, id);
                here(db, video_id, id, kept.as_deref().unwrap_or(id))
            })
        })
        .or_else(|| crate::downloads::exported_copy(db, video_id))
}

fn here(db: &Db, video_id: &str, id: &str, file: &str) -> Option<PlaybackData> {
    if !Path::new(file).is_file() {
        return None;
    }
    let mut data = crate::local::playback_data(video_id, file).ok()?;
    data.loudness_db = data.loudness_db.or_else(|| db.own_loudness(id));
    Some(data)
}

/// The first song after `current` that plays.
pub fn next_of<T>(items: &[T], current: usize, plays: impl Fn(&T) -> bool) -> Option<usize> {
    items.iter().enumerate().skip(current + 1).find(|(_, i)| plays(i)).map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_goes_on_with_the_next_song_that_is_here() {
        let here = [true, false, false, true, true];
        assert_eq!(next_of(&here, 1, |h| *h), Some(3));
        assert_eq!(next_of(&here, 4, |h| *h), None, "never back to what was heard");
        assert_eq!(next_of(&here[..3], 0, |h| *h), None);
        assert_eq!(next_of::<bool>(&[], 0, |h| *h), None);
    }

    #[test]
    fn only_the_switch_turns_it_on() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        assert!(!is_on(&db));
        assert!(by_itself(&db));
        db.set_setting(MANUAL, "true");
        db.set_setting(AUTO, "false");
        assert!(is_on(&db));
        assert!(!by_itself(&db));
    }

    #[test]
    fn a_song_that_is_nowhere_here_has_no_copy() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        assert!(copy(&db, "dQw4w9WgXcQ").is_none());
        assert!(!on_disk("dQw4w9WgXcQ"));
    }
}
