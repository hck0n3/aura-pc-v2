//! How loud the user's own files are, for the ones that carry no ReplayGain. Each is measured once,
//! when it is about to be heard (`state/level.rs`), and remembered by its name, size and date.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use rusqlite::OptionalExtension;

use crate::db::Db;
use crate::orchestrator::PlaybackData;

pub const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS own_levels (
        key      TEXT PRIMARY KEY,
        -- As YouTube's `loudnessDb`. NULL: nothing in it to measure.
        loudness REAL
    );
"#;

/// The same file wherever its folder goes. `None` when it is not on this disk.
pub fn key_of(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let changed = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(format!("{}:{changed}:{}", meta.len(), path.file_name()?.to_string_lossy()))
}

/// What was measured of it, or `None` if nobody has.
pub fn known(db: &Db, key: &str) -> Option<Option<f64>> {
    let sql = "SELECT loudness FROM own_levels WHERE key = ?1";
    db.conn().query_row(sql, [key], |r| r.get(0)).optional().ok()?
}

pub fn keep(db: &Db, key: &str, loudness: Option<f64>) {
    let sql = "INSERT OR REPLACE INTO own_levels(key, loudness) VALUES (?1, ?2)";
    if let Err(e) = db.conn().execute(sql, rusqlite::params![key, loudness]) {
        tracing::warn!(error = %e, "own music: a volume was not kept");
    }
}

/// The song with its measured level, where its file says none.
pub fn with_level(db: &Db, mut data: PlaybackData) -> PlaybackData {
    if data.loudness_db.is_none() {
        let level = key_of(Path::new(&data.stream_url)).and_then(|key| known(db, &key));
        data.loudness_db = level.flatten();
    }
    data
}

/// Listens to the whole file, unless it says or it is known. A file that can't be read counts as silent.
pub fn learn(db: &Db, path: &Path) -> Option<f64> {
    let key = key_of(path)?;
    if let Some(level) = known(db, &key) {
        return level;
    }
    if let Some(said) = crate::local::loudness_in(path) {
        return Some(said);
    }
    let scratch = std::env::temp_dir().join(format!("aura-level-{}.pcm", std::process::id()));
    let level =
        player::measure_loudness(&path.to_string_lossy(), &scratch, &AtomicBool::new(false))
            .inspect_err(|e| tracing::debug!(error = %e, "own music: a volume was not measured"))
            .ok()
            .flatten()
            // `loudnessDb` is how far from -14 LUFS a song is.
            .map(|lufs| lufs + 14.0);
    keep(db, &key, level);
    level
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two seconds of a 1 kHz tone at this peak, 16-bit stereo.
    fn wav(path: &Path, peak: f64) {
        let mut pcm = Vec::new();
        for i in 0..88_200 {
            let x = peak * (std::f64::consts::TAU * 1000.0 * f64::from(i) / 44_100.0).sin();
            let s = ((x * 32_767.0) as i16).to_le_bytes();
            pcm.extend([s[0], s[1], s[0], s[1]]);
        }
        let mut file = Vec::new();
        file.extend(b"RIFF");
        file.extend((36 + pcm.len() as u32).to_le_bytes());
        file.extend(b"WAVEfmt ");
        file.extend(16u32.to_le_bytes());
        file.extend([1, 0, 2, 0]);
        file.extend(44_100u32.to_le_bytes());
        file.extend(176_400u32.to_le_bytes());
        file.extend([4, 0, 16, 0]);
        file.extend(b"data");
        file.extend((pcm.len() as u32).to_le_bytes());
        file.extend(pcm);
        std::fs::write(path, file).unwrap();
    }

    #[test]
    fn a_file_without_replaygain_is_measured_once_and_found_again_where_it_moves() {
        let dir = std::env::temp_dir().join(format!("aura-own-level-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("moved")).unwrap();
        let db = Db::open(Path::new(":memory:")).unwrap();
        let (file, moved) = (dir.join("a.wav"), dir.join("moved/a.wav"));
        wav(&file, 10f64.powf(-20.0 / 20.0));
        let data = |path: &Path| {
            let path = path.to_string_lossy().into_owned();
            with_level(&db, crate::local::playback_of("LOCAL:a", path, "local"))
        };
        assert_eq!(data(&file).loudness_db, None);
        let level = learn(&db, &file).unwrap();
        assert!((level + 6.0).abs() < 0.2, "{level}");
        assert_eq!(data(&file).loudness_db, Some(level));

        std::fs::rename(&file, &moved).unwrap();
        assert_eq!(data(&moved).loudness_db, Some(level));
        // Something else under that name.
        wav(&moved, 0.0);
        std::fs::write(dir.join("other.wav"), b"not music").unwrap();
        assert_eq!(learn(&db, &dir.join("other.wav")), None);
        let key = key_of(&dir.join("other.wav")).unwrap();
        assert_eq!(known(&db, &key), Some(None), "it is not tried on every play");
        let _ = std::fs::remove_dir_all(dir);
    }
}
