//! When the music folders are read (`local::scan`), and what the page is told meanwhile.
//!
//! One read at a time, off to the side: the first one of a big disk takes minutes, and what it has
//! found so far is already there to browse and play.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{Emitter, State};

use crate::local::{self, Progress};
use crate::state::AppState;

/// Opening the tab reads the folders again when the last time is this long ago.
const STALE: Duration = Duration::from_secs(5 * 60);
/// Launching does too, once the rest of the app has had its turn.
const AFTER_LAUNCH: Duration = Duration::from_secs(4);
const TELL_EVERY: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, PartialEq)]
enum Scope {
    All,
    Folder(String),
}

struct Scan {
    running: Option<Progress>,
    /// Asked for while one was running.
    next: Option<Scope>,
    last: Option<Instant>,
}

static SCAN: Mutex<Scan> = Mutex::new(Scan { running: None, next: None, last: None });
static STOP: AtomicBool = AtomicBool::new(false);

fn tell(state: &AppState, progress: Option<Progress>) {
    let _ = state.app.emit("own-progress", progress);
}

fn start(state: &Arc<AppState>, scope: Scope) {
    {
        let mut scan = SCAN.lock().unwrap();
        if scan.running.is_some() {
            let same = scan.next.as_ref().is_none_or(|n| *n == scope);
            scan.next = Some(if same { scope } else { Scope::All });
            return;
        }
        scan.running = Some(Progress::default());
        STOP.store(false, Ordering::SeqCst);
    }
    tell(state, Some(Progress::default()));
    let state = state.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut scope = scope;
        loop {
            read(&state, &scope);
            let mut scan = SCAN.lock().unwrap();
            if scope == Scope::All {
                scan.last = Some(Instant::now());
            }
            match scan.next.take() {
                Some(next) => scope = next,
                None => {
                    scan.running = None;
                    break;
                }
            }
            STOP.store(false, Ordering::SeqCst);
        }
        let moved = crate::own_moved::adopt(&state.db, crate::own::Source::Local);
        tauri::async_runtime::block_on(state.own_moved(moved));
        tell(&state, None);
        let renewed = state.own.renew(&state, crate::own::Source::Local);
        tauri::async_runtime::block_on(renewed);
        // Songs that left may be pinned, or in the lists the page keeps.
        let _ = state.app.emit("own-scanned", ());
    });
}

fn read(state: &AppState, scope: &Scope) {
    let started = Instant::now();
    let told = Mutex::new(Instant::now());
    let seen = Mutex::new(Progress::default());
    let progress = |p: Progress| {
        *seen.lock().unwrap() = p;
        SCAN.lock().unwrap().running = Some(p);
        let mut told = told.lock().unwrap();
        if told.elapsed() >= TELL_EVERY {
            *told = Instant::now();
            tell(state, Some(p));
        }
    };
    let only = match scope {
        Scope::All => None,
        Scope::Folder(f) => Some(Path::new(f)),
    };
    let stop = || STOP.load(Ordering::Relaxed);
    let gone = local::scan(&state.db, &local::covers_dir(&state.app), only, &stop, &progress);
    let p = *seen.lock().unwrap();
    let ms = started.elapsed().as_millis() as u64;
    tracing::info!(found = p.found, read = p.read, gone = gone.len(), ms, "local music: scanned");
}

/// Read what is new in one of the folders, for the downloads that land there.
pub fn folder_changed(state: &Arc<AppState>, folder: String) {
    start(state, Scope::Folder(folder));
}

pub fn spawn_at_launch(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(AFTER_LAUNCH).await;
        if !local::folders(&state.db).is_empty() {
            start(&state, Scope::All);
        }
    });
}

/// The app is closing: what was read so far is stored, and the next launch goes on from there.
pub fn shutdown() {
    let mut scan = SCAN.lock().unwrap();
    scan.next = None;
    STOP.store(true, Ordering::SeqCst);
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    path: String,
    /// False with its drive unplugged; its songs stay, and play again once it is back.
    online: bool,
    songs: i64,
    size: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    folders: Vec<FolderView>,
    /// Folders inside those whose files are left out, and the seconds a song has to last.
    excluded: Vec<String>,
    shortest: i64,
    progress: Option<Progress>,
}

