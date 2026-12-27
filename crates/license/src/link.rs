//! The code this computer shows so the user's phone can set it up, exactly as an Android TV does
//! (`tvlink` in the Android app): to the phone, this app is one more TV.
//!
//! The QR holds a one-use secret. The relay only ever sees [`Code::relay_id`], a hash of it. The
//! phone seals the session twice: outside with the code's key, inside with an ECDH to the key pair
//! made here for this code. A photo of the QR alone therefore opens nothing.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine};
use p256::pkcs8::{DecodePublicKey, EncodePublicKey};
use p256::{PublicKey, SecretKey};
use rand::rngs::OsRng;
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// No 0/O, 1/I/L.
const ALPHABET: &[u8; 31] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const CODE_LEN: usize = 25;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const VERSION: i64 = 1;

const HELLO: &str = "hello";
const SESSION: &str = "session";
const LOCAL: &str = "local";
const ACK: &str = "ack";

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn seal(key: &[u8; 32], aad: &str, plain: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut out);
    let sealed = Aes256Gcm::new(key.into())
        .encrypt(Nonce::from_slice(&out), Payload { msg: plain, aad: aad.as_bytes() })
        .expect("AES-GCM takes any message this short");
    out.extend(sealed);
    out
}

/// `bytes` is nonce, ciphertext and tag, as [`seal`] writes them.
fn open(key: &[u8; 32], aad: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() <= NONCE_LEN + TAG_LEN {
        return None;
    }
    let (nonce, msg) = bytes.split_at(NONCE_LEN);
    Aes256Gcm::new(key.into())
        .decrypt(Nonce::from_slice(nonce), Payload { msg, aad: aad.as_bytes() })
        .ok()
}

fn public_der(secret: &SecretKey) -> Vec<u8> {
    let der = secret.public_key().to_public_key_der();
    der.expect("a P-256 public key always encodes").into_vec()
}

/// One code and the key pair made for it. Lives only in memory.
pub struct Code {
    text: String,
    secret: SecretKey,
}

impl Code {
    pub fn generate() -> Self {
        let secret = SecretKey::random(&mut OsRng);
        Self { text: Self::of(&public_der(&secret)), secret }
    }

    /// The code is a hash of the public key made for it, so a phone that finds this computer on its
    /// own network can tell that key from the one of somebody with a photo of the QR.
    /// `TvLinkCode.of` on Android checks the same.
    fn of(public: &[u8]) -> String {
        // Past the last whole multiple of the alphabet some letters would come up more often.
        let even = 256 - 256 % ALPHABET.len();
        (0u32..)
            .flat_map(|block| {
                sha256(&[b"aura-tvlink-code:", block.to_string().as_bytes(), b":", public])
            })
            .map(usize::from)
            .filter(|v| *v < even)
            .map(|v| ALPHABET[v % ALPHABET.len()] as char)
            .take(CODE_LEN)
            .collect()
    }

