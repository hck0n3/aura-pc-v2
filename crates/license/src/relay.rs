//! Waiting for the phone: one socket to the relay (`docs/worker/rooms` in the Android repo) for as
//! long as the code is on screen. No polling: the relay pushes the session, or says the code ended.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{SinkExt, StreamExt};
use reqwest::header;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{protocol::Role, Message};
use tokio_tungstenite::WebSocketStream;

use crate::link::{Code, Session};

pub const BASE: &str = "https://aura-rooms.toberto4000.workers.dev";
/// How long the relay keeps a code alive after the hello.
pub const TTL: Duration = Duration::from_secs(120);
const PING: Duration = Duration::from_secs(25);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Received(Session),
    Expired,
    AlreadyUsed,
    /// Something arrived that this code does not open. Never imported.
    Invalid,
    /// The network dropped. The same code can wait again until it expires.
    Disconnected,
    /// The relay itself is failing: it answered with an error, or cut the socket before taking the code.
    ServerDown,
}

/// Open the socket, announce this device and wait. `on_waiting` runs once the relay has the code,
/// which is when a phone can use it. `http` must speak HTTP/1.1 only, or the upgrade fails.
pub async fn wait(
    http: &reqwest::Client,
    base: &str,
    code: &Code,
    device: &str,
    on_waiting: impl Fn(),
) -> End {
    // Connected, but the code not confirmed yet: a cut then is the relay's doing.
    let unanswered = AtomicBool::new(false);
    let confirmed = || {
        unanswered.store(false, Ordering::Relaxed);
        on_waiting();
    };
    let end = run(http, base, code, device, &unanswered, confirmed).await;
    end.unwrap_or(if unanswered.load(Ordering::Relaxed) {
        End::ServerDown
    } else {
        End::Disconnected
    })
}

async fn run(
    http: &reqwest::Client,
    base: &str,
    code: &Code,
    device: &str,
    unanswered: &AtomicBool,
    on_waiting: impl Fn(),
) -> Option<End> {
    let request = http
        .get(format!("{base}/tvlink/wait?id={}", code.relay_id()))
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket")
        .header(header::SEC_WEBSOCKET_VERSION, "13")
        .header(header::SEC_WEBSOCKET_KEY, STANDARD.encode(rand::random::<[u8; 16]>()))
        .send();
    let response = tokio::time::timeout(CONNECT_TIMEOUT, request).await.ok()?.ok()?;
    let status = response.status();
    if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Some(End::ServerDown);
    }
    if status != reqwest::StatusCode::SWITCHING_PROTOCOLS {
        return None;
    }
    let io = response.upgrade().await.ok()?;
    unanswered.store(true, Ordering::Relaxed);
    let mut ws = WebSocketStream::from_raw_socket(io, Role::Client, None).await;

    let hello = json!({ "type": "hello", "payload": { "hello": code.hello(device) } });
    ws.send(Message::text(hello.to_string())).await.ok()?;

    loop {
        let frame = match tokio::time::timeout(PING, ws.next()).await {
            Ok(frame) => frame?.ok()?,
            // Quiet for a while: keep the connection open through routers that drop idle ones.
            Err(_) => {
                ws.send(Message::Ping(Default::default())).await.ok()?;
                continue;
            }
        };
        let text = match &frame {
            Message::Text(text) => text.as_str(),
            Message::Close(_) => return None,
            _ => continue,
        };
        let Ok(msg) = serde_json::from_str::<Value>(text) else { continue };
        match msg["type"].as_str() {
            Some("waiting") => on_waiting(),
            Some("session") => {
                let opened = msg["payload"]["session"].as_str().and_then(|b| code.open_session(b));
                let Some(session) = opened else { return Some(End::Invalid) };
                // The ack is what spends the code's single use, and what tells the phone it worked.
                let _ = ws.send(Message::text(json!({ "type": "ack" }).to_string())).await;
                let _ = tokio::time::timeout(Duration::from_secs(2), ws.close(None)).await;
                return Some(End::Received(session));
            }
            Some("expired") => return Some(End::Expired),
            Some("error") if msg["payload"]["code"] == "already_used" => {
                return Some(End::AlreadyUsed)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A relay that answers `reply` to the upgrade and hangs up.
    async fn relay_that(reply: &'static str) -> End {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0; 2048]).await;
            socket.write_all(reply.as_bytes()).await.unwrap();
        });
        let http = reqwest::Client::builder().no_proxy().http1_only().build().unwrap();
        wait(&http, &base, &Code::generate(), "PC", || {}).await
    }

    #[tokio::test]
    async fn a_failing_relay_is_not_a_lost_connection() {
        let error = "HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(relay_that(error).await, End::ServerDown);
        let cut =
            "HTTP/1.1 101 Switching Protocols\r\nconnection: upgrade\r\nupgrade: websocket\r\n\r\n";
        assert_eq!(relay_that(cut).await, End::ServerDown);
        assert_eq!(relay_that("").await, End::Disconnected);
    }
}
