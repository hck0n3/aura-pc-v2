//! Talking to "Ask for music": what the page hears is recognized here as it comes, and is done once
//! they stop talking. `rememberAuraVoiceSearch` in Aura for Android, with the recognizer that the
//! phone brings replaced by one that runs on this computer.
//!
//! What was said is never logged.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ::dictation::ear::{Ear, Turn, NOBODY, SETTLE};
use ::dictation::whisper::{plain, Whisper};
use ::dictation::{model, sound};
use karaoke::download::{Cancel, Error, Source, Timeouts};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::karaoke_model::{error_code, ModelManager, ProgressThrottle, RuntimeError};
use crate::request::listener::most_heard;
use crate::state::AppState;

const EVENT: &str = "dictation";
const MODEL_EVENT: &str = "dictation-model";
/// A pause this long is worth reading what was said up to it.
const BREATH: f32 = 0.35;
/// While they go on talking, it is read again after this many seconds.
const REREAD: f32 = 1.2;
/// The words have not changed in this long: what keeps sounding is not a voice.
const STEADY: f32 = 5.0;
/// The microphone stopped sending.
const DEAF: Duration = Duration::from_secs(3);
/// The recognizer takes some 400 MB, and loads in a second or two.
const KEPT: Duration = Duration::from_secs(120);
const ARTISTS: usize = 25;

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Heard {
    /// So far.
    Text {
        text: String,
    },
    Done {
        text: String,
    },
    /// Nobody talked, or no words came out of it.
    Nothing,
    Failed,
}

#[derive(Clone, Serialize)]
struct Message {
    id: u64,
    #[serde(flatten)]
    heard: Heard,
}

/// The dictation under way.
struct Listening {
    id: u64,
    ear: Ear,
    rate: usize,
    /// Samples heard, of this ear.
    total: usize,
    fed: Instant,
    /// They pressed "done".
    finish: bool,
}

static LISTENING: Mutex<Option<Listening>> = Mutex::new(None);
static FED: Condvar = Condvar::new();
static RECOGNIZER: Mutex<Option<(Whisper, Instant)>> = Mutex::new(None);

fn listening() -> MutexGuard<'static, Option<Listening>> {
    LISTENING.lock().unwrap_or_else(|e| e.into_inner())
}

fn recognizer() -> MutexGuard<'static, Option<(Whisper, Instant)>> {
    RECOGNIZER.lock().unwrap_or_else(|e| e.into_inner())
}

fn dir(app: &AppHandle) -> PathBuf {
    app.state::<Arc<ModelManager>>().dir().join(model::DIR)
}

/// Start listening to samples at `rate`. What is playing stops, and stays stopped when the dictation
/// ends (Android's owner: "once I finish dictating it doesn't have to resume the song before").
/// `hint` is a sentence in the language of the request, with words that are likely in one.
pub fn start(app: &AppHandle, rate: usize, hint: &str) -> Result<u64, String> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if !(8_000..=384_000).contains(&rate) {
        return Err("bad rate".into());
    }
    let state = app.state::<Arc<AppState>>().inner().clone();
    state.silence();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let ear = Ear::new(rate);
    let new = Listening { id, ear, rate, total: 0, fed: Instant::now(), finish: false };
    *listening() = Some(new);
    FED.notify_all();

    let (app, hint) = (app.clone(), hint.to_owned());
    let run = move || {
        let end = listen(&app, id, || hint_of(&state, &hint), &language(&state));
        let ours = {
            let mut now = listening();
            let ours = now.as_ref().is_some_and(|l| l.id == id);
            if ours {
                *now = None;
            }
            ours
        };
        // Otherwise it was called off, or another one began.
        if ours {
            let heard = end.unwrap_or_else(|e| {
                let error = karaoke::sanitize_error(&e.to_string());
                tracing::warn!(target: "app_lib::dictation", %error, "dictation failed");
                Heard::Failed
            });
            let _ = app.emit(EVENT, Message { id, heard });
        }
        rest_later();
    };
    std::thread::Builder::new().name("dictation".into()).spawn(run).map_err(|e| e.to_string())?;
    Ok(id)
}

/// `false`: that dictation is over.
pub fn feed(id: u64, samples: &[f32]) -> bool {
    let mut now = listening();
    let Some(l) = now.as_mut().filter(|l| l.id == id) else { return false };
    l.ear.hear(samples);
    l.total += samples.len();
    l.fed = Instant::now();
    drop(now);
    FED.notify_all();
    true
}