    /// `ABCDE-FGHJK-…`, for typing into the phone.
    pub fn pretty(&self) -> String {
        self.text
            .as_bytes()
            .chunks(5)
            .map(|c| std::str::from_utf8(c).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("-")
    }

    /// What the QR carries. Any camera app opens it in Aura on the phone.
    pub fn link(&self) -> String {
        format!("echomusic://tvlogin?c={}", self.pretty())
    }

    /// The relay's name for this code. Cannot be turned back into the code.
    pub fn relay_id(&self) -> String {
        sha256(&[b"aura-tvlink-id:", self.text.as_bytes()])[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// What this computer calls out on its own network: not [`Self::relay_id`], or whoever listens
    /// there could spend the code on the relay.
    pub fn local_id(&self) -> String {
        sha256(&[b"aura-tvlink-lan:", self.text.as_bytes()])[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn key(&self) -> [u8; 32] {
        sha256(&[b"aura-tvlink-key:", self.text.as_bytes()])
    }

    fn aad(&self, purpose: &str) -> String {
        format!("aura-tvlink:{purpose}:{}", self.relay_id())
    }

    /// The sealed hello: which device is asking, shown on the phone before it agrees to send.
    pub fn hello(&self, device: &str) -> String {
        let public = public_der(&self.secret);
        let body = json!({ "v": VERSION, "device": device, "pub": STANDARD.encode(public) });
        STANDARD.encode(seal(&self.key(), &self.aad(HELLO), body.to_string().as_bytes()))
    }

    /// Tells the phone which session arrived. Sealed, so nobody else on the Wi-Fi can say it.
    pub fn ack(&self, session: &str) -> String {
        let digest = sha256(&[session.as_bytes()]);
        STANDARD.encode(seal(&self.key(), &self.aad(ACK), &digest))
    }

    /// The port a phone on this network listens at ([`crate::local`]). Only one that scanned the code
    /// can write it.
    pub fn open_local(&self, blob: &str) -> Option<u16> {
        let port = open(&self.key(), &self.aad(LOCAL), &STANDARD.decode(blob).ok()?)?;
        std::str::from_utf8(&port).ok()?.parse().ok().filter(|p| *p != 0)
    }

    #[cfg(test)]
    pub fn seal_local(&self, port: u16) -> String {
        STANDARD.encode(seal(&self.key(), &self.aad(LOCAL), port.to_string().as_bytes()))
    }

    #[cfg(test)]
    pub fn sealed_by_a_phone(&self, plain: &[u8]) -> String {
        tests::phone_seal(&self.text, &self.secret.public_key(), plain)
    }

    /// The session inside `blob`, or `None` unless it was sealed with this code, for this key pair.
    pub fn open_session(&self, blob: &str) -> Option<Session> {
        let outer = STANDARD.decode(blob).ok()?;
        let inner = open(&self.key(), &self.aad(SESSION), &outer)?;
        // Two bytes of key length, the phone's public key, then nonce, ciphertext and tag.
        let (len, rest) = inner.split_first_chunk::<2>()?;
        let (public, sealed) = rest.split_at_checked(u16::from_be_bytes(*len).into())?;
        let peer = PublicKey::from_public_key_der(public).ok()?;
        let shared = p256::ecdh::diffie_hellman(self.secret.to_nonzero_scalar(), peer.as_affine());
        let key = sha256(&[b"aura-tvlink-session:", shared.raw_secret_bytes(), &self.key()]);
        Session::parse(&open(&key, &self.aad("session-inner"), sealed)?)
    }
}

/// How this device joins the phone's synced devices, as the phone decided it.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum Pairing {
    /// The phone does not sync: leave this device's pairing alone.
    #[default]
    None,
    /// By this code (normalized), on this server ("" for the default one).
    Code { code: String, server: String },
    /// By the license itself: the same key and email land in the same room.
    License { server: String },
}

/// A device-sync code as it is compared and hashed (`SyncCode.normalize` on Android).
fn normalize_sync_code(raw: &str) -> Option<String> {
    let clean: String = raw
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii() && ALPHABET.contains(&(*c as u8)))
        .collect();
    (clean.len() == 20).then_some(clean)
}

/// What the phone hands over. The Google session is what the ordinary sign-in stores.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub cookie: String,
    pub license_key: String,
    pub license_email: String,
    /// Whose license it is, as [`crate::person::tags`]. Empty from an older phone.
    pub license_owner: Vec<String>,
    pub pairing: Pairing,
    /// The phone's model, for "received from …".
    pub from: String,
}

/// Redacted on purpose: it holds a login and a license.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session(<redacted>)")
    }
}

impl Session {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let v: Value = serde_json::from_slice(bytes).ok()?;
        if v["v"] != json!(VERSION) {
            return None;
        }
        let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_owned();
        let from = text("from").chars().filter(|c| !c.is_control()).take(60).collect();
        let server = text("ss");
        let pairing = match (text("sp").as_str(), normalize_sync_code(&text("sc"))) {
            ("code", Some(code)) => Pairing::Code { code, server },
            ("license", _) => Pairing::License { server },
            _ => Pairing::None,
        };
        Some(Self {
            cookie: text("cookie"),
            license_key: text("lk"),
            license_email: text("le"),
            license_owner: v["lo"]
                .as_array()
                .map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
            pairing,
            from,
        })
    }
}

