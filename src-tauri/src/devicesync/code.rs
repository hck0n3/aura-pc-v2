//! The secret that pairs a user's devices, and the room it names. Byte for byte what Aura for
//! Android computes (`devicesync/SyncCode.kt`): the same code or the same licence has to land the
//! computer in the same room as the phone.

use sha2::{Digest, Sha256};

/// No look-alikes (0/O, 1/I/L).
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
pub const LENGTH: usize = 20;

/// A new code, normalized (no dashes).
pub fn generate() -> String {
    use rand::Rng;
    let mut rng = rand::rngs::OsRng;
    (0..LENGTH).map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char).collect()
}

/// The code as it is compared and hashed, or `None` when it is not a full one. Takes a typed code,
/// a dashed one or the link inside the QR (`echomusic://pair?code=…`).
pub fn normalize(input: &str) -> Option<String> {
    let input = input.trim();
    let input = input.strip_prefix("echomusic://pair?code=").unwrap_or(input);
    let clean: String = input
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii() && ALPHABET.contains(&(*c as u8)))
        .collect();
    (clean.len() == LENGTH).then_some(clean)
}

/// `AAAA-BBBB-…`, for showing it.
pub fn pretty(normalized: &str) -> String {
    let chars: Vec<char> = normalized.chars().collect();
    chars.chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

/// What the QR carries; the phone's camera opens it in Aura.
pub fn pair_link(normalized: &str) -> String {
    format!("echomusic://pair?code={}", pretty(normalized))
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// The room of a typed code. The server only ever sees this hash.
pub fn group_id(normalized: &str) -> String {
    sha256_hex(&format!("aura-sync:{normalized}"))
}

/// The room of a licence: every device of the same buyer signed in with the same Google account meets
/// there with nothing to type. With the licence alone, everyone who shared it saw each other's
/// library. The same text as `SyncCode.autoGroupId` on Android.
pub fn auto_group_id(license_key: &str, email: &str, account: &str) -> Option<String> {
    let key = license_key.trim();
    let mail = email.trim().to_lowercase();
    let account = account.trim().to_lowercase();
    if key.is_empty() || mail.is_empty() || account.is_empty() {
        return None;
    }
    Some(sha256_hex(&format!("aura-sync-auto:{key}|{mail}|{account}")))
}

/// The room's address as an HTTP URL (the socket is an upgrade of it), from whatever was pasted.
pub fn room_url(server: &str, group: &str) -> Option<String> {
    let s = server.trim().trim_end_matches('/');
    let s = s.strip_suffix("/sync").unwrap_or(s).trim_end_matches('/');
    if s.is_empty() || s.contains(char::is_whitespace) {
        return None;
    }
    let base = if let Some(rest) = s.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = s.strip_prefix("ws://") {
        format!("http://{rest}")
    } else if s.starts_with("https://") || s.starts_with("http://") {
        s.to_owned()
    } else {
        format!("https://{s}")
    };
    Some(format!("{base}/sync?g={group}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_survives_typing_dashes_and_the_qr_link() {
        let code = generate();
        assert_eq!(code.len(), LENGTH);
        assert_eq!(normalize(&pretty(&code)).as_deref(), Some(code.as_str()));
        assert_eq!(normalize(&pretty(&code).to_lowercase()).as_deref(), Some(code.as_str()));
        assert_eq!(normalize(&pair_link(&code)).as_deref(), Some(code.as_str()));
        assert_eq!(normalize("ABCD-EFGH"), None);
    }

    /// Computed outside this code (`printf %s … | sha256sum`), with the prefixes of SyncCode.kt.
    #[test]
    fn rooms_match_the_phone() {
        assert_eq!(
            group_id("ABCDEFGHJKMNPQRSTUVW"),
            "d7d7b55cb850216b124a854b09e039153ef87de518b591dabd8cdee85a6e1eff"
        );
        assert_eq!(
            auto_group_id(" KEY-1 ", " User@Example.COM ", " @Ana ").as_deref(),
            Some("073635ed7d69c9416f14dc06c94902c08e2c3bee08ed4ae1fb5ca0c1ebb3b0d4")
        );
        assert_eq!(auto_group_id("", "a@b.c", "@ana"), None);
        assert_eq!(auto_group_id("k", " ", "@ana"), None);
    }

    #[test]
    fn any_pasted_server_becomes_the_same_address() {
        for s in ["https://x.dev", "x.dev/", "wss://x.dev/sync", "https://x.dev/sync/"] {
            assert_eq!(room_url(s, "ab").as_deref(), Some("https://x.dev/sync?g=ab"), "{s}");
        }
        assert_eq!(
            room_url("ws://127.0.0.1:1", "ab").as_deref(),
            Some("http://127.0.0.1:1/sync?g=ab")
        );
        assert_eq!(room_url("  ", "ab"), None);
        assert_eq!(room_url("a b", "ab"), None);
    }
}
