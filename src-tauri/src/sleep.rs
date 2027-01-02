//! The sleep timer: stop the music after some minutes, or when the song playing ends.
//!
//! It lives here rather than in the UI because it has to work with the window closed to the tray,
//! where the webview's timers are throttled or the page is gone.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{Emitter, State};

use crate::state::AppState;

/// The last stretch fades out instead of cutting the song.
const FADE_MS: i64 = 10_000;
const FADE_STEPS: u32 = 40;
/// How long the wait before the fade sleeps at a time. Bounded because the deadline is wall-clock
/// time and a suspended machine stops tokio's clock: one long sleep would run late by however long
/// the lid was closed.
const WAIT_SLICE_MS: i64 = 30_000;
/// Longest timer the UI can ask for.
const MAX_MINUTES: i64 = 24 * 60;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum SleepMode {
    #[default]
    Off,
    /// Stops at this Unix time, in ms. The UI counts down to it on its own.
    #[serde(rename_all = "camelCase")]
    Time { ends_at: i64 },
    /// Stops when this song does.
    Song {
        #[serde(skip)]
        video_id: String,
        /// It played to its end, so whatever starts next is past it, even the same song again.
        #[serde(skip)]
        ended: bool,
    },
}

#[derive(Default)]
struct Inner {
    mode: SleepMode,
    /// Bumped by every change, so the task of a timer that was replaced knows to leave.
    gen: u64,
}

#[derive(Default)]
pub struct SleepTimer(Mutex<Inner>);

impl SleepTimer {
    pub fn mode(&self) -> SleepMode {
        self.0.lock().unwrap().mode.clone()
    }

    fn set(&self, mode: SleepMode) -> u64 {
        let mut inner = self.0.lock().unwrap();
        inner.mode = mode;
        inner.gen += 1;
        inner.gen
    }

    /// Turn off the timer started under `gen`. False when it is no longer the one running.
    fn finish(&self, gen: u64) -> bool {
        let mut inner = self.0.lock().unwrap();
        if inner.gen != gen {
            return false;
        }
        inner.mode = SleepMode::Off;
        inner.gen += 1;
        true
    }

    fn is_current(&self, gen: u64) -> bool {
        self.0.lock().unwrap().gen == gen
    }

    /// Run `f` unless the timer started under `gen` was replaced. Under the lock, so a fade step
    /// cannot land after the change that put the volume back.
    fn while_current(&self, gen: u64, f: impl FnOnce()) -> bool {
        let inner = self.0.lock().unwrap();
        let current = inner.gen == gen;
        if current {
            f();
        }
        current
    }

    pub fn is_after_song(&self) -> bool {
        matches!(self.0.lock().unwrap().mode, SleepMode::Song { .. })
    }

    /// The song playing reached its end.
    pub fn song_ended(&self) {
        if let SleepMode::Song { ended, .. } = &mut self.0.lock().unwrap().mode {
            *ended = true;
        }
    }

    /// The Song/Video switch traded the playing id for its other version.
    pub fn song_swapped(&self, from: &str, to: &str) {
        if let SleepMode::Song { video_id, .. } = &mut self.0.lock().unwrap().mode {
            if video_id == from {
                *video_id = to.to_owned();
            }
        }
    }

    /// Whether "end of this song" is due now that `starting` is about to play, and if so turn it
    /// off. `None` when the caller already knows the song is over.
    pub fn take_after_song(&self, starting: Option<&str>) -> bool {
        let mut inner = self.0.lock().unwrap();
        let due = match &inner.mode {
            SleepMode::Song { video_id, ended } => {
                *ended || starting.map_or(true, |id| id != video_id)
            }
            _ => false,
        };
        if due {
            inner.mode = SleepMode::Off;
            inner.gen += 1;
        }
        due
    }
}

/// Amplitude at `step` of [`FADE_STEPS`]: a quarter cosine, 1 to 0.
fn fade_amp(step: u32) -> f64 {
    let turn = f64::from(step.min(FADE_STEPS)) / f64::from(FADE_STEPS);
    if step >= FADE_STEPS {
        0.0
    } else {
        (turn * std::f64::consts::FRAC_PI_2).cos()
    }
}

/// How long to hold a step so that the ones left end on the deadline.
fn step_delay_ms(left_ms: i64, step: u32) -> i64 {
    let steps_left = i64::from(FADE_STEPS.saturating_sub(step) + 1);
    (left_ms.max(0) / steps_left).max(1)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The new deadline: `minutes` from now, or on top of a running timer when `extend` is set.
fn deadline(mode: &SleepMode, minutes: i64, extend: bool, now: i64) -> i64 {
    let from = match mode {
        SleepMode::Time { ends_at } if extend => (*ends_at).max(now),
        _ => now,
    };
    (from + minutes * 60_000).min(now + MAX_MINUTES * 60_000)
}

impl AppState {
    pub(crate) fn emit_sleep_timer(&self) {
        let _ = self.app.emit("sleep-timer", self.sleep.mode());
    }

    async fn sleep_at(self: Arc<Self>, ends_at: i64, gen: u64) {
        loop {
            let wait = ends_at - now_ms() - FADE_MS;
            if wait <= 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(wait.min(WAIT_SLICE_MS) as u64)).await;
            if !self.sleep.is_current(gen) {
                return;
            }
        }
        // It always runs to the deadline, playing or not: music resumed inside the fade comes back
        // at the faded level rather than being stopped early.
        for step in 1..=FADE_STEPS {
            let left = ends_at - now_ms();
            if left <= 0 {
                break;
            }
            // Turned off or extended mid-fade: whoever did it put the volume back.
            if !self.sleep.while_current(gen, || {
                let _ = self.player.set_sleep_gain(fade_amp(step));
            }) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(step_delay_ms(left, step) as u64)).await;
        }
        if !self.sleep.finish(gen) {
            return;
        }
        self.pause_for_sleep();
        // Let the output go quiet first, or the last buffer is heard at full volume.
        tokio::time::sleep(Duration::from_millis(150)).await;
        let _ = self.player.set_sleep_gain(1.0);
        tracing::info!("sleep timer: music paused");
        self.emit_sleep_timer();
    }
}

