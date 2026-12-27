//! The same QR over the Wi-Fi this computer and the phone share, for when the relay fails.
//! `TvLinkLocal.kt` in the Android app is the other end. The computer is the one that calls because
//! the Windows firewall lets in the answer to a call; a Linux one set to refuse everything does not.
//!
//! What travels is what the relay carries, sealed the same way. The network hears only
//! [`Code::local_id`], a hash of the code.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use futures_util::stream::{FuturesUnordered, StreamExt};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::{sleep, timeout};

use crate::link::{Code, Session};
use crate::relay::TTL;

const PORT: u16 = 47915;
const PREFIX: &str = "aura-tvlink 1 ";
const MAX_LINE: u64 = 48 * 1024;
const CALL_EVERY: Duration = Duration::from_secs(2);
/// Phones answered at the same time.
const MAX_TALKS: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Call until a phone that scanned `code` hands over its session. Never ends otherwise: drop it
/// with the code.
pub async fn wait(code: &Code, device: &str) -> Session {
    wait_at(code, device, PORT, None).await
}

async fn wait_at(code: &Code, device: &str, port: u16, only: Option<Ipv4Addr>) -> Session {
    let mut talks = FuturesUnordered::new();
    let mut talking = Vec::new();
    loop {
        let mut ended = Vec::new();
        let found = {
            let calling = async {
                // Each time: joining the phone's hotspot is one of the ways here.
                let targets = match only {
                    Some(to) => vec![to],
                    None => everyone().await,
                };
                let phone = call(code, port, &targets, &talking).await;
                // Never a tight loop, whatever the network answers.
                sleep(Duration::from_millis(500)).await;
                phone
            };
            tokio::pin!(calling);
            // More than one at a time, or whoever answers first could keep the phone out.
            loop {
                tokio::select! {
                    Some((phone, session)) = talks.next() => match session {
                        Some(session) => return session,
                        None => ended.push(phone),
                    },
                    found = &mut calling => break found,
                }
            }
        };
        talking.retain(|p| !ended.contains(p));
        if let Some(phone) = found.filter(|_| talking.len() < MAX_TALKS) {
            talking.push(phone);
            talks.push(async move { (phone, exchange(code, device, phone).await) });
        }
    }
}

/// Where the phone that scanned this code listens, if one answers that is not in `talking`.
async fn call(
    code: &Code,
    port: u16,
    targets: &[Ipv4Addr],
    talking: &[SocketAddr],
) -> Option<SocketAddr> {
    let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    udp.set_broadcast(true).ok()?;
    let probe = format!("{PREFIX}{}", code.local_id());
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
                let phone = SocketAddr::new(from.ip(), port);
                if !talking.contains(&phone) {
                    return phone;
                }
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
    let sealed = line.trim_end();
    let session = code.open_session(sealed)?;
    let _ = write.write_all(format!("{}\n", code.ack(sealed)).as_bytes()).await;
    let _ = write.shutdown().await;
    Some(session)
}

/// Every network this computer is on. The general address alone leaves by one of them only.
async fn everyone() -> Vec<Ipv4Addr> {
    let mut out = networks().await;
    out.push(Ipv4Addr::BROADCAST);
    out
}

#[cfg(not(windows))]
async fn networks() -> Vec<Ipv4Addr> {
    let all = if_addrs::get_if_addrs().unwrap_or_default().into_iter();
    all.filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => v4.broadcast,
            _ => None,
        })
        .collect()
}

/// Windows answers for the computer's own name with its address in each network, without the size of
/// the network: taken as the one home routers and hotspots use, 255.255.255.0.
#[cfg(windows)]
async fn networks() -> Vec<Ipv4Addr> {
    let Ok(name) = std::env::var("COMPUTERNAME") else { return Vec::new() };
    let Ok(found) = tokio::net::lookup_host((name, 0)).await else { return Vec::new() };
    found
        .filter_map(|a| match a.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_loopback() => {
                let [a, b, c, _] = ip.octets();
                Some(Ipv4Addr::new(a, b, c, 255))
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phone's end, as far as `sealed` says.
    async fn phone(udp: UdpSocket, code: &Code, sealed: String) -> String {
        let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut buf = [0u8; 512];
        let (n, from) = udp.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], format!("aura-tvlink 1 {}", code.local_id()).as_bytes());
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
        let here = Some(Ipv4Addr::LOCALHOST);
        let (session, ack) =
            tokio::join!(wait_at(&code, "Aura PC", port, here), phone(udp, &code, sealed));
        assert_eq!(session.license_key, "KEY");
        assert!(ack.len() > 40 && ack.ends_with('\n'));
    }

    #[tokio::test]
    async fn a_session_for_another_computer_is_neither_taken_nor_acknowledged() {
        let code = Code::generate();
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = udp.local_addr().unwrap().port();
        let sealed = Code::generate().sealed_by_a_phone(br#"{"v":1,"lk":"KEY"}"#);
        let here = Some(Ipv4Addr::LOCALHOST);
        tokio::select! {
            _ = wait_at(&code, "Aura PC", port, here) => panic!("took it"),
            ack = phone(udp, &code, sealed) => assert_eq!(ack, ""),
        }
    }

    #[tokio::test]
    async fn somebody_who_answers_first_and_says_nothing_does_not_keep_the_phone_out() {
        let code = Code::generate();
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = udp.local_addr().unwrap().port();
        let mute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sealed = code.sealed_by_a_phone(br#"{"v":1,"lk":"KEY"}"#);
        let answers = async {
            let mut buf = [0u8; 512];
            let (_, from) = udp.recv_from(&mut buf).await.unwrap();
            let reply = format!("{PREFIX}{}", code.seal_local(mute.local_addr().unwrap().port()));
            udp.send_to(reply.as_bytes(), from).await.unwrap();
            let _held = mute.accept().await.unwrap();
            phone(udp, &code, sealed).await
        };
        let here = Some(Ipv4Addr::LOCALHOST);
        let (session, ack) = tokio::join!(wait_at(&code, "Aura PC", port, here), answers);
        assert_eq!(session.license_key, "KEY");
        assert!(ack.len() > 40 && ack.ends_with('\n'));
    }

    #[tokio::test]
    async fn the_computer_calls_in_its_own_networks_too() {
        let all = everyone().await;
        assert_eq!(all.last(), Some(&Ipv4Addr::BROADCAST));
        assert!(all.len() > 1, "{all:?}");
    }
}
