//! The app's side of device sync: what this computer plays, and carrying out what others ask of it.

use std::sync::Arc;
use std::time::Duration;

use innertube::SongItem;
use serde_json::Value;
use tauri::Emitter;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::WebSocketStream;

use super::now::{self, NowItem, NowState};
use super::{Boxed, Config, Host, Notice, Order, Socket, Wire};
use crate::state::{AppState, ON_REPEAT_ID};

pub const CODE: &str = "device_sync_code";
pub const SERVER: &str = "device_sync_server";
pub const AUTO: &str = "device_sync_auto";
pub const HANDOFF: &str = "device_sync_handoff";
pub const LIBRARY: &str = "device_sync_library";
pub const NAME: &str = "device_sync_name";
pub const DEVICE_ID: &str = "device_sync_id";

/// Long enough for a slow network, short enough that the backoff stays in charge.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

pub struct AppHost(pub Arc<AppState>);

/// The name the other devices show for this one: what the user typed, else the computer's own.
pub fn default_name() -> String {
    let name = gethostname::gethostname().to_string_lossy().trim().to_owned();
    if name.is_empty() {
        "PC".into()
    } else {
        name
    }
}

/// Whether another device can play it: a YouTube id does, a file on this computer or a podcast's own
/// audio address does not.
pub fn travels(id: &str) -> bool {
    !crate::local::is_local_song(id) && !id.is_empty() && id.len() <= 80 && !id.contains(':')
}

pub fn wire_item(s: &SongItem) -> NowItem {
    NowItem {
        id: s.video_id.clone(),
        title: s.title.clone(),
        artist: s.artists.clone(),
        // Not the path of a cover on this disk.
        cover: s.thumbnail.clone().filter(|c| c.starts_with("http")).unwrap_or_default(),
    }
}

fn song(i: NowItem) -> SongItem {
    SongItem {
        video_id: i.id,
        title: i.title,
        artists: i.artist,
        thumbnail: Some(i.cover).filter(|c| c.starts_with("https://")),
        ..SongItem::default()
    }
}

/// The playing context as the other apps name it, or `None` for one only this computer knows.
pub fn context_id(source_id: &str) -> Option<String> {
    let id = source_id.strip_prefix("VL").unwrap_or(source_id);
    if source_id.starts_with("MPRE") {
        return Some(format!("AL:{source_id}"));
    }
    // Likes, a radio and an album's audio playlist read as someone else's list over there.
    let own = id == ON_REPEAT_ID || ["LM", "RD", "OLAK"].iter().any(|p| id.starts_with(p));
    (!own && id.starts_with("PL")).then(|| format!("OL:{id}"))
}

fn source_id(context: &str) -> Option<String> {
    let (kind, id) = context.split_once(':')?;
    matches!(kind, "OL" | "AL").then(|| id.to_owned()).filter(|id| !id.is_empty())
}

/// An on/off setting that is on until switched off.
fn on(state: &AppState, key: &str) -> bool {
    state.db.get_setting(key).as_deref() != Some("false")
}

impl super::library::Taste for AppHost {
    fn like(&self, song: SongItem, at_ms: i64, on: bool) {
        self.0.apply_remote_like(song, at_ms, on);
    }

    fn dislike(&self, kind: aura_reco::dislikes::Kind, id: &str, on: bool) {
        self.0.apply_remote_dislike(kind, id, on);
    }

    fn follow(&self, channel: &str, name: &str, on: bool) {
        self.0.apply_remote_follow(channel, name, on);
    }

    fn album(&self, id: &str, title: &str, cover: &str, on: bool) {
        self.0.apply_remote_album(id, title, cover, on);
    }
}

impl Host for AppHost {
    fn now(&self, ahead: usize, max_chars: usize) -> Boxed<Option<NowState>> {
        let state = self.0.clone();
        Box::pin(async move {
            let q = state.sync_queue(now::WINDOW_BEHIND, ahead).await?;
            let items: Vec<NowItem> = q.items.iter().map(|s| wire_item(s).trimmed()).collect();
            let (items, index, cut) = now::window(&items, q.index, ahead, max_chars);
            Some(NowState {
                items,
                index,
                position_ms: (state.current_position().max(0.0) * 1_000.0) as i64,
                duration_ms: (q.duration * 1_000.0) as i64,
                playing: state.is_playing(),
                volume: Some(state.player.volume() * 10),
                shuffle: Some(q.shuffled),
                context_id: q.source_id.as_deref().and_then(context_id),
                more: q.more || cut,
                ..NowState::default()
            })
        })
    }

    fn run(&self, order: Order) -> Boxed<()> {
        let state = self.0.clone();
        Box::pin(async move {
            match order {
                Order::Play => {
                    if !state.is_playing() {
                        state.resume_or_toggle_here().await;
                    }
                }
                Order::Pause => {
                    let _ = state.player.pause();
                }
                Order::Toggle => state.resume_or_toggle_here().await,
                Order::Next => state.next_in_queue_here().await,
                Order::Prev => state.prev_in_queue_here().await,
                Order::Seek { ms } => {
                    let _ = state.user_seek_here(ms.max(0) as f64 / 1_000.0).await;
                }
                Order::SeekBy { ms } => {
                    let to = (state.current_position() + ms as f64 / 1_000.0).max(0.0);
                    let _ = state.user_seek_here(to).await;
                }
                Order::Shuffle { on } => {
                    let is = state.sync_queue(0, 0).await.is_some_and(|q| q.shuffled);
                    if on != Some(is) {
                        state.toggle_shuffle_here().await;
                    }
                }
                Order::Volume { level } => set_volume(&state, |_| level),
                Order::VolumeBy { delta } => set_volume(&state, |v| v + delta),
                Order::PlayItem { id } => state.play_queued_here(&id).await,
                // Meant for the song the other device was showing; by now it may be over.
                Order::Like { id } => {
                    if state.is_current(&id).await {
                        state.like_current().await;
                    }
                }
                Order::Dislike { id } => {
                    if state.is_current(&id).await {
                        state.dislike_current().await;
                    }
                }
                Order::Queue { items, next } => {
                    let items: Vec<SongItem> = items.into_iter().map(song).collect();
                    if next {
                        state.play_next_here(items, None).await;
                    } else {
                        state.add_to_queue_here(items, None, None).await;
                    }
                }
                Order::Start { items, index, .. } => {
                    let items = items.into_iter().map(song).collect();
                    state.play_tracks_here(items, Some(index), None, None, false, None).await;
                }
            }
        })
    }

