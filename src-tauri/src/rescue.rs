//! «¿La música dejó de sonar?»: every repair Aura already has, run once and in order because the
//! user asked, and then a real song is asked for without playing it. The same plan as Aura on
//! Android (`PlaybackRescue.kt`). The account, the music and the downloads are never touched.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{Emitter, State};

use crate::orchestrator::ResolveError;
use crate::state::AppState;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    /// The offline switch, and whether YouTube Music answers.
    Connection,
    /// The player table published online: the fix that arrives without an update.
    LiveFix,
    /// YouTube's player code and what runs it.
    Decoder,
    /// The anonymous session and its tokens. A signed-in one is never replaced.
    Session,
    /// The addresses kept for the songs of the queue.
    Links,
    /// A real song resolved, and its bytes asked for.
    TestSong,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum StepState {
    Running,
    Done,
    Failed,
}

/// What the page explains. It turns `WaitForFix` into "there is a newer version" when there is one:
/// the page is what looks for updates (updater.svelte.ts).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Fixed,
    NoInternet,
    OfflineModeOn,
    /// YouTube is refusing the account: signing in again is the user's step.
    SessionExpired,
    WaitForFix,
}

#[derive(Clone, Copy, Default)]
struct Facts {
    offline_mode: bool,
    online: bool,
    test_passed: bool,
    signed_in: bool,
    session_refused: bool,
}