/// A QR as an SVG path of unit squares, with the side of its viewBox (the quiet zone included).
pub fn qr_path(text: &str) -> Option<(String, i32)> {
    use qrcodegen::{QrCode, QrCodeEcc};
    const QUIET: i32 = 4;
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let mut path = String::new();
    for y in 0..qr.size() {
        for x in (0..qr.size()).filter(|&x| qr.get_module(x, y)) {
            path.push_str(&format!("M{} {}h1v1h-1z", x + QUIET, y + QUIET));
        }
    }
    Some((path, qr.size() + 2 * QUIET))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phone's half, sealed the way the Android app does it.
    pub fn phone_seal(code: &str, tv_public: &PublicKey, plain: &[u8]) -> String {
        let phone = Code { text: code.into(), secret: SecretKey::random(&mut OsRng) };
        let shared =
            p256::ecdh::diffie_hellman(phone.secret.to_nonzero_scalar(), tv_public.as_affine());
        let key = sha256(&[b"aura-tvlink-session:", shared.raw_secret_bytes(), &phone.key()]);
        let public = phone.secret.public_key().to_public_key_der().unwrap();
        let mut inner = (public.as_bytes().len() as u16).to_be_bytes().to_vec();
        inner.extend(public.as_bytes());
        inner.extend(seal(&key, &phone.aad("session-inner"), plain));
        STANDARD.encode(seal(&phone.key(), &phone.aad(SESSION), &inner))
    }

    #[test]
    fn a_code_reads_like_the_ones_the_phone_accepts() {
        let c = Code::generate();
        assert_eq!(c.text.len(), 25);
        assert!(c.text.bytes().all(|b| ALPHABET.contains(&b)));
        assert_eq!(c.pretty().len(), 29);
        assert_eq!(c.link(), format!("echomusic://tvlogin?c={}", c.pretty()));
        assert_eq!(c.relay_id().len(), 32);
        assert_ne!(c.text, Code::generate().text);
    }

    #[test]
    fn the_code_comes_from_the_key_as_android_checks_it() {
        assert_eq!(Code::of(b"aura"), "HFZ73ZBUP4VS2HCEKT5FCRG4H");
        let c = Code::generate();
        assert_eq!(c.text, Code::of(&public_der(&c.secret)));
        assert_ne!(c.local_id(), c.relay_id());
    }

    #[test]
    fn a_session_sealed_for_this_code_opens() {
        let c = Code::generate();
        let body =
            br#"{"v":1,"cookie":"SAPISID=a","from":"samsung S25","lk":" KEY ","le":"a@b.c","lo":["aa","bb"]}"#;
        let s = c.open_session(&phone_seal(&c.text, &c.secret.public_key(), body)).unwrap();
        assert_eq!(
            s,
            Session {
                cookie: "SAPISID=a".into(),
                license_key: "KEY".into(),
                license_email: "a@b.c".into(),
                license_owner: vec!["aa".into(), "bb".into()],
                pairing: Pairing::None,
                from: "samsung S25".into(),
            }
        );
        assert_eq!(format!("{s:?}"), "Session(<redacted>)");
    }

    #[test]
    fn the_acknowledgement_names_the_session_and_needs_the_code() {
        let code = Code::generate();
        let ack = STANDARD.decode(code.ack("blob")).unwrap();
        let digest = open(&code.key(), &code.aad(ACK), &ack).unwrap();
        assert_eq!(digest, sha256(&[b"blob"]));
        let other = Code::generate();
        assert!(open(&other.key(), &other.aad(ACK), &ack).is_none());
    }

    #[test]
    fn nothing_else_opens() {
        let c = Code::generate();
        let body = br#"{"v":1,"lk":"KEY"}"#;
        // The right code but another computer's key pair: what a photo of the QR gives.
        let other = SecretKey::random(&mut OsRng).public_key();
        assert!(c.open_session(&phone_seal(&c.text, &other, body)).is_none());
        // Another code.
        let wrong = phone_seal(&Code::generate().text, &c.secret.public_key(), body);
        assert!(c.open_session(&wrong).is_none());
        // Garbage, a truncated blob, a future version.
        assert!(c.open_session("").is_none());
        assert!(c.open_session("AAAA").is_none());
        let future = phone_seal(&c.text, &c.secret.public_key(), br#"{"v":2,"lk":"KEY"}"#);
        assert!(c.open_session(&future).is_none());
    }

    #[test]
    fn the_phone_decides_the_pairing() {
        let pairing = |b: &str| Session::parse(b.as_bytes()).unwrap().pairing;
        assert!(
            pairing(r#"{"v":1,"sp":"code","sc":"abcd-efgh-jkmn-pqrs-tuvw","ss":"wss://x"}"#)
                == Pairing::Code { code: "ABCDEFGHJKMNPQRSTUVW".into(), server: "wss://x".into() }
        );
        assert!(pairing(r#"{"v":1,"sp":"license"}"#) == Pairing::License { server: String::new() });
        assert!(pairing(r#"{"v":1,"sp":"code","sc":"short"}"#) == Pairing::None);
        assert!(pairing(r#"{"v":1,"sc":"ABCDEFGHJKMNPQRSTUVW"}"#) == Pairing::None);
    }

    #[test]
    fn the_qr_has_a_quiet_zone() {
        let (path, side) = qr_path(&Code::generate().link()).unwrap();
        assert!(side > 8 + 21);
        assert!(path.starts_with("M4 4h1v1h-1z"));
    }
}
