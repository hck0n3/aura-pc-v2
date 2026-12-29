//! Guest mode, as on Android (`utils/GuestProfile.kt`): a second, throwaway profile. Whoever uses it
//! listens signed out, with an empty library, and nothing they do reaches the owner's
//! recommendations or account.
//!
//! `data_dir` here is the folder of the account in use (profiles.rs): its library is the owner's.
//!
//! The profile is chosen once per process, before the database is opened ([`init`]), and switching
//! restarts the app ([`switch`]), so no store ever changes under a running screen. The guest's
//! database, covers, downloads and cloud sign-ins live in their own folder ([`dir`]), deleted on the
//! owner's next start and before a new guest begins. Caches of public data (streams, lyrics models,
//! discographies) stay shared.
//!
//! That is the guest without memory. The one with memory ([`MEMORY_DIR`]), asked for on the way in,
//! is kept and goes on where it was left. Neither sees the other.
//!
//! The guest can also play what the owner has downloaded, from the owner's own files, which they
//! can't delete (`Db::lend_downloads`).
//!
//! The license is the computer's, not the profile's: it is read from the owner's database.
//!
//! The page keeps the theme, but also pins and recents, in localStorage, and both profiles have the
//! same one. So the owner's is set aside when a guest comes in, and [`page_script`] swaps the
//! contents before the page reads any of it.
//!
//! How the app is set up is not the guest's to lose: what was changed goes back to the owner
//! ([`carry_back`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::backup;
use crate::db::Db;
use crate::state::AppState;

/// What a command the guest may not use answers. The UI words it.
pub const NOT_FOR_GUESTS: &str = "guest_mode";

const DB_FILE: &str = "aura.sqlite";
const DIR: &str = "guest";
/// [`DIR`] of the guest with memory, which nothing deletes.
const MEMORY_DIR: &str = "guest-memory";
/// There while the guest profile is the one in use.
const MARKER: &str = "guest-mode";
/// What [`MARKER`] says for the guest with memory. It is empty for the other.
const WITH_MEMORY: &str = "memory";
/// The localStorage the guest with memory left, in their folder.
const MEMORY_WEB: &str = "web.json";
/// The owner's localStorage, set aside.
const OWNER_WEB: &str = "guest-owner-web.json";
/// The localStorage the next window starts with.
const NEXT_WEB: &str = "guest-next-web.json";

/// Of what a backup carries, the part that says what the owner listens to. The rest of it is how
/// they like the app to work and sound, which the guest starts with. A setting that isn't in the
/// backup list (accounts, tokens, the queue) never gets here at all.
const PERSONAL: &[&str] = &[
    "blocked_artists",
    "lastfm_config",
    "onboarding_genres",
    "own_auto_lists",
    "pinnedPodcasts",
    "podcastProgress",
    "podcastSpeeds",
    "radar_followed",
];
/// Settings a backup leaves out because they belong to this computer. So does the guest.
const THIS_COMPUTER: &[&str] =
    &["autostart", "download_folder", "mini_position", "proxy", "update_channel"];
const PERSONAL_WEB: &[&str] =
    &["aura:personal", "new_playlist_where", "playlist_sort", "playlist_suggestions_hidden"];

static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The guest in is the one with memory.
static REMEMBERS: AtomicBool = AtomicBool::new(false);
/// Clearing out the last guest and preparing the next one never overlap.
static TIDYING: Mutex<()> = Mutex::new(());

pub type Web = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
struct NextWeb {
    /// The profile these belong to. Written before the switch is final, so an interrupted one is
    /// told apart here.
    guest: bool,
    /// Left in localStorage once applied, so that a reload doesn't apply them again.
    token: String,
    entries: Web,
    /// These keys stay as the page has them, and all it had is set aside under [`SET_ASIDE`]: what
    /// profiles.rs does when it changes the profile with no page open to ask.
    #[serde(default)]
    keep: Vec<String>,
}