fn decide(f: Facts) -> Outcome {
    if f.offline_mode {
        Outcome::OfflineModeOn
    } else if !f.online {
        Outcome::NoInternet
    } else if f.test_passed {
        Outcome::Fixed
    } else if f.signed_in && f.session_refused {
        Outcome::SessionExpired
    } else {
        Outcome::WaitForFix
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    outcome: Outcome,
    /// The user's own proxy is worth a look: with a dead one nothing plays.
    proxy: bool,
}

/// Repairs repeated back to back look automated and fix nothing more.
const COOLDOWN: Duration = Duration::from_secs(2 * 60);
static LAST_RUN: Mutex<Option<Instant>> = Mutex::new(None);

/// Seconds until another run may start, 0 when it may.
fn wait_left(last: Option<Instant>, now: Instant) -> u64 {
    let left = last.map_or(Duration::ZERO, |at| COOLDOWN.saturating_sub(now - at));
    left.as_secs_f64().ceil() as u64
}

/// A song that has been on YouTube since the start, for when nothing of the user's can be tested.
const FALLBACK_SONG: &str = "dQw4w9WgXcQ";

fn test_song(queued: Option<&str>) -> &str {
    let online = |id: &&str| {
        id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    queued.filter(online).unwrap_or(FALLBACK_SONG)
}

impl AppState {
    fn rescue_step(&self, step: Step, state: StepState) {
        if state != StepState::Running {
            tracing::info!(?step, ?state, "rescue");
        }
        let _ = self.app.emit("rescue-step", serde_json::json!({ "step": step, "state": state }));
    }

    /// One step, given up on after `secs`.
    async fn rescue_run(&self, step: Step, secs: u64, work: impl Future<Output = bool>) -> bool {
        self.rescue_step(step, StepState::Running);
        let ok = tokio::time::timeout(Duration::from_secs(secs), work).await.unwrap_or(false);
        self.rescue_step(step, if ok { StepState::Done } else { StepState::Failed });
        ok
    }

    async fn rescue(&self) -> Outcome {
        let mut facts = Facts {
            offline_mode: crate::offline::is_on(&self.db),
            signed_in: self.it.is_logged_in(),
            ..Default::default()
        };
        facts.online = self
            .rescue_run(Step::Connection, 10, async {
                !facts.offline_mode && crate::http::network_reachable().await
            })
            .await;
        if !facts.online {
            return decide(facts);
        }
        self.rescue_run(Step::LiveFix, 25, self.orchestrator.repair_table()).await;
        self.rescue_run(Step::Decoder, 20, async {
            self.orchestrator.repair_decoder().await;
            true
        })
        .await;
        self.rescue_run(Step::Session, 25, async {
            self.orchestrator.repair_tokens().await;
            if facts.signed_in {
                return true;
            }
            match self.it.fetch_visitor_data().await {
                Ok(visitor) => {
                    self.db.set_setting("visitor_data", &visitor);
                    self.it.set_visitor_data(Some(visitor));
                    true
                }
                Err(_) => false,
            }
        })
        .await;
        let (queue, current) = self.queued_ids().await;
        self.rescue_run(Step::Links, 10, async {
            queue.iter().for_each(|id| self.db.evict_stream(id));
            true
        })
        .await;
        let id = test_song(current.as_deref());
        tracing::info!(video_id = id, "rescue: testing");
        facts.test_passed = self
            .rescue_run(Step::TestSong, 60, async {
                for id in [id, FALLBACK_SONG] {
                    // Every address it answers with has already been asked for its bytes.
                    match self
                        .orchestrator
                        .resolve(id, false, self.quality(), &self.disabled_clients())
                        .await
                    {
                        Ok(_) => return true,
                        Err(e) => {
                            facts.session_refused |= matches!(e, ResolveError::SignInRequired(_));
                            tracing::warn!(video_id = id, error = %e, "rescue: test song failed");
                        }
                    }
                    if id == FALLBACK_SONG {
                        break;
                    }
                }
                false
            })
            .await;
        if !facts.test_passed {
            facts.online = crate::http::network_reachable().await;
        }
        decide(facts)
    }
}

/// Run the repair. Each step is told as `rescue-step`; the error is the seconds left to wait.
#[tauri::command]
pub async fn rescue_playback(state: State<'_, Arc<AppState>>) -> Result<Report, u64> {
    {
        let mut last = LAST_RUN.lock().unwrap();
        let wait = wait_left(*last, Instant::now());
        if wait > 0 {
            return Err(wait);
        }
        *last = Some(Instant::now());
    }
    let outcome = state.rescue().await;
    tracing::info!(?outcome, "rescue");
    if matches!(outcome, Outcome::NoInternet | Outcome::OfflineModeOn) {
        // Nothing was repaired: the user fixes that and tries again.
        *LAST_RUN.lock().unwrap() = None;
    }
    let proxy =
        crate::http::has_proxy() && !matches!(outcome, Outcome::Fixed | Outcome::OfflineModeOn);
    Ok(Report { outcome, proxy })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_the_first_thing_that_explains_it() {
        let ok = Facts { online: true, ..Default::default() };
        assert_eq!(decide(Facts { test_passed: true, ..ok }), Outcome::Fixed);
        assert_eq!(decide(Facts { offline_mode: true, ..ok }), Outcome::OfflineModeOn);
        assert_eq!(decide(Facts::default()), Outcome::NoInternet);
        assert_eq!(decide(ok), Outcome::WaitForFix);
        let refused = Facts { session_refused: true, ..ok };
        assert_eq!(decide(refused), Outcome::WaitForFix, "no account to sign in again");
        assert_eq!(decide(Facts { signed_in: true, ..refused }), Outcome::SessionExpired);
    }

    #[test]
    fn waits_two_minutes_between_runs() {
        let now = Instant::now();
        assert_eq!(wait_left(None, now), 0);
        assert_eq!(wait_left(Some(now), now), 120);
        assert_eq!(wait_left(Some(now), now + Duration::from_millis(119_500)), 1);
        assert_eq!(wait_left(Some(now), now + COOLDOWN), 0);
    }

    #[test]
    fn tests_a_song_that_is_online() {
        assert_eq!(test_song(Some("abcDEF_-123")), "abcDEF_-123");
        assert_eq!(test_song(Some("local:/music/a.mp3")), FALLBACK_SONG);
        assert_eq!(test_song(None), FALLBACK_SONG);
    }
}
