//! What the "discover music" features keep on this machine: the shuffle's no-repeat memory, the
//! followed artists and their releases, the live stations and the recognized songs.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension};

use super::{all, Db};
use crate::discover::live_radio::Station;
use crate::discover::radar::Release;
use crate::discover::recognize::Recognized;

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
    -- The iTunes artist each followed one is; NULL when there is none that can be proven.
    CREATE TABLE IF NOT EXISTS radar_artists (
        artist_id  TEXT PRIMARY KEY,
        itunes_id  INTEGER,
        checked_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS radar_releases (
        id        TEXT PRIMARY KEY,
        json      TEXT NOT NULL,
        found_at  INTEGER NOT NULL,
        announced INTEGER NOT NULL DEFAULT 0
    );
    -- When each followed artist's own page was last read whole, and last tried in vain. `channel`
    -- is what its button subscribes, often not `artist_id`.
    CREATE TABLE IF NOT EXISTS radar_pages (
        artist_id TEXT PRIMARY KEY,
        read_at   INTEGER NOT NULL DEFAULT 0,
        tried_at  INTEGER NOT NULL DEFAULT 0,
        channel   TEXT
    );
    -- The day an album came out, which never changes: days since 1970-01-01.
    CREATE TABLE IF NOT EXISTS radar_days (
        album_id TEXT PRIMARY KEY,
        day      INTEGER NOT NULL
    );
    -- The releases the page has shown: the album, or the release's id without one.
    CREATE TABLE IF NOT EXISTS radar_seen (
        id TEXT PRIMARY KEY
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
        let changed = join_lap(&tx, theirs)?;
        tx.commit()?;
        Ok(changed)
    }
}

/// [`Db::shuffle_merge`], as a step of something bigger.
fn join_lap(tx: &rusqlite::Connection, theirs: &ShuffleLap) -> rusqlite::Result<bool> {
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
    Ok(changed)
}

/// What a copy's shuffles had already played, joined to what has been played here as from another
/// device of the user. Its lists go by the name every device knows them by; one that is not here
/// is left out.
pub(super) fn merge_shuffle(
    tx: &rusqlite::Connection,
    data: &crate::backup::Data,
    playlists: &HashMap<i64, (i64, bool)>,
) -> rusqlite::Result<()> {
    // A list that is here under another name was still told to be the same one.
    let called: HashMap<&str, i64> = match data.tables.get("local_playlists") {
        Some(lists) => (lists.rows.iter())
            .filter_map(|r| {
                let here = playlists.get(&lists.get(r, "id").as_i64()?)?;
                Some((lists.get(r, "sync_id").as_str()?, here.0))
            })
            .collect(),
        None => HashMap::new(),
    };
    let mut known: HashMap<String, Option<String>> = HashMap::new();
    let mut here = |ctx: &str| -> rusqlite::Result<Option<String>> {
        if let Some(found) = known.get(ctx) {
            return Ok(found.clone());
        }
        let found = match ctx.strip_prefix("PL:") {
            None => Some(ctx.to_owned()),
            Some(key) => {
                let key = key.strip_prefix("VL").unwrap_or(key);
                // A copy of a list the account already shows is played from the account's.
                let local: Option<i64> = tx
                    .query_row(
                        "SELECT s.local_id FROM devsync_playlists s
                         JOIN local_playlists p ON p.id = s.local_id
                         WHERE (s.sync_id = ?1 OR s.browse_id IN (?1, 'VL' || ?1))
                         AND NOT EXISTS (SELECT 1 FROM playlist_track t
                             WHERE t.playlist_id IN (s.browse_id, 'VL' || s.browse_id))",
                        [key],
                        |r| r.get(0),
                    )
                    .optional()?
                    .or_else(|| {
                        called.get(key).filter(|_| crate::backup::is_own_playlist(key)).copied()
                    });
                match local {
                    Some(id) => Some(format!("PL:{}{id}", crate::state::LOCAL_PLAYLIST_PREFIX)),
                    None if crate::backup::is_own_playlist(key)
                        || key.starts_with(crate::state::LOCAL_PLAYLIST_PREFIX) =>
                    {
                        None
                    }
                    None => Some(format!("OL:{key}")),
                }
            }
        };
        known.insert(ctx.to_owned(), found.clone());
        Ok(found)
    };
    let mut laps: HashMap<String, ShuffleLap> = HashMap::new();
    if let Some(theirs) = data.tables.get("shuffle_laps") {
        for r in &theirs.rows {
            let get = |c: &str| theirs.get(r, c);
            let Some(ctx) = get("ctx").as_str() else { continue };
            let epoch = get("epoch").as_i64().unwrap_or(0);
            let last = get("last").as_str().map(str::to_owned);
            laps.insert(ctx.into(), ShuffleLap { ctx: ctx.into(), epoch, ids: Vec::new(), last });
        }
    }
    if let Some(heard) = data.tables.get("shuffle_heard") {
        let mut rows: Vec<_> = heard.rows.iter().collect();
        rows.sort_by_key(|r| heard.get(r, "seq").as_i64());
        for r in rows {
            let (ctx, song) = (heard.get(r, "ctx").as_str(), heard.get(r, "video_id").as_str());
            let Some((ctx, song)) = ctx.zip(song) else { continue };
            let first = || ShuffleLap { ctx: ctx.into(), epoch: 0, ids: Vec::new(), last: None };
            laps.entry(ctx.into()).or_insert_with(first).ids.push(song.to_owned());
        }
    }
    for lap in laps.into_values() {
        if let Some(ctx) = here(&lap.ctx)? {
            join_lap(tx, &ShuffleLap { ctx, ..lap })?;
        }
    }
    Ok(())
}

