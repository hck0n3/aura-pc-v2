//! Cloud songs kept on this computer, to play with no connection. The file is the cloud's own, byte
//! by byte: what is kept sounds the same.
//!
//! One song after another, so that what is playing has the connection; what was left half way when
//! Aura closed goes on from there.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use tauri::Emitter;
use tokio::io::AsyncWriteExt;

use super::SCHEME;
use crate::db::{now_secs, Db};
use crate::own::Source;
use crate::state::AppState;

pub const SCHEMA: &str = r#"
    -- The cloud songs the user asked to have here. `fingerprint` is that of the file kept.
    CREATE TABLE IF NOT EXISTS cloud_kept (
        id          TEXT PRIMARY KEY,
        path        TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        done        INTEGER NOT NULL DEFAULT 0,
        at          INTEGER NOT NULL
    );
"#;

/// A song whose cloud stops answering is given up on for now after this long.
const SILENCE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    songs: i64,
    size: i64,
    waiting: i64,
    /// Of the song on its way, out of a hundred. `None` while nothing is.
    percent: Option<u8>,
    /// Why it stopped: `offline`, `reconnect`, `disk` or `other`.
    failed: Option<&'static str>,
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static NOW: Mutex<(Option<u8>, Option<&'static str>)> = Mutex::new((None, None));

struct Wanted {
    id: String,
    remote: String,
    file: String,
    size: i64,
    fingerprint: String,
}

impl Db {
    fn keep_cloud(&self, ids: &[String]) {
        let mut conn = self.conn();
        let Ok(tx) = conn.transaction() else { return };
        for id in ids {
            let _ = tx.execute(
                "INSERT OR IGNORE INTO cloud_kept(id, path, fingerprint, at)
                 SELECT id, '', '', ?2 FROM cloud_tracks WHERE id = ?1",
                rusqlite::params![id, now_secs()],
            );
        }
        let _ = tx.commit();
    }

    /// The files of these songs, which are kept no more.
    fn let_go_cloud(&self, ids: &[String]) -> Vec<String> {
        let mut conn = self.conn();
        let Ok(tx) = conn.transaction() else { return Vec::new() };
        let sql = "DELETE FROM cloud_kept WHERE id = ?1 RETURNING path";
        let files =
            ids.iter().filter_map(|id| tx.query_row(sql, [id], |r| r.get(0)).ok()).collect();
        let _ = tx.commit();
        files
    }

    /// The next one to bring: never brought, or changed in the cloud since.
    fn next_cloud(&self) -> Option<Wanted> {
        let sql = "SELECT t.id, t.remote, t.file, t.size, t.fingerprint
                   FROM cloud_kept k JOIN cloud_tracks t ON t.id = k.id
                   WHERE k.done = 0 OR k.fingerprint != t.fingerprint
                   ORDER BY k.at, k.rowid LIMIT 1";
        let row = |r: &rusqlite::Row| {
            Ok(Wanted {
                id: r.get(0)?,
                remote: r.get(1)?,
                file: r.get(2)?,
                size: r.get(3)?,
                fingerprint: r.get(4)?,
            })
        };
        self.conn().query_row(sql, [], row).ok()
    }

    /// `false` when the user let it go meanwhile.
    fn cloud_brought(&self, w: &Wanted, path: &str) -> bool {
        let sql = "UPDATE cloud_kept SET path = ?2, fingerprint = ?3, done = 1 WHERE id = ?1";
        self.conn().execute(sql, [&w.id, path, &w.fingerprint]).is_ok_and(|n| n > 0)
    }

    fn kept_totals(&self) -> (i64, i64, i64) {
        let sql = "SELECT COALESCE(SUM(k.done), 0), COALESCE(SUM(k.done * t.size), 0),
                          COALESCE(SUM(k.done = 0), 0)
                   FROM cloud_kept k JOIN cloud_tracks t ON t.id = k.id";
        self.conn()
            .query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap_or_default()
    }

    /// Of these songs, the ones asked for, and whether each is here already.
    pub fn kept_of(&self, ids: &[&str]) -> std::collections::HashMap<String, bool> {
        let conn = self.conn();
        let mut out = std::collections::HashMap::new();
        for part in ids.chunks(500) {
            let holes = vec!["?"; part.len()].join(",");
            let sql = format!("SELECT id, done FROM cloud_kept WHERE id IN ({holes})");
            let Ok(mut stmt) = conn.prepare(&sql) else { continue };
            let rows = stmt.query_map(rusqlite::params_from_iter(part), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
            });
            out.extend(rows.into_iter().flatten().flatten());
        }
        out
    }
}

