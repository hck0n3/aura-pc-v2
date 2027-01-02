//! What the listener did with their own songs: liked them, played them, kept them for offline.
//!
//! It changes with every song that plays, so it is not part of the index (`own.rs`): a question that
//! needs it reads it, and it only holds the songs something was done with.

use std::collections::HashMap;

use serde::Deserialize;

use crate::db::Db;
use crate::own::Source;

/// Only the songs with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Liked,
    Played,
    Kept,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Marked {
    /// When it was liked, in milliseconds.
    pub liked: Option<i64>,
    pub plays: u32,
    /// Seconds listened to, and when it was last.
    pub heard: i64,
    pub last: i64,
    pub kept: bool,
}

impl Marked {
    pub fn has(&self, mark: Mark) -> bool {
        match mark {
            Mark::Liked => self.liked.is_some(),
            Mark::Played => self.plays > 0,
            Mark::Kept => self.kept,
        }
    }
}

#[derive(Debug, Default)]
pub struct Marks {
    /// By the song's row in the database.
    own: HashMap<i64, Marked>,
    /// By the video id, of what Aura downloaded.
    online: HashMap<String, Marked>,
}

impl Marks {
    pub fn read(db: &Db, source: Source) -> Marks {
        let mut marks = Marks::default();
        let (table, id) = match source {
            Source::Local => ("local_tracks", "path"),
            Source::Cloud => ("cloud_tracks", "id"),
        };
        let conn = db.conn();
        // The id of an own song is "LOCAL:" and its path.
        let liked = "SELECT video_id, liked_at, 0, 0 FROM liked_songs";
        let heard = "SELECT video_id, COUNT(*), SUM(secs), MAX(played_at) FROM listens
                     GROUP BY video_id";
        // A song known on the web is liked and heard by its id there, whichever file it plays from.
        let own = format!("t.{id} = substr(f.video_id, 7) AND f.video_id GLOB 'LOCAL:*'");
        let web = format!(
            "t.{id} IN (SELECT path FROM local_twins WHERE video_id = f.video_id)
             AND f.video_id NOT GLOB 'LOCAL:*'"
        );
        for (facts, is_like, on) in
            [(liked, true, &own), (heard, false, &own), (liked, true, &web), (heard, false, &web)]
        {
            let sql = format!("SELECT f.*, t.rowid FROM ({facts}) f LEFT JOIN {table} t ON {on}");
            let Ok(mut stmt) = conn.prepare(&sql) else { continue };
            let Ok(mut rows) = stmt.query([]) else { continue };
            while let Ok(Some(r)) = rows.next() {
                let numbers = (r.get(1), r.get(2), r.get(3), r.get(4));
                let (Ok(video), (Ok(a), Ok(b), Ok(c), Ok(row))) = (r.get(0), numbers) else {
                    continue;
                };
                let (video, a, b, c, row): (String, i64, i64, i64, Option<i64>) =
                    (video, a, b, c, row);
                let marked = match row {
                    Some(row) => marks.own.entry(row).or_default(),
                    None if source == Source::Local && !crate::local::is_local_song(&video) => {
                        marks.online.entry(video).or_default()
                    }
                    None => continue,
                };
                if is_like {
                    marked.liked = marked.liked.max(Some(a));
                } else if row.is_none() {
                    // Met once by each way of looking.
                    (marked.plays, marked.heard, marked.last) = (a as u32, b, c);
                } else {
                    marked.plays += a as u32;
                    marked.heard += b;
                    marked.last = marked.last.max(c);
                }
            }
        }
        if source == Source::Cloud {
            let sql = "SELECT t.rowid FROM cloud_kept k JOIN cloud_tracks t ON t.id = k.id
                       WHERE k.done = 1";
            if let Ok(mut stmt) = conn.prepare(sql) {
                let rows = stmt.query_map([], |r| r.get::<_, i64>(0));
                for row in rows.into_iter().flatten().flatten() {
                    marks.own.entry(row).or_default().kept = true;
                }
            }
        }
        marks
    }

    pub fn own(&self, row: i64) -> Marked {
        self.own.get(&row).copied().unwrap_or_default()
    }

    pub fn online(&self, video_id: &str) -> Marked {
        self.online.get(video_id).copied().unwrap_or_default()
    }
}
