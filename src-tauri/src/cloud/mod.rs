//! Your music in OneDrive and Dropbox, played from there without downloading it.
//!
//! A cloud song is a local song whose file is elsewhere: its video id is `LOCAL:aura-cloud://…`, so
//! everything that already works for a file on disk (queue, playlists, shuffle, albums, lyrics,
//! what is never sent to YouTube) works for it untouched. Only two things differ: where its row
//! comes from ([`index`]) and where its bytes do ([`open`]).
//!
//! The id is the one Aura for Android gives the same file: the cloud and a digest of the path, so a
//! path never reaches a log or another service.
//!
//! Aura only ever reads. What it may ask of a cloud is the list in [`rclone`].

pub mod flow;
pub mod index;
pub mod login;
pub mod offline;
pub mod rclone;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::db::{now_secs, Db};
use crate::state::AppState;
use index::{Plan, Progress};
use rclone::{Lease, Rclone};

/// What a cloud file's "path" starts with, where a file on disk has its real one.
pub const SCHEME: &str = "aura-cloud://";
const ACCOUNTS: &str = "cloud_accounts";
const INDEXED_AT: &str = "cloud_indexed_at";
/// The folder of the songs already heard.
pub const HEARD: &str = "cloud-cache";
const DAY: i64 = 86_400;
/// Less than rclone stays up with nothing to do.
const STAYS_WARM: Duration = Duration::from_secs(5 * 60);
/// Before the first look after launch, and between tries while songs are left to read.
const FIRST_LOOK: Duration = Duration::from_secs(5);
const LOOK_AGAIN: Duration = Duration::from_secs(60);
const LOOK_RARELY: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_BROWSE: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Onedrive,
    Dropbox,
}

impl Provider {
    const ALL: [Provider; 2] = [Provider::Onedrive, Provider::Dropbox];

    pub fn remote(self) -> &'static str {
        match self {
            Provider::Onedrive => "aura-onedrive",
            Provider::Dropbox => "aura-dropbox",
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Provider::Onedrive => "onedrive",
            Provider::Dropbox => "dropbox",
        }
    }
}

/// One connected cloud. `folders` holds the ones the user chose; "" is all of it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Account {
    pub folders: Vec<String>,
    /// The provider stopped taking the sign-in.
    pub reconnect: bool,
}

/// By remote.
pub type Accounts = BTreeMap<String, Account>;

pub fn accounts(db: &Db) -> Accounts {
    db.get_setting(ACCOUNTS).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_accounts(db: &Db, a: &Accounts) {
    db.set_setting(ACCOUNTS, &serde_json::to_string(a).unwrap_or_else(|_| "{}".into()));
}

fn mark(db: &Db, remote: &str, reconnect: bool) {
    let mut a = accounts(db);
    if let Some(account) = a.get_mut(remote).filter(|a| a.reconnect != reconnect) {
        account.reconnect = reconnect;
        save_accounts(db, &a);
    }
}

pub fn song_id(remote: &str, path: &str) -> String {
    let digest = Sha256::digest(format!("{remote}\0{path}"));
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{SCHEME}{remote}/{hex}")
}

struct Cloud {
    app: AppHandle,
    rclone: Rclone,
    /// The songs already heard, to play again with nothing to wait for.
    heard: std::path::PathBuf,
    /// The sign-in under way: which cloud, and what it is doing.
    login: Mutex<Option<(Provider, &'static str, u8)>>,
    cancelled: AtomicBool,
    indexing: Mutex<Option<Progress>>,
    /// Asked again while a run was going: the folders may have changed under it.
    again: AtomicBool,
}

static CLOUD: OnceLock<Cloud> = OnceLock::new();

/// Once, from setup.
pub fn init(app: &AppHandle) {
    let Some(dir) = crate::guest::app_dir(app) else { return };
    let heard = dir.join(HEARD);
    let old = heard.clone();
    std::thread::spawn(move || flow::tidy(&old));
    let _ = CLOUD.set(Cloud {
        app: app.clone(),
        rclone: Rclone::new(dir.join("cloud")),
        heard,
        login: Mutex::default(),
        cancelled: AtomicBool::new(false),
        indexing: Mutex::default(),
        again: AtomicBool::new(false),
    });
}

fn cloud() -> Result<&'static Cloud, String> {
    CLOUD.get().ok_or_else(|| "other".into())
}

/// The app is closing. Bounded: a daemon that won't answer is killed, not waited for.
pub fn shutdown() {
    if let Some(c) = CLOUD.get() {
        tauri::async_runtime::block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(5), c.rclone.shutdown()).await;
        });
    }
}

