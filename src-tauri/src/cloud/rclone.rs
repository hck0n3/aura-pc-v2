//! The rclone program behind the cloud music: fetched once, started only while something needs it,
//! and asked for nothing but the calls in [`ALLOWED`].
//!
//! rclone (MIT) is what speaks to OneDrive and Dropbox. Its official build is downloaded the first
//! time a cloud is connected and checked against a pinned SHA-256. It runs as a daemon on
//! 127.0.0.1, on a random port behind a random password, and quits ten minutes after its last use.
//!
//! The accounts' tokens are in rclone's own config file, encrypted with a password of ours that is
//! sealed for this Windows user (DPAPI), or readable only by this user elsewhere. rclone's output
//! is never kept or logged: it can name files and accounts.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

const VERSION: &str = "1.76.0";
/// (os, arch, the name rclone gives it, SHA-256 of the zip) from the release's own SHA256SUMS.
const BUILDS: [(&str, &str, &str, &str); 6] = [
    (
        "windows",
        "x86_64",
        "windows-amd64",
        "8b4fd2737ade4e70c057ef4a49deb7cffe94b0fb9d7587c189d149823f21a1dc",
    ),
    (
        "windows",
        "aarch64",
        "windows-arm64",
        "c406c8a69a5a408e50624aa990fbb0a6266b3a4e83782a94de3cb96f50f86f10",
    ),
    (
        "linux",
        "x86_64",
        "linux-amd64",
        "b00f00b3266c3764413afe599d3ec316f6f43b3e0ea8a0bc1d186d2133e46df7",
    ),
    (
        "linux",
        "aarch64",
        "linux-arm64",
        "ee169016675e23a69d77240565133ff7dbc9b33d16fa8f7053d4af39f1eaeb78",
    ),
    (
        "macos",
        "x86_64",
        "osx-amd64",
        "4f5835733d52b818340f97b1fc0348a70461534d123363a183ca2b660219595a",
    ),
    (
        "macos",
        "aarch64",
        "osx-arm64",
        "e72dc90b70f4947a7b72b61bde4a4fbba5777b2874fb448951ffdde67ebd0ab7",
    ),
];

/// Longer than a song: the one after it would otherwise wait for rclone to start all over.
const IDLE_STOP: Duration = Duration::from_secs(10 * 60);

/// Every rclone call Aura may make. It is read-only toward the clouds: nothing that copies, moves,
/// deletes or uploads is here, and neither is anything that could change the daemon's own settings.
/// The `config/` ones touch only the config file on this computer.
const ALLOWED: [&str; 11] = [
    "core/version",
    "core/quit",
    "config/create",
    "config/update",
    "config/delete",
    "config/oauthstatus",
    "config/oauthstop",
    "operations/list",
    "job/status",
    "job/stop",
    "serve/start",
];

/// What went wrong with a call. `said` is rclone's own text, to tell one failure from another: it
/// can carry a path or an account, so it is never shown or logged.
#[derive(Debug, Clone, Default)]
pub struct RcError {
    pub said: String,
}

impl RcError {
    fn lost() -> Self {
        RcError { said: "daemon lost".into() }
    }
}

pub fn token(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

/// For loopback only. The user's proxy must never see these requests: they carry the password, and
/// a proxy could not reach this machine's 127.0.0.1 anyway.
pub fn direct() -> &'static reqwest::Client {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    HTTP.get_or_init(|| reqwest::Client::builder().no_proxy().build().unwrap_or_default())
}

#[derive(Clone)]
pub struct Rc {
    port: u16,
    user: String,
    pass: String,
}

impl Rc {
    pub async fn call(&self, method: &str, body: Value) -> Result<Value, RcError> {
        assert!(ALLOWED.contains(&method), "rclone call not allowed: {method}");
        let res = direct()
            .post(format!("http://127.0.0.1:{}/{method}", self.port))
            .basic_auth(&self.user, Some(&self.pass))
            .header("content-type", "application/json")
            .body(body.to_string())
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .map_err(|_| RcError::lost())?;
        let status = res.status();
        let v: Value = serde_json::from_slice(&res.bytes().await.map_err(|_| RcError::lost())?)
            .unwrap_or_default();
        if status.is_success() {
            return Ok(v);
        }
        let said = v.get("error").and_then(Value::as_str).unwrap_or_default().to_owned();
        Err(RcError { said })
    }
}

