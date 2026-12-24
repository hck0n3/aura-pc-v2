//! What the "discover music" features keep on this machine: the shuffle's no-repeat memory, the
//! followed artists and their releases, the live stations and the recognized songs.

use rusqlite::{params, OptionalExtension};

use super::Db;

pub(super) const SCHEMA: &str = r#"
    -- The lap of the shuffle on each list: `epoch` goes up every time it starts over, which is what
    -- tells the user's other devices to drop the songs of the lap before.
    CREATE TABLE IF NOT EXISTS shuffle_laps (
        ctx   TEXT PRIMARY KEY,
        epoch INTEGER NOT NULL DEFAULT 0,
        last  TEXT
    );
    CREATE TABLE IF NOT EXISTS shuffle_heard (
        seq      INTEGER PRIMARY KEY AUTOINCREMENT,
        ctx      TEXT NOT NULL,
        video_id TEXT NOT NULL,
        UNIQUE (ctx, video_id)
    );
    CREATE TABLE IF NOT EXISTS followed_artists (
        artist_id   TEXT PRIMARY KEY,
        name        TEXT NOT NULL,
        thumbnail   TEXT,
        followed_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS radar_releases (
        id         TEXT PRIMARY KEY,
        artist_id  TEXT NOT NULL,
        json       TEXT NOT NULL,
        found_at   INTEGER NOT NULL,
        announced  INTEGER NOT NULL DEFAULT 0,
        dismissed  INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS live_stations (
        id          TEXT PRIMARY KEY,
        json        TEXT NOT NULL,
        favorite_at INTEGER,
        played_at   INTEGER
    );
    CREATE TABLE IF NOT EXISTS recognitions (
        id   INTEGER PRIMARY KEY AUTOINCREMENT,
        at   INTEGER NOT NULL,
        json TEXT NOT NULL
    );
"#;

// `shuffle_laps` and `shuffle_merge` are what the sync with the user's other devices calls.

/// The most ids one list hands to the user's other devices, the limit the sync server keeps.
#[allow(dead_code)]
const MAX_SHARED_IDS: usize = 3_000;

/// The current no-repeat lap of one list. The same shape the other devices exchange.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShuffleLap {
    pub ctx: String,
    pub epoch: i64,
    /// Heard in this lap, oldest first.
    pub ids: Vec<String>,
    pub last: Option<String>,
}

impl Db {
    pub fn shuffle_lap(&self, ctx: &str) -> ShuffleLap {
        let conn = self.0.lock().unwrap();
        let (epoch, last) = conn
            .query_row("SELECT epoch, last FROM shuffle_laps WHERE ctx = ?1", [ctx], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap_or((0, None));
        let ids = conn
            .prepare("SELECT video_id FROM shuffle_heard WHERE ctx = ?1 ORDER BY seq")
            .and_then(|mut s| s.query_map([ctx], |r| r.get(0))?.collect())
            .unwrap_or_default();
        ShuffleLap { ctx: ctx.to_owned(), epoch, ids, last }
    }

    /// Every list with a lap, for the user's other devices.
    #[allow(dead_code)]
    pub fn shuffle_laps(&self) -> Vec<ShuffleLap> {
        let contexts: Vec<String> = {
            let conn = self.0.lock().unwrap();
            conn.prepare("SELECT ctx FROM shuffle_laps")
                .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
                .unwrap_or_default()
        };
        contexts
            .iter()
            .map(|ctx| {
                let mut lap = self.shuffle_lap(ctx);
                let over = lap.ids.len().saturating_sub(MAX_SHARED_IDS);
                lap.ids.drain(..over);
                lap
            })
            .collect()
    }

    /// A song of the list was heard. A song heard again moves to the end of the lap. Answers with
    /// the lap's epoch.
    pub fn shuffle_mark(&self, ctx: &str, video_id: &str) -> rusqlite::Result<i64> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO shuffle_heard(ctx, video_id) VALUES(?1, ?2)",
            [ctx, video_id],
        )?;
        tx.execute(
            "INSERT INTO shuffle_laps(ctx, last) VALUES(?1, ?2)
                ON CONFLICT(ctx) DO UPDATE SET last = excluded.last",
            [ctx, video_id],
        )?;
        let epoch =
            tx.query_row("SELECT epoch FROM shuffle_laps WHERE ctx = ?1", [ctx], |r| r.get(0))?;
        tx.commit()?;
        Ok(epoch)
    }

    /// Start the list's lap over: nothing in it counts as heard any more.
    pub fn shuffle_restart(&self, ctx: &str) -> rusqlite::Result<i64> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM shuffle_heard WHERE ctx = ?1", [ctx])?;
        tx.execute(
            "INSERT INTO shuffle_laps(ctx, epoch) VALUES(?1, 1)
                ON CONFLICT(ctx) DO UPDATE SET epoch = epoch + 1, last = NULL",
            [ctx],
        )?;
        let epoch =
            tx.query_row("SELECT epoch FROM shuffle_laps WHERE ctx = ?1", [ctx], |r| r.get(0))?;
        tx.commit()?;
        Ok(epoch)
    }

    /// Merge what another device of the user reports: a later lap replaces this one, the same lap
    /// adds up, an earlier one is stale. Says whether anything changed.
    #[allow(dead_code)]
    pub fn shuffle_merge(&self, theirs: &ShuffleLap) -> rusqlite::Result<bool> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let ours: Option<i64> = tx
            .query_row("SELECT epoch FROM shuffle_laps WHERE ctx = ?1", [&theirs.ctx], |r| r.get(0))
            .optional()?;
        if ours.is_some_and(|epoch| theirs.epoch < epoch) {
            return Ok(false);
        }
        let mut changed = ours.unwrap_or(0) < theirs.epoch;
        if changed {
            tx.execute("DELETE FROM shuffle_heard WHERE ctx = ?1", [&theirs.ctx])?;
        }
        tx.execute(
            "INSERT INTO shuffle_laps(ctx, epoch, last) VALUES(?1, ?2, ?3)
                ON CONFLICT(ctx) DO UPDATE SET
                    epoch = excluded.epoch, last = COALESCE(excluded.last, last)",
            params![theirs.ctx, theirs.epoch, theirs.last],
        )?;
        for id in theirs.ids.iter().filter(|id| !id.is_empty()) {
            changed |= tx.execute(
                "INSERT OR IGNORE INTO shuffle_heard(ctx, video_id) VALUES(?1, ?2)",
                [&theirs.ctx, id],
            )? > 0;
        }
        tx.commit()?;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        Db::open(std::path::Path::new(":memory:")).unwrap()
    }

    fn lap(epoch: i64, ids: &[&str]) -> ShuffleLap {
        ShuffleLap {
            ctx: "OL:PL1".into(),
            epoch,
            ids: ids.iter().map(|s| s.to_string()).collect(),
            last: ids.last().map(|s| s.to_string()),
        }
    }

    #[test]
    fn a_lap_keeps_the_order_heard_and_restarts_empty() {
        let d = db();
        for id in ["a", "b", "a"] {
            assert_eq!(d.shuffle_mark("OL:PL1", id).unwrap(), 0);
        }
        assert_eq!(d.shuffle_lap("OL:PL1"), lap(0, &["b", "a"]));
        assert_eq!(d.shuffle_restart("OL:PL1").unwrap(), 1);
        assert_eq!(d.shuffle_lap("OL:PL1"), lap(1, &[]));
        assert_eq!(d.shuffle_laps().len(), 1);
    }

    #[test]
    fn another_device_adds_to_the_same_lap_and_a_later_one_replaces_it() {
        let d = db();
        d.shuffle_mark("OL:PL1", "a").unwrap();
        assert!(d.shuffle_merge(&lap(0, &["a", "b"])).unwrap());
        assert_eq!(d.shuffle_lap("OL:PL1").ids, ["a", "b"]);
        assert!(!d.shuffle_merge(&lap(0, &["b"])).unwrap());
        assert!(d.shuffle_merge(&lap(2, &["c"])).unwrap());
        assert_eq!(d.shuffle_lap("OL:PL1"), lap(2, &["c"]));
        assert!(!d.shuffle_merge(&lap(1, &["z"])).unwrap());
        assert_eq!(d.shuffle_lap("OL:PL1").ids, ["c"]);
    }
}
