//! One library per Google account. What someone listens to, their playlists, likes, taste, clouds and
//! paired devices belong to the account they signed in with, so signing in with another one opens
//! another profile instead of showing it all to somebody else.
//!
//! The first account keeps the app's data folder as it always was. Every other one has a folder of
//! its own in `accounts/`, with the same files. Which one is in use is read once per process, before
//! the database is opened ([`init`]), and going to another starts the app again ([`open`]), as guest
//! mode does. Guest mode lives inside the folder in use (guest.rs).
//!
//! Nothing is ever deleted here: signing back in with an account finds its library as it was.
//!
//! The license is the computer's: it stays in the first account's database.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::db::{account_key, Db, StoredAccount};
use crate::guest::{self, Web};

const DB_FILE: &str = "aura.sqlite";
const DIR: &str = "accounts";
const INDEX: &str = "profiles.json";
/// The localStorage of a profile that is not in use.
const WEB: &str = "account-web.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Profile {
    /// Its folder in `accounts/`; empty for the first one, which is the app's data folder.
    dir: String,
    /// Every name its Google account is known by ([`names`]). Empty until somebody signs in.
    names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Index {
    active: String,
    profiles: Vec<Profile>,
}

impl Default for Index {
    fn default() -> Self {
        Self { active: String::new(), profiles: vec![Profile::default()] }
    }
}

/// Where an account's library is.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    Here,
    /// In this other folder of `accounts/` (empty: the app's data folder).
    There(String),
    /// Nowhere yet.
    Nowhere,
}

/// A sign-in on its way to the profile it belongs to.
pub struct Move {
    pub account: StoredAccount,
    pub names: Vec<String>,
    /// The device sync settings a phone sent along with the account.
    pub settings: Vec<(String, String)>,
}

static HOME: OnceLock<PathBuf> = OnceLock::new();
static INDEX_LOCK: Mutex<()> = Mutex::new(());