/// They are done talking: what was said is sent without waiting for the silence.
pub fn finish(id: u64) {
    if let Some(l) = listening().as_mut().filter(|l| l.id == id) {
        l.finish = true;
    }
    FED.notify_all();
}

/// Call it off: nothing is sent.
pub fn stop(id: u64) {
    let mut now = listening();
    if now.as_ref().is_some_and(|l| l.id == id) {
        *now = None;
    }
    drop(now);
    FED.notify_all();
}

/// What to do about what was heard so far.
#[derive(Debug, PartialEq)]
enum Next {
    Wait,
    Read,
    /// Read what is new, and that is all.
    End,
    /// The recognizer takes no more at a time: read it and go on.
    Turn,
}

/// `read`: up to where it was read, and how much had been heard by then. `changed`: when the words
/// last changed.
fn next(l: &Listening, read: Option<(usize, usize)>, changed: Option<usize>, before: bool) -> Next {
    let seconds = |samples: usize| samples as f32 / l.rate as f32;
    let fresh = read.map(|r| r.0) != Some(l.ear.last_voice());
    if l.finish || l.fed.elapsed() > DEAF {
        return Next::End;
    }
    match l.ear.turn() {
        // After a full turn, silence is the end of what was said in it.
        Turn::Waiting if seconds(l.total) >= if before { SETTLE } else { NOBODY } => Next::End,
        Turn::Waiting => Next::Wait,
        Turn::Paused(quiet) if quiet >= SETTLE => Next::End,
        _ if changed.is_some_and(|at| seconds(l.total - at) >= STEADY) => Next::End,
        _ if l.ear.is_full() => Next::Turn,
        Turn::Paused(quiet) if quiet >= BREATH && fresh => Next::Read,
        Turn::Talking if fresh && seconds(l.total - read.map_or(0, |r| r.1)) >= REREAD => {
            Next::Read
        }
        _ => Next::Wait,
    }
}

fn listen(
    app: &AppHandle,
    id: u64,
    hint: impl FnOnce() -> String,
    language: &str,
) -> anyhow::Result<Heard> {
    let mut kept = recognizer();
    if kept.is_none() {
        let runtime = crate::karaoke_runtime::ensure(app).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4);
        let dir = dir(app);
        let loaded = Whisper::load(runtime, &dir, threads);
        if loaded.is_err() {
            discard_damaged(&dir);
        }
        *kept = Some((loaded?, Instant::now()));
    }
    let (whisper, used) = kept.as_mut().expect("just loaded");
    let hint = hint();

    let mut before = String::new();
    let mut text = String::new();
    let mut read: Option<(usize, usize)> = None;
    let mut changed: Option<usize> = None;
    let mut now = listening();
    loop {
        let Some(l) = now.as_ref().filter(|l| l.id == id) else { return Ok(Heard::Nothing) };
        let step = next(l, read, changed, !before.is_empty());
        if step == Next::Wait {
            now = FED
                .wait_timeout(now, Duration::from_millis(500))
                .unwrap_or_else(|e| e.into_inner())
                .0;
            continue;
        }
        let voice = l.ear.last_voice();
        let (rate, total, length) = (l.rate, l.total, l.ear.said().len());
        if read.map(|r| r.0) != Some(voice) && length > 0 {
            let said = l.ear.said().to_vec();
            drop(now);
            let words = whisper.hear(&sound::resample(&said, rate), language, &hint)?;
            let words = plain(&words);
            *used = Instant::now();
            read = Some((voice, total));
            if words != text {
                text = words;
                changed = Some(total);
                let text = join(&before, &text);
                let _ = app.emit(EVENT, Message { id, heard: Heard::Text { text } });
            } else {
                changed.get_or_insert(total);
            }
            now = listening();
        }
        let Some(l) = now.as_mut().filter(|l| l.id == id) else { return Ok(Heard::Nothing) };
        if step == Next::Turn {
            before = join(&before, &std::mem::take(&mut text));
            let rest = l.ear.said()[length..].to_vec();
            l.ear = Ear::new(rate);
            l.ear.hear(&rest);
            l.total = rest.len();
            (read, changed) = (None, None);
        } else if step == Next::End {
            // Unless they went on talking while the end was being read.
            let steady = changed.is_some_and(|at| (total - at) as f32 / rate as f32 >= STEADY);
            let deaf = l.fed.elapsed() > DEAF;
            if l.finish || steady || deaf || l.ear.last_voice() == voice {
                let text = join(&before, &text);
                return Ok(if text.is_empty() { Heard::Nothing } else { Heard::Done { text } });
            }
        }
    }
}

