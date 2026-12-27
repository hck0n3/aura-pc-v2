//! The same QR over the Wi-Fi this computer and the phone share, for when the relay fails.
//! `TvLinkLocal.kt` in the Android app is the other end, and says why the computer is the one that
//! calls: its firewall then has nothing to let in.
//!
//! What travels is what the relay carries, sealed the same way. The network hears only
//! [`Code::relay_id`], a hash of the code.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::{sleep, timeout};

use crate::link::{Code, Session};
use crate::relay::TTL;

const PORT: u16 = 47915;
const PREFIX: &str = "aura-tvlink 1 ";
const MAX_LINE: u64 = 48 * 1024;
const CALL_EVERY: Duration = Duration::from_secs(2);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Call until a phone that scanned `code` hands over its session. Never ends otherwise: drop it
/// with the code.
pub async fn wait(code: &Code, device: &str) -> Session {
    wait_at(code, device, PORT, everyone).await
}

async fn wait_at(
    code: &Code,
    device: &str,
    port: u16,
    targets: impl Fn() -> Vec<Ipv4Addr>,
) -> Session {
    loop {
        if let Some(phone) = call(code, port, &targets()).await {
            if let Some(session) = exchange(code, device, phone).await {
                return session;
            }
        }
        // Never a tight loop, whatever the network answers.
        sleep(Duration::from_millis(500)).await;
    }
}

/// Where the phone that scanned this code listens, if one answers.
async fn call(code: &Code, port: u16, targets: &[Ipv4Addr]) -> Option<SocketAddr> {
    let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    udp.set_broadcast(true).ok()?;
    let probe = format!("{PREFIX}{}", code.relay_id());
    for to in targets {
        let _ = udp.send_to(probe.as_bytes(), (*to, port)).await;
    }
    let answer = async {
        let mut buf = [0u8; 512];
        loop {
            // Windows reports an address nobody listens at as an error here: the others may answer.
            let Ok((n, from)) = udp.recv_from(&mut buf).await else {
                sleep(Duration::from_millis(50)).await;
                continue;
            };
            let sealed = std::str::from_utf8(&buf[..n]).ok().and_then(|t| t.strip_prefix(PREFIX));
            if let Some(port) = sealed.and_then(|s| code.open_local(s)) {
                return SocketAddr::new(from.ip(), port);
            }
        }
    };
    timeout(CALL_EVERY, answer).await.ok()
}

async fn exchange(code: &Code, device: &str, phone: SocketAddr) -> Option<Session> {
    let mut tcp = timeout(CONNECT_TIMEOUT, TcpStream::connect(phone)).await.ok()?.ok()?;
    let (read, mut write) = tcp.split();
    write.write_all(format!("{}\n", code.hello(device)).as_bytes()).await.ok()?;
    let mut line = String::new();
    // The person is still deciding on the phone.
    let mut reader = BufReader::new(read.take(MAX_LINE));
    timeout(TTL, reader.read_line(&mut line)).await.ok()?.ok()?;
    let session = code.open_session(line.trim_end())?;
    let _ = write.write_all(b"ack\n").await;
    let _ = write.shutdown().await;
    Some(session)
}

/// Every network this computer is on. The general address alone leaves by one of them only.
fn everyone() -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match (i.ip(), i.addr) {
            (IpAddr::V4(_), if_addrs::IfAddr::V4(v4)) => v4.broadcast,
            _ => None,
        })
        .collect();
    out.push(Ipv4Addr::BROADCAST);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phone's end, as far as `sealed` says.
    async fn phone(udp: UdpSocket, code: &Code, sealed: String) -> String {
        let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut buf = [0u8; 512];
        let (n, from) = udp.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], format!("aura-tvlink 1 {}", code.relay_id()).as_bytes());
        // Somebody else on the network, who did not scan the code, is not followed.
        udp.send_to(b"aura-tvlink 1 1234", from).await.unwrap();
        let port = tcp.local_addr().unwrap().port();
        let reply = format!("{PREFIX}{}", code.seal_local(port));
        udp.send_to(reply.as_bytes(), from).await.unwrap();
        let (stream, _) = tcp.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut hello = String::new();
        stream.read_line(&mut hello).await.unwrap();
        assert!(!hello.trim().is_empty());
        stream.write_all(format!("{sealed}\n").as_bytes()).await.unwrap();
        let mut ack = String::new();
        let _ = stream.read_line(&mut ack).await;
        ack
    }

    #[tokio::test]
    async fn the_phone_on_the_same_network_hands_over_the_session() {
        let code = Code::generate();
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = udp.local_addr().unwrap().port();
        let sealed = code.sealed_by_a_phone(br#"{"v":1,"lk":"KEY"}"#);
        let here = || vec![Ipv4Addr::LOCALHOST];
        let (session, ack) =
            tokio::join!(wait_at(&code, "Aura PC", port, here), phone(udp, &code, sealed));
        assert_eq!(session.license_key, "KEY");
        assert_eq!(ack, "ack\n");
    }

    #[tokio::test]
    async fn a_session_for_another_computer_is_neither_taken_nor_acknowledged() {
        let code = Code::generate();
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = udp.local_addr().unwrap().port();
        let sealed = Code::generate().sealed_by_a_phone(br#"{"v":1,"lk":"KEY"}"#);
        let here = || vec![Ipv4Addr::LOCALHOST];
        tokio::select! {
            _ = wait_at(&code, "Aura PC", port, here) => panic!("took it"),
            ack = phone(udp, &code, sealed) => assert_eq!(ack, ""),
        }
    }
}