// --- what the page shows -------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    provider: Provider,
    connected: bool,
    reconnect: bool,
    folders: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginView {
    provider: Provider,
    /// `component` (downloading rclone, with `percent`), `browser` or `starting`.
    step: &'static str,
    percent: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    accounts: Vec<AccountView>,
    login: Option<LoginView>,
    indexing: Option<Progress>,
    songs: i64,
    /// Songs still known by their file name alone.
    pending: i64,
    indexed_at: Option<i64>,
}

impl Status {
    /// Whether the user had already said where the music is in this cloud.
    pub fn chosen(&self, provider: Provider) -> bool {
        self.accounts.iter().any(|a| a.provider == provider && !a.folders.is_empty())
    }
}

pub fn status(db: &Db) -> Status {
    let a = accounts(db);
    let (songs, pending) = db.count_cloud_tracks();
    let c = CLOUD.get();
    Status {
        accounts: Provider::ALL
            .into_iter()
            .map(|provider| {
                let account = a.get(provider.remote());
                AccountView {
                    provider,
                    connected: account.is_some(),
                    reconnect: account.is_some_and(|a| a.reconnect),
                    folders: account.map(|a| a.folders.clone()).unwrap_or_default(),
                }
            })
            .collect(),
        login: c
            .and_then(|c| *c.login.lock().unwrap())
            .map(|(provider, step, percent)| LoginView { provider, step, percent }),
        indexing: c.and_then(|c| c.indexing.lock().unwrap().clone()),
        songs,
        pending,
        indexed_at: db.get_setting(INDEXED_AT).and_then(|s| s.parse().ok()),
    }
}

impl Cloud {
    fn changed(&self, db: &Db) {
        let _ = self.app.emit("cloud-status", status(db));
    }

    fn login_step(&self, db: &Db, step: Option<(Provider, &'static str, u8)>) {
        *self.login.lock().unwrap() = step;
        self.changed(db);
    }
}

// --- accounts ------------------------------------------------------------------------------------

/// Sign in to a cloud, fetching rclone first if this is the first one.
pub async fn connect(
    db: &Db,
    provider: Provider,
    page: login::ReturnPage,
) -> Result<Status, String> {
    let c = cloud()?;
    {
        let mut login = c.login.lock().unwrap();
        if login.is_some() {
            return Err("busy".into());
        }
        *login = Some((provider, "starting", 0));
    }
    c.cancelled.store(false, Ordering::SeqCst);
    c.changed(db);
    let done = sign_in(c, db, provider, &page).await;
    let outcome = done.err().unwrap_or("ok");
    tracing::info!(provider = provider.kind(), outcome, "cloud: sign-in finished");
    if done.is_ok() {
        let mut a = accounts(db);
        a.entry(provider.remote().into()).or_default().reconnect = false;
        save_accounts(db, &a);
    }
    c.login_step(db, None);
    done.map(|()| status(db)).map_err(str::to_owned)
}

async fn sign_in(
    c: &Cloud,
    db: &Db,
    provider: Provider,
    page: &login::ReturnPage,
) -> Result<(), &'static str> {
    c.rclone.install(|pct| c.login_step(db, Some((provider, "component", pct)))).await?;
    c.login_step(db, Some((provider, "starting", 0)));
    let lease = c.rclone.lease().await.map_err(|_| "other")?;
    c.rclone.forget_serve(provider.remote()).await;
    let done = login::run(
        &lease,
        provider,
        page,
        |url| {
            c.login_step(db, Some((provider, "browser", 0)));
            crate::lastfm::open_browser(url)
        },
        || c.cancelled.load(Ordering::SeqCst),
    )
    .await;
    // The half-made account is gone from rclone, and with it the one it was replacing.
    if done.is_err() {
        mark(db, provider.remote(), true);
    }
    done
}

