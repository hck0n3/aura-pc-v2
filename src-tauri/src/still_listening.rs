//! «¿Sigues escuchando?»: after three hours of music with nobody touching Aura, pause it and ask.
//! With no answer in a minute it stays stopped. Same times and rules as Aura on Android
//! (`StillListeningPolicy`): any pause, and any skip, seek or pick of the listener's, starts the
//! three hours again.
//!
//! The question is drawn by the page (`StillListeningDialog.svelte`). The count lives here because
//! the page's timers are throttled while the window is hidden, which is when this matters most.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager, State};

use crate::state::AppState;

/// Music on end before asking.
const ASK_AFTER: Duration = Duration::from_secs(3 * 60 * 60);
/// How long the question waits for an answer.
const ANSWER_WINDOW: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Inner {
    /// When the music started, or the listener last did something with it. `None` while paused.
    since: Option<Instant>,
    /// The question on screen, by number, so the minute of an old one cannot close a newer one.
    asking: Option<u64>,
    asked: u64,
}

#[derive(Default)]
pub struct StillListening(Mutex<Inner>);

impl StillListening {
    /// Play or pause, from anywhere. Repeats of "playing" (every song change says so) do not start
    /// the count again. True when playing settled a question that was up.
    pub fn playing(&self, playing: bool, now: Instant) -> bool {
        let mut s = self.0.lock().unwrap();
        if !playing {
            s.since = None;
            return false;
        }
        s.since.get_or_insert(now);
        s.asking.take().is_some()
    }

    /// The listener picked, skipped or moved within a song.
    pub fn touched(&self, now: Instant) {
        if let Some(since) = &mut self.0.lock().unwrap().since {
            *since = now;
        }
    }

    /// The number of the question to put up, once, when the three hours are over.
    pub fn due(&self, now: Instant) -> Option<u64> {
        let mut s = self.0.lock().unwrap();
        let since = s.since?;
        if s.asking.is_some() || now.saturating_duration_since(since) < ASK_AFTER {
            return None;
        }
        // The pause that comes with the question says so later: count nothing until then.
        s.since = None;
        s.asked += 1;
        s.asking = Some(s.asked);
        s.asking
    }

    /// Take the question down: that one, or whichever is up. False when it was already gone.
    pub fn settle(&self, question: Option<u64>) -> bool {
        let mut s = self.0.lock().unwrap();
        if question.is_some() && s.asking != question {
            return false;
        }
        s.asking.take().is_some()
    }

    pub fn asking(&self) -> bool {
        self.0.lock().unwrap().asking.is_some()
    }
}

impl AppState {
    fn emit_still_listening(&self) {
        let _ = self.app.emit("still-listening", self.still_listening.asking());
    }

    /// From every play and pause.
    pub(crate) fn still_listening_playing(&self, playing: bool) {
        if self.still_listening.playing(playing, Instant::now()) {
            self.emit_still_listening();
        }
    }

    /// From every position tick, the only clock that runs exactly while music does.
    pub(crate) fn still_listening_tick(&self) {
        let Some(question) = self.still_listening.due(Instant::now()) else { return };
        tracing::info!("still listening: asked, music paused");
        // As for the sleep timer: nothing may bring the music back behind the question.
        self.pause_for_sleep();
        self.emit_still_listening();
        if !self.app.webview_windows().values().any(|w| w.is_focused().unwrap_or(false)) {
            let spanish = self.db.get_setting("locale").is_some_and(|l| l.starts_with("es"));
            let (title, body) = notice(spanish);
            crate::notify::action(&self.app, title, body);
        }
        let Some(me) = self.app.try_state::<Arc<AppState>>().map(|s| s.inner().clone()) else {
            return;
        };
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(ANSWER_WINDOW).await;
            if me.still_listening.settle(Some(question)) {
                tracing::info!("still listening: no answer, music stays stopped");
                me.emit_still_listening();
            }
        });
    }
}

fn notice(spanish: bool) -> (&'static str, &'static str) {
    if spanish {
        (
            "¿Sigues escuchando?",
            "La música lleva 3 horas sonando, así que la pausamos. Pulsa reproducir para seguir.",
        )
    } else {
        (
            "Still listening?",
            "The music has been playing for 3 hours, so it was paused. Press play to go on.",
        )
    }
}

/// Whether the question is up, for a page that has just loaded.
#[tauri::command]
pub fn still_listening_asking(state: State<'_, Arc<AppState>>) -> bool {
    state.still_listening.asking()
}

/// The answer from the dialog.
#[tauri::command]
pub async fn answer_still_listening(
    state: State<'_, Arc<AppState>>,
    yes: bool,
) -> Result<(), String> {
    // Too late, or already playing again: the music is as the listener left it.
    if state.still_listening.settle(None) {
        state.emit_still_listening();
        if yes {
            state.resume_or_toggle_here().await;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    #[test]
    fn asks_once_after_three_hours_of_music() {
        let (s, start) = (StillListening::default(), Instant::now());
        assert_eq!(s.due(start + 9 * HOUR), None, "nothing plays, nothing to ask");
        s.playing(true, start);
        // Every song says it is playing; that is still the same music.
        s.playing(true, start + 2 * HOUR);
        assert_eq!(s.due(start + 3 * HOUR - Duration::from_secs(1)), None);
        assert_eq!(s.due(start + 3 * HOUR), Some(1));
        assert!(s.asking());
        assert_eq!(s.due(start + 3 * HOUR), None, "already asking");
    }

    #[test]
    fn a_pause_or_the_listener_starts_the_count_again() {
        let (s, start) = (StillListening::default(), Instant::now());
        s.playing(true, start);
        s.playing(false, start + 2 * HOUR);
        s.playing(true, start + 2 * HOUR);
        assert_eq!(s.due(start + 4 * HOUR), None);
        s.touched(start + 4 * HOUR);
        assert_eq!(s.due(start + 6 * HOUR), None);
        assert!(s.due(start + 7 * HOUR).is_some());
    }

    #[test]
    fn touching_a_paused_player_does_not_start_the_count() {
        let (s, start) = (StillListening::default(), Instant::now());
        s.touched(start);
        assert_eq!(s.due(start + 5 * HOUR), None);
    }

    #[test]
    fn playing_again_answers_and_the_pause_of_the_question_does_not() {
        let (s, start) = (StillListening::default(), Instant::now());
        s.playing(true, start);
        s.due(start + 3 * HOUR);
        assert!(!s.playing(false, start + 3 * HOUR));
        assert!(s.asking());
        assert!(s.playing(true, start + 3 * HOUR));
        assert!(!s.asking());
        assert_eq!(s.due(start + 5 * HOUR), None, "three hours from the answer");
        assert!(s.due(start + 6 * HOUR).is_some());
    }

    #[test]
    fn the_minute_of_an_old_question_leaves_a_new_one_up() {
        let (s, start) = (StillListening::default(), Instant::now());
        s.playing(true, start);
        let old = s.due(start + 3 * HOUR);
        s.playing(true, start + 3 * HOUR);
        let new = s.due(start + 6 * HOUR);
        assert_ne!(old, new);
        assert!(!s.settle(old));
        assert!(s.asking());
        assert!(s.settle(new));
        assert!(!s.settle(None));
    }
}