/// The file kept of a cloud song, if it is still there.
pub fn file_of(db: &Db, id: &str) -> Option<String> {
    if !id.starts_with(SCHEME) {
        return None;
    }
    let sql = "SELECT path FROM cloud_kept WHERE id = ?1 AND done = 1";
    let path: String = db.conn().query_row(sql, [id], |r| r.get(0)).ok()?;
    if Path::new(&path).is_file() {
        return Some(path);
    }
    // Deleted from outside: it is brought again.
    let _ = db.conn().execute("UPDATE cloud_kept SET done = 0 WHERE id = ?1", [id]);
    None
}

pub fn status(db: &Db) -> Kept {
    let (songs, size, waiting) = db.kept_totals();
    let (percent, failed) = *NOW.lock().unwrap();
    Kept { songs, size, waiting, percent, failed }
}

fn tell(state: &AppState) {
    let _ = state.app.emit("cloud-kept", status(&state.db));
}

fn dir(state: &AppState) -> Option<PathBuf> {
    Some(crate::guest::app_dir(&state.app)?.join("cloud-music"))
}

pub async fn keep(state: &Arc<AppState>, ids: Vec<String>) {
    state.db.keep_cloud(&ids);
    start(state.clone());
    crate::own::changed(Source::Cloud);
    tell(state);
}

pub async fn let_go(state: &Arc<AppState>, ids: Vec<String>) {
    for file in state.db.let_go_cloud(&ids).iter().filter(|f| !f.is_empty()) {
        let _ = tokio::fs::remove_file(file).await;
    }
    crate::own::changed(Source::Cloud);
    tell(state);
}

/// Bring what is waiting. Asked again while it is at it, that one goes on with the new ones.
pub fn start(state: Arc<AppState>) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        *NOW.lock().unwrap() = (None, None);
        sweep(&state).await;
        while let Some(wanted) = state.db.next_cloud() {
            *NOW.lock().unwrap() = (Some(0), None);
            tell(&state);
            if let Err(code) = bring(&state, &wanted).await {
                tracing::info!(code, "cloud: a song was not kept");
                if code == "missing" {
                    state.db.let_go_cloud(&[wanted.id]);
                    continue;
                }
                NOW.lock().unwrap().1 = Some(code);
                break;
            }
            crate::own::changed(Source::Cloud);
        }
        NOW.lock().unwrap().0 = None;
        RUNNING.store(false, Ordering::SeqCst);
        tell(&state);
    });
}