pub fn cancel() {
    if let Some(c) = CLOUD.get() {
        c.cancelled.store(true, Ordering::SeqCst);
    }
}

/// Forget a cloud: its sign-in and its songs here. Nothing in the cloud is touched.
pub async fn disconnect(db: &Db, provider: Provider) -> Result<Status, String> {
    let c = cloud()?;
    if c.rclone.installed() {
        let lease = c.rclone.lease().await.map_err(|_| "other")?;
        c.rclone.forget_serve(provider.remote()).await;
        lease
            .rc
            .call("config/delete", json!({ "name": provider.remote() }))
            .await
            .map_err(|_| "other")?;
    }
    let mut a = accounts(db);
    a.remove(provider.remote());
    save_accounts(db, &a);
    let ids: Vec<_> = db.cloud_files(provider.remote()).into_iter().map(|f| f.id).collect();
    db.delete_cloud_tracks(&ids);
    flow::trim(&c.heard, 0);
    c.changed(db);
    Ok(status(db))
}

#[derive(Debug, Clone, Serialize)]
pub struct Folder {
    name: String,
    path: String,
}

/// The folders inside one, for choosing where the music is.
pub async fn browse(db: &Db, provider: Provider, path: &str) -> Result<Vec<Folder>, String> {
    let lease = cloud()?.rclone.lease().await.map_err(|_| "other")?;
    let entries = index::list(&lease, provider.remote(), path).await.map_err(|e| {
        let code = login::classify(&e);
        mark(db, provider.remote(), code == "reconnect");
        code.to_owned()
    })?;
    let mut folders: Vec<Folder> = entries
        .into_iter()
        .filter(|e| e.dir)
        .map(|e| Folder { name: e.name, path: e.path })
        .collect();
    folders.sort_by_key(|f| f.name.to_lowercase());
    folders.truncate(MAX_BROWSE);
    Ok(folders)
}

pub fn set_folders(state: &Arc<AppState>, provider: Provider, folders: Vec<String>) -> Status {
    let mut a = accounts(&state.db);
    if let Some(account) = a.get_mut(provider.remote()) {
        account.folders = index::outermost(&folders);
        save_accounts(&state.db, &a);
        // Not walked yet: closing Aura half way through must not pass for done.
        state.db.set_setting(INDEXED_AT, "0");
        sync(state.clone(), Plan::ALL);
    }
    status(&state.db)
}

// --- the library ---------------------------------------------------------------------------------

/// Start a run, or have the one going start over when it ends.
pub fn sync(state: Arc<AppState>, plan: Plan) {
    let Some(c) = CLOUD.get() else { return };
    {
        let mut indexing = c.indexing.lock().unwrap();
        if indexing.is_some() {
            c.again.store(true, Ordering::SeqCst);
            return;
        }
        *indexing = Some(Progress::default());
    }
    c.changed(&state.db);
    tauri::async_runtime::spawn(async move {
        let covers = crate::local::covers_dir(&c.app);
        let mut plan = plan;
        loop {
            let accounts = accounts(&state.db);
            let last = Mutex::new(std::time::Instant::now());
            let (walked, done) = index::run(&state.db, &c.rclone, &accounts, &covers, plan, |p| {
                *c.indexing.lock().unwrap() = Some(p);
                let mut last = last.lock().unwrap();
                if last.elapsed() > Duration::from_millis(300) {
                    *last = std::time::Instant::now();
                    c.changed(&state.db);
                }
            })
            .await;
            let outcome = done.err().unwrap_or("ok");
            let (songs, unread) = state.db.count_cloud_tracks();
            tracing::info!(outcome, walked, songs, unread, "cloud: library read");
            if walked {
                let moved = crate::own_moved::adopt(&state.db, crate::own::Source::Cloud);
                state.own_moved(moved).await;
                state.db.set_setting(INDEXED_AT, &now_secs().to_string());
            }
            if outcome == "reconnect" {
                // Which one is asked of each, cheaply, rather than guessed.
                if let Ok(lease) = c.rclone.lease().await {
                    for remote in accounts.keys() {
                        let root = index::list(&lease, remote, "").await;
                        let dead = root.is_err_and(|e| login::classify(&e) == "reconnect");
                        mark(&state.db, remote, dead);
                    }
                }
            }
            if !c.again.swap(false, Ordering::SeqCst) {
                *c.indexing.lock().unwrap() = None;
                c.changed(&state.db);
                state.own.renew(&state, crate::own::Source::Cloud).await;
                // Also what changed in the cloud since it was kept.
                offline::start(state.clone());
                let _ = c.app.emit("cloud-library", json!({ "outcome": outcome }));
                return;
            }
            plan = Plan::ALL;
        }
    });
}

