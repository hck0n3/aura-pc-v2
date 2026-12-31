//! The Aura license on this computer: what is stored, when it is checked, and what the UI is told.
//! The rules, the server and the QR protocol are `crates/license`, shared by design with the Android
//! app; this is the glue.
//!
//! The key and the purchase email never reach the webview or the log. The UI sees a [`Snapshot`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use license::backend::{self, Status};
use license::link::{self, Code, Pairing, Session};
use license::logic::{AppState as Entitlement, Outcome, Stored};
use license::relay::{self, End};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Listener, Manager};

use crate::db::Db;
use crate::state::{AppState, SignInOutcome};

const KEY: &str = "license_key";
const EMAIL: &str = "license_email";
const RECORD: &str = "license_record";
const FALLBACK_DEVICE_ID: &str = "license_device_id";

/// How often the license is looked at while the app stays open (✕ hides to the tray, so for days).
const TICK: Duration = Duration::from_secs(30 * 60);
/// How often that look goes to the server, once it has answered. Under the two idle days after which
/// the server gives this computer's place to another device.
const ONLINE_EVERY_MS: i64 = 12 * 60 * 60 * 1000;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    last_verified_at: i64,
    demo_started_at: i64,
    last_seen_at: i64,
    last_state: Option<Entitlement>,
    /// The server called the stored key a master key.
    master: bool,
    /// Why the key is blocked here, when no purchase email would solve it ([`why`]).
    blocked: Option<Status>,
    /// A master key activated since those have a limit per person, so the server may refuse it.
    counted: bool,
    /// Whose license it is, when a phone sent it by QR: empty until known. `None` when it was typed.
    owner: Option<Vec<String>>,
}

/// A master key typed by hand follows whoever signs in; read from a QR it stays with the account it
/// came with, or with the first one that signs in here when the phone could not say whose it was.
/// Google does not always give the same names: the ones seen together with a known one are the
/// owner's too. `LicenseManager.heldByAnother` on Android.
fn held_by_another(owner: &mut Option<Vec<String>>, person: Option<&[String]>) -> bool {
    let (Some(owner), Some(person)) = (owner, person) else { return false };
    if license::person::another(owner, Some(person)) {
        return true;
    }
    let new: Vec<String> = person.iter().filter(|t| !owner.contains(t)).cloned().collect();
    owner.extend(new);
    false
}

/// Whose license it is after activating. A QR that only brings the same key again (to sign in or to
/// sync) does not tie a computer where it was typed, or that is older than the rule.
fn owner_kept(
    known_master: bool,
    stored: &Option<Vec<String>>,
    sent: Option<Vec<String>>,
) -> Option<Vec<String>> {
    if known_master && stored.is_none() {
        None
    } else {
        sent
    }
}

/// The reasons for a block that the purchase email does not solve.
fn why(status: Status) -> Option<Status> {
    matches!(status, Status::DeviceShared | Status::DeviceFull | Status::OtherAccount)
        .then_some(status)
}

/// What the UI knows about the license.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    state: Entitlement,
    entitled: bool,
    demo_days_left: i64,
    /// The last four characters of the stored key, or of the one a phone sent that is still waiting
    /// for its purchase email.
    key_hint: Option<String>,
    /// A master key: pairs devices only by a typed code.
    master: bool,
    /// Why it is blocked, when no purchase email would solve it.
    blocked: Option<Status>,
}

/// A code on screen.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkCode {
    code: String,
    qr_path: String,
    qr_side: i32,
    ttl_ms: u64,
}

/// `license-link`: what is happening with the code on screen.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkEvent<'a> {
    /// The code it is about, so a late event of a replaced code is ignored.
    code: &'a str,
    step: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<&'a str>,
    /// How activating the phone's license went. Absent when the phone had none.
    #[serde(skip_serializing_if = "Option::is_none")]
    license: Option<Status>,
    /// Whether the phone's Google session signed in here. Absent when it sent none.
    #[serde(skip_serializing_if = "Option::is_none")]
    signed_in: Option<bool>,
}

impl<'a> LinkEvent<'a> {
    fn step(code: &'a str, step: &'static str) -> Self {
        Self { code, step, from: None, license: None, signed_in: None }
    }
}

/// A phone's license: the key, the purchase email and whose it is.
#[derive(Clone)]
struct Offered {
    key: String,
    email: String,
    owner: Option<Vec<String>>,
}

