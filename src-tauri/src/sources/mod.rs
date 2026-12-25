//! The other places an import can read a library from (#375 only knew Spotify): Deezer by link,
//! Tidal and Amazon Music by signing in. Ported from Aura for Android, so both read the same lists.
//!
//! Every source ends in the same [`crate::spotify::Library`], and everything after that (matching,
//! review, writing) is `import.rs`'s and doesn't know where a track came from. Nothing here ever
//! writes to a service.
//!
//! Tidal and Amazon Music are signed in to in a private window (`incognito`) that is destroyed
//! afterwards, and what it yields lives in memory for the length of one read. No session is stored,
//! so there is none to leak or to log out of.
//!
//! Errors are the short codes `import.errors.*` words in the UI. No title, account name, URL or
//! response body is logged.

pub mod amazon;
pub mod deezer;
pub mod tidal;

use std::time::Duration;

use serde_json::Value;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, Url, WebviewUrl, WebviewWindowBuilder};

use crate::spotify::{Library, ListKind, SourceList, SourceTrack};

const TIMEOUT: Duration = Duration::from_secs(25);

/// How far a long read has got, for the dialog: lists read, of how many.
fn progress(app: Option<&AppHandle>, done: usize, total: usize) {
    if let Some(app) = app {
        let _ = app.emit("import-reading", serde_json::json!({ "done": done, "total": total }));
    }
}

fn list(
    kind: ListKind,
    name: String,
    cover: Option<String>,
    tracks: Vec<SourceTrack>,
) -> SourceList {
    let (tracks, skipped): (Vec<_>, Vec<_>) =
        tracks.into_iter().partition(|t| !t.title.trim().is_empty());
    SourceList {
        kind,
        name,
        owner: None,
        cover,
        url: None,
        tracks,
        skipped: skipped.len(),
        truncated: false,
    }
}

/// The lists with songs in them, or `empty`.
fn library(lists: Vec<SourceList>) -> Result<Library, String> {
    let lists: Vec<_> = lists.into_iter().filter(|l| !l.tracks.is_empty()).collect();
    if lists.is_empty() {
        return Err("empty".into());
    }
    Ok(Library { lists })
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// An id a service sends as a number in one place and a string in another.
fn id(v: &Value) -> Option<String> {
    match v.get("id")? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn retry_after(res: &reqwest::Response) -> Option<Duration> {
    let secs: u64 = res.headers().get("retry-after")?.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(secs.min(60)))
}

// --- signing in ----------------------------------------------------------------------------------

/// Something the sign-in window did.
enum Seen {
    /// Went to the address the service sends a finished sign-in back to. Never opened: it is ours
    /// to read.
    Callback(Url),
    Loaded(Url),
    Closed,
}

type Events = tokio::sync::mpsc::UnboundedReceiver<Seen>;

/// A private window on `url`. `callback` is the scheme whose address is reported and not opened.
async fn open_window(
    app: &AppHandle,
    label: &'static str,
    title: String,
    url: Url,
    callback: &'static str,
) -> Result<Events, String> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let (built_tx, built_rx) = tokio::sync::oneshot::channel();
    let app2 = app.clone();
    // GTK wants window creation on the main thread.
    app.run_on_main_thread(move || {
        if let Some(w) = app2.get_webview_window(label) {
            let _ = w.destroy();
        }
        let (nav, load) = (tx.clone(), tx.clone());
        let builder = WebviewWindowBuilder::new(&app2, label, WebviewUrl::External(url))
            .title(title)
            .inner_size(520.0, 760.0)
            .incognito(true)
            .user_agent(amazon::DESKTOP_UA)
            .on_navigation(move |url| {
                let ours = url.scheme() == callback;
                if ours {
                    let _ = nav.send(Seen::Callback(url.clone()));
                }
                !ours
            })
            .on_page_load(move |_w, payload| {
                if matches!(payload.event(), PageLoadEvent::Finished) {
                    let _ = load.send(Seen::Loaded(payload.url().clone()));
                }
            });
        let built = crate::http::proxied(builder).build().map(|w| {
            w.on_window_event(move |e| {
                if matches!(e, tauri::WindowEvent::Destroyed) {
                    let _ = tx.send(Seen::Closed);
                }
            });
        });
        let _ = built_tx.send(built.map_err(|e| e.to_string()));
    })
    .map_err(|e| e.to_string())?;
    built_rx.await.map_err(|_| "window_failed")?.map_err(|e| {
        tracing::warn!(error = %e, "import: the sign-in window did not open");
        "window_failed".to_owned()
    })?;
    Ok(rx)
}

fn close_window(app: &AppHandle, label: &'static str) {
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = app2.get_webview_window(label) {
            let _ = w.destroy();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untitled_rows_are_counted_and_empty_lists_dropped() {
        let t = |title: &str| SourceTrack { title: title.into(), ..Default::default() };
        let l = list(ListKind::Playlist, "Mix".into(), None, vec![t("A"), t(" ")]);
        assert_eq!((l.tracks.len(), l.skipped), (1, 1));
        let none = list(ListKind::Liked, String::new(), None, vec![]);
        assert_eq!(library(vec![none.clone(), l]).unwrap().lists.len(), 1);
        assert_eq!(library(vec![none]).unwrap_err(), "empty");
    }
}