/// Keep the library up to date with nobody asking: go on with the songs that are left to read,
/// from the one Aura was closed or updated on, and look for new music once a day.
pub fn spawn_auto_sync(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_LOOK).await;
        offline::start(state.clone());
        let mut left = i64::MAX;
        let mut pause = LOOK_AGAIN;
        let mut next = tokio::time::Instant::now();
        loop {
            let now = tokio::time::Instant::now();
            let ready = accounts(&state.db).values().any(|a| !a.folders.is_empty() && !a.reconnect);
            if CLOUD.get().is_some_and(|c| c.indexing.lock().unwrap().is_some()) {
                next = now + pause; // counted from the end of the run
            } else if ready && now >= next {
                let unread = state.db.count_cloud_tracks().1;
                let at = state.db.get_setting(INDEXED_AT).and_then(|s| s.parse::<i64>().ok());
                let walk = at.is_none_or(|at| !(0..DAY).contains(&(now_secs() - at)));
                if unread > 0 || walk {
                    // No nearer than last time: the cloud is out of reach, or refuses those songs.
                    let stuck = unread >= left;
                    pause = if stuck { (pause * 2).min(LOOK_RARELY) } else { LOOK_AGAIN };
                    left = unread;
                    next = now + pause;
                    sync(state.clone(), Plan { walk, limit: usize::MAX });
                } else {
                    (left, pause) = (i64::MAX, LOOK_AGAIN);
                }
            }
            tokio::time::sleep(LOOK_AGAIN / 4).await;
        }
    });
}

// --- playing -------------------------------------------------------------------------------------

/// A cloud file opened for reading. The daemon stays up for as long as this does.
pub struct Opened {
    pub url: String,
    pub authorization: String,
    _lease: Option<Lease>,
}

async fn open_file(remote: &str, path: &str) -> Result<Opened, &'static str> {
    let lease = CLOUD.get().ok_or("other")?.rclone.lease().await.map_err(|_| "other")?;
    let files = lease.files(remote);
    let authorization = files.authorization();
    Ok(Opened { url: files.url(path), authorization, _lease: Some(lease) })
}

/// Where a cloud song is on disk once it has been heard whole.
fn heard(db: &Db, id: &str) -> Option<std::path::PathBuf> {
    let t = db.cloud_track(id)?;
    let digest = crate::local::short_digest(&format!("{id}\0{}", t.fingerprint));
    let ext = t.file.rsplit_once('.').map_or("bin".into(), |(_, ext)| ext.to_lowercase());
    Some(CLOUD.get()?.heard.join(format!("{digest}.{ext}")))
}

/// Get ready what every song waits for: the program, and the sign-in with the cloud. Someone is
/// looking at their songs.
pub fn warm(db: &Db) {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let Some(c) = CLOUD.get().filter(|c| c.rclone.installed()) else { return };
    let remotes: Vec<_> =
        accounts(db).into_iter().filter(|(_, a)| !a.reconnect).map(|(r, _)| r).collect();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if remotes.is_empty() || last.is_some_and(|at| at.elapsed() < STAYS_WARM) {
        return;
    }
    *last = Some(std::time::Instant::now());
    tauri::async_runtime::spawn(async move {
        let Ok(lease) = c.rclone.lease().await else { return };
        for remote in remotes {
            // A name that is not there costs the cloud one look, and no folder to list.
            let files = lease.files(&remote);
            let ask = rclone::direct()
                .head(files.url("aura"))
                .header("authorization", files.authorization())
                .timeout(Duration::from_secs(30));
            let _ = ask.send().await;
        }
    });
}