pub struct License {
    db: Arc<Db>,
    app: AppHandle,
    device_id: String,
    entitled: AtomicBool,
    /// One check or activation at a time: both read, ask the server, and write.
    turn: tokio::sync::Mutex<()>,
    /// When the server last gave a usable answer (Unix ms), zero for never in this run.
    answered_at: Mutex<i64>,
    /// What a phone sent that did not activate, so the user only has to add the email.
    offered: Mutex<Option<Offered>>,
    waiting: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    /// Whose device the server was last told this is.
    told: Mutex<Option<Vec<String>>>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn record(db: &Db) -> Record {
    db.get_setting(RECORD).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn secret(db: &Db, name: &str) -> Option<String> {
    db.get_setting(name).and_then(|s| vault::open(&s)).filter(|s| !s.is_empty())
}

fn stored(db: &Db) -> Stored {
    let r = record(db);
    Stored {
        has_key: secret(db, KEY).is_some(),
        last_verified_at: r.last_verified_at,
        demo_started_at: r.demo_started_at,
        last_seen_at: r.last_seen_at,
        permanent: r.master,
    }
}

fn save(db: &Db, s: &Stored, last_state: Entitlement, master: bool, blocked: Option<Status>) {
    let r = Record {
        last_verified_at: s.last_verified_at,
        demo_started_at: s.demo_started_at,
        last_seen_at: s.last_seen_at,
        last_state: Some(last_state),
        master,
        blocked,
        ..record(db)
    };
    store(db, &r);
}

fn store(db: &Db, r: &Record) {
    db.set_setting(RECORD, &serde_json::to_string(&r).unwrap_or_default());
}

/// What device sync may pair by: the key and the purchase email the server confirmed, or `None`
/// when either is missing or the key is a master key (those only pair by a typed code).
/// `LicenseManager.syncIdentity` on Android.
pub fn sync_identity(db: &Db) -> Option<(String, String)> {
    if record(db).master {
        return None;
    }
    Some((secret(db, KEY)?, secret(db, EMAIL)?))
}

/// The phone's pairing, in the settings device sync reads.
fn pairing_settings(pairing: &Pairing) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (code, server) = match pairing {
        Pairing::None => return out,
        Pairing::Code { code, server } => (code.as_str(), server),
        Pairing::License { server } => {
            out.push(("device_sync_auto".to_owned(), "true".to_owned()));
            ("", server)
        }
    };
    out.push(("device_sync_code".to_owned(), code.to_owned()));
    out.push(("device_sync_server".to_owned(), server.clone()));
    out
}

impl License {
    /// Decides from what is stored, so nothing waits for the network at launch. [`Self::spawn`]
    /// asks the server right after.
    pub fn new(db: Arc<Db>, app: AppHandle) -> Arc<Self> {
        let state = stored(&db).resolve_offline(record(&db).last_state, now_ms());
        let device_id = device_id(&db);
        Arc::new(Self {
            db,
            app,
            device_id,
            entitled: AtomicBool::new(state.entitled()),
            turn: Default::default(),
            answered_at: Mutex::new(0),
            offered: Mutex::new(None),
            waiting: Mutex::new(None),
            told: Mutex::new(None),
        })
    }

    /// Whether the app may play. Cheap: asked on every start of a track.
    pub fn entitled(&self) -> bool {
        self.entitled.load(Ordering::Relaxed)
    }

    /// The Google account in use, as the server counts people. The guest is here on its owner's.
    fn person(&self, key: &str) -> Option<Vec<String>> {
        let state = self.app.try_state::<Arc<AppState>>()?;
        if crate::guest::active() {
            return None;
        }
        if !state.it.is_logged_in() {
            return Some(Vec::new());
        }
        Some(license::person::tags(key, &crate::profiles::active_names(&self.app)))
    }