/// Files nothing refers to any more: their song left the cloud, or its cloud was taken off Aura.
async fn sweep(state: &Arc<AppState>) {
    let Some(dir) = dir(state) else { return };
    let gone: Vec<String> = {
        let conn = state.db.conn();
        // What moved in the cloud is waiting for its new name (own_moved.rs), not gone.
        let sql = "SELECT id FROM cloud_kept WHERE id NOT IN (SELECT id FROM cloud_tracks)
                   AND id NOT IN (SELECT id FROM own_lost)";
        let Ok(mut stmt) = conn.prepare(sql) else { return };
        let rows = stmt.query_map([], |r| r.get(0));
        rows.into_iter().flatten().flatten().collect()
    };
    state.db.let_go_cloud(&gone);
    let used: std::collections::HashSet<String> = {
        let conn = state.db.conn();
        let Ok(mut stmt) = conn.prepare("SELECT path FROM cloud_kept") else { return };
        let rows = stmt.query_map([], |r| r.get(0));
        rows.into_iter().flatten().flatten().collect()
    };
    let Ok(mut files) = tokio::fs::read_dir(&dir).await else { return };
    while let Ok(Some(f)) = files.next_entry().await {
        let path = f.path();
        let half = path.extension().is_some_and(|e| e == "part");
        if !half && !used.contains(path.to_string_lossy().as_ref()) {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
}

async fn bring(state: &Arc<AppState>, w: &Wanted) -> Result<(), &'static str> {
    let dir = dir(state).ok_or("other")?;
    tokio::fs::create_dir_all(&dir).await.map_err(|_| "disk")?;
    let digest = crate::local::short_digest(&format!("{}\0{}", w.id, w.fingerprint));
    let ext = Path::new(&w.file).extension().map(|e| e.to_string_lossy().to_lowercase());
    let out = dir.join(format!("{digest}.{}", ext.as_deref().unwrap_or("bin")));
    let old = file_of(&state.db, &w.id);
    if let Some(heard) = super::heard(&state.db, &w.id).filter(|f| super::flow::is_kept(f)) {
        let part = PathBuf::from(format!("{}.part", out.to_string_lossy()));
        // `fetch` finds nothing left to ask for.
        let _ = tokio::fs::copy(heard, part).await;
    }
    let told = Mutex::new(0u8);
    fetch(&w.remote, &w.file, w.size, &out, |percent| {
        let mut told = told.lock().unwrap();
        if *told != percent {
            *told = percent;
            NOW.lock().unwrap().0 = Some(percent);
            tell(state);
        }
    })
    .await?;
    let path = out.to_string_lossy().into_owned();
    if !state.db.cloud_brought(w, &path) {
        let _ = tokio::fs::remove_file(&out).await;
    }
    if let Some(old) = old.filter(|old| *old != path) {
        let _ = tokio::fs::remove_file(old).await;
    }
    Ok(())
}

/// A cloud file, whole, as the file `out`. What is there of it from another time is not asked for
/// again.
pub async fn fetch(
    remote: &str,
    file: &str,
    size: i64,
    out: &Path,
    progress: impl Fn(u8),
) -> Result<(), &'static str> {
    let part = PathBuf::from(format!("{}.part", out.to_string_lossy()));
    let size = size.max(0) as u64;
    let mut have = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
    if have > size {
        have = 0;
    }
    if have < size || size == 0 {
        let from = super::open_file(remote, file).await?;
        let ask = super::rclone::direct()
            .get(&from.url)
            .header("authorization", &from.authorization)
            .header("range", format!("bytes={have}-"));
        let answer = tokio::time::timeout(SILENCE, ask.send()).await;
        let answer = answer.map_err(|_| "offline")?.map_err(|_| "offline")?;
        match answer.status().as_u16() {
            206 => {}
            200 => have = 0,
            _ => return Err(super::flow::checked(answer).await.err().unwrap_or("other")),
        }
        let mut open = tokio::fs::OpenOptions::new();
        let open = open.create(true).write(true).append(have > 0).truncate(have == 0);
        let mut disk = open.open(&part).await.map_err(|_| "disk")?;
        let mut bytes = answer.bytes_stream();
        loop {
            let next = tokio::time::timeout(SILENCE, bytes.next()).await.map_err(|_| "offline")?;
            let Some(next) = next else { break };
            let next = next.map_err(|_| "offline")?;
            disk.write_all(&next).await.map_err(|_| "disk")?;
            have += next.len() as u64;
            progress((have * 100 / size.max(1)).min(100) as u8);
            // What is playing comes first.
            if super::index::hearing() {
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        }
        disk.flush().await.map_err(|_| "disk")?;
    }
    if size > 0 && have != size {
        // More than it should be is not that file.
        if have > size {
            let _ = tokio::fs::remove_file(&part).await;
        }
        return Err("offline");
    }
    tokio::fs::rename(&part, out).await.map_err(|_| "disk")
}