/// Everything the player needs for a cloud song, once its first bytes are here. The address is one
/// of the audio proxy's, which brings the rest (flow.rs). `Err` is `missing`, `reconnect`,
/// `offline` or `other`.
pub async fn playback_data(
    db: &Db,
    video_id: &str,
    id: &str,
) -> Result<crate::orchestrator::PlaybackData, &'static str> {
    let here = |path: &str| {
        let mut data = crate::local::playback_data(video_id, path).ok()?;
        data.loudness_db = data.loudness_db.or_else(|| db.own_loudness(id));
        Some(data)
    };
    if let Some(data) = offline::file_of(db, id).and_then(|kept| here(&kept)) {
        return Ok(data);
    }
    let (remote, path) = db.cloud_file(id).ok_or("missing")?;
    let out = heard(db, id).ok_or("other")?;
    if flow::is_kept(&out) {
        if let Some(data) = here(&out.to_string_lossy()) {
            return Ok(data);
        }
    }
    index::make_way();
    let began = std::time::Instant::now();
    let (r, p) = (remote.clone(), path.clone());
    let open = Box::new(move || -> futures_util::future::BoxFuture<'static, _> {
        let (r, p) = (r.clone(), p.clone());
        Box::pin(async move { open_file(&r, &p).await })
    });
    let flow = flow::of(&out, open).map_err(|_| "other")?;
    let mut code = match flow.ready().await {
        Ok(_) => {
            tracing::info!(ms = began.elapsed().as_millis() as u64, "cloud: song ready");
            mark(db, &remote, false);
            let url = crate::audioproxy::register_cloud(flow).ok_or("other")?;
            let data = crate::local::playback_of(video_id, url, "cloud");
            return Ok(crate::orchestrator::PlaybackData {
                loudness_db: db.own_loudness(id),
                ..data
            });
        }
        Err(code) => code,
    };
    // The song is forgotten for it, so its folder has to say so too.
    if code == "missing" {
        code = why_not(&remote, &path).await;
    }
    if code == "reconnect" {
        mark(db, &remote, true);
        cloud().map_err(|_| "other")?.changed(db);
    }
    tracing::info!(code, ms = began.elapsed().as_millis() as u64, "cloud: song not playable");
    Err(code)
}

/// Why a file doesn't open: its folder says whether it is gone, and its error whether the account
/// is.
async fn why_not(remote: &str, path: &str) -> &'static str {
    let Some(c) = CLOUD.get() else { return "other" };
    let Ok(lease) = c.rclone.lease().await else { return "other" };
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    match index::list(&lease, remote, dir).await {
        Ok(files) if files.iter().any(|f| f.path == path) => "other",
        Ok(_) => "missing",
        Err(e) if e.said.contains("directory not found") => "missing",
        Err(e) => login::classify(&e),
    }
}

/// The song that is playing is known by its file name alone, or was read before Aura looked at
/// everything it does now: it goes before the others.
pub async fn read_now(state: Arc<AppState>, id: String) {
    let Some(c) = CLOUD.get() else { return };
    let covers = crate::local::covers_dir(&c.app);
    if index::read_song(&state.db, &c.rclone, &id, &covers).await {
        state.own.renew(&state, crate::own::Source::Cloud).await;
        state.own_song_read(&id).await;
    }
}