    pub fn spawn(self: &Arc<Self>) {
        let me = self.clone();
        // Whoever signs in may be the other person of a shared license: the server is told at once.
        self.app.listen("auth-changed", move |_| {
            let me = me.clone();
            tauri::async_runtime::spawn(async move {
                let person = secret(&me.db, KEY).and_then(|key| me.person(&key));
                if person
                    .is_some_and(|p| !p.is_empty() && me.told.lock().unwrap().as_ref() != Some(&p))
                {
                    me.check().await;
                }
            });
        });
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                let answered = *me.answered_at.lock().unwrap();
                if now_ms() - answered >= ONLINE_EVERY_MS {
                    me.check().await;
                } else {
                    let _turn = me.turn.lock().await;
                    let state = me.current();
                    let r = record(&me.db);
                    me.settle(&stored(&me.db), state, r.master, r.blocked);
                }
                tokio::time::sleep(TICK).await;
            }
        });
    }

    /// The state without asking the server.
    fn current(&self) -> Entitlement {
        stored(&self.db).resolve_offline(record(&self.db).last_state, now_ms())
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.current();
        let offered = self.offered.lock().unwrap().as_ref().map(|o| o.key.clone());
        let key = offered.or_else(|| secret(&self.db, KEY));
        Snapshot {
            state,
            entitled: state.entitled(),
            demo_days_left: stored(&self.db).demo_days_left(now_ms()),
            key_hint: key.map(|k| {
                let chars: Vec<char> = k.chars().collect();
                chars[chars.len().saturating_sub(4)..].iter().collect()
            }),
            master: record(&self.db).master,
            blocked: record(&self.db).blocked.filter(|_| state == Entitlement::DeviceBlocked),
        }
    }

    /// Persist a decision and act on it: playback stops when it takes the app away, and the UI
    /// hears about it either way.
    fn settle(&self, s: &Stored, state: Entitlement, master: bool, blocked: Option<Status>) {
        save(&self.db, s, state, master, blocked);
        let was = self.entitled.swap(state.entitled(), Ordering::Relaxed);
        if was && !state.entitled() {
            tracing::info!(?state, "license: playback stopped");
            if let Some(app) = self.app.try_state::<Arc<AppState>>() {
                let _ = app.player.pause();
            }
        }
        let _ = self.app.emit("license-changed", self.snapshot());
    }

    /// Ask the server about the stored key, or about this computer's demo when there is none.
    pub async fn check(&self) -> Snapshot {
        let _turn = self.turn.lock().await;
        let http = crate::http::client();
        let mut s = stored(&self.db);
        s.touch(now_ms());
        let Record { mut master, mut blocked, counted, mut owner, .. } = record(&self.db);

        let state = if let Some(key) = secret(&self.db, KEY) {
            let email = secret(&self.db, EMAIL);
            let person = self.person(&key);
            let who = person.as_deref();
            let id = &self.device_id;
            let ask = |email| backend::verify(http, backend::BASE, &key, id, email, who, counted);
            let known = owner.clone();
            // Before asking: the server would give one of that other person's places to this PC.
            let v = if master && held_by_another(&mut owner, who) {
                backend::Verified::refused(Status::OtherAccount)
            } else {
                let v = ask(email.as_deref()).await;
                // The buyer changed the email on Gumroad: carry on with the key alone rather than
                // lock this computer out over something the user can't see.
                if v.status == Status::EmailMismatch {
                    ask(None).await
                } else {
                    v
                }
            };
            if owner != known {
                store(&self.db, &Record { owner, ..record(&self.db) });
            }
            let now = now_ms();
            match v.status {
                Status::NetworkError => {
                    // No verdict. Keep the last one, inside the offline grace. A block for the
                    // account needs no server to end: its own account is back.
                    let last = record(&self.db).last_state;
                    let last = last.filter(|_| blocked != Some(Status::OtherAccount));
                    blocked = blocked.filter(|b| *b != Status::OtherAccount);
                    s.resolve_offline(last, now)
                }
                status => {
                    if status == Status::Active {
                        s.verified(now);
                        master |= v.master;
                    }
                    blocked = why(status);
                    *self.answered_at.lock().unwrap() = now;
                    *self.told.lock().unwrap() = person;
                    s.resolve(status.outcome(), now)
                }
            }
        } else {
            let on_record = backend::demo(http, backend::BASE, &self.device_id, false).await;
            let now = now_ms();
            if let Some(demo) = on_record {
                *self.answered_at.lock().unwrap() = now;
                if let Some(d) = demo {
                    s.merge_demo(d.started_at, d.server_time, now);
                }
            }
            s.resolve(Outcome::Unverified, now)
        };
        self.settle(&s, state, master, blocked);
        self.snapshot()
    }

    /// Start the three-day demo. The server keeps it by computer, so this needs a connection:
    /// `false` when it could not be reached.
    pub async fn start_demo(&self) -> bool {
        let _turn = self.turn.lock().await;
        let demo = backend::demo(crate::http::client(), backend::BASE, &self.device_id, true).await;
        let Some(Some(d)) = demo else { return false };
        let now = now_ms();
        let mut s = stored(&self.db);
        s.merge_demo(d.started_at, d.server_time, now);
        self.settle(&s, s.resolve(Outcome::Unverified, now), record(&self.db).master, None);
        true
    }

    /// Activate `key`, and keep it only if the server says it is active. An empty key means the one
    /// a phone sent, or else the stored one: that is how a blocked computer adds the email.
    pub async fn activate(&self, key: &str, email: &str) -> Status {
        self.activate_from(key, email, None).await
    }

    /// `owner` is whose license it is, when a phone sent the key.
    async fn activate_from(
        &self,
        key: &str,
        email: &str,
        mut owner: Option<Vec<String>>,
    ) -> Status {
        let _turn = self.turn.lock().await;
        let (mut key, mut email) = (key.trim().to_owned(), email.trim().to_owned());
        let again = key.is_empty();
        if key.is_empty() {
            let offered = self.offered.lock().unwrap().clone();
            if let Some(o) = offered {
                (key, owner) = (o.key, o.owner);
                if email.is_empty() {
                    email = o.email;
                }
            } else if let Some(k) = secret(&self.db, KEY) {
                (key, owner) = (k, record(&self.db).owner);
            } else {
                return Status::InvalidKey;
            }
        }
        let http = crate::http::client();
        let person = self.person(&key);
        let (id, who) = (&self.device_id, person.as_deref());
        let same_key = secret(&self.db, KEY).as_deref() == Some(key.as_str());
        let r = record(&self.db);
        // Activated before the limit existed, the same key again does not bring it under it.
        let counted = !(same_key && r.master && !r.counted);
        let known_master = same_key && r.master;
        owner = owner_kept(known_master, &r.owner, owner);
        // Before asking, as in [`Self::check`].
        if again && known_master && held_by_another(&mut owner, who) {
            return Status::OtherAccount;
        }
        let v = backend::verify(http, backend::BASE, &key, id, Some(&email), who, counted).await;
        tracing::info!(status = ?v.status, "license: activation");
        if v.status != Status::Active {
            return v.status;
        }
        // The same key stays a master key even if an older server forgets to say so.
        let master = v.master || known_master;
        // Not a key typed now, nor a QR whose account is still about to sign in.
        if again && master && held_by_another(&mut owner, who) {
            return Status::OtherAccount;
        }
        store(&self.db, &Record { counted: v.counted, owner, ..r });
        self.db.set_setting(KEY, &vault::seal(&key));
        // Only an email the server matched with the purchase is worth sending again.
        if v.email_ok {
            self.db.set_setting(EMAIL, &vault::seal(&email));
        } else if !email.is_empty() || !same_key {
            // The key alone, sent again, does not take away the email already here.
            self.db.delete_setting(EMAIL);
        }
        *self.offered.lock().unwrap() = None;
        *self.told.lock().unwrap() = person;
        let now = now_ms();
        *self.answered_at.lock().unwrap() = now;
        let mut s = stored(&self.db);
        s.verified(now);
        self.settle(&s, Entitlement::Active, master, None);
        let _ = self.app.emit("device-sync-refresh", ());
        Status::Active
    }

    // --- the QR ---------------------------------------------------------------------------------

    /// Show a new code and wait for a phone to answer it. Replaces the one on screen.
    pub fn start_link(self: &Arc<Self>) -> Option<LinkCode> {
        let code = Code::generate();
        let (qr_path, qr_side) = link::qr_path(&code.link())?;
        let shown = LinkCode {
            code: code.pretty(),
            qr_path,
            qr_side,
            ttl_ms: relay::TTL.as_millis() as u64,
        };
        let me = self.clone();
        let mut waiting = self.waiting.lock().unwrap();
        if let Some(old) = waiting.take() {
            old.abort();
        }
        *waiting = Some(tauri::async_runtime::spawn(async move { me.wait_for_phone(code).await }));
        Some(shown)
    }

    pub fn stop_link(&self) {
        if let Some(task) = self.waiting.lock().unwrap().take() {
            task.abort();
        }
    }

    async fn wait_for_phone(self: Arc<Self>, code: Code) {
        let shown = code.pretty();
        let emit = |step| {
            let _ = self.app.emit("license-link", LinkEvent::step(&shown, step));
        };
        let http = crate::http::upgrade_client();
        let device = device_name();
        // The relay counts from the hello; the slack leaves the last word to it.
        let deadline = tokio::time::Instant::now() + relay::TTL + Duration::from_secs(5);
        let relay_failed = tokio::sync::Notify::new();
        let by_relay = async {
            loop {
                let wait = relay::wait(&http, relay::BASE, &code, &device, || emit("waiting"));
                match tokio::time::timeout_at(deadline, wait).await {
                    Ok(End::Received(session)) => return Ok(session),
                    Ok(End::AlreadyUsed) => return Err("used"),
                    Ok(End::Invalid) => return Err("invalid"),
                    Ok(End::Expired) | Err(_) => return Err("expired"),
                    // The same code and key pair keep working until they expire, so a phone that
                    // already scanned it is not left talking to a dead code.
                    Ok(end @ (End::Disconnected | End::ServerDown)) => {
                        relay_failed.notify_one();
                        emit(if end == End::ServerDown { "server_down" } else { "disconnected" });
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                }
            }
        };
        // From the start, not only once the relay fails here: it may fail for the phone alone. Except
        // on a Mac, which asks the user for the local network the first time.
        let by_wifi = async {
            if cfg!(target_os = "macos") {
                relay_failed.notified().await;
            }
            license::local::wait(&code, &device).await
        };
        let session = tokio::select! {
            got = by_relay => match got {
                Ok(session) => session,
                Err(step) => return emit(step),
            },
            session = by_wifi => session,
        };
        // From here on the screen may close (activating the license closes it) without cutting the
        // import short.
        self.waiting.lock().unwrap().take();
        self.import(&shown, session).await;
    }

    /// The key and email of the computer's license, for [`sync_identity`].
    pub fn sync_identity(&self) -> Option<(String, String)> {
        sync_identity(&self.db)
    }

    /// Apply what the phone sent: license, Google session, and then the pairing, which belongs to the
    /// library of the account that came with it.
    async fn import(&self, code: &str, session: Session) {
        let from = Some(session.from.as_str());
        let _ =
            self.app.emit("license-link", LinkEvent { from, ..LinkEvent::step(code, "received") });
        // The license is the computer's, but a guest never gets the phone's pairing or account.
        let guest = crate::guest::active();
        let mut license = None;
        if !session.license_key.is_empty() {
            let status = {
                let owner = Some(session.license_owner.clone());
                self.activate_from(&session.license_key, &session.license_email, owner).await
            };
            if status != Status::Active {
                *self.offered.lock().unwrap() = Some(Offered {
                    key: session.license_key.clone(),
                    email: session.license_email.clone(),
                    owner: Some(session.license_owner.clone()),
                });
                let _ = self.app.emit("license-changed", self.snapshot());
            }
            license = Some(status);
        }
        let mut signed_in = None;
        // Signed in on the library open now, and not in one the app is about to start again in.
        let mut here = false;
        let state = self.app.try_state::<Arc<AppState>>().map(|s| s.inner().clone());
        if let Some(state) = state.filter(|_| !guest) {
            state.hold_pairing(pairing_settings(&session.pairing));
            if !session.cookie.is_empty() {
                let result = state.sign_in(session.cookie, None).await;
                here = matches!(
                    result,
                    Ok(SignInOutcome::Complete | SignInOutcome::SelectionRequired)
                );
                if let Err(e) = &result {
                    tracing::warn!(error = %e, "license: the phone's session did not sign in");
                }
                signed_in = Some(result.is_ok());
            }
            state.settle_pairing(signed_in != Some(false));
            // Turned away as nobody's computer: the account that came in the same QR may say it is one
            // more of the same person's.
            let full = matches!(
                license,
                Some(Status::DeviceMismatch | Status::DeviceShared | Status::DeviceFull)
            );
            if full && here {
                license = Some(self.activate("", "").await);
                let _ = self.app.emit("license-changed", self.snapshot());
            }
            let _ = self.app.emit("device-sync-refresh", ());
        }
        let done = LinkEvent { from, license, signed_in, ..LinkEvent::step(code, "done") };
        let _ = self.app.emit("license-link", done);
    }
}