    fn take(&self, taken: NowState, position_ms: i64) -> Boxed<()> {
        let state = self.0.clone();
        Box::pin(async move {
            let source = taken.context_id.as_deref().and_then(source_id);
            let items = taken.items.into_iter().map(song).collect();
            let from = Some(taken.device_name).filter(|n| !n.is_empty());
            let at = position_ms as f64 / 1_000.0;
            state.take_over(items, taken.index, at, source, from).await;
        })
    }

    fn config(&self) -> Config {
        let db = &self.0.db;
        let text = |k: &str| db.get_setting(k).unwrap_or_default().trim().to_owned();
        let name = Some(text(NAME)).filter(|n| !n.is_empty()).unwrap_or_else(default_name);
        // The guest's database has neither, and one typed as a guest would open the owner's room.
        let guest = crate::guest::active();
        Config {
            server: text(SERVER),
            code: if guest { String::new() } else { text(CODE) },
            auto: on(&self.0, AUTO),
            handoff: on(&self.0, HANDOFF),
            library: on(&self.0, LIBRARY),
            name: name.chars().take(40).collect(),
            device_id: text(DEVICE_ID),
            licence: if guest { None } else { self.0.license.sync_identity() },
            account: if guest { None } else { self.0.sync_account() },
        }
    }

    fn save_device_id(&self, id: &str) {
        self.0.db.set_setting(DEVICE_ID, id);
    }

    fn publish(&self, status: Value) {
        let _ = self.0.app.emit("device-sync", status);
    }

    fn notice(&self, notice: Notice) {
        let _ = self.0.app.emit("device-sync-notice", notice);
    }

    fn library_applied(&self) {
        let _ = self.0.app.emit("playlists-synced", ());
    }

    fn shuffle_moved(&self) {
        let moved = serde_json::json!({ "remote": true });
        let _ = self.0.app.emit(super::SHUFFLE_CHANGED, moved);
    }

    fn connect(&self, url: String) -> Boxed<Result<Socket, String>> {
        Box::pin(connect(url))
    }
}

/// 0..=1000 on the wire, 0..=100 here.
fn set_volume(state: &AppState, f: impl FnOnce(i64) -> i64) {
    crate::hotkeys::change_volume(state, &state.app, |v| {
        (f(v * 10).clamp(0, 1_000) as f64 / 10.0).round() as i64
    });
}

/// A WebSocket over the app's own HTTP client, so it goes through the user's proxy like every
/// other request (http.rs).
pub async fn connect(url: String) -> Result<Socket, String> {
    use base64::Engine as _;
    let key = base64::engine::general_purpose::STANDARD.encode(rand::random::<[u8; 16]>());
    let handshake = async {
        let res = crate::http::upgrade_client()
            .get(url)
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", &key)
            .send()
            .await
            // The URL holds the room, so it stays out of the error.
            .map_err(|e| e.without_url().to_string())?;
        if res.status() != reqwest::StatusCode::SWITCHING_PROTOCOLS {
            return Err(format!("HTTP {}", res.status().as_u16()));
        }
        let io = res.upgrade().await.map_err(|e| e.without_url().to_string())?;
        let io: Box<dyn Wire> = Box::new(io);
        Ok(WebSocketStream::from_raw_socket(io, Role::Client, None).await)
    };
    let out = tokio::time::timeout(CONNECT_TIMEOUT, handshake).await;
    let out = out.unwrap_or_else(|_| Err("timed out".into()));
    if let Err(e) = &out {
        tracing::debug!(error = %e, "device sync: could not connect");
    }
    out
}

/// What [`AppState::sync_queue`] hands over: the rows around the playing one.
pub struct QueueWindow {
    pub items: Vec<SongItem>,
    /// The playing row, within `items`.
    pub index: usize,
    /// The queue goes on after `items`.
    pub more: bool,
    pub shuffled: bool,
    pub source_id: Option<String>,
    pub duration: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_context_travels_only_when_the_other_apps_know_it() {
        assert_eq!(context_id("VLPLabc").as_deref(), Some("OL:PLabc"));
        assert_eq!(context_id("PLabc").as_deref(), Some("OL:PLabc"));
        assert_eq!(context_id("MPREb_1").as_deref(), Some("AL:MPREb_1"));
        for own in ["LM", "VLLM", "RDAMVMx", "OLAK5uy_x", "LOCALPLAYLIST:3", ON_REPEAT_ID] {
            assert_eq!(context_id(own), None, "{own}");
        }
        assert_eq!(source_id("OL:PLabc").as_deref(), Some("PLabc"));
        assert_eq!(source_id("PL:LPabcdefgh"), None);
    }
}