/// The names an account can be recognised by. One in common is the same account: Google mints a new
/// session id on every sign-in, and leaves the email or the handle out of some answers.
pub fn names(cookie: &str, account: &serde_json::Value, data_sync_id: Option<&str>) -> Vec<String> {
    let text = |key: &str| {
        let value = account.get(key).and_then(serde_json::Value::as_str).unwrap_or("").trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    let mut names: Vec<String> = [
        ("session", account_key(cookie)),
        ("email", text("email").map(|v| v.to_lowercase())),
        ("handle", text("handle").map(|v| v.to_lowercase())),
        ("channel", text("channelId")),
        ("sync", data_sync_id.filter(|v| !v.is_empty()).map(str::to_owned)),
    ]
    .into_iter()
    .filter_map(|(kind, value)| value.map(|v| format!("{kind}:{v}")))
    .collect();
    // An account with no channel can come with nothing else that outlives the session.
    if names.len() < 2 {
        names.extend(text("name").map(|v| format!("name:{v}")));
    }
    names
}

pub fn names_of(account: &StoredAccount) -> Vec<String> {
    let json = account.account_json.as_deref().and_then(|j| serde_json::from_str(j).ok());
    names(&account.session_cookie, &json.unwrap_or_default(), account.data_sync_id.as_deref())
}

impl Index {
    fn load(data_dir: &Path) -> Self {
        let read: Option<Self> = guest::read_json(&data_dir.join(DIR).join(INDEX));
        read.filter(|i| i.profiles.iter().any(|p| p.dir == i.active)).unwrap_or_default()
    }

    /// Beside its final name first: half an index would lose track of every other library.
    fn save(&self, data_dir: &Path) -> Result<(), String> {
        let dir = data_dir.join(DIR);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let part = dir.join("profiles.part");
        guest::write_json(&part, self)?;
        std::fs::rename(part, dir.join(INDEX)).map_err(|e| e.to_string())
    }

    fn active(&mut self) -> &mut Profile {
        let at = self.profiles.iter().position(|p| p.dir == self.active).unwrap_or(0);
        &mut self.profiles[at]
    }

    fn place(&mut self, names: &[String]) -> Place {
        let known = |p: &Profile| p.names.iter().any(|n| names.contains(n));
        let active = self.active();
        // Nobody has signed in here yet: what is here is theirs.
        let unclaimed = active.names.is_empty();
        if known(active) {
            return Place::Here;
        }
        match self.profiles.iter().find(|p| known(p)) {
            Some(p) => Place::There(p.dir.clone()),
            None if unclaimed => Place::Here,
            None => Place::Nowhere,
        }
    }
}

impl Profile {
    fn learn(&mut self, names: &[String]) -> bool {
        let new: Vec<_> = names.iter().filter(|n| !self.names.contains(n)).cloned().collect();
        self.names.extend(new.iter().cloned());
        !new.is_empty()
    }
}

fn folder(data_dir: &Path, dir: &str) -> PathBuf {
    if dir.is_empty() {
        data_dir.to_owned()
    } else {
        data_dir.join(DIR).join(dir)
    }
}

/// Read which account's profile to start with, before any store is opened. Answers its folder, and
/// the database that holds the license when it is not the one in that folder.
pub fn init(data_dir: &Path) -> (PathBuf, Option<Db>) {
    let mut index = Index::load(data_dir);
    if index.active.is_empty() {
        if index.active().names.is_empty() {
            if let Err(e) = settle(data_dir, &mut index) {
                tracing::warn!(error = %e, "accounts: the library is not anyone's yet");
            }
        }
        // `settle` can have moved the account in use out.
        index = Index::load(data_dir);
    }
    let mut license = None;
    if !index.active.is_empty() {
        match Db::open(&data_dir.join(DB_FILE)) {
            Ok(db) if folder(data_dir, &index.active).join(DB_FILE).exists() => license = Some(db),
            // The first account's startup knows what to do with a damaged database.
            _ => {
                tracing::warn!("accounts: that profile did not open, going to the first one");
                index.active = String::new();
                let _ = index.save(data_dir);
            }
        }
    }
    let home = folder(data_dir, &index.active);
    let _ = HOME.set(home.clone());
    (home, license)
}

/// An install from before each account had its own library: all of it is in one, and it goes to the
/// account that was here first. Another one signed in now gets a profile of its own.
fn settle(data_dir: &Path, index: &mut Index) -> Result<(), String> {
    let file = data_dir.join(DB_FILE);
    if !file.exists() {
        return Ok(());
    }
    let db = Db::open(&file).map_err(|e| e.to_string())?;
    let accounts = db.list_accounts();
    let Some(first) = accounts.first() else { return Ok(()) };
    let active = db.get_setting("active_account");
    let current = accounts.iter().find(|a| Some(&a.id) == active.as_ref());
    index.active().learn(&names_of(first));
    if let Some(current) = current.filter(|c| c.id != first.id) {
        let names = names_of(current);
        if index.place(&names) != Place::Here {
            let moved = Move { account: current.clone(), names, settings: Vec::new() };
            // No page to ask for its localStorage yet: it sets it aside itself (`SET_ASIDE`).
            enter(data_dir, index, &db, &moved, None)?;
            tracing::info!("accounts: the account in use has a library of its own from now on");
            if first.selected_identity_json.is_some() {
                db.restore_account(first).map_err(|e| e.to_string())?;
            } else {
                db.set_pending_auth_selection(&first.session_cookie, Some(&first.id))
                    .map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
    }
    index.save(data_dir)
}

/// The folder of the account in use.
pub fn home(data_dir: &Path) -> PathBuf {
    HOME.get().cloned().unwrap_or_else(|| data_dir.to_owned())
}

/// Whose library is an account's. When it is the one open, its new names are written down.
pub fn place(app: &AppHandle, names: &[String]) -> Result<Place, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let _turn = INDEX_LOCK.lock().unwrap();
    let mut index = Index::load(&data_dir);
    let place = index.place(names);
    if place == Place::Here && index.active().learn(names) {
        index.save(&data_dir)?;
    }
    Ok(place)
}

/// Everything the account in use is known by.
pub fn active_names(app: &AppHandle) -> Vec<String> {
    let Ok(data_dir) = app.path().app_data_dir() else { return Vec::new() };
    let _turn = INDEX_LOCK.lock().unwrap();
    std::mem::take(&mut Index::load(&data_dir).active().names)
}

/// Prepare the profile `moved` belongs to and make it the one the app starts with.
fn enter(
    data_dir: &Path,
    index: &mut Index,
    from: &Db,
    moved: &Move,
    web: Option<&Web>,
) -> Result<(), String> {
    let leaving = folder(data_dir, &index.active);
    let dir = match index.place(&moved.names) {
        Place::Here => return Err("That account is the one in use.".into()),
        Place::There(dir) => dir,
        Place::Nowhere => format!("{:016x}", rand::random::<u64>()),
    };
    let target = folder(data_dir, &dir);
    let new = !target.join(DB_FILE).exists();
    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    let db = Db::open(&target.join(DB_FILE)).map_err(|e| e.to_string())?;
    if new {
        for (key, value) in from.all_settings() {
            if guest::is_guest_setting(&key) || key == "seen_version" {
                db.set_setting(&key, &value);
            }
        }
        let _ = std::fs::copy(leaving.join("app-icon.png"), target.join("app-icon.png"));
    }
    for (key, value) in &moved.settings {
        db.set_setting(key, value);
    }
    // The saved accounts are the same everywhere, and these are the ones just used.
    let account = &moved.account;
    db.replace_accounts(&from.list_accounts()).map_err(|e| e.to_string())?;
    db.upsert_account(account).map_err(|e| e.to_string())?;
    from.upsert_account(account).map_err(|e| e.to_string())?;
    if account.selected_identity_json.is_some() {
        db.restore_account(account).map_err(|e| e.to_string())?;
    } else {
        db.set_pending_auth_selection(&account.session_cookie, Some(&account.id))
            .map_err(|e| e.to_string())?;
        if let Some(visitor) = &account.visitor_data {
            db.set_setting("visitor_data", visitor);
        }
    }
    let page = match web {
        Some(web) => {
            let mut leaves = web.clone();
            // The first account's, from when its library was split off with no page open.
            let aside = leaves.remove(guest::SET_ASIDE);
            if let Some(first) = aside.and_then(|j| serde_json::from_str::<Web>(&j).ok()) {
                guest::write_json(&data_dir.join(WEB), &first)?;
            }
            guest::write_json(&leaving.join(WEB), &leaves)?;
            let kept = guest::read_json::<Web>(&target.join(WEB));
            Some(kept.unwrap_or_else(|| guest::guest_web(web)))
        }
        None => None,
    };
    guest::write_owner_web(&target, page)?;

    let at = index.profiles.iter().position(|p| p.dir == dir).unwrap_or_else(|| {
        index.profiles.push(Profile { dir: dir.clone(), names: Vec::new() });
        index.profiles.len() - 1
    });
    index.profiles[at].learn(&moved.names);
    // Last: until it is written, the next start is the profile being left.
    index.active = dir;
    index.save(data_dir)
}

/// Go to the profile of the account that just signed in, and start the app again in it. `web` is all
/// of the page's localStorage.
#[tauri::command]
pub async fn open_account_profile(
    state: tauri::State<'_, std::sync::Arc<crate::state::AppState>>,
    web: Web,
) -> Result<(), String> {
    guest::refuse()?;
    let state = state.inner().clone();
    let Some(moved) = state.take_move() else { return Ok(()) };
    let data_dir = state.app.path().app_data_dir().map_err(|e| e.to_string())?;
    let _ = state.player.pause();
    let from = state.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _turn = INDEX_LOCK.lock().unwrap();
        let mut index = Index::load(&data_dir);
        enter(&data_dir, &mut index, &from.db, &moved, Some(&web))
    })
    .await
    .map_err(|e| e.to_string())??;
    tracing::info!("accounts: starting again in the other account's profile");
    // Not `restart`: see the tray's own.
    state.app.request_restart();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aura-profiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn account(session: &str, handle: &str, added_at: i64) -> StoredAccount {
        let cookie = format!("SAPISID={session}");
        StoredAccount {
            id: account_key(&cookie).unwrap(),
            session_cookie: cookie,
            data_sync_id: None,
            selected_identity_json: Some(format!(r#"{{"name":"{handle}","handle":"{handle}"}}"#)),
            account_json: Some(format!(r#"{{"name":"{handle}","handle":"{handle}"}}"#)),
            visitor_data: Some(format!("visitor-{session}")),
            added_at,
        }
    }

    fn moved(account: StoredAccount) -> Move {
        Move { names: names_of(&account), account, settings: Vec::new() }
    }

    fn web(entries: &[(&str, &str)]) -> Web {
        entries.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    fn open(data_dir: &Path, dir: &str) -> Db {
        Db::open(&folder(data_dir, dir).join(DB_FILE)).unwrap()
    }

    #[test]
    fn another_account_gets_an_empty_library_and_the_first_one_keeps_its_own() {
        let dir = data_dir("other");
        let ana = account("a", "@ana", 1);
        let db = open(&dir, "");
        db.upsert_account(&ana).unwrap();
        db.restore_account(&ana).unwrap();
        for (k, v) in [
            ("quality", "HIGH"),
            ("queue_json", "[1]"),
            ("device_sync_code", "ROOM"),
            ("cloud_accounts", "{}"),
            ("lastfm_session_key", "s"),
            ("blocked_artists", "[1]"),
            ("license_key", "KEY"),
        ] {
            db.set_setting(k, v);
        }
        db.create_local_playlist("De Ana", 1).unwrap();
        let mut index = Index::default();
        settle(&dir, &mut index).unwrap();
        assert_eq!(index.active, "", "nobody else was here");

        let page = web(&[("primary-theme", "aura"), ("aura:personal", "{1}"), ("foryou", "[1]")]);
        let luis = account("b", "@luis", 2);
        enter(&dir, &mut index, &db, &moved(luis.clone()), Some(&page)).unwrap();

        let theirs = Index::load(&dir).active;
        assert!(!theirs.is_empty());
        let other = open(&dir, &theirs);
        assert!(other.local_playlists().is_empty());
        assert_eq!(other.get_setting("quality").as_deref(), Some("HIGH"));
        for key in [
            "queue_json",
            "device_sync_code",
            "cloud_accounts",
            "lastfm_session_key",
            "blocked_artists",
            "license_key",
        ] {
            assert_eq!(other.get_setting(key), None, "{key}");
        }
        assert_eq!(other.get_setting("active_account"), Some(luis.id.clone()));
        assert_eq!(other.list_accounts().len(), 2, "both are still one click away");
        let script = guest::page_script(&folder(&dir, &theirs));
        assert!(script.contains("primary-theme"));
        assert!(!script.contains("foryou") && !script.contains("{1}"));

        // The first one is as it was, signed in with its own account.
        assert_eq!(db.local_playlists().len(), 1);
        assert_eq!(db.get_setting("active_account"), Some(ana.id.clone()));

        // And back, after Google gave its session a new id.
        let ana = account("a2", "@Ana", 3);
        enter(&dir, &mut index, &other, &moved(ana.clone()), Some(&web(&[("x", "y")]))).unwrap();
        assert_eq!(Index::load(&dir).active, "");
        assert_eq!(db.get_setting("active_account"), Some(ana.id));
        assert_eq!(db.local_playlists().len(), 1);
        assert!(guest::page_script(&dir).contains("foryou"));
        assert_eq!(index.place(&names_of(&luis)), Place::There(theirs));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_mixed_library_goes_to_the_account_that_was_here_first() {
        let dir = data_dir("mixed");
        let db = open(&dir, "");
        let (ana, luis) = (account("a", "@ana", 1), account("b", "@luis", 2));
        db.upsert_account(&ana).unwrap();
        db.upsert_account(&luis).unwrap();
        db.restore_account(&luis).unwrap();
        db.create_local_playlist("De Ana", 1).unwrap();
        settle(&dir, &mut Index::default()).unwrap();

        let theirs = Index::load(&dir).active;
        assert!(!theirs.is_empty(), "the one in use is Luis's");
        let other = open(&dir, &theirs);
        assert!(other.local_playlists().is_empty());
        assert_eq!(other.get_setting("active_account"), Some(luis.id));
        assert_eq!(db.local_playlists().len(), 1);
        assert_eq!(db.get_setting("active_account"), Some(ana.id.clone()));

        // What the page held was set aside by the page itself, and goes back with its account.
        let script = guest::page_script(&folder(&dir, &theirs));
        assert!(script.contains(guest::SET_ASIDE) && script.contains("primary-theme"));
        let page = web(&[(guest::SET_ASIDE, r#"{"aura:personal":"{1}"}"#), ("foryou", "[2]")]);
        let mut index = Index::load(&dir);
        enter(&dir, &mut index, &other, &moved(ana), Some(&page)).unwrap();
        let script = guest::page_script(&dir);
        assert!(script.contains("aura:personal") && !script.contains("foryou"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_library_with_no_account_is_for_whoever_signs_in_first() {
        let mut index = Index::default();
        let ana = names_of(&account("a", "@ana", 1));
        assert_eq!(index.place(&ana), Place::Here);
        assert!(index.active().learn(&ana));
        assert_eq!(index.place(&names_of(&account("z", "@ANA", 1))), Place::Here);
        assert_eq!(index.place(&names_of(&account("b", "@luis", 1))), Place::Nowhere);
    }

    #[test]
    fn what_a_phone_sent_with_the_account_goes_to_its_library() {
        let dir = data_dir("pairing");
        let db = open(&dir, "");
        db.upsert_account(&account("a", "@ana", 1)).unwrap();
        let mut index = Index::default();
        settle(&dir, &mut index).unwrap();
        let mut luis = moved(account("b", "@luis", 2));
        luis.account.selected_identity_json = None;
        luis.settings = vec![("device_sync_code".into(), "ROOM".into())];
        enter(&dir, &mut index, &db, &luis, Some(&Web::new())).unwrap();
        let other = open(&dir, &index.active);
        assert_eq!(other.get_setting("device_sync_code").as_deref(), Some("ROOM"));
        assert_eq!(other.get_setting("account_selection_pending").as_deref(), Some("true"));
        assert_eq!(db.get_setting("device_sync_code"), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_account_is_known_by_what_outlives_its_session() {
        let named = |j: &str| names("SAPISID=a", &serde_json::from_str(j).unwrap(), None).len();
        assert_eq!(named(r#"{"name":"Ana"}"#), 2);
        assert_eq!(named(r#"{"name":"Ana","handle":"@ana"}"#), 2);
        assert_eq!(named("{}"), 1);
    }
}