/// What the phone shows before it sends anything. The system, never the computer's own name.
fn device_name() -> String {
    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    };
    format!("Aura PC ({os})")
}

/// The id the server counts this computer by. Derived from the system's own machine id, so
/// reinstalling Aura or deleting its data neither takes a second place on the license nor restarts
/// the demo. Hashed: the raw id is nobody else's business.
fn device_id(db: &Db) -> String {
    use sha2::{Digest, Sha256};
    if let Some(id) = machine_id().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
        let hash = Sha256::digest(format!("aura-pc-device:{id}"));
        return hash[..16].iter().fold("pc-".to_owned(), |s, b| s + &format!("{b:02x}"));
    }
    if let Some(id) = db.get_setting(FALLBACK_DEVICE_ID) {
        return id;
    }
    let id = format!("pc-{:032x}", rand::random::<u128>());
    db.set_setting(FALLBACK_DEVICE_ID, &id);
    id
}

#[cfg(target_os = "linux")]
fn machine_id() -> Option<String> {
    std::fs::read_to_string("/etc/machine-id").ok()
}

#[cfg(target_os = "macos")]
fn machine_id() -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = text.lines().find(|l| l.contains("IOPlatformUUID"))?;
    Some(line.rsplit('"').nth(1)?.to_owned())
}