fn status(state: &AppState) -> Status {
    let folders = local::folders(&state.db);
    let mut counts = vec![(0, 0); folders.len()];
    state.db.each_local_file(|path, size| {
        if let Some(i) = folders.iter().position(|f| Path::new(path).starts_with(f)) {
            counts[i].0 += 1;
            counts[i].1 += size;
        }
    });
    let view = |(path, (songs, size)): (String, (i64, i64))| {
        let online = local::is_online(&path) || (songs == 0 && Path::new(&path).is_dir());
        FolderView { path, online, songs, size }
    };
    Status {
        folders: folders.into_iter().zip(counts).map(view).collect(),
        excluded: local::excluded(&state.db),
        shortest: local::shortest(&state.db),
        progress: SCAN.lock().unwrap().running,
    }
}

type St<'a> = State<'a, Arc<AppState>>;

#[tauri::command]
pub async fn local_status(state: St<'_>) -> Result<Status, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || status(&st)).await.map_err(|e| e.to_string())
}

/// Read the folders again. Not `asked` for by the user, only when it has been a while.
#[tauri::command]
pub async fn local_scan(state: St<'_>, asked: bool) -> Result<(), String> {
    let stale = SCAN.lock().unwrap().last.is_none_or(|at| at.elapsed() >= STALE);
    let running = SCAN.lock().unwrap().running.is_some();
    if (asked || stale) && !running && !local::folders(&state.db).is_empty() {
        start(&state, Scope::All);
    }
    Ok(())
}

#[tauri::command]
pub async fn local_add_folder(state: St<'_>, path: String) -> Result<Status, String> {
    local::add_folder(&state.db, path);
    local::allow_music_paths(&state.app, &state.db);
    start(&state, Scope::All);
    local_status(state).await
}

/// Stop watching a folder. Its songs leave the library; nothing on the disk is touched.
#[tauri::command]
pub async fn local_remove_folder(state: St<'_>, path: String) -> Result<Status, String> {
    local::remove_folder(&state.db, &path);
    // The read under way may be of that very folder.
    STOP.store(true, Ordering::SeqCst);
    start(&state, Scope::All);
    local_status(state).await
}

/// Leave a folder out of the library, or take it back in.
#[tauri::command]
pub async fn local_exclude(state: St<'_>, path: String, out: bool) -> Result<Status, String> {
    local::exclude(&state.db, &path, out);
    STOP.store(true, Ordering::SeqCst);
    start(&state, Scope::All);
    local_status(state).await
}

/// Leave out the songs that last less than this.
#[tauri::command]
pub async fn local_set_shortest(state: St<'_>, secs: i64) -> Result<Status, String> {
    local::set_shortest(&state.db, secs);
    crate::own::changed(crate::own::Source::Local);
    state.own.renew(&state, crate::own::Source::Local).await;
    local_status(state).await
}

/// Read every file again, also those that didn't change.
#[tauri::command]
pub async fn local_read_again(state: St<'_>) -> Result<(), String> {
    state.db.read_local_again();
    start(&state, Scope::All);
    Ok(())
}

#[tauri::command]
pub async fn artist_split(state: St<'_>) -> Result<crate::artist_split::View, String> {
    Ok(crate::artist_split::view(&state.db))
}

#[tauri::command]
pub async fn set_artist_split(
    state: St<'_>,
    choice: crate::artist_split::Choice,
) -> Result<crate::artist_split::View, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || crate::artist_split::choose(&st.db, choice))
        .await
        .map_err(|e| e.to_string())?;
    for source in [crate::own::Source::Local, crate::own::Source::Cloud] {
        state.own.renew(&state, source).await;
    }
    Ok(crate::artist_split::view(&state.db))
}