/// The text file that goes with a song: the same name, and `.lrc`.
pub async fn lyrics_beside(db: &Db, id: &str) -> Option<String> {
    let (remote, path) = db.cloud_file(id)?;
    let stem = path.strip_suffix(&format!(".{}", path.rsplit_once('.')?.1))?;
    let from = open_file(&remote, &format!("{stem}.lrc")).await.ok()?;
    let answer = rclone::direct()
        .get(&from.url)
        .header("authorization", &from.authorization)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()
        .filter(|a| a.content_length().is_some_and(|n| (1..=LYRICS_LIMIT).contains(&n)))?;
    Some(crate::own_lyrics::decoded(&answer.bytes().await.ok()?))
}

const LYRICS_LIMIT: u64 = 512 * 1024;

/// Save a cloud song's own file where the user says.
pub async fn save_copy(db: &Db, id: &str, to: &std::path::Path) -> Result<(), &'static str> {
    let heard = heard(db, id).filter(|f| flow::is_kept(f));
    if let Some(kept) = offline::file_of(db, id).map(Into::into).or(heard) {
        return tokio::fs::copy(kept, to).await.map(|_| ()).map_err(|_| "disk");
    }
    let (remote, file) = db.cloud_file(id).ok_or("missing")?;
    let size = db.cloud_size(id).unwrap_or(0);
    offline::fetch(&remote, &file, size, to, |_| {}).await
}