/// The localStorage entry with everything the page held before its profile changed by itself.
pub const SET_ASIDE: &str = "aura:set-aside";

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Refuse a command that would touch an account or the owner's data.
pub fn refuse() -> Result<(), String> {
    if active() {
        return Err(NOT_FOR_GUESTS.into());
    }
    Ok(())
}

/// Read which profile to start with. First thing, before any store is opened. In the guest profile
/// it answers the owner's database, for the license.
///
/// One that doesn't open leaves nothing to license the guest with, so the app starts as the owner,
/// whose startup knows what to do with a damaged database.
pub fn init(data_dir: &Path) -> Option<Db> {
    if !data_dir.join(MARKER).exists() {
        let data_dir = data_dir.to_owned();
        std::thread::spawn(move || {
            if let Err(e) = discard(&data_dir) {
                tracing::warn!(error = %e, "guest: the last guest's files are still there");
            }
        });
        return None;
    }
    match Db::open(&data_dir.join(DB_FILE)) {
        // A guest entered before Aura asked for an account.
        Ok(owner) if !signed_in(&owner) => {
            tracing::info!("guest: the owner is not signed in, leaving");
            end_without_owner(data_dir, &owner);
            None
        }
        Ok(owner) => {
            let remembers = remembers(data_dir);
            tracing::info!(remembers, "guest: starting in the guest profile");
            REMEMBERS.store(remembers, Ordering::Relaxed);
            ACTIVE.store(true, Ordering::Relaxed);
            Some(owner)
        }
        Err(e) => {
            tracing::warn!(error = %e, "guest: the owner's database did not open, leaving");
            let _ = leave(data_dir);
            None
        }
    }
}

/// Whether the guest who is in, or about to be, is the one with memory.
fn remembers(data_dir: &Path) -> bool {
    std::fs::read_to_string(data_dir.join(MARKER)).is_ok_and(|m| m == WITH_MEMORY)
}

fn folder(data_dir: &Path, remember: bool) -> PathBuf {
    data_dir.join(if remember { MEMORY_DIR } else { DIR })
}

/// Aura asks for a Google account, and a guest is let in on the owner's.
fn signed_in(owner: &Db) -> bool {
    owner.get_setting("session_cookie").is_some_and(|c| !c.is_empty())
}

/// [`leave`] with no page to ask for its localStorage: the settings in the database still stay.
fn end_without_owner(data_dir: &Path, owner: &Db) {
    let web = read_json::<Web>(&data_dir.join(OWNER_WEB)).unwrap_or_default();
    let kept = Db::open(&folder(data_dir, remembers(data_dir)).join(DB_FILE))
        .map_err(|e| e.to_string())
        .and_then(|guest| carry_back(data_dir, owner, &guest, &web));
    if let Err(e) = kept.and_then(|()| leave(data_dir)) {
        tracing::warn!(error = %e, "guest: could not leave cleanly");
    }
}

/// Where the profile in use keeps what is its own: the app's data folder, or the guest's inside it.
pub fn dir(data_dir: &Path) -> PathBuf {
    if active() {
        folder(data_dir, REMEMBERS.load(Ordering::Relaxed))
    } else {
        data_dir.to_owned()
    }
}

/// [`dir`] of the running app.
pub fn app_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| dir(&crate::profiles::home(&d)))
}

/// The owner's database and localStorage, while a guest is in.
pub fn owner(app: &AppHandle) -> Result<(Db, Web), String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let home = crate::profiles::home(&data_dir);
    let db = Db::open(&home.join(DB_FILE)).map_err(|_| "database")?;
    Ok((db, read_json(&home.join(OWNER_WEB)).unwrap_or_default()))
}

fn discard(data_dir: &Path) -> std::io::Result<()> {
    let _turn = TIDYING.lock().unwrap();
    remove(data_dir)
}