/// Where the files of one cloud are read, for the life of the daemon that serves them.
#[derive(Clone)]
pub struct Serve {
    port: u16,
    /// What goes before a file's path.
    root: String,
    user: String,
    pass: String,
}

impl Serve {
    pub fn url(&self, path: &str) -> String {
        let path: Vec<_> = path.split('/').map(urlencoding::encode).collect();
        format!("http://127.0.0.1:{}/{}{}", self.port, self.root, path.join("/"))
    }

    pub fn authorization(&self) -> String {
        use base64::engine::general_purpose::STANDARD;
        format!("Basic {}", STANDARD.encode(format!("{}:{}", self.user, self.pass)))
    }
}

struct Running {
    child: Child,
    rc: Rc,
    serves: Vec<(String, Serve)>,
}

/// Where rclone and its config live.
#[derive(Clone)]
pub struct Rclone {
    inner: Arc<Inner>,
}

struct Inner {
    dir: PathBuf,
    running: Mutex<Option<Running>>,
    uses: AtomicUsize,
    /// Bumped by every use, so a stop that was scheduled before one knows it is out of date.
    turn: AtomicUsize,
}

/// Keeps the daemon up. Dropping the last one lets it stop, some minutes later.
pub struct Lease {
    pub rc: Rc,
    owner: Rclone,
}

impl Lease {
    /// The files of `remote`, straight from the daemon: it asks the cloud for the one that is wanted
    /// and nothing else.
    pub fn files(&self, remote: &str) -> Serve {
        let root = format!("{}/", urlencoding::encode(&format!("[{remote}:]")));
        Serve { port: self.rc.port, root, user: self.rc.user.clone(), pass: self.rc.pass.clone() }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.owner.inner.uses.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.owner.stop_when_idle();
        }
    }
}

impl Rclone {
    pub fn new(dir: PathBuf) -> Self {
        Rclone {
            inner: Arc::new(Inner {
                dir,
                running: Mutex::new(None),
                uses: AtomicUsize::new(0),
                turn: AtomicUsize::new(0),
            }),
        }
    }

    fn binary(&self) -> PathBuf {
        let name = if cfg!(windows) { "rclone.exe" } else { "rclone" };
        self.inner.dir.join(format!("rclone-{VERSION}")).join(name)
    }

    pub fn installed(&self) -> bool {
        self.binary().is_file()
    }

