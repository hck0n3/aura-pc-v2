//! Guest mode, as on Android (`utils/GuestProfile.kt`): a second, throwaway profile. Whoever uses it
//! listens signed out, with an empty library, and nothing they do reaches the owner's
//! recommendations or account.
//!
//! The profile is chosen once per process, before the database is opened ([`init`]), and switching
//! restarts the app ([`switch`]), so no store ever changes under a running screen. The guest's
//! database, covers, downloads and cloud sign-ins live in their own folder ([`dir`]), deleted on the
//! owner's next start and before a new guest begins. Caches of public data (streams, lyrics models,
//! discographies) stay shared.
//!
//! The guest can also play what the owner has downloaded, from the owner's own files, which they
//! can't delete (`Db::lend_downloads`).
//!
//! The license is the computer's, not the profile's: it is read from the owner's database.
//!
//! The page keeps the theme, but also pins and recents, in localStorage, and both profiles have the
//! same one. So the owner's is set aside when a guest comes in, and [`page_script`] swaps the
//! contents before the page reads any of it.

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
/// There while the guest profile is the one in use.
const MARKER: &str = "guest-mode";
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
/// Clearing out the last guest and preparing the next one never overlap.
static TIDYING: Mutex<()> = Mutex::new(());

type Web = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
struct NextWeb {
    /// The profile these belong to. Written before the switch is final, so an interrupted one is
    /// told apart here.
    guest: bool,
    /// Left in localStorage once applied, so that a reload doesn't apply them again.
    token: String,
    entries: Web,
}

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
        Ok(owner) => {
            tracing::info!("guest: starting in the guest profile");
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

/// Where the profile in use keeps what is its own: the app's data folder, or the guest's inside it.
pub fn dir(data_dir: &Path) -> PathBuf {
    if active() {
        data_dir.join(DIR)
    } else {
        data_dir.to_owned()
    }
}

/// [`dir`] of the running app.
pub fn app_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| dir(&d))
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

/// The settings a guest starts with, out of the owner's.
fn guest_settings(owner: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    let kept = |k: &str| {
        THIS_COMPUTER.contains(&k) || (backup::is_preference(k) && !PERSONAL.contains(&k))
    };
    let mut out: Vec<_> = owner.into_iter().filter(|(k, _)| kept(k)).collect();
    // The guest's likes don't fill the disk. Theirs to turn on, for as long as they stay.
    out.retain(|(k, _)| k != crate::downloads::ON_LIKE_SETTING);
    out.push((crate::downloads::ON_LIKE_SETTING.into(), "false".into()));
    out
}

fn guest_web(owner: &Web) -> Web {
    let kept = |k: &str| backup::is_web_preference(k) && !PERSONAL_WEB.contains(&k);
    owner.iter().filter(|(k, _)| kept(k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

fn write_next_web(data_dir: &Path, guest: bool, entries: Web) -> Result<(), String> {
    let token = format!("{:016x}", rand::random::<u64>());
    write_json(&data_dir.join(NEXT_WEB), &NextWeb { guest, token, entries })
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Prepare a fresh guest. The marker goes last: until it is there, the next start is the owner's.
fn enter(data_dir: &Path, owner: &Db, web: &Web) -> Result<(), String> {
    let _turn = TIDYING.lock().unwrap();
    let guest_dir = data_dir.join(DIR);
    remove(data_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&guest_dir).map_err(|e| e.to_string())?;
    let db = Db::open(&guest_dir.join(DB_FILE)).map_err(|e| e.to_string())?;
    for (key, value) in guest_settings(owner.all_settings()) {
        db.set_setting(&key, &value);
    }
    owner.lend_downloads(&db).map_err(|e| e.to_string())?;
    // The picked app icon is part of how the app looks.
    let _ = std::fs::copy(data_dir.join("app-icon.png"), guest_dir.join("app-icon.png"));
    write_json(&data_dir.join(OWNER_WEB), web)?;
    write_next_web(data_dir, true, guest_web(web))?;
    std::fs::write(data_dir.join(MARKER), b"").map_err(|e| e.to_string())
}

/// Back to the owner's profile from the next start on. The guest's files are open until then, so
/// that start is what deletes them.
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
    let next = read_json::<NextWeb>(&data_dir.join(NEXT_WEB)).filter(|n| n.guest == guest);
    if let Some(next) = next {
        let next = serde_json::to_string(&next).unwrap_or_default();
        script.push_str(&format!(
            "try{{const n={next},k='aura:profile';\
             if(localStorage.getItem(k)!==n.token){{localStorage.clear();\
             for(const e in n.entries)localStorage.setItem(e,n.entries[e]);\
             localStorage.setItem(k,n.token);}}}}catch{{}}"
        ));
    }
    script
}

/// Enter the guest profile, or leave it, and start the app again in the other one. `web` is all of
/// the page's localStorage.
#[tauri::command]
pub async fn switch_guest_mode(
    state: tauri::State<'_, Arc<AppState>>,
    guest: bool,
    web: Web,
) -> Result<(), String> {
    if guest == active() {
        return Ok(());
    }
    let state = state.inner().clone();
    let data_dir = state.app.path().app_data_dir().map_err(|e| e.to_string())?;
    let _ = state.player.pause();
    let owner = state.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if guest {
            enter(&data_dir, &owner.db, &web)
        } else {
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
        enter(&dir, &owner, &page).unwrap();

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
        enter(&dir, &owner, &page).unwrap();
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
    fn what_is_personal_is_named_as_the_backup_names_it() {
        assert!(PERSONAL.iter().all(|k| backup::is_preference(k)), "a renamed setting");
        assert!(PERSONAL_WEB.iter().all(|k| backup::is_web_preference(k)), "a renamed page key");
    }
}
