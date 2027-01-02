//! ✕ on the main window: ask whether to minimize or close Aura, or do what the user chose for good.
//!
//! The question itself is drawn by the page (`CloseDialog.svelte`), and a page can hang. One that
//! has not said it is showing the question does not keep the window open: the next ✕ closes Aura.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;
use crate::tray;

/// `minimize`, `quit`, or anything else (unset included) to ask every time. The older
/// `close_to_tray` switch is not read: it never offered the question.
pub const SETTING: &str = "close_action";

/// How long the page gets to put the question up before the next ✕ stops waiting for it. Longer
/// than an impatient double click on a busy PC.
const PATIENCE: Duration = Duration::from_secs(3);

/// When the page was asked, until it answers that the question is up.
static UNANSWERED: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Debug, PartialEq, Clone, Copy)]
enum OnClose {
    Ask,
    Minimize,
    Quit,
}

fn on_close(setting: Option<&str>, unanswered_for: Option<Duration>) -> OnClose {
    match setting {
        Some("minimize") => OnClose::Minimize,
        Some("quit") => OnClose::Quit,
        _ if unanswered_for.is_some_and(|waited| waited >= PATIENCE) => OnClose::Quit,
        _ => OnClose::Ask,
    }
}

/// ✕, Alt+F4, or the window manager asked to close the main window.
pub fn requested(window: &tauri::Window, api: &tauri::CloseRequestApi) {
    let app = window.app_handle();
    let setting = app.try_state::<Arc<AppState>>().and_then(|s| s.db.get_setting(SETTING));
    let mut unanswered = UNANSWERED.lock().unwrap();
    match on_close(setting.as_deref(), unanswered.map(|since| since.elapsed())) {
        // The window goes, and lib.rs exits once it is destroyed.
        OnClose::Quit => {}
        OnClose::Minimize => {
            api.prevent_close();
            minimize(app);
        }
        OnClose::Ask => {
            api.prevent_close();
            unanswered.get_or_insert_with(Instant::now);
            drop(unanswered);
            // Closed from the taskbar while minimized: the question has to be seen.
            let _ = window.unminimize();
            let _ = window.set_focus();
            let _ = app.emit_to("main", "close-asked", ());
        }
    }
}

/// Out of the way with the music still playing: in the tray, or in the taskbar where there is no
/// tray icon to come back from (#232).
fn minimize(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else { return };
    if tray::available() {
        let _ = window.hide();
        tray::set_main_visible(app, false);
    } else {
        let _ = window.minimize();
    }
}

/// The page has the question on screen.
#[tauri::command]
pub fn close_question_shown() {
    *UNANSWERED.lock().unwrap() = None;
}

/// The answer. `remember` makes it what ✕ does from now on; Settings ▸ General changes it back.
#[tauri::command]
pub fn answer_close(
    app: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    quit: bool,
    remember: bool,
) {
    if remember {
        state.db.set_setting(SETTING, if quit { "quit" } else { "minimize" });
    }
    if quit {
        app.exit(0);
    } else {
        minimize(&app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_until_told_otherwise() {
        assert_eq!(on_close(None, None), OnClose::Ask);
        assert_eq!(on_close(Some("ask"), None), OnClose::Ask);
        assert_eq!(on_close(Some("minimize"), None), OnClose::Minimize);
        assert_eq!(on_close(Some("quit"), None), OnClose::Quit);
    }

    #[test]
    fn a_page_that_never_asks_cannot_hold_the_window_open() {
        assert_eq!(on_close(None, Some(Duration::from_millis(300))), OnClose::Ask);
        assert_eq!(on_close(None, Some(PATIENCE)), OnClose::Quit);
        assert_eq!(on_close(Some("minimize"), Some(PATIENCE)), OnClose::Minimize);
    }
}