    /// Download rclone if it isn't here yet. `progress` gets the percentage.
    pub async fn install(&self, progress: impl Fn(u8)) -> Result<(), &'static str> {
        use futures_util::StreamExt;
        if self.installed() {
            return Ok(());
        }
        let (_, _, name, sha) = BUILDS
            .iter()
            .find(|(os, arch, ..)| *os == std::env::consts::OS && *arch == std::env::consts::ARCH)
            .ok_or("unsupported")?;
        let file = format!("rclone-v{VERSION}-{name}.zip");
        let mut bytes = Vec::new();
        for base in [
            format!("https://downloads.rclone.org/v{VERSION}/{file}"),
            format!("https://github.com/rclone/rclone/releases/download/v{VERSION}/{file}"),
        ] {
            bytes.clear();
            let Ok(res) = crate::http::client().get(base).send().await else { continue };
            if !res.status().is_success() {
                continue;
            }
            let total = res.content_length().unwrap_or(0).max(1);
            let mut body = res.bytes_stream();
            let mut shown = 0;
            let whole = loop {
                match tokio::time::timeout(Duration::from_secs(30), body.next()).await {
                    Ok(Some(Ok(b))) => bytes.extend_from_slice(&b),
                    Ok(None) => break true,
                    _ => break false,
                }
                let now = (bytes.len() as u64 * 100 / total).min(100) as u8;
                if now != shown {
                    shown = now;
                    progress(now);
                }
            };
            if whole && format!("{:x}", Sha256::digest(&bytes)) == *sha {
                break;
            }
            tracing::warn!(whole, "cloud: the rclone download was not the pinned file");
            bytes.clear();
        }
        if bytes.is_empty() {
            return Err("offline");
        }
        let target = self.binary();
        tauri::async_runtime::spawn_blocking(move || extract(&bytes, &target))
            .await
            .map_err(|_| "other")?
            .map_err(|e| {
                tracing::warn!(kind = ?e.kind(), "cloud: could not write rclone");
                "other"
            })?;
        tracing::info!("cloud: rclone {VERSION} installed");
        Ok(())
    }

    /// Start the daemon if it isn't running, and keep it running while the lease lives.
    pub async fn lease(&self) -> Result<Lease, RcError> {
        let mut running = self.inner.running.lock().await;
        self.inner.turn.fetch_add(1, Ordering::SeqCst);
        let alive = match running.as_mut() {
            Some(r) => matches!(r.child.try_wait(), Ok(None)),
            None => false,
        };
        if !alive {
            *running = Some(self.start().await.map_err(|said| {
                tracing::warn!(reason = said, "cloud: rclone did not start");
                RcError { said: said.into() }
            })?);
        }
        let rc = running.as_ref().expect("just started").rc.clone();
        self.inner.uses.fetch_add(1, Ordering::SeqCst);
        Ok(Lease { rc, owner: self.clone() })
    }

    /// The file server of `remote`, started on the first ask. It lists every folder on the way to a
    /// file, and remembers them: for reading many. One file alone comes sooner through
    /// [`Lease::files`].
    pub async fn serve(&self, lease: &Lease, remote: &str) -> Result<Serve, RcError> {
        let mut running = self.inner.running.lock().await;
        let running = running.as_mut().ok_or_else(RcError::lost)?;
        if let Some((_, s)) = running.serves.iter().find(|(r, _)| r == remote) {
            return Ok(s.clone());
        }
        let serve = Serve {
            port: free_port().map_err(|_| RcError::lost())?,
            root: String::new(),
            user: token(16),
            pass: token(32),
        };
        let body = json!({
            "type": "http",
            "fs": format!("{remote}:"),
            "addr": format!("127.0.0.1:{}", serve.port),
            "user": serve.user,
            "pass": serve.pass,
            "read_only": true,
            "vfs_cache_mode": "off",
            // Tags: a header, and a picture at most. Left to itself rclone asks for all the rest of
            // the song, and most of it is on its way before anyone says to stop.
            "vfs_read_chunk_size": "256k",
            "dir_cache_time": "1h",
            "disable_zip": true,
            "disable_dir_list": true,
            // rclone reads 16 MB ahead of whoever is reading: for a title that is the whole song.
            "_config": { "BufferSize": "0" },
        });
        lease.rc.call("serve/start", body).await?;
        // The call answers once the server is being started, not once it is listening.
        for _ in 0..50 {
            if tokio::net::TcpStream::connect(("127.0.0.1", serve.port)).await.is_ok() {
                running.serves.push((remote.to_owned(), serve.clone()));
                return Ok(serve);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(RcError::lost())
    }

    /// A cloud whose sign-in changed gets a new file server: the old one holds the old token.
    pub async fn forget_serve(&self, remote: &str) {
        if let Some(r) = self.inner.running.lock().await.as_mut() {
            r.serves.retain(|(name, ..)| name != remote);
        }
    }

    async fn start(&self) -> Result<Running, &'static str> {
        let binary = self.binary();
        if !binary.is_file() {
            return Err("not installed");
        }
        let dir = &self.inner.dir;
        self.quit_leftover().await;
        let password = self.prepare_config(&binary).await?;
        let rc = Rc { port: free_port().map_err(|_| "no port")?, user: token(16), pass: token(32) };
        // Known to the next run, which can then ask a daemon a crash left behind to quit.
        let note = json!({ "port": rc.port, "user": rc.user, "pass": rc.pass }).to_string();
        let _ = write_private(&dir.join("daemon.json"), note.as_bytes());
        let mut child = self
            .command(&binary)
            .arg("rcd")
            .arg(format!("--rc-addr=127.0.0.1:{}", rc.port))
            .arg(format!("--config={}", self.config().display()))
            .arg(format!("--cache-dir={}", dir.join("cache").display()))
            .arg("--ask-password=false")
            // Files can be read from the daemon's own address, behind the same password.
            .arg("--rc-serve")
            // A file server first asks the cloud to be told of changes, and when the cloud says no
            // to that (OneDrive does to some accounts) it waits for ever and never opens.
            .arg("--disable=ChangeNotify")
            // The environment, not the arguments: other users can list those.
            .env("RCLONE_RC_USER", &rc.user)
            .env("RCLONE_RC_PASS", &rc.pass)
            .env("RCLONE_CONFIG_PASS", password)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| "spawn failed")?;
        for _ in 0..75 {
            if rc.call("core/version", json!({})).await.is_ok() {
                tracing::info!("cloud: rclone started");
                return Ok(Running { child, rc, serves: Vec::new() });
            }
            if !matches!(child.try_wait(), Ok(None)) {
                return Err("exited");
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let _ = child.kill().await;
        Err("never answered")
    }

    fn config(&self) -> PathBuf {
        self.inner.dir.join("rclone.conf")
    }

    fn command(&self, binary: &Path) -> Command {
        let mut c = Command::new(binary);
        // The user's own rclone settings are not ours to run with.
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("RCLONE_") {
                c.env_remove(k);
            }
        }
        if let Some(p) = crate::http::proxy() {
            for k in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
                c.env(k, p);
            }
        }
        #[cfg(windows)]
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    }

    /// The config's password, with an empty encrypted config made beside it the first time. One
    /// without the other is no use, so then both start over and the user signs in again.
    async fn prepare_config(&self, binary: &Path) -> Result<String, &'static str> {
        use tokio::io::AsyncWriteExt;
        let (key, config) = (self.inner.dir.join("key"), self.config());
        // An antivirus or a rclone still closing can hold either for a moment, right after an
        // update above all. That is no reason to lose the sign-in.
        for wait in [0, 200, 500, 1000, 2000] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            match stored_password(&key, &config) {
                Stored::Password(password) => return Ok(password),
                Stored::Nothing => break,
                Stored::Unreadable | Stored::Broken => {}
            }
        }
        match stored_password(&key, &config) {
            Stored::Password(password) => return Ok(password),
            Stored::Unreadable => return Err("config not readable"),
            Stored::Broken => tracing::warn!("cloud: the sign-ins did not open, starting over"),
            Stored::Nothing => {}
        }
        if config.exists() {
            std::fs::rename(&config, config.with_extension("lost"))
                .map_err(|_| "config not readable")?;
        }
        let password = token(32);
        let sealed = vault::seal(&password).ok_or("could not seal the key")?;
        write_private(&key, sealed.as_bytes()).map_err(|_| "could not store the key")?;
        let mut child = self
            .command(binary)
            .args(["config", "encryption", "set"])
            .arg(format!("--config={}", config.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| "spawn failed")?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(format!("{password}\n{password}\n").as_bytes()).await;
        }
        let _ = tokio::time::timeout(Duration::from_secs(20), child.wait()).await;
        // Never carry on with tokens about to land in a plain file.
        let encrypted = std::fs::read_to_string(&config).is_ok_and(|s| s.contains(ENCRYPTED));
        encrypted.then_some(password).ok_or("config not encrypted")
    }

    async fn quit_leftover(&self) {
        let file = self.inner.dir.join("daemon.json");
        let Some(v) =
            std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            return;
        };
        let _ = std::fs::remove_file(&file);
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        let Some(port) = v.get("port").and_then(Value::as_u64) else { return };
        let old = Rc { port: port as u16, user: text("user"), pass: text("pass") };
        let quit = old.call("core/quit", json!({}));
        let _ = tokio::time::timeout(Duration::from_secs(2), quit).await;
    }

    fn stop_when_idle(&self) {
        let me = self.clone();
        let turn = me.inner.turn.load(Ordering::SeqCst);
        // Leases can be dropped as the app shuts its runtime down, with nothing left to spawn on.
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(IDLE_STOP).await;
            let mut running = me.inner.running.lock().await;
            if me.inner.uses.load(Ordering::SeqCst) == 0
                && me.inner.turn.load(Ordering::SeqCst) == turn
            {
                me.stop(&mut running).await;
            }
        });
    }

    async fn stop(&self, running: &mut Option<Running>) {
        let Some(mut r) = running.take() else { return };
        let _ = r.rc.call("core/quit", json!({})).await;
        if tokio::time::timeout(Duration::from_secs(3), r.child.wait()).await.is_err() {
            let _ = r.child.kill().await;
        }
        let _ = std::fs::remove_file(self.inner.dir.join("daemon.json"));
        tracing::info!("cloud: rclone stopped");
    }

    /// The app is closing: nothing may outlive it.
    pub async fn shutdown(&self) {
        let mut running = self.inner.running.lock().await;
        self.stop(&mut running).await;
    }
}