#[cfg(windows)]
fn machine_id() -> Option<String> {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 128];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: `size` is the buffer's length in bytes, and the call never writes past it.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Cryptography"),
            w!("MachineGuid"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// The key and the email at rest. On Windows, sealed to the user's account (DPAPI), so a copy of the
/// database opens nowhere else. Elsewhere as they are, like the Google session in the same database.
mod vault {
    #[cfg(windows)]
    const PREFIX: &str = "dpapi:";

    #[cfg(not(windows))]
    pub fn seal(plain: &str) -> String {
        plain.to_owned()
    }

    #[cfg(not(windows))]
    pub fn open(stored: &str) -> Option<String> {
        Some(stored.to_owned())
    }

    /// Falls back to the plain text if Windows refuses: a paying user must not be locked out by it.
    #[cfg(windows)]
    pub fn seal(plain: &str) -> String {
        use base64::{engine::general_purpose::STANDARD, Engine};
        match dpapi(plain.as_bytes(), true) {
            Some(sealed) => format!("{PREFIX}{}", STANDARD.encode(sealed)),
            None => plain.to_owned(),
        }
    }

    #[cfg(windows)]
    pub fn open(stored: &str) -> Option<String> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        match stored.strip_prefix(PREFIX) {
            Some(b64) => String::from_utf8(dpapi(&STANDARD.decode(b64).ok()?, false)?).ok(),
            None => Some(stored.to_owned()),
        }
    }

    #[cfg(windows)]
    fn dpapi(input: &[u8], seal: bool) -> Option<Vec<u8>> {
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };
        let data =
            CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        // SAFETY: `data` borrows `input` for the call, which only reads it. On success Windows
        // allocates `out`, copied here and freed once.
        unsafe {
            if seal {
                CryptProtectData(&data, None, None, None, None, flags, &mut out)
            } else {
                CryptUnprotectData(&data, None, None, None, None, flags, &mut out)
            }
            .ok()?;
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(out.pbData.cast())));
            Some(bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        Db::open(std::path::Path::new(":memory:")).unwrap()
    }

    #[test]
    fn secrets_open_back() {
        let sealed = vault::seal("AAAA-BBBB ñ");
        assert_eq!(vault::open(&sealed).as_deref(), Some("AAAA-BBBB ñ"));
        #[cfg(windows)]
        {
            assert!(sealed.starts_with("dpapi:"), "Windows sealed nothing");
            // Copied from another account: asked for again, not used as a key.
            assert_eq!(vault::open("dpapi:AAAA"), None);
        }
    }

    #[test]
    fn this_computer_keeps_its_id() {
        let id = device_id(&db());
        assert_eq!(id.len(), "pc-".len() + 32);
        #[cfg(windows)]
        assert!(machine_id().is_some_and(|m| m.len() >= 32), "no MachineGuid");
        // The random fallback, where there is no machine id, is kept with the data.
        let kept = db();
        assert_eq!(device_id(&kept), device_id(&kept));
    }

    #[test]
    fn a_decision_survives_a_restart() {
        let db = db();
        assert_eq!(stored(&db), Stored::default());
        db.set_setting(KEY, &vault::seal("KEY"));
        let s = Stored {
            has_key: true,
            last_verified_at: 5,
            demo_started_at: 3,
            last_seen_at: 9,
            permanent: false,
        };
        save(&db, &s, Entitlement::Expired, false, None);
        assert_eq!(stored(&db), s);
        assert_eq!(record(&db).last_state, Some(Entitlement::Expired));
        save(&db, &s, Entitlement::Active, true, None);
        assert!(stored(&db).permanent);
    }

    #[test]
    fn a_qr_with_the_key_already_typed_here_ties_nothing() {
        let sent = Some(vec!["a".to_owned()]);
        assert_eq!(owner_kept(true, &None, sent.clone()), None, "typed, or before the rule");
        assert_eq!(owner_kept(false, &None, sent.clone()), sent, "new here");
        assert_eq!(owner_kept(true, &Some(vec!["b".to_owned()]), sent.clone()), sent, "came by QR");
        assert_eq!(owner_kept(true, &sent, None), None, "typed now");
    }

    #[test]
    fn a_master_key_never_pairs_by_email() {
        let db = db();
        db.set_setting(KEY, &vault::seal("KEY"));
        assert_eq!(sync_identity(&db), None);
        db.set_setting(EMAIL, &vault::seal("a@b.c"));
        assert_eq!(sync_identity(&db), Some(("KEY".into(), "a@b.c".into())));
        save(&db, &stored(&db), Entitlement::Active, true, None);
        assert_eq!(sync_identity(&db), None);
    }

    #[test]
    fn a_check_keeps_whose_license_it_is() {
        let db = db();
        store(&db, &Record { counted: true, owner: Some(vec!["aa".into()]), ..Default::default() });
        save(&db, &stored(&db), Entitlement::DeviceBlocked, true, why(Status::OtherAccount));
        let r = record(&db);
        assert!(r.counted && r.master);
        assert_eq!((r.owner, r.blocked), (Some(vec!["aa".to_owned()]), Some(Status::OtherAccount)));
        assert_eq!(why(Status::DeviceMismatch), None, "the purchase email solves that one");
        // What an older version wrote.
        db.set_setting(RECORD, r#"{"master":true,"shared":true}"#);
        assert!(record(&db).master && !record(&db).counted && record(&db).owner.is_none());
    }

    #[test]
    fn a_license_from_a_qr_stays_with_its_account() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (a, b) = (names(&["a", "a2"]), names(&["b"]));
        let mut typed = None;
        assert!(!held_by_another(&mut typed, Some(&a)) && !held_by_another(&mut typed, Some(&b)));
        // An older phone, or one signed out, does not say whose it is: the first account here.
        let mut owner = Some(Vec::new());
        assert!(!held_by_another(&mut owner, None) && !held_by_another(&mut owner, Some(&[])));
        assert!(!held_by_another(&mut owner, Some(&a)));
        assert!(held_by_another(&mut owner, Some(&b)));
        // One name in common brings the others.
        assert!(!held_by_another(&mut owner, Some(&names(&["a2", "a3"]))));
        assert!(!held_by_another(&mut owner, Some(&names(&["a3"]))));
    }

    #[test]
    fn the_phone_pairing_lands_where_sync_reads_it() {
        let db = db();
        let get = |k: &str| db.get_setting(k);
        let save_pairing = |db: &Db, pairing: &Pairing| {
            for (key, value) in pairing_settings(pairing) {
                db.set_setting(&key, &value);
            }
        };
        save_pairing(&db, &Pairing::None);
        assert_eq!(get("device_sync_code"), None);
        save_pairing(&db, &Pairing::Code { code: "ABC".into(), server: "wss://x".into() });
        assert_eq!(get("device_sync_code").as_deref(), Some("ABC"));
        assert_eq!(get("device_sync_server").as_deref(), Some("wss://x"));
        assert_eq!(get("device_sync_auto"), None);
        save_pairing(&db, &Pairing::License { server: String::new() });
        assert_eq!(get("device_sync_code").as_deref(), Some(""));
        assert_eq!(get("device_sync_server").as_deref(), Some(""));
        assert_eq!(get("device_sync_auto").as_deref(), Some("true"));
    }
}