fn join(a: &str, b: &str) -> String {
    [a, b].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Whisper's name for the language of the app.
fn language(state: &AppState) -> String {
    let locale = state.db.get_setting("locale").unwrap_or_default();
    match locale.split(['_', '-']).next().unwrap_or_default() {
        "" => "en".into(),
        "fil" => "tl".into(),
        code => code.into(),
    }
}

/// The artists they play the most are the names they are likely to say.
fn hint_of(state: &AppState, hint: &str) -> String {
    let mut seen = HashSet::new();
    let heard = most_heard(&state.db);
    let artists = heard.iter().filter_map(|(song, _)| {
        let song = crate::request::youtube::song_of(song);
        song.primary().map(str::to_owned)
    });
    let artists: Vec<String> =
        artists.filter(|a| seen.insert(a.to_lowercase())).take(ARTISTS).collect();
    if artists.is_empty() {
        return hint.to_owned();
    }
    format!("{hint} {}.", artists.join(", "))
}

/// Lets go of the recognizer once nobody has talked to it for a while.
fn rest_later() {
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(KEPT + Duration::from_secs(1)).await;
        let _ = tauri::async_runtime::spawn_blocking(|| {
            if listening().is_none() {
                recognizer().take_if(|(_, used)| used.elapsed() >= KEPT);
            }
        })
        .await;
    });
}

/// Takes out what is not what was downloaded, so that it is offered again.
fn discard_damaged(dir: &std::path::Path) {
    for file in model::FILES {
        let path = dir.join(file.name);
        let whole = std::fs::read(&path)
            .is_ok_and(|bytes| crate::karaoke_model::compute_sha256(&bytes) == file.sha256);
        if !whole {
            let _ = std::fs::remove_file(path);
        }
    }
}

// --- The recognizer's download ---

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Model {
    /// This computer cannot run it.
    Unsupported,
    /// `size` bytes to download.
    Missing {
        size: u64,
        /// Why the download stopped: `network`, `verify`, `disk` or `failed`.
        error: Option<&'static str>,
    },
    Downloading {
        done: u64,
        size: u64,
    },
    Ready,
}

static DOWNLOADING: AtomicBool = AtomicBool::new(false);
/// The part under way is the one karaoke needs too, which its manager downloads.
static ON_RUNTIME: AtomicBool = AtomicBool::new(false);
static CANCEL: LazyLock<Cancel> = LazyLock::new(Cancel::new);

pub fn model(app: &AppHandle) -> Model {
    if karaoke::runtime_pkg::current().is_none() {
        return Model::Unsupported;
    }
    let size = app.state::<Arc<ModelManager>>().runtime_missing() + model::missing(&dir(app));
    match size {
        0 => Model::Ready,
        size if DOWNLOADING.load(Ordering::SeqCst) => Model::Downloading { done: 0, size },
        size => Model::Missing { size, error: None },
    }
}

/// Downloads what is missing, telling the UI how it goes.
pub async fn download(app: &AppHandle) {
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return;
    }
    CANCEL.reset();
    let result = fetch(app).await;
    DOWNLOADING.store(false, Ordering::SeqCst);
    let mut now = model(app);
    if let (Err(e), Model::Missing { error, .. }) = (&result, &mut now) {
        *error = match e {
            RuntimeError::Download(Error::Cancelled) => None,
            RuntimeError::Download(e) => Some(error_code(e)),
            RuntimeError::Unpack => Some("failed"),
        };
        if let Some(code) = error {
            tracing::warn!(target: "app_lib::dictation", code, "speech model download failed");
        }
    }
    let _ = app.emit(MODEL_EVENT, now);
}

