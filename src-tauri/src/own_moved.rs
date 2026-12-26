//! A file of the user's own music that was moved or renamed is still the same song: its likes, its
//! place in playlists and what was heard of it go with it.
//!
//! A song that leaves the collection is written down in `own_lost` with its size and date, which
//! moving a file does not change. When a file with the same ones turns up, that day or the next year,
//! it is that song.

use std::collections::HashMap;

use rusqlite::Transaction;

use crate::db::Db;
use crate::local::SONG_PREFIX;
use crate::own::Source;

pub const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS own_lost (
        id    TEXT PRIMARY KEY,
        key   TEXT NOT NULL,
        name  TEXT NOT NULL,
        added INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS own_lost_key ON own_lost(key);
"#;

/// What a source's songs are, and what tells one file from another there.
fn table(source: Source) -> (&'static str, &'static str, &'static str, &'static str) {
    match source {
        Source::Local => ("local_tracks", "path", "path", "size || ':' || mtime"),
        Source::Cloud => ("cloud_tracks", "id", "file", "fingerprint"),
    }
}

fn name_of(place: &str) -> &str {
    place.rsplit(['/', '\\']).next().unwrap_or(place)
}

/// Before these songs leave the collection.
pub fn remember(tx: &Transaction, source: Source, ids: &[String]) {
    let (table, id, place, key) = table(source);
    let sql = format!(
        "INSERT OR REPLACE INTO own_lost(id, key, name, added)
         SELECT {id}, {key}, {place}, added FROM {table} WHERE {id} = ?1 AND size > 0"
    );
    for lost in ids {
        let _ = tx.prepare_cached(&sql).and_then(|mut q| q.execute([lost]));
    }
}

/// The songs that left and are there again under another name: gives each its own back. Answers the
/// old and the new path of each.
pub fn adopt(db: &Db, source: Source) -> Vec<(String, String)> {
    let (table, id, place, key) = table(source);
    let mut conn = db.conn();
    let Ok(tx) = conn.transaction() else { return Vec::new() };
    let none = tx.query_row("SELECT 1 FROM own_lost LIMIT 1", [], |_| Ok(())).is_err();
    if none {
        return Vec::new();
    }
    let sql = format!(
        "SELECT l.id, l.name, l.added, t.{id}, t.{place}
         FROM {table} t JOIN own_lost l ON l.key = {key}"
    );
    /// Where a lost song is now, and whether its file is called the same.
    type Heir = (String, bool, i64);
    let mut heirs: HashMap<String, Heir> = HashMap::new();
    {
        let Ok(mut stmt) = tx.prepare(&sql) else { return Vec::new() };
        let Ok(mut rows) = stmt.query([]) else { return Vec::new() };
        while let Ok(Some(r)) = rows.next() {
            let row = (|| -> rusqlite::Result<(String, String, i64, String, String)> {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })();
            let Ok((old, was, added, new, now)) = row else { continue };
            // Back in its place, it is nobody else's.
            let same = old == new || name_of(&was) == name_of(&now);
            let had = heirs.get(&old);
            if old == new || had.is_none_or(|(at, named, _)| *at != old && !named && same) {
                heirs.insert(old, (new, same, added));
            }
        }
    }
    let mut moved = Vec::new();
    for (old, (new, _, added)) in heirs {
        let _ = tx.execute("DELETE FROM own_lost WHERE id = ?1", [&old]);
        let _ = tx.execute(
            &format!("UPDATE {table} SET added = ?2 WHERE {id} = ?1 AND ?2 > 0"),
            rusqlite::params![new, added],
        );
        if old != new {
            hand_over(&tx, &old, &new);
            moved.push((old, new));
        }
    }
    match tx.commit() {
        Ok(()) => moved,
        Err(e) => {
            tracing::warn!(error = %e, "own music: moved files were not followed");
            Vec::new()
        }
    }
}

/// Everything the user did with the song `old`, to `new`.
fn hand_over(tx: &Transaction, old: &str, new: &str) {
    let ids = [format!("{SONG_PREFIX}{old}"), format!("{SONG_PREFIX}{new}")];
    for table in ["liked_songs", "listen_songs", "local_playlist_tracks"] {
        let sql = format!(
            "UPDATE OR IGNORE {table} SET video_id = ?2,
                song_json = json_set(song_json, '$.video_id', ?2) WHERE video_id = ?1"
        );
        let _ = tx.execute(&sql, [&ids[0], &ids[1]]);
    }
    for table in ["listens", "lyrics_cache"] {
        let sql = format!("UPDATE OR IGNORE {table} SET video_id = ?2 WHERE video_id = ?1");
        let _ = tx.execute(&sql, [&ids[0], &ids[1]]);
    }
    // What the new one had already stays, and the old one's is not there twice.
    for table in ["liked_songs", "listen_songs", "local_playlist_tracks", "lyrics_cache"] {
        let _ = tx.execute(&format!("DELETE FROM {table} WHERE video_id = ?1"), [&ids[0]]);
    }
    let _ = tx.execute("UPDATE OR IGNORE cloud_kept SET id = ?2 WHERE id = ?1", [old, new]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{Facts, LocalTrack};

    fn track(path: &str, size: i64, mtime: i64) -> LocalTrack {
        LocalTrack {
            path: path.into(),
            title: "Uno".into(),
            artist: "Ana".into(),
            album: "Primero".into(),
            album_key: "k".into(),
            album_artist: None,
            track_no: 0,
            disc_no: 0,
            duration_secs: 100,
            cover: None,
            mtime,
            facts: Facts { size, ..Facts::default() },
        }
    }

    #[test]
    fn a_moved_file_keeps_what_was_done_with_it() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        db.put_local_tracks(&[track("/m/uno.flac", 10, 5), track("/m/dos.flac", 11, 5)]);
        let song = r#"{"video_id":"LOCAL:/m/uno.flac","title":"Uno"}"#;
        db.set_liked("LOCAL:/m/uno.flac", Some((song, 7)));
        db.record_listen("LOCAL:/m/uno.flac", song, 9, 60);

        db.delete_local_tracks(&["/m/uno.flac".into(), "/m/dos.flac".into()]);
        assert!(adopt(&db, Source::Local).is_empty(), "nothing took their place yet");
        db.put_local_tracks(&[track("/n/01 uno.flac", 10, 5), track("/n/tres.flac", 11, 6)]);
        let moved = adopt(&db, Source::Local);
        assert_eq!(moved, [("/m/uno.flac".to_owned(), "/n/01 uno.flac".to_owned())]);
        assert!(db.is_liked("LOCAL:/n/01 uno.flac") && !db.is_liked("LOCAL:/m/uno.flac"));
        assert_eq!(db.recent_listens(9)[0].0, "LOCAL:/n/01 uno.flac");
        let json = db.listened_song("LOCAL:/n/01 uno.flac").unwrap();
        assert!(json.contains("/n/01 uno.flac"));
        assert!(adopt(&db, Source::Local).is_empty());
    }

    #[test]
    fn a_file_that_comes_back_is_itself_and_not_its_copy() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        db.put_local_tracks(&[track("/m/uno.flac", 10, 5), track("/copy/uno.flac", 10, 5)]);
        db.set_liked("LOCAL:/m/uno.flac", Some((r#"{"video_id":"x"}"#, 7)));
        db.delete_local_tracks(&["/m/uno.flac".into()]);
        db.put_local_tracks(&[track("/m/uno.flac", 10, 5)]);
        assert!(adopt(&db, Source::Local).is_empty());
        assert!(db.is_liked("LOCAL:/m/uno.flac"));
    }
}