// --- release radar -------------------------------------------------------------------------------

impl Db {
    /// Today and the hour on the user's clock.
    pub fn local_now(&self) -> (String, i64) {
        let conn = self.0.lock().unwrap();
        let sql = "SELECT date('now', 'localtime'),
            CAST(strftime('%H', 'now', 'localtime') AS INTEGER)";
        conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap_or_else(|_| ("1970-01-01".into(), 0))
    }

    /// The albums a song was heard from since `since`.
    pub fn played_albums(&self, since: i64) -> HashSet<String> {
        let sql = "SELECT DISTINCT json_extract(s.song_json, '$.album_id') AS album
            FROM listens l JOIN listen_songs s ON s.video_id = l.video_id
            WHERE l.played_at >= ?1 AND album IS NOT NULL";
        all(&self.0.lock().unwrap(), sql, [since], |r| r.get(0)).into_iter().collect()
    }

    /// The iTunes id found for an artist, if any, and when it was looked for.
    pub fn radar_identity(&self, artist_id: &str) -> Option<(Option<i64>, i64)> {
        let conn = self.0.lock().unwrap();
        let sql = "SELECT itunes_id, checked_at FROM radar_artists WHERE artist_id = ?1";
        conn.query_row(sql, [artist_id], |r| Ok((r.get(0)?, r.get(1)?))).ok()
    }

    pub fn set_radar_identity(&self, artist_id: &str, itunes_id: Option<i64>, now: i64) {
        let conn = self.0.lock().unwrap();
        let _ = conn.execute(
            "INSERT OR REPLACE INTO radar_artists(artist_id, itunes_id, checked_at)
                VALUES(?1, ?2, ?3)",
            params![artist_id, itunes_id, now],
        );
    }

    pub fn radar_releases(&self) -> Vec<Release> {
        let rows: Vec<String> =
            all(&self.0.lock().unwrap(), "SELECT json FROM radar_releases", [], |r| r.get(0));
        rows.iter().filter_map(|json| serde_json::from_str(json).ok()).collect()
    }

    pub fn add_radar(&self, found: &[Release], now: i64) {
        self.save_radar(found, now, i64::MIN);
    }

    /// Add what a pass found and drop what no pass has found since `stale`. A row keeps whether it
    /// was announced.
    pub fn save_radar(&self, found: &[Release], now: i64, stale: i64) {
        let mut conn = self.0.lock().unwrap();
        let Ok(tx) = conn.transaction() else { return };
        for release in found {
            let Ok(json) = serde_json::to_string(release) else { continue };
            let _ = tx.execute(
                "INSERT INTO radar_releases(id, json, found_at) VALUES(?1, ?2, ?3)
                    ON CONFLICT(id) DO UPDATE SET json = excluded.json, found_at = excluded.found_at",
                params![release.id, json, now],
            );
        }
        let _ = tx.execute("DELETE FROM radar_releases WHERE found_at < ?1", [stale]);
        let _ = tx.commit();
    }

    /// A moment (`2026-12-29T05:00:00+00:00`) as a date on the user's clock.
    pub fn local_date(&self, moment: &str) -> Option<String> {
        let conn = self.0.lock().unwrap();
        conn.query_row("SELECT date(?1, 'localtime')", [moment], |r| r.get(0)).ok()
    }

