//! Data saver: the smallest sound, and nothing fetched that was not asked for (music videos, moving
//! covers, the next song ahead of time, mixes between songs, scrobbles). What the user chose for
//! each of those stays saved, and comes back when this goes off.

use innertube::models::player::AudioQuality;

use crate::db::Db;

pub const SETTING: &str = "data_saver";

pub fn is_on(db: &Db) -> bool {
    db.get_setting(SETTING).as_deref() == Some("true")
}

/// The sound to ask for: what the user picked, or the smallest while saving.
pub fn quality(db: &Db) -> AudioQuality {
    match db.get_setting("quality").as_deref() {
        _ if is_on(db) => AudioQuality::Low,
        Some("LOW") => AudioQuality::Low,
        Some("AUTO") => AudioQuality::Auto,
        _ => AudioQuality::High,
    }
}

/// Whether songs bring their music video.
pub fn music_videos(db: &Db) -> bool {
    !is_on(db) && db.is_on("music_videos")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn saving_takes_the_smallest_of_everything_and_gives_it_back() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set_setting("quality", "HIGH");
        db.set_setting("music_videos", "true");
        db.set_setting("crossfade", "true");
        db.set_setting("lastfm_config", r#"{"enabled":true}"#);

        db.set_setting(SETTING, "true");
        assert_eq!(quality(&db), AudioQuality::Low);
        assert!(!music_videos(&db) && !crate::state::wants_video(&db));
        assert_eq!(crate::state::saved_crossfade(&db), None);
        assert!(!crate::lastfm::ScrobbleConfig::load(&db).enabled);

        db.set_setting(SETTING, "false");
        assert_eq!(quality(&db), AudioQuality::High);
        assert!(music_videos(&db) && crate::state::wants_video(&db));
        assert!(crate::state::saved_crossfade(&db).is_some());
        assert!(crate::lastfm::ScrobbleConfig::load(&db).enabled);
    }
}