const ENCRYPTED: &str = "RCLONE_ENCRYPT_V0:";

#[derive(Debug, PartialEq)]
enum Stored {
    Password(String),
    /// Nobody has signed in yet.
    Nothing,
    /// They are there, and can't be read now.
    Unreadable,
    /// Read, and not a pair that opens.
    Broken,
}

fn stored_password(key: &Path, config: &Path) -> Stored {
    // rclone moves the config aside while it writes a new one: stopped right there, it is only
    // under that name.
    let aside = config.with_extension("conf.old");
    if !config.exists() && aside.exists() {
        let _ = std::fs::rename(&aside, config);
    }
    match (std::fs::read_to_string(key), std::fs::read_to_string(config)) {
        (Ok(sealed), Ok(text)) if text.contains(ENCRYPTED) => {
            vault::open(&sealed).map_or(Stored::Broken, Stored::Password)
        }
        (Ok(_), Ok(_)) => Stored::Broken,
        (Err(e), _) | (_, Err(e)) => match e.kind() {
            std::io::ErrorKind::NotFound => Stored::Nothing,
            std::io::ErrorKind::InvalidData => Stored::Broken,
            _ => Stored::Unreadable,
        },
    }
}

fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// Written whole before it gets its name, so a half-written program is never found there.
fn extract(zip: &[u8], target: &Path) -> std::io::Result<()> {
    let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip))?;
    let entry = (0..zip.len())
        .find(|&i| {
            zip.by_index(i).is_ok_and(|f| f.is_file() && f.name().rsplit('/').next() == Some(&name))
        })
        .ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(target.parent().ok_or(std::io::ErrorKind::NotFound)?)?;
    let part = target.with_extension("part");
    std::io::copy(&mut zip.by_index(entry)?, &mut std::fs::File::create(&part)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&part, target)
}