    /// Per artist, when their page was read whole and when it was last tried in vain.
    pub fn radar_pages(&self) -> HashMap<String, (i64, i64)> {
        let sql = "SELECT artist_id, read_at, tried_at FROM radar_pages";
        let row = |r: &rusqlite::Row| Ok((r.get(0)?, (r.get(1)?, r.get(2)?)));
        all(&self.0.lock().unwrap(), sql, [], row).into_iter().collect()
    }

    pub fn radar_page_read(&self, artist_id: &str, whole: bool, now: i64) {
        let column = if whole { "read_at" } else { "tried_at" };
        let sql = format!(
            "INSERT INTO radar_pages(artist_id, {column}) VALUES(?1, ?2)
                ON CONFLICT(artist_id) DO UPDATE SET {column} = excluded.{column}"
        );
        let _ = self.0.lock().unwrap().execute(&sql, params![artist_id, now]);
    }

    pub fn set_radar_channel(&self, artist_id: &str, channel: &str) {
        let sql = "UPDATE radar_pages SET channel = ?2 WHERE artist_id = ?1";
        let _ = self.0.lock().unwrap().execute(sql, [artist_id, channel]);
    }

    /// Per artist, what their page's button subscribes, where it is another channel.
    pub fn radar_channels(&self) -> HashMap<String, String> {
        let sql = "SELECT artist_id, channel FROM radar_pages WHERE channel <> artist_id";
        all(&self.0.lock().unwrap(), sql, [], |r| Ok((r.get(0)?, r.get(1)?))).into_iter().collect()
    }

    /// Their page is due again.
    pub fn forget_radar_page(&self, artist_id: &str) {
        let conn = self.0.lock().unwrap();
        let _ = conn.execute(
            "UPDATE radar_pages SET read_at = 0, tried_at = 0 WHERE artist_id = ?1",
            [artist_id],
        );
    }

    pub fn radar_days(&self) -> HashMap<String, i64> {
        let sql = "SELECT album_id, day FROM radar_days";
        all(&self.0.lock().unwrap(), sql, [], |r| Ok((r.get(0)?, r.get(1)?))).into_iter().collect()
    }

    pub fn save_radar_days(&self, days: &[(String, i64)]) {
        let mut conn = self.0.lock().unwrap();
        let Ok(tx) = conn.transaction() else { return };
        for (album, day) in days {
            let sql = "INSERT OR REPLACE INTO radar_days(album_id, day) VALUES(?1, ?2)";
            let _ = tx.execute(sql, params![album, day]);
        }
        let _ = tx.commit();
    }

    pub fn drop_radar(&self, ids: &[String]) {
        let conn = self.0.lock().unwrap();
        for id in ids {
            let _ = conn.execute("DELETE FROM radar_releases WHERE id = ?1", [id]);
        }
    }

    pub fn radar_seen(&self) -> HashSet<String> {
        let sql = "SELECT id FROM radar_seen";
        all(&self.0.lock().unwrap(), sql, [], |r| r.get(0)).into_iter().collect()
    }

    /// The page showed these.
    pub fn mark_radar_seen<'a>(&self, ids: impl Iterator<Item = &'a str>) {
        let mut conn = self.0.lock().unwrap();
        let Ok(tx) = conn.transaction() else { return };
        for id in ids {
            let _ = tx.execute("INSERT OR IGNORE INTO radar_seen(id) VALUES(?1)", [id]);
        }
        let _ = tx.commit();
    }

    pub fn radar_announced(&self) -> HashSet<String> {
        let sql = "SELECT id FROM radar_releases WHERE announced = 1";
        all(&self.0.lock().unwrap(), sql, [], |r| r.get(0)).into_iter().collect()
    }

    pub fn mark_radar_announced(&self, ids: &[&str]) {
        let conn = self.0.lock().unwrap();
        for id in ids {
            let _ = conn.execute("UPDATE radar_releases SET announced = 1 WHERE id = ?1", [id]);
        }
    }
}

// --- live radio ----------------------------------------------------------------------------------

const MAX_FAVORITES: i64 = 200;
const MAX_RECENT: i64 = 30;

impl Db {
    pub fn station(&self, id: &str) -> Option<Station> {
        let conn = self.0.lock().unwrap();
        let sql = "SELECT json FROM live_stations WHERE id = ?1";
        let json: String = conn.query_row(sql, [id], |r| r.get(0)).ok()?;
        serde_json::from_str(&json).ok()
    }