fn remove(data_dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(data_dir.join(DIR)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// How the app works, and nothing about who listens.
pub fn is_guest_setting(key: &str) -> bool {
    THIS_COMPUTER.contains(&key) || (backup::is_preference(key) && !PERSONAL.contains(&key))
}

/// The settings a guest starts with, out of the owner's.
fn guest_settings(owner: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    let mut out: Vec<_> = owner.into_iter().filter(|(k, _)| is_guest_setting(k)).collect();
    // The guest's likes don't fill the disk. Theirs to turn on, for as long as they stay.
    out.retain(|(k, _)| k != crate::downloads::ON_LIKE_SETTING);
    out.push((crate::downloads::ON_LIKE_SETTING.into(), "false".into()));
    out
}

pub fn guest_web(owner: &Web) -> Web {
    let kept = |k: &str| backup::is_web_preference(k) && !PERSONAL_WEB.contains(&k);
    owner.iter().filter(|(k, _)| kept(k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// What `now` changes of `before`: a value set or moved, or none for one put back to its default.
fn changes(before: &Web, now: &Web) -> Vec<(String, Option<String>)> {
    let set = now.iter().filter(|(k, v)| before.get(*k) != Some(*v));
    let unset = before.keys().filter(|k| !now.contains_key(*k));
    set.map(|(k, v)| (k.clone(), Some(v.clone()))).chain(unset.map(|k| (k.clone(), None))).collect()
}

/// Keep how the app was set up as a guest. Whoever turns a switch in Settings expects it to stay
/// turned: dropped with the rest of the guest, it looked as if an update had reset the app. Only
/// what a guest starts with counts, so nothing of what was heard gets through. The owner's side has
/// not moved since the guest came in, so it still says what the guest was given.
fn carry_back(data_dir: &Path, owner: &Db, guest: &Db, web: &Web) -> Result<(), String> {
    let given: Web = guest_settings(owner.all_settings()).into_iter().collect();
    let now: Web = guest.all_settings().into_iter().filter(|(k, _)| is_guest_setting(k)).collect();
    for (key, value) in changes(&given, &now) {
        match value {
            Some(value) => owner.set_setting(&key, &value),
            None => owner.delete_setting(&key),
        }
    }
    let icon = folder(data_dir, remembers(data_dir)).join("app-icon.png");
    if icon.exists() {
        let _ = std::fs::copy(icon, data_dir.join("app-icon.png"));
    }
    let Some(mut page) = read_json::<Web>(&data_dir.join(OWNER_WEB)) else { return Ok(()) };
    for (key, value) in changes(&guest_web(&page), &guest_web(web)) {
        match value {
            Some(value) => page.insert(key, value),
            None => page.remove(&key),
        };
    }
    write_json(&data_dir.join(OWNER_WEB), &page)
}

/// The page of the owner's profile starts with `entries`. `None`: with how the app was set up, and
/// what it held is set aside.
pub fn write_owner_web(data_dir: &Path, entries: Option<Web>) -> Result<(), String> {
    let keep = match entries {
        Some(_) => Vec::new(),
        None => backup::web_preferences()
            .filter(|k| !PERSONAL_WEB.contains(k))
            .map(str::to_owned)
            .collect(),
    };
    write_next(data_dir, false, entries.unwrap_or_default(), keep)
}

fn write_next_web(data_dir: &Path, guest: bool, entries: Web) -> Result<(), String> {
    write_next(data_dir, guest, entries, Vec::new())
}

fn write_next(data_dir: &Path, guest: bool, entries: Web, keep: Vec<String>) -> Result<(), String> {
    let token = format!("{:016x}", rand::random::<u64>());
    write_json(&data_dir.join(NEXT_WEB), &NextWeb { guest, token, entries, keep })
}

pub fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Prepare a fresh guest, or the one with memory as they left it, with the app set up as the owner
/// has it now. The marker goes last: until it is there, the next start is the owner's.
fn enter(data_dir: &Path, owner: &Db, web: &Web, remember: bool) -> Result<(), String> {
    let _turn = TIDYING.lock().unwrap();
    let guest_dir = folder(data_dir, remember);
    remove(data_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&guest_dir).map_err(|e| e.to_string())?;
    let (db, _) = Db::open_or_quarantine(&guest_dir.join(DB_FILE)).map_err(|e| e.to_string())?;
    for (key, _) in db.all_settings().iter().filter(|(k, _)| is_guest_setting(k)) {
        db.delete_setting(key);
    }
    for (key, value) in guest_settings(owner.all_settings()) {
        db.set_setting(&key, &value);
    }
    // An update the owner has seen since is not news to a guest who comes back.
    if let Some(seen) = owner.get_setting("seen_version").filter(|_| remember) {
        db.set_setting("seen_version", &seen);
    }
    owner.lend_downloads(&db).map_err(|e| e.to_string())?;
    // The picked app icon is part of how the app looks.
    let _ = std::fs::remove_file(guest_dir.join("app-icon.png"));
    let _ = std::fs::copy(data_dir.join("app-icon.png"), guest_dir.join("app-icon.png"));
    write_json(&data_dir.join(OWNER_WEB), web)?;
    let mut page = read_json::<Web>(&guest_dir.join(MEMORY_WEB)).unwrap_or_default();
    for key in guest_web(&page).keys() {
        page.remove(key);
    }
    page.extend(guest_web(web));
    write_next_web(data_dir, true, page)?;
    let marker = if remember { WITH_MEMORY } else { "" };
    std::fs::write(data_dir.join(MARKER), marker).map_err(|e| e.to_string())
}

/// What the page of the guest with memory holds, for when they come back.
fn keep_page(data_dir: &Path, web: &Web) -> Result<(), String> {
    if !remembers(data_dir) {
        return Ok(());
    }
    write_json(&folder(data_dir, true).join(MEMORY_WEB), web)
}

/// Back to the owner's profile from the next start on. The guest's files are open until then, so
/// that start is what deletes them, unless this guest is the one with memory.
fn leave(data_dir: &Path) -> Result<(), String> {
    if let Some(web) = read_json::<Web>(&data_dir.join(OWNER_WEB)) {
        write_next_web(data_dir, false, web)?;
    }
    std::fs::remove_file(data_dir.join(MARKER)).map_err(|e| e.to_string())
}

/// What the main window runs before its page: tells it which profile this is, and gives it that
/// profile's localStorage when it has just changed.
pub fn page_script(data_dir: &Path) -> String {
    let guest = active();
    let mut script = format!("window.__auraGuest={guest};");
    if guest && REMEMBERS.load(Ordering::Relaxed) {
        script.push_str("window.__auraGuestMemory=true;");
    }
    let next = read_json::<NextWeb>(&data_dir.join(NEXT_WEB)).filter(|n| n.guest == guest);
    if let Some(next) = next {
        let next = serde_json::to_string(&next).unwrap_or_default();
        script.push_str(&format!(
            "try{{const n={next},k='aura:profile';\
             if(localStorage.getItem(k)!==n.token){{const o={{...localStorage}};localStorage.clear();\
             for(const e of n.keep)if(e in o)localStorage.setItem(e,o[e]);\
             if(n.keep.length)localStorage.setItem('{SET_ASIDE}',JSON.stringify(o));\
             for(const e in n.entries)localStorage.setItem(e,n.entries[e]);\
             localStorage.setItem(k,n.token);}}}}catch{{}}"
        ));
    }
    script
}

/// Enter the guest profile, or leave it, and start the app again in the other one. `web` is all of
/// the page's localStorage. `remember`: enter as the guest with memory.
#[tauri::command]
pub async fn switch_guest_mode(
    state: tauri::State<'_, Arc<AppState>>,
    guest: bool,
    remember: bool,
    web: Web,
) -> Result<(), String> {
    if guest == active() {
        return Ok(());
    }
    let state = state.inner().clone();
    if guest && !signed_in(&state.db) {
        return Err("Sign in with Google first.".into());
    }
    let data_dir = state.app.path().app_data_dir().map_err(|e| e.to_string())?;
    let data_dir = crate::profiles::home(&data_dir);
    let _ = state.player.pause();
    let profile = state.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if guest {
            enter(&data_dir, &profile.db, &web, remember)
        } else {
            // Not worth staying a guest for: the settings are kept if they can be.
            let kept = Db::open(&data_dir.join(DB_FILE))
                .map_err(|e| e.to_string())
                .and_then(|owner| carry_back(&data_dir, &owner, &profile.db, &web));
            if let Err(e) = kept {
                tracing::warn!(error = %e, "guest: the settings changed as a guest are lost");
            }
            if let Err(e) = keep_page(&data_dir, &web) {
                tracing::warn!(error = %e, "guest: the page is not remembered");
            }
            leave(&data_dir)
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    tracing::info!(guest, "guest: switching profile");
    // Not `restart`: see the tray's own.
    state.app.request_restart();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aura-guest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn web(entries: &[(&str, &str)]) -> Web {
        entries.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn a_guest_starts_with_the_preferences_and_nothing_else() {
        let dir = data_dir("fresh");
        let owner = Db::open(&dir.join(DB_FILE)).unwrap();
        for (k, v) in [
            ("quality", "HIGH"),
            ("proxy", "http://localhost:1"),
            ("download_on_like", "true"),
            ("session_cookie", "SAPISID=x"),
            ("visitor_data", "v"),
            ("license_key", "KEY"),
            ("lastfm_session_key", "s"),
            ("listenbrainz_token", "t"),
            ("device_sync_code", "ABC"),
            ("cloud_accounts", "{}"),
            ("queue_json", "[]"),
            ("backup_auto", "true"),
            ("blocked_artists", "[]"),
            ("podcastProgress", "{}"),
            ("spotify_source:LOCALPLAYLIST:1", "{}"),
        ] {
            owner.set_setting(k, v);
        }
        let page = web(&[("primary-theme", "aura"), ("aura:personal", "{}"), ("foryou", "[]")]);
        // Something a previous guest left behind.
        std::fs::create_dir_all(dir.join(DIR).join("offline")).unwrap();
        enter(&dir, &owner, &page, false).unwrap();

        assert!(!dir.join(DIR).join("offline").exists());
        let guest = Db::open(&dir.join(DIR).join(DB_FILE)).unwrap();
        let mut settings: Vec<_> = guest.all_settings().into_iter().collect();
        settings.sort();
        let expected =
            [("download_on_like", "false"), ("proxy", "http://localhost:1"), ("quality", "HIGH")];
        assert_eq!(settings, expected.map(|(k, v)| (k.to_owned(), v.to_owned())));
        assert_eq!(owner.get_setting("session_cookie").as_deref(), Some("SAPISID=x"));

        let next: NextWeb = read_json(&dir.join(NEXT_WEB)).unwrap();
        assert!(next.guest);
        assert_eq!(next.entries, web(&[("primary-theme", "aura")]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn leaving_gives_the_owner_everything_back() {
        let dir = data_dir("back");
        let owner = Db::open(&dir.join(DB_FILE)).unwrap();
        let page = web(&[("aura:personal", "{\"pins\":[1]}"), ("foryou", "[]")]);
        enter(&dir, &owner, &page, false).unwrap();
        assert!(dir.join(MARKER).exists());
        // Interrupted or not, the owner never gets the guest's page.
        assert_eq!(page_script(&dir), "window.__auraGuest=false;");

        leave(&dir).unwrap();
        assert!(!dir.join(MARKER).exists());
        let next: NextWeb = read_json(&dir.join(NEXT_WEB)).unwrap();
        assert!(!next.guest);
        assert_eq!(next.entries, page);
        assert!(page_script(&dir).contains("aura:personal"));
        discard(&dir).unwrap();
        assert!(!dir.join(DIR).exists());
        discard(&dir).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_next_guest_finds_nothing_of_the_last() {
        let dir = data_dir("again");
        let owner = Db::open(&dir.join(DB_FILE)).unwrap();
        owner.record_listen("own", "{}", 100, 60);
        let page = web(&[("primary-theme", "aura"), ("home_hero", "{owner}")]);
        enter(&dir, &owner, &page, false).unwrap();
        {
            let guest = Db::open(&dir.join(DIR).join(DB_FILE)).unwrap();
            assert!(guest.recent_listens(10).is_empty(), "the owner's plays");
            guest.record_listen("heard", "{}", 200, 60);
            guest.set_setting("visitor_data", "guest");
            let guest_page = web(&[("primary-theme", "aura"), ("home_hero", "{guest}")]);
            carry_back(&dir, &owner, &guest, &guest_page).unwrap();
        }
        leave(&dir).unwrap();
        assert_eq!(owner.recent_listens(10).len(), 1, "the owner's stay theirs");

        // With no owner's start in between, whose clean-up would hide what `enter` leaves.
        enter(&dir, &owner, &page, false).unwrap();
        let guest = Db::open(&dir.join(DIR).join(DB_FILE)).unwrap();
        assert!(guest.recent_listens(10).is_empty());
        assert_eq!(guest.get_setting("visitor_data"), None);
        let next: NextWeb = read_json(&dir.join(NEXT_WEB)).unwrap();
        assert_eq!(next.entries, web(&[("primary-theme", "aura")]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_guest_with_memory_goes_on_where_they_were() {
        let dir = data_dir("memory");
        let owner = Db::open(&dir.join(DB_FILE)).unwrap();
        owner.record_listen("own", "{}", 100, 60);
        owner.set_setting("quality", "HIGH");
        owner.set_setting("crossfade", "true");
        owner.set_setting("session_cookie", "SAPISID=x");
        let page = web(&[("primary-theme", "aura"), ("home_hero", "{owner}")]);
        let memory = dir.join(MEMORY_DIR).join(DB_FILE);
        enter(&dir, &owner, &page, true).unwrap();
        assert!(remembers(&dir));
        {
            let guest = Db::open(&memory).unwrap();
            assert!(guest.recent_listens(10).is_empty(), "the owner's plays");
            assert_eq!(guest.get_setting("session_cookie"), None);
            guest.record_listen("heard", "{}", 200, 60);
            guest.set_setting("visitor_data", "guest");
            guest.set_setting("quality", "LOW");
            let left = web(&[("primary-theme", "nord"), ("home_hero", "{guest}")]);
            carry_back(&dir, &owner, &guest, &left).unwrap();
            keep_page(&dir, &left).unwrap();
        }
        assert_eq!(owner.get_setting("quality").as_deref(), Some("LOW"));
        leave(&dir).unwrap();
        discard(&dir).unwrap();
        // The owner changes how the app is set up, and a guest without memory comes and goes.
        owner.set_setting("quality", "MAX");
        owner.delete_setting("crossfade");
        owner.set_setting("seen_version", "9.9.9");
        enter(&dir, &owner, &page, false).unwrap();
        assert!(!remembers(&dir));
        let other = Db::open(&dir.join(DIR).join(DB_FILE)).unwrap();
        assert!(other.recent_listens(10).is_empty(), "the other guest's plays");
        drop(other);
        keep_page(&dir, &web(&[("home_hero", "{other}")])).unwrap();
        leave(&dir).unwrap();
        discard(&dir).unwrap();

        enter(&dir, &owner, &page, true).unwrap();
        let guest = Db::open(&memory).unwrap();
        assert_eq!(guest.recent_listens(10).len(), 1);
        assert_eq!(guest.get_setting("visitor_data").as_deref(), Some("guest"));
        assert_eq!(guest.get_setting("quality").as_deref(), Some("MAX"));
        assert_eq!(guest.get_setting("crossfade"), None);
        assert_eq!(guest.get_setting("seen_version").as_deref(), Some("9.9.9"));
        let next: NextWeb = read_json(&dir.join(NEXT_WEB)).unwrap();
        assert_eq!(next.entries, web(&[("primary-theme", "aura"), ("home_hero", "{guest}")]));
        assert_eq!(owner.recent_listens(10).len(), 1, "the owner's stay theirs");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn what_a_guest_sets_up_stays() {
        let dir = data_dir("carry");
        let owner = Db::open(&dir.join(DB_FILE)).unwrap();
        for (k, v) in [
            ("quality", "HIGH"),
            ("crossfade", "true"),
            ("download_on_like", "true"),
            ("session_cookie", "SAPISID=x"),
            ("blocked_artists", "[1]"),
        ] {
            owner.set_setting(k, v);
        }
        let page = web(&[("primary-theme", "aura"), ("zoom", "1"), ("aura:personal", "{1}")]);
        enter(&dir, &owner, &page, false).unwrap();

        let guest = Db::open(&dir.join(DIR).join(DB_FILE)).unwrap();
        guest.set_setting("prevent_duplicates", "true");
        guest.set_setting("quality", "LOW");
        guest.delete_setting("crossfade");
        guest.set_setting("blocked_artists", "[2]");
        guest.set_setting("queue_json", "[]");
        guest.set_setting("visitor_data", "guest");
        let guest_page =
            web(&[("primary-theme", "nord"), ("aura:personal", "{2}"), ("foryou", "[]")]);
        carry_back(&dir, &owner, &guest, &guest_page).unwrap();
        leave(&dir).unwrap();

        let mut settings = owner.all_settings();
        settings.sort();
        let expected = [
            ("blocked_artists", "[1]"),
            // Off for every guest: untouched, it stays as the owner had it.
            ("download_on_like", "true"),
            ("prevent_duplicates", "true"),
            ("quality", "LOW"),
            ("session_cookie", "SAPISID=x"),
        ];
        assert_eq!(settings, expected.map(|(k, v)| (k.to_owned(), v.to_owned())));
        let next: NextWeb = read_json(&dir.join(NEXT_WEB)).unwrap();
        assert_eq!(next.entries, web(&[("primary-theme", "nord"), ("aura:personal", "{1}")]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_guest_needs_a_signed_in_owner() {
        let dir = data_dir("owner");
        let owner = Db::open(&dir.join(DB_FILE)).unwrap();
        owner.set_setting("quality", "HIGH");
        let page = web(&[("primary-theme", "aura"), ("aura:personal", "{1}")]);
        enter(&dir, &owner, &page, false).unwrap();
        Db::open(&dir.join(DIR).join(DB_FILE)).unwrap().set_setting("quality", "LOW");

        assert!(!signed_in(&owner));
        assert!(init(&dir).is_none());
        assert!(!active());
        assert!(!dir.join(MARKER).exists());
        assert_eq!(owner.get_setting("quality").as_deref(), Some("LOW"));
        let next: NextWeb = read_json(&dir.join(NEXT_WEB)).unwrap();
        assert_eq!(next.entries, page);

        owner.set_setting("session_cookie", "SAPISID=x");
        assert!(signed_in(&owner));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn what_is_personal_is_named_as_the_backup_names_it() {
        assert!(PERSONAL.iter().all(|k| backup::is_preference(k)), "a renamed setting");
        assert!(PERSONAL_WEB.iter().all(|k| backup::is_web_preference(k)), "a renamed page key");
    }
}
