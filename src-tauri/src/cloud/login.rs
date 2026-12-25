//! Signing in to a cloud, in the user's own browser and on the provider's own page.
//!
//! rclone runs the sign-in: it listens on 127.0.0.1:53682, Aura opens that page, it sends the
//! browser on to Microsoft or Dropbox, and they send it back there with the answer. OneDrive then
//! has a question left (which drive), answered here. Listing the root proves the account works, and
//! any failure on the way takes the half-made account with it.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};

use super::rclone::{Lease, RcError};
use super::Provider;

const TIMEOUT: Duration = Duration::from_secs(5 * 60);
const URL_WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(1500);
const MAX_DRIVES: usize = 3;
/// Read-only. Dropbox has no such choice for a shared app: there the promise is the list of calls
/// in `rclone.rs`.
const ONEDRIVE_SCOPES: &str = "Files.Read Files.Read.All offline_access";

/// The words of the page the browser ends on.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReturnPage {
    done_title: String,
    done_body: String,
    failed_title: String,
    failed_body: String,
}

impl ReturnPage {
    /// One line, because rclone refuses a value with a line break. `{{ if .OK }}` is rclone's own
    /// template language, so a brace in a translation must not become part of it.
    fn html(&self) -> String {
        let e = |s: &str| {
            s.chars().fold(String::new(), |mut out, c| {
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '"' => out.push_str("&quot;"),
                    '{' => out.push_str("&#123;"),
                    '}' => out.push_str("&#125;"),
                    '\n' | '\r' => out.push(' '),
                    c => out.push(c),
                }
                out
            })
        };
        format!(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Aura</title><style>\
             body{{margin:0;padding:72px 24px;background:#000;color:#fff;font-family:sans-serif;\
             text-align:center}}p{{color:#ccc;line-height:1.5}}h1{{color:#3FE7CE}}</style></head>\
             <body>{{{{ if .OK }}}}<h1>{}</h1><p>{}</p>{{{{ else }}}}<h1>{}</h1><p>{}</p>\
             {{{{ end }}}}</body></html>",
            e(&self.done_title),
            e(&self.done_body),
            e(&self.failed_title),
            e(&self.failed_body),
        )
    }
}

/// Only rclone's own page on this computer is ever opened.
fn is_ours(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:53682/auth?state=").is_some_and(|state| {
        !state.is_empty()
            && state.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.~%=".contains(&b))
    })
}

/// rclone's text for a failure, as one of the codes the UI words.
pub fn classify(e: &RcError) -> &'static str {
    let said = e.said.to_lowercase();
    let any = |marks: &[&str]| marks.iter().any(|m| said.contains(m));
    if any(&["authentication was cancelled"]) {
        "cancelled"
    } else if any(&["access_denied", "access denied", "user_cancelled"]) {
        "denied"
    } else if any(&[
        "invalid_grant",
        "token expired",
        "token has been expired",
        "revoked",
        "unauthorized",
        "http error 401",
        "couldn't fetch token",
        "empty token",
        "expired_access_token",
        "invalid_access_token",
        "aadsts",
        "interaction_required",
        "didn't find section in config file",
    ]) {
        "reconnect"
    } else if any(&[
        "no such host",
        "network is unreachable",
        "i/o timeout",
        "dial tcp",
        "connection reset",
        "tls handshake timeout",
        "context deadline exceeded",
        "temporary failure in name resolution",
    ]) {
        "offline"
    } else {
        "other"
    }
}

