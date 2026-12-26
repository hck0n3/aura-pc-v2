//! Optional: what someone plays and loves on ListenBrainz fine-tunes what Aura recommends. It is
//! read once a day into a small memory here; recommending never waits for the network.
//! The rules are in `aura_reco::listenbrainz_taste`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use aura_reco::listenbrainz_taste as rules;
use serde_json::Value;
use tauri::State;

use crate::db::Db;
use crate::listenbrainz;
use crate::music_facts::now_ms;
use crate::state::AppState;

const ON: &str = "listenbrainz_taste";
const READ_AT: &str = "listenbrainz_taste_at";
const STORE: &str = "listenbrainz_taste";
const EVERY_MS: i64 = 24 * 60 * 60 * 1000;
const LOOK_EVERY: Duration = Duration::from_secs(60 * 60);
const TOP_ARTISTS: &str = "100";
const LOVED: &str = "200";

type St<'a> = State<'a, Arc<AppState>>;

fn enabled(db: &Db) -> bool {
    db.get_setting(ON).as_deref() == Some("true")
}

fn read_at(db: &Db) -> Option<i64> {
    db.get_setting(READ_AT)?.parse().ok()
}

/// The weight of each artist, or nothing while it is off.
pub fn weights(db: &Db) -> HashMap<String, f64> {
    if !enabled(db) {
        return HashMap::new();
    }
    db.reco(STORE).into_iter().filter_map(|(name, w)| Some((name, w.parse().ok()?))).collect()
}

fn forget(db: &Db) {
    db.reco_edit(STORE, |rows| rows.clear());
    db.set_setting(READ_AT, "");
}

struct Answer {
    status: u16,
    body: Value,
    /// No request is left for now.
    stop: bool,
}

async fn ask(url: String, token: &str, query: &[(&str, &str)]) -> reqwest::Result<Answer> {
    let request = crate::http::client().get(url).query(query);
    let request = request
        .header("Authorization", format!("Token {token}"))
        .header("User-Agent", listenbrainz::USER_AGENT)
        .timeout(Duration::from_secs(30));
    let answer = request.send().await?;
    let status = answer.status().as_u16();
    let left = answer.headers().get("X-RateLimit-Remaining").and_then(|v| v.to_str().ok());
    let stop = status == 429 || left.and_then(|v| v.trim().parse::<i64>().ok()) == Some(0);
    // 204 while the statistics are not calculated yet: no body.
    let body = if status == 200 { answer.json().await? } else { Value::Null };
    Ok(Answer { status, body, stop })
}

/// The last six months, or everything when that is not calculated yet; and what they loved.
async fn read(root: &str, user: &str, token: &str) -> reqwest::Result<HashMap<String, f64>> {
    let (mut top, mut stop) = (Vec::new(), false);
    for range in ["half_yearly", "all_time"] {
        let url = format!("{root}/1/stats/user/{user}/artists");
        let answer = ask(url, token, &[("range", range), ("count", TOP_ARTISTS)]).await?;
        stop = answer.stop;
        top = rules::top_artists(&answer.body);
        if !top.is_empty() || stop || answer.status != 204 {
            break;
        }
    }
    let mut loved = Vec::new();
    if !stop {
        let url = format!("{root}/1/feedback/user/{user}/get-feedback");
        let query = [("score", "1"), ("count", LOVED), ("metadata", "true")];
        // What is played most is worth keeping even when this one fails.
        if let Ok(answer) = ask(url, token, &query).await {
            loved = rules::loved_artists(&answer.body);
        }
    }
    Ok(rules::weights(&top, &loved))
}

/// Read it now, if it is on and there is an account. A failure keeps what was known.
async fn refresh(state: &AppState) {
    let Some(account) = listenbrainz::account(&state.db) else { return };
    if !enabled(&state.db) {
        return;
    }
    let weights = match read(&account.root, &account.user, &account.token).await {
        Ok(weights) if !weights.is_empty() => weights,
        Ok(_) => return tracing::info!("listenbrainz taste: nothing to use yet"),
        Err(e) => return tracing::warn!(error = %e.without_url(), "listenbrainz taste: not read"),
    };
    // Switched off, or another account, while this was on its way.
    let same = listenbrainz::account(&state.db).is_some_and(|now| now.token == account.token);
    if !same || !enabled(&state.db) {
        return;
    }
    tracing::info!(artists = weights.len(), "listenbrainz taste: read");
    state.db.reco_edit(STORE, |rows| {
        rows.clear();
        rows.extend(weights.into_iter().map(|(name, w)| (name, w.to_string())));
    });
    state.db.set_setting(READ_AT, &now_ms().to_string());
    state.taste_changed_here();
}

/// Another account, or none: what the last one said goes.
pub fn account_changed(state: &Arc<AppState>) {
    forget(&state.db);
    state.taste_changed_here();
    let state = state.clone();
    tauri::async_runtime::spawn(async move { refresh(&state).await });
}

/// Once a day, for as long as the app runs.
pub async fn watch(state: Arc<AppState>) {
    tokio::time::sleep(Duration::from_secs(120)).await;
    loop {
        if read_at(&state.db).is_none_or(|at| !(0..EVERY_MS).contains(&(now_ms() - at))) {
            refresh(&state).await;
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    /// Milliseconds. None: not read yet.
    read_at: Option<i64>,
    artists: usize,
}

#[tauri::command]
pub fn listenbrainz_taste(state: St<'_>) -> Status {
    let db = &state.db;
    Status { enabled: enabled(db), read_at: read_at(db), artists: db.reco(STORE).len() }
}

/// Answers once it has been read.
#[tauri::command]
pub async fn set_listenbrainz_taste(state: St<'_>, enabled: bool) -> Result<Status, String> {
    state.db.set_setting(ON, if enabled { "true" } else { "false" });
    if enabled {
        refresh(&state).await;
    } else {
        forget(&state.db);
        state.taste_changed_here();
    }
    Ok(listenbrainz_taste(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_counts_only_while_it_is_on() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        db.reco_put(STORE, &[("queen".into(), "0.5".into())]);
        assert!(weights(&db).is_empty());
        db.set_setting(ON, "true");
        assert_eq!(weights(&db)["queen"], 0.5);
        forget(&db);
        assert!(weights(&db).is_empty() && read_at(&db).is_none());
    }
}