/// A file only this user can read. Windows' app-data folder already is.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(bytes)
}

/// The config password at rest: sealed for this Windows account, so the file is no use copied.
/// Elsewhere the file's own permissions are the lock.
mod vault {
    #[cfg(not(windows))]
    pub fn seal(plain: &str) -> Option<String> {
        Some(plain.to_owned())
    }

    #[cfg(not(windows))]
    pub fn open(stored: &str) -> Option<String> {
        Some(stored.trim().to_owned()).filter(|s| !s.is_empty())
    }

    #[cfg(windows)]
    pub fn seal(plain: &str) -> Option<String> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        dpapi(plain.as_bytes(), true).map(|b| STANDARD.encode(b))
    }

    #[cfg(windows)]
    pub fn open(stored: &str) -> Option<String> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        String::from_utf8(dpapi(&STANDARD.decode(stored.trim()).ok()?, false)?).ok()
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

    #[test]
    fn every_call_is_read_only() {
        for m in ALLOWED {
            assert!(!m.starts_with("operations/") || m == "operations/list", "{m}");
            assert!(!m.starts_with("sync/") && !m.starts_with("options/") && m != "core/command");
        }
    }

    #[test]
    fn a_path_is_encoded_piece_by_piece() {
        let s = Serve { port: 5, root: String::new(), user: "u".into(), pass: "p".into() };
        assert_eq!(s.url("Música/a #1?.mp3"), "http://127.0.0.1:5/M%C3%BAsica/a%20%231%3F.mp3");
    }

    #[test]
    fn a_sign_in_that_cannot_be_read_now_is_not_taken_for_none() {
        let dir = std::env::temp_dir().join(format!("aura-rclone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (key, config) = (dir.join("key"), dir.join("rclone.conf"));
        assert_eq!(stored_password(&key, &config), Stored::Nothing);

        write_private(&key, vault::seal("secret-1").unwrap().as_bytes()).unwrap();
        let old = dir.join("rclone.conf.old");
        std::fs::write(&old, format!("{ENCRYPTED}\nabc")).unwrap();
        // rclone was stopped between putting the old one aside and naming the new one.
        assert_eq!(stored_password(&key, &config), Stored::Password("secret-1".into()));
        assert!(config.exists());

        // A folder in its place reads as an error that is not "missing", as a locked file does.
        std::fs::remove_file(&config).unwrap();
        std::fs::create_dir(&config).unwrap();
        assert_eq!(stored_password(&key, &config), Stored::Unreadable);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_key_opens_back() {
        assert_eq!(vault::open(&vault::seal("secret-1").unwrap()).as_deref(), Some("secret-1"));
    }
}