    fn stations_by(&self, column: &str, limit: i64) -> Vec<Station> {
        let sql = format!(
            "SELECT json FROM live_stations WHERE {column} IS NOT NULL
                ORDER BY {column} DESC, rowid DESC LIMIT ?1"
        );
        let rows: Vec<String> = all(&self.0.lock().unwrap(), &sql, [limit], |r| r.get(0));
        rows.iter().filter_map(|json| serde_json::from_str(json).ok()).collect()
    }

    /// Newest first.
    pub fn favorite_stations(&self) -> Vec<Station> {
        self.stations_by("favorite_at", MAX_FAVORITES)
    }

    /// Last played first.
    pub fn recent_stations(&self) -> Vec<Station> {
        self.stations_by("played_at", MAX_RECENT)
    }

    fn keep_station(&self, station: &Station, column: &str, at: Option<i64>) {
        let Ok(json) = serde_json::to_string(station) else { return };
        let conn = self.0.lock().unwrap();
        let _ = conn.execute(
            &format!(
                "INSERT INTO live_stations(id, json, {column}) VALUES(?1, ?2, ?3)
                    ON CONFLICT(id) DO UPDATE SET json = excluded.json, {column} = excluded.{column}"
            ),
            params![station.id, json, at],
        );
    }

    pub fn station_played(&self, station: &Station, at: i64) {
        self.keep_station(station, "played_at", Some(at));
    }

    pub fn set_station_favorite(&self, station: &Station, at: Option<i64>) {
        self.keep_station(station, "favorite_at", at);
    }
}

// --- recognized songs ----------------------------------------------------------------------------

const MAX_RECOGNIZED: i64 = 200;

impl Db {
    /// Newest first.
    pub fn recognized(&self) -> Vec<Recognized> {
        let rows: Vec<(i64, i64, String)> = all(
            &self.0.lock().unwrap(),
            "SELECT id, at, json FROM recognitions ORDER BY id DESC",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        );
        rows.into_iter()
            .filter_map(|(id, at, json)| {
                let song: Recognized = serde_json::from_str(&json).ok()?;
                Some(Recognized { id, at, ..song })
            })
            .collect()
    }

    pub fn add_recognized(&self, song: &Recognized, at: i64) -> Option<i64> {
        let json = serde_json::to_string(song).ok()?;
        let conn = self.0.lock().unwrap();
        conn.execute("INSERT INTO recognitions(at, json) VALUES(?1, ?2)", params![at, json])
            .ok()?;
        let id = conn.last_insert_rowid();
        let _ = conn.execute("DELETE FROM recognitions WHERE id <= ?1", [id - MAX_RECOGNIZED]);
        Some(id)
    }

    /// One, or all of them.
    pub fn forget_recognized(&self, id: Option<i64>) {
        let conn = self.0.lock().unwrap();
        let _ = match id {
            Some(id) => conn.execute("DELETE FROM recognitions WHERE id = ?1", [id]),
            None => conn.execute("DELETE FROM recognitions", []),
        };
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

    #[test]
    fn a_station_is_a_favorite_and_a_recent_one_apart() {
        let d = db();
        let station = |id: &str| Station { id: id.into(), ..Default::default() };
        d.station_played(&station("a"), 1);
        d.station_played(&station("b"), 2);
        d.set_station_favorite(&station("a"), Some(3));
        let ids = |s: Vec<Station>| s.into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(d.recent_stations()), ["b", "a"]);
        assert_eq!(ids(d.favorite_stations()), ["a"]);
        d.set_station_favorite(&station("a"), None);
        assert!(d.favorite_stations().is_empty());
        assert_eq!(ids(d.recent_stations()), ["b", "a"]);
    }

    #[test]
    fn recognized_songs_are_listed_newest_first() {
        let d = db();
        let song = |t: &str| Recognized { title: t.into(), ..Default::default() };
        d.add_recognized(&song("one"), 1);
        let two = d.add_recognized(&song("two"), 2);
        let titles = |d: &Db| d.recognized().into_iter().map(|s| s.title).collect::<Vec<_>>();
        assert_eq!(titles(&d), ["two", "one"]);
        d.forget_recognized(two);
        assert_eq!(titles(&d), ["one"]);
        d.forget_recognized(None);
        assert!(titles(&d).is_empty());
    }
}