async fn fetch(app: &AppHandle) -> Result<(), RuntimeError> {
    let manager = app.state::<Arc<ModelManager>>().inner().clone();
    let dir = dir(app);
    let runtime = manager.runtime_missing();
    let size = runtime + model::missing(&dir);
    let throttle = Mutex::new(ProgressThrottle::new(Duration::from_millis(250)));
    let report = |done: u64| {
        if throttle.lock().is_ok_and(|mut t| t.should_emit()) {
            let _ = app.emit(MODEL_EVENT, Model::Downloading { done: done.min(size), size });
        }
    };
    report(0);
    ON_RUNTIME.store(true, Ordering::SeqCst);
    let installed = manager.install_runtime(&report).await;
    ON_RUNTIME.store(false, Ordering::SeqCst);
    installed?;
    std::fs::create_dir_all(&dir).map_err(|e| Error::Io(e.to_string()))?;
    let mut finished = runtime;
    for file in model::FILES.iter().filter(|f| !f.is_in(&dir)) {
        let source = Source {
            url: file.url,
            size: file.size,
            sha256: file.sha256,
            hosts: model::HOSTS,
            https_only: true,
        };
        karaoke::download::fetch(
            crate::http::client(),
            &source,
            &dir.join(format!("{}.part", file.name)),
            &dir.join(file.name),
            Timeouts::default(),
            &CANCEL,
            |n| report(finished + n),
        )
        .await?;
        finished += file.size;
    }
    Ok(())
}

pub fn cancel_download(app: &AppHandle) {
    CANCEL.cancel();
    if ON_RUNTIME.load(Ordering::SeqCst) {
        app.state::<Arc<ModelManager>>().cancel_download();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = 1000;

    fn heard(parts: &[(f32, f32)]) -> Listening {
        let mut ear = Ear::new(RATE);
        let mut total = 0;
        for (loud, seconds) in parts {
            let samples: Vec<f32> = (0..(seconds * RATE as f32) as usize)
                .map(|i| if i % 2 == 0 { *loud } else { -*loud })
                .collect();
            total += samples.len();
            ear.hear(&samples);
        }
        Listening { id: 1, ear, rate: RATE, total, fed: Instant::now(), finish: false }
    }

    #[test]
    fn it_waits_for_a_real_silence() {
        assert_eq!(next(&heard(&[(0.001, 2.0)]), None, None, false), Next::Wait);
        assert_eq!(next(&heard(&[(0.001, 8.1)]), None, None, false), Next::End, "nobody came");
        assert_eq!(next(&heard(&[(0.001, 2.0)]), None, None, true), Next::End, "after a turn");

        let talking = heard(&[(0.001, 0.5), (0.1, 0.9)]);
        assert_eq!(next(&talking, None, None, false), Next::Read);
        let read = Some((talking.ear.last_voice() - 60, talking.total - 60));
        assert_eq!(next(&talking, read, None, false), Next::Wait, "read a moment ago");

        let breath = heard(&[(0.001, 0.5), (0.1, 1.0), (0.001, 0.8)]);
        assert_eq!(next(&breath, None, None, false), Next::Read);
        let read = Some((breath.ear.last_voice(), breath.total));
        assert_eq!(next(&breath, read, Some(breath.total), false), Next::Wait, "it is not the end");

        let done = heard(&[(0.001, 0.5), (0.1, 1.0), (0.001, 1.7)]);
        assert_eq!(next(&done, read, None, false), Next::End);
    }

    #[test]
    fn it_ends_when_told_when_the_microphone_dies_and_when_it_is_no_voice() {
        let mut l = heard(&[(0.001, 0.5), (0.1, 0.5)]);
        l.finish = true;
        assert_eq!(next(&l, None, None, false), Next::End);

        let mut l = heard(&[(0.001, 0.5), (0.1, 0.5)]);
        l.fed = Instant::now() - DEAF * 2;
        assert_eq!(next(&l, None, None, false), Next::End);

        let mut l = heard(&[(0.001, 0.5), (0.1, 2.0)]);
        l.total += (STEADY * RATE as f32) as usize;
        assert_eq!(next(&l, None, Some(2500), false), Next::End);
    }

    #[test]
    fn a_long_one_goes_by_turns() {
        // With breaths, or the room itself would have become as loud.
        let l = heard(&[[(0.1, 1.5), (0.001, 0.3)]; 17].concat());
        assert_eq!(next(&l, Some((0, l.total)), Some(l.total), false), Next::Turn);
        assert_eq!(join("salsa", "de los 80"), "salsa de los 80");
        assert_eq!(join("", "salsa"), "salsa");
    }
}