/// OneDrive's choices of drive, the likeliest first. One account can list several "personal" drives
/// of which only the one called OneDrive opens; someone else's SharePoint is never picked.
fn drives(option: &Value) -> Vec<String> {
    let all: Vec<(&str, &str)> = option
        .get("Examples")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| Some((e.get("Value")?.as_str()?, e.get("Help")?.as_str()?)))
        .filter(|(id, _)| !id.is_empty())
        .collect();
    let own = |help: &str| help.ends_with("(personal)") || help.ends_with("(business)");
    let mut ranked: Vec<_> = all.iter().filter(|(_, h)| own(h)).collect();
    ranked.sort_by_key(|(_, h)| !(*h == "OneDrive (personal)" || *h == "OneDrive (business)"));
    if ranked.is_empty() {
        ranked.extend(all.first());
    }
    let mut out: Vec<String> = Vec::new();
    for (id, _) in ranked {
        if !out.iter().any(|o| o == id) {
            out.push((*id).to_owned());
        }
    }
    out.truncate(MAX_DRIVES);
    out
}

fn parameters(provider: Provider, page: &ReturnPage) -> Value {
    let mut p = json!({
        "config_is_local": "true",
        "config_auth_no_browser": "true",
        "config_template": page.html(),
    });
    if provider == Provider::Onedrive {
        p["access_scopes"] = ONEDRIVE_SCOPES.into();
        p["config_type"] = "onedrive".into();
        p["config_drive_ok"] = "true".into();
    }
    p
}

/// Sign in. `open` is handed the page to show; `cancelled` is asked between looks.
pub async fn run(
    lease: &Lease,
    provider: Provider,
    page: &ReturnPage,
    open: impl Fn(&str) -> Result<(), String>,
    cancelled: impl Fn() -> bool,
) -> Result<(), &'static str> {
    let done = attempt(lease, provider, page, open, cancelled).await;
    if done.is_err() {
        let _ = lease.rc.call("config/oauthstop", json!({})).await;
        let _ = lease.rc.call("config/delete", json!({ "name": provider.remote() })).await;
    }
    done
}

async fn attempt(
    lease: &Lease,
    provider: Provider,
    page: &ReturnPage,
    open: impl Fn(&str) -> Result<(), String>,
    cancelled: impl Fn() -> bool,
) -> Result<(), &'static str> {
    let rc = &lease.rc;
    let name = provider.remote();
    // One left waiting would still hold the port the browser comes back to.
    let _ = rc.call("config/oauthstop", json!({})).await;
    let parameters = parameters(provider, page);
    let job = rc
        .call(
            "config/create",
            json!({
                "name": name,
                "type": provider.kind(),
                "parameters": parameters,
                "opt": { "nonInteractive": true },
                "_async": true,
            }),
        )
        .await
        .map_err(|e| classify(&e))?;
    let job = job.get("jobid").cloned().ok_or("other")?;
    let started = Instant::now();
    let mut opened = false;
    let mut out = loop {
        if cancelled() {
            return Err("cancelled");
        }
        let status =
            rc.call("job/status", json!({ "jobid": job })).await.map_err(|e| classify(&e))?;
        if status.get("finished").and_then(Value::as_bool) == Some(true) {
            if status.get("success").and_then(Value::as_bool) != Some(true) {
                let said = status.get("error").and_then(Value::as_str).unwrap_or_default();
                return Err(classify(&RcError { said: said.into() }));
            }
            break status.get("output").cloned().unwrap_or_default();
        }
        if !opened {
            let s = rc.call("config/oauthstatus", json!({})).await.map_err(|e| classify(&e))?;
            if let Some(url) = s.get("authUrl").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                if !is_ours(url) {
                    return Err("other");
                }
                open(url).map_err(|_| "browser")?;
                opened = true;
            } else if started.elapsed() > URL_WAIT {
                return Err("other");
            }
        }
        if started.elapsed() > TIMEOUT {
            return Err("timeout");
        }
        tokio::time::sleep(if opened { POLL } else { Duration::from_millis(300) }).await;
    };

    // The questions left. Each refused drive costs two rounds, and one round is the last answer.
    let mut refused: Vec<String> = Vec::new();
    let mut offered: Option<String> = None;
    for _ in 0..=2 * MAX_DRIVES {
        let state = out.get("State").and_then(Value::as_str).unwrap_or_default().to_owned();
        if state.is_empty() {
            return check(lease, provider).await;
        }
        if let Some(said) = out.get("Error").and_then(Value::as_str).filter(|e| !e.is_empty()) {
            // "This drive doesn't exist" is about the drive; anything else about the account.
            let about_drive = said.contains("HTTP error 400") || said.contains("HTTP error 404");
            match offered.take().filter(|_| about_drive) {
                Some(drive) => refused.push(drive),
                None => return Err(classify(&RcError { said: said.to_owned() })),
            }
        }
        let option = out.get("Option").filter(|o| o.is_object());
        let answer = match option.and_then(|o| o.get("Name")).and_then(Value::as_str) {
            Some("config_is_local" | "config_drive_ok") => "true".to_owned(),
            Some("config_type") => "onedrive".to_owned(),
            Some("config_driveid") => {
                let drive = option
                    .map(drives)
                    .unwrap_or_default()
                    .into_iter()
                    .find(|d| !refused.contains(d))
                    .ok_or("other")?;
                offered = Some(drive.clone());
                drive
            }
            Some(_) => return Err("other"),
            None => out.get("Result").and_then(Value::as_str).unwrap_or_default().to_owned(),
        };
        out = rc
            .call(
                "config/update",
                json!({
                    "name": name,
                    "parameters": parameters,
                    "opt": {
                        "nonInteractive": true, "continue": true, "state": state, "result": answer,
                    },
                }),
            )
            .await
            .map_err(|e| classify(&e))?;
    }
    Err("other")
}

