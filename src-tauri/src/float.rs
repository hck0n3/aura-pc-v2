//! The music video in a small window of its own, over whatever else is open.
//!
//! It is the main window itself, made small and kept on top: mpv draws the picture into that window
//! (`nativevideo.rs`), and moving it to another one would cut the video. The page shows only the
//! picture meanwhile (`FloatVideo.svelte`). What the window was like is written down before anything
//! changes, so quitting, or a crash, with the small one up still opens the app as it was.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

use crate::db::Db;
use crate::state::AppState;

/// 16:9, as music videos are.
const SIZE: (f64, f64) = (480.0, 270.0);
const LEAST: (f64, f64) = (256.0, 144.0);
/// The main window's own, as in tauri.conf.json.
const MAIN_LEAST: (f64, f64) = (640.0, 620.0);
const MARGIN: f64 = 24.0;
/// Where the user left the small one, and how the main window was before it.
const FLOAT_KEY: &str = "float_window";
const BEFORE_KEY: &str = "float_before";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Place {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    #[serde(default)]
    maximized: bool,
    #[serde(default)]
    decorated: bool,
}

impl Place {
    fn of(w: &WebviewWindow) -> Option<Place> {
        let (at, size) = (w.outer_position().ok()?, w.inner_size().ok()?);
        Some(Place {
            x: at.x,
            y: at.y,
            w: size.width,
            h: size.height,
            maximized: w.is_maximized().unwrap_or(false),
            decorated: w.is_decorated().unwrap_or(false),
        })
    }

    fn put(self, w: &WebviewWindow) {
        let _ = w.set_size(PhysicalSize::new(self.w, self.h));
        let _ = w.set_position(PhysicalPosition::new(self.x, self.y));
    }
}

fn read(db: &Db, key: &str) -> Option<Place> {
    db.get_setting(key).and_then(|s| serde_json::from_str(&s).ok())
}

fn write(db: &Db, key: &str, place: Option<Place>) {
    let text = place.and_then(|p| serde_json::to_string(&p).ok()).unwrap_or_default();
    db.set_setting(key, &text);
}

fn main_window(app: &AppHandle) -> Option<(WebviewWindow, Arc<AppState>)> {
    Some((app.get_webview_window("main")?, app.try_state::<Arc<AppState>>()?.inner().clone()))
}

/// Whether the small window is up.
fn is_on(db: &Db) -> bool {
    read(db, BEFORE_KEY).is_some()
}

/// Main thread: the calls have to land in the order they are made.
fn open(app: &AppHandle) {
    let Some((w, state)) = main_window(app) else { return };
    if is_on(&state.db) {
        return;
    }
    let maximized = w.is_maximized().unwrap_or(false);
    if maximized {
        // The size it goes back to when it is not maximized any more is the one to write down.
        let _ = w.unmaximize();
    }
    let Some(before) = Place::of(&w) else { return };
    write(&state.db, BEFORE_KEY, Some(Place { maximized, ..before }));
    #[cfg(target_os = "linux")]
    let _ = w.with_webview(|wv| {
        // As in mini.rs: WebKitGTK's view would hold the window open at 200 px.
        use gtk::prelude::WidgetExt;
        wv.inner().set_size_request(1, 1);
    });
    if before.decorated && !cfg!(target_os = "macos") {
        let _ = w.set_decorations(false);
    }
    let _ = w.set_min_size(Some(LogicalSize::new(LEAST.0, LEAST.1)));
    let _ = w.set_always_on_top(true);
    let left = read(&state.db, FLOAT_KEY).filter(|p| {
        crate::mini::on_a_display(&w, PhysicalPosition::new(p.x, p.y), PhysicalSize::new(p.w, p.h))
    });
    if let Some(place) = left.or_else(|| corner(&w)) {
        place.put(&w);
    }
}

/// The bottom right of the display the app is on, clear of its taskbar.
fn corner(w: &WebviewWindow) -> Option<Place> {
    let m = w.current_monitor().ok().flatten().or_else(|| w.primary_monitor().ok().flatten())?;
    let (area, scale) = (m.work_area(), m.scale_factor());
    let px = |logical: f64| (logical * scale).round() as i32;
    let (width, height) = (px(SIZE.0), px(SIZE.1));
    Some(Place {
        x: area.position.x + area.size.width as i32 - width - px(MARGIN),
        y: area.position.y + area.size.height as i32 - height - px(MARGIN),
        w: width as u32,
        h: height as u32,
        maximized: false,
        decorated: false,
    })
}

/// Back to the window it was. Main thread.
fn close(app: &AppHandle) {
    let Some((w, state)) = main_window(app) else { return };
    let Some(before) = read(&state.db, BEFORE_KEY) else { return };
    if let Some(small) = Place::of(&w).filter(|p| !p.maximized) {
        write(&state.db, FLOAT_KEY, Some(small));
    }
    let _ = w.set_always_on_top(false);
    if before.decorated && !cfg!(target_os = "macos") {
        let _ = w.set_decorations(true);
    }
    before.put(&w);
    let _ = w.set_min_size(Some(LogicalSize::new(MAIN_LEAST.0, MAIN_LEAST.1)));
    if before.maximized {
        let _ = w.maximize();
    }
    write(&state.db, BEFORE_KEY, None);
}

/// Aura was quit with the small window up: open as it was before it. From `setup`, once the
/// window-state plugin has put back the size it saw last.
pub fn recover(w: &WebviewWindow, db: &Db) {
    let Some(before) = read(db, BEFORE_KEY) else { return };
    before.put(w);
    if before.maximized {
        let _ = w.maximize();
    }
    write(db, BEFORE_KEY, None);
}

/// Quitting: remember where the small one was.
pub fn save_position(app: &AppHandle) {
    let Some((w, state)) = main_window(app) else { return };
    if is_on(&state.db) {
        write(&state.db, FLOAT_KEY, Place::of(&w));
    }
}

/// Make the main window the small one, or itself again.
#[tauri::command]
pub async fn float_window(app: AppHandle, on: bool) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if on {
            open(&handle);
        } else {
            close(&handle);
        }
        let _ = tx.send(());
    })
    .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_window_was_is_kept_until_it_is_back() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        assert!(!is_on(&db));
        let was = Place { x: -5, y: 7, w: 1200, h: 800, maximized: true, decorated: false };
        write(&db, BEFORE_KEY, Some(was));
        assert!(is_on(&db));
        assert_eq!(read(&db, BEFORE_KEY), Some(was));
        write(&db, BEFORE_KEY, None);
        assert!(!is_on(&db));
    }
}