type St<'a> = State<'a, Arc<AppState>>;

#[tauri::command]
pub fn sleep_timer(state: St<'_>) -> SleepMode {
    state.sleep.mode()
}

/// `minutes` starts a timer (or adds to the one running, with `extend`), `after_song` stops when
/// the current song ends, and neither turns it off. Whatever was set before is replaced.
#[tauri::command]
pub async fn set_sleep_timer(
    state: St<'_>,
    minutes: Option<i64>,
    extend: Option<bool>,
    after_song: Option<bool>,
) -> Result<SleepMode, String> {
    let state = state.inner().clone();
    let before = state.sleep.mode();
    let minutes = minutes.filter(|m| *m > 0).map(|m| m.min(MAX_MINUTES));

    if after_song == Some(true) {
        let video_id = state.current_video_id().await.ok_or("nothing is playing")?;
        // Before the lookahead goes, so that a prime already resolving cannot put it back.
        state.sleep.set(SleepMode::Song { video_id, ended: false });
        state.hold_lookahead().await;
    } else if let Some(minutes) = minutes {
        let ends_at = deadline(&before, minutes, extend == Some(true), now_ms());
        let gen = state.sleep.set(SleepMode::Time { ends_at });
        tauri::async_runtime::spawn(state.clone().sleep_at(ends_at, gen));
    } else {
        state.sleep.set(SleepMode::Off);
    }
    // The timer replaced may have been fading.
    let _ = state.player.set_sleep_gain(1.0);
    if matches!(before, SleepMode::Song { .. }) && after_song != Some(true) {
        let state = state.clone();
        tauri::async_runtime::spawn(async move { state.release_lookahead().await });
    }
    state.emit_sleep_timer();
    Ok(state.sleep.mode())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(id: &str) -> SleepTimer {
        let t = SleepTimer::default();
        t.set(SleepMode::Song { video_id: id.into(), ended: false });
        t
    }

    #[test]
    fn end_of_song_waits_for_another_song() {
        let t = after("a");
        assert!(!t.take_after_song(Some("a")), "a retry of the same song is not its end");
        assert!(t.take_after_song(Some("b")));
        assert!(!t.take_after_song(Some("c")), "it fires once");
        assert_eq!(t.mode(), SleepMode::Off);
    }

    #[test]
    fn end_of_song_fires_when_the_same_song_comes_round_again() {
        let t = after("a");
        t.song_ended();
        assert!(t.take_after_song(Some("a")));
    }

    #[test]
    fn end_of_song_follows_the_song_video_switch() {
        let t = after("song");
        t.song_swapped("song", "video");
        assert!(!t.take_after_song(Some("video")));
        assert!(t.take_after_song(Some("next")));
    }

    #[test]
    fn a_minutes_timer_ignores_track_changes() {
        let t = SleepTimer::default();
        t.set(SleepMode::Time { ends_at: 1 });
        t.song_ended();
        assert!(!t.take_after_song(None));
        assert!(!t.is_after_song());
    }

    #[test]
    fn a_replaced_timer_cannot_finish() {
        let t = SleepTimer::default();
        let old = t.set(SleepMode::Time { ends_at: 1 });
        let new = t.set(SleepMode::Time { ends_at: 2 });
        assert!(!t.is_current(old));
        assert!(!t.finish(old));
        assert_eq!(t.mode(), SleepMode::Time { ends_at: 2 });
        assert!(t.finish(new));
        assert_eq!(t.mode(), SleepMode::Off);
    }

    #[test]
    fn extending_adds_to_the_time_left() {
        let running = SleepMode::Time { ends_at: 100_000 };
        assert_eq!(deadline(&running, 15, true, 40_000), 100_000 + 15 * 60_000);
        assert_eq!(deadline(&running, 15, false, 40_000), 40_000 + 15 * 60_000);
        assert_eq!(deadline(&SleepMode::Off, 15, true, 40_000), 40_000 + 15 * 60_000);
        // Never past a day out, however many times it is pressed.
        let far = SleepMode::Time { ends_at: MAX_MINUTES * 60_000 };
        assert_eq!(deadline(&far, 15, true, 0), MAX_MINUTES * 60_000);
    }

    #[test]
    fn the_fade_ends_silent_and_on_time() {
        assert!(fade_amp(1) > 0.99);
        assert!((1..FADE_STEPS).all(|s| fade_amp(s + 1) < fade_amp(s)));
        assert_eq!(fade_amp(FADE_STEPS), 0.0);
        assert_eq!(step_delay_ms(FADE_MS, 1), 250);
        assert_eq!(step_delay_ms(250, FADE_STEPS), 250);
        assert_eq!(step_delay_ms(-5, 3), 1);
    }

    #[test]
    fn the_ui_gets_a_tagged_mode() {
        let json = |m| serde_json::to_value::<SleepMode>(m).unwrap();
        assert_eq!(json(SleepMode::Off), serde_json::json!({ "mode": "off" }));
        assert_eq!(
            json(SleepMode::Time { ends_at: 5 }),
            serde_json::json!({ "mode": "time", "endsAt": 5 })
        );
        assert_eq!(
            json(SleepMode::Song { video_id: "x".into(), ended: false }),
            serde_json::json!({ "mode": "song" })
        );
    }
}