/// Where rclone lives, for a test that brings its own.
#[cfg(test)]
pub fn test_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("AURA_TEST_RCLONE_DIR").map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The digest Aura for Android computes for the same file (CloudSongIds.of).
    #[test]
    fn an_id_is_stable_and_hides_the_path() {
        let id = song_id("aura-dropbox", "Music/My song.mp3");
        assert_eq!(id, song_id("aura-dropbox", "Music/My song.mp3"));
        assert_ne!(id, song_id("aura-onedrive", "Music/My song.mp3"));
        assert!(id.starts_with("aura-cloud://aura-dropbox/") && !id.contains("song"));
        assert_eq!(id.rsplit('/').next().unwrap().len(), 32);
    }

    fn tone(path: &std::path::Path, tags: &[(&str, &str)]) {
        let mut c = std::process::Command::new("ffmpeg");
        c.args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=3"]);
        for (k, v) in tags {
            c.arg("-metadata").arg(format!("{k}={v}"));
        }
        assert!(c.arg(path).status().unwrap().success());
    }

    /// The real rclone over a folder standing in for the cloud: installed, encrypted config, a
    /// listing, tags read through ranges, a deletion noticed, and nothing left running.
    /// `AURA_TEST_RCLONE_DIR=/some/dir cargo test -p aura-app real_rclone -- --ignored`
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "network, ffmpeg"]
    async fn real_rclone_over_a_folder() {
        let dir = test_dir().expect("AURA_TEST_RCLONE_DIR");
        let music = dir.join("music");
        let _ = std::fs::remove_dir_all(&music);
        std::fs::create_dir_all(music.join("Álbum #1")).unwrap();
        tone(
            &music.join("Álbum #1/uno.mp3"),
            &[("title", "Uno"), ("artist", "Ana"), ("album", "Primero"), ("track", "2/9")],
        );
        tone(&music.join("Álbum #1/dos.flac"), &[("title", "Dos"), ("artist", "Ana")]);
        tone(&music.join("Beto - Tres.ogg"), &[]);
        tone(&music.join("cuatro.m4a"), &[("title", "Cuatro"), ("artist", "Ana")]);
        std::fs::write(music.join("notes.txt"), "x").unwrap();
        std::fs::write(music.join("Álbum #1/cover.jpg"), "jpeg").unwrap();

        let rclone = Rclone::new(dir.join("cloud"));
        rclone.install(|_| {}).await.unwrap();
        let lease = rclone.lease().await.unwrap();
        let remote = "aura-dropbox";
        let make = json!({
            "name": remote, "type": "alias", "parameters": { "remote": music.to_str().unwrap() },
            "opt": { "nonInteractive": true },
        });
        lease.rc.call("config/create", make).await.unwrap();
        let conf = std::fs::read_to_string(dir.join("cloud/rclone.conf")).unwrap();
        assert!(conf.contains("RCLONE_ENCRYPT_V0:") && !conf.contains("alias"));

        let db = Db::open(&dir.join("t.db")).unwrap();
        let account = Account { folders: vec![String::new()], reconnect: false };
        let accounts = Accounts::from([(remote.to_owned(), account)]);
        let covers = dir.join("covers");
        let run = || index::run(&db, &rclone, &accounts, &covers, Plan::ALL, |_| {});
        run().await.1.unwrap();
        let find = |title: &str| {
            db.cloud_tracks(None)
                .into_iter()
                .find(|t| t.title == title)
                .unwrap_or_else(|| panic!("{title} not in {:?}", db.cloud_tracks(None)))
        };
        assert_eq!(db.count_cloud_tracks(), (4, 0));
        let uno = find("Uno");
        assert_eq!((uno.artist.as_str(), uno.album.as_str(), uno.track_no), ("Ana", "Primero", 2));
        assert_eq!(uno.duration_secs, 3);
        assert!(uno.cover.is_some(), "the folder's picture");
        assert_eq!(find("Dos").artist, "Ana");
        assert_eq!(find("Tres").artist, "Beto");
        find("Cuatro");

        std::fs::remove_file(music.join("cuatro.m4a")).unwrap();
        run().await.1.unwrap();
        assert_eq!(db.count_cloud_tracks(), (3, 0));

        // A write is refused by the server itself.
        let serve = rclone.serve(&lease, remote).await.unwrap();
        for files in [&serve, &lease.files(remote)] {
            let put = rclone::direct()
                .put(files.url("new.mp3"))
                .header("authorization", files.authorization())
                .body("x")
                .send()
                .await
                .unwrap();
            assert!(!put.status().is_success());
            assert!(!music.join("new.mp3").exists());
            let get = |name: &str| rclone::direct().get(files.url(name));
            let open = get("Beto - Tres.ogg").send().await.unwrap();
            assert_eq!(open.status(), 401, "nobody else on this machine gets in");
            let part = get("Álbum #1/uno.mp3")
                .header("authorization", files.authorization())
                .header("range", "bytes=0-2");
            let part = part.send().await.unwrap();
            assert_eq!(part.status(), 206);
            assert_eq!(&part.bytes().await.unwrap()[..], b"ID3");
        }

        drop(lease);
        rclone.shutdown().await;
        assert!(rclone::direct().get(serve.url("x")).send().await.is_err(), "still running");
    }

    /// Microsoft and Dropbox take rclone's request as far as their own sign-in page.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "network"]
    async fn real_sign_in_reaches_the_provider() {
        let dir = test_dir().expect("AURA_TEST_RCLONE_DIR").join("signin");
        let rclone = Rclone::new(dir);
        rclone.install(|_| {}).await.unwrap();
        let lease = rclone.lease().await.unwrap();
        let page: login::ReturnPage = serde_json::from_value(json!({
            "doneTitle": "a", "doneBody": "b", "failedTitle": "c", "failedBody": "d"
        }))
        .unwrap();
        for (provider, host) in [
            (Provider::Onedrive, "login.microsoftonline.com"),
            (Provider::Dropbox, "www.dropbox.com"),
        ] {
            let seen = Mutex::new(String::new());
            let done = login::run(
                &lease,
                provider,
                &page,
                |url| {
                    *seen.lock().unwrap() = url.to_owned();
                    Ok(())
                },
                || !seen.lock().unwrap().is_empty(),
            );
            // The page has to be asked for while the sign-in is still waiting on it.
            let look = async {
                loop {
                    let url = seen.lock().unwrap().clone();
                    if !url.is_empty() {
                        let c = reqwest::Client::builder()
                            .no_proxy()
                            .redirect(reqwest::redirect::Policy::none())
                            .build()
                            .unwrap();
                        let r = c.get(url).send().await.unwrap();
                        return r.headers()["location"].to_str().unwrap().to_owned();
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            let (done, to) = tokio::join!(done, look);
            assert_eq!(done, Err("cancelled"));
            assert!(to.starts_with(&format!("https://{host}/")), "{provider:?}");
        }
        rclone.shutdown().await;
    }
}