/// The account answers: its root can be listed.
async fn check(lease: &Lease, provider: Provider) -> Result<(), &'static str> {
    super::index::list(lease, provider.remote(), "").await.map(drop).map_err(|e| classify(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rclones_own_page_opens() {
        assert!(is_ours("http://127.0.0.1:53682/auth?state=Ab-9_x"));
        for u in [
            "http://127.0.0.1:53682/auth?state=",
            "https://127.0.0.1:53682/auth?state=a",
            "http://127.0.0.1:53682.evil.example/auth?state=a",
            "http://127.0.0.1:53682@evil.example/auth?state=a",
            "http://127.0.0.1:53682/auth?state=a&\" --x",
        ] {
            assert!(!is_ours(u), "{u}");
        }
    }

    #[test]
    fn the_right_drive_comes_first() {
        let o = json!({ "Examples": [
            { "Value": "site", "Help": "Team (documentLibrary)" },
            { "Value": "meta", "Help": "ODCMetadataArchive (personal)" },
            { "Value": "mine", "Help": "OneDrive (personal)" },
            { "Value": "mine", "Help": "OneDrive (personal)" },
        ]});
        assert_eq!(drives(&o), ["mine", "meta"]);
        let shared = json!({ "Examples": [{ "Value": "site", "Help": "Team (documentLibrary)" }] });
        assert_eq!(drives(&shared), ["site"]);
    }

    #[test]
    fn the_page_is_one_line_and_its_words_are_words() {
        let page = ReturnPage {
            done_title: "Done {{ .Evil }}".into(),
            done_body: "a\nb <script>".into(),
            failed_title: "No".into(),
            failed_body: "x".into(),
        };
        let html = page.html();
        assert!(!html.contains('\n') && !html.contains("<script>") && !html.contains(".Evil }}"));
        assert!(html.contains("{{ if .OK }}") && html.contains("{{ else }}"));
    }

    #[test]
    fn failures_told_apart() {
        let c = |s: &str| classify(&RcError { said: s.into() });
        assert_eq!(c("couldn't fetch token: invalid_grant"), "reconnect");
        assert_eq!(c("dial tcp: lookup x: no such host"), "offline");
        assert_eq!(c("Error: access_denied"), "denied");
        assert_eq!(c("something else"), "other");
    }
}
