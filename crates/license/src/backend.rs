//! The license server, the Worker the Android app uses (`docs/worker/worker.js` there). It checks the
//! key against Gumroad and counts the devices: one per key, or, when the purchase email goes along, up
//! to three of one person or one each of two ([`crate::person`]).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::logic::Outcome;

pub const BASE: &str = "https://round-math-d64e.toberto4000.workers.dev";
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Active,
    Ended,
    InvalidKey,
    DeviceMismatch,
    /// Two people share the license and this device is one too many: each has one.
    DeviceShared,
    /// This person already uses the license on every device it allows; no email changes that.
    DeviceFull,
    /// The license came by QR for one Google account and another one is open here now
    /// ([`crate::person::another`]).
    OtherAccount,
    /// The email sent is not the one that bought the license. Only answers a request that had one.
    EmailMismatch,
    NetworkError,
}

impl Status {
    pub fn outcome(self) -> Outcome {
        match self {
            Status::Active => Outcome::Active,
            Status::Ended | Status::InvalidKey => Outcome::Ended,
            Status::DeviceMismatch
            | Status::DeviceShared
            | Status::DeviceFull
            | Status::OtherAccount
            | Status::EmailMismatch => Outcome::DeviceMismatch,
            Status::NetworkError => Outcome::Unverified,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verified {
    pub status: Status,
    /// The server confirmed the email against the purchase.
    pub email_ok: bool,
    /// A master key: four devices per person (a paid license, three), and it never pairs devices by email.
    pub master: bool,
    /// The server knows the limit per person and has this device under it. An older one never says so.
    pub counted: bool,
}

impl Verified {
    /// Turned away without asking the server.
    pub fn refused(status: Status) -> Self {
        Self { status, email_ok: false, master: false, counted: false }
    }
}

/// A demo the server has on record for a device, in the server's own clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Demo {
    pub started_at: i64,
    pub server_time: i64,
}

fn parse_verify(body: &str) -> Verified {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let status = match v["status"].as_str() {
        Some("active") => Status::Active,
        Some("ended") => Status::Ended,
        Some("invalid") => Status::InvalidKey,
        Some("device_mismatch")
            if matches!(v["reason"].as_str(), Some("shared" | "people_limit")) =>
        {
            Status::DeviceShared
        }
        Some("device_mismatch") if v["reason"] == "full" => Status::DeviceFull,
        Some("device_mismatch") => Status::DeviceMismatch,
        Some("email_mismatch") => Status::EmailMismatch,
        _ => Status::NetworkError,
    };
    let flag = |k: &str| status == Status::Active && v[k] == json!(true);
    Verified {
        status,
        email_ok: flag("email_ok"),
        master: flag("master"),
        counted: flag("counted"),
    }
}

/// `None` is "the server gave no usable answer"; `Some(None)` is "no demo on record".
fn parse_demo(body: &str) -> Option<Option<Demo>> {
    let v: Value = serde_json::from_str(body).ok()?;
    match v["status"].as_str()? {
        "ok" => Some(Some(Demo {
            started_at: v["demo_started_at"].as_i64()?,
            server_time: v["server_time"].as_i64()?,
        })),
        "none" => Some(None),
        _ => None,
    }
}

async fn post(http: &reqwest::Client, url: String, body: Value) -> Option<String> {
    http.post(url)
        .header("content-type", "application/json")
        .body(body.to_string())
        .timeout(TIMEOUT)
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()
}

/// `person` is [`crate::person::tags`], empty with nobody signed in; `None` when that is not known.
/// `counted`: activated since a master key has a limit per person, so it may be refused.
/// Any network or parse failure is [`Status::NetworkError`], which the caller answers with the
/// offline grace.
pub async fn verify(
    http: &reqwest::Client,
    base: &str,
    key: &str,
    device_id: &str,
    email: Option<&str>,
    person: Option<&[String]>,
    counted: bool,
) -> Verified {
    let mut body = json!({ "license_key": key, "device_id": device_id });
    if let Some(email) = email.map(str::trim).filter(|e| !e.is_empty()) {
        body["email"] = email.into();
    }
    if let Some(person) = person {
        body["person"] = json!(person);
    }
    if counted {
        body["counted"] = true.into();
    }
    parse_verify(&post(http, format!("{base}/verify"), body).await.unwrap_or_default())
}

/// The demo on record for this device. `start` registers one when there is none; the server keys it
/// by device, so reinstalling can't restart it.
pub async fn demo(
    http: &reqwest::Client,
    base: &str,
    device_id: &str,
    start: bool,
) -> Option<Option<Demo>> {
    let body = json!({ "device_id": device_id, "start": start });
    parse_demo(&post(http, format!("{base}/demo"), body).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_answers_map_to_statuses() {
        let status = |b: &str| parse_verify(b).status;
        assert_eq!(status(r#"{"status":"active"}"#), Status::Active);
        assert_eq!(status(r#"{"status":"ended"}"#), Status::Ended);
        assert_eq!(status(r#"{"status":"invalid"}"#), Status::InvalidKey);
        assert_eq!(status(r#"{"status":"device_mismatch"}"#), Status::DeviceMismatch);
        let full = r#"{"status":"device_mismatch","reason":"device_limit"}"#;
        assert_eq!(status(full), Status::DeviceMismatch);
        for reason in ["shared", "people_limit"] {
            let body = format!(r#"{{"status":"device_mismatch","reason":"{reason}"}}"#);
            assert_eq!(status(&body), Status::DeviceShared);
        }
        let full = r#"{"status":"device_mismatch","reason":"full"}"#;
        assert_eq!(status(full), Status::DeviceFull);
        assert_eq!(status(r#"{"status":"email_mismatch"}"#), Status::EmailMismatch);
        // A server that could not reach Gumroad, and a captive portal's page, are not a verdict.
        assert_eq!(status(r#"{"status":"error"}"#), Status::NetworkError);
        assert_eq!(status("<html>"), Status::NetworkError);
        assert_eq!(status(""), Status::NetworkError);
    }

    #[test]
    fn the_email_only_counts_when_the_server_confirmed_it() {
        assert!(parse_verify(r#"{"status":"active","email_ok":true}"#).email_ok);
        let master = parse_verify(r#"{"status":"active","master":true}"#);
        assert!(master.master && !master.email_ok && !master.counted);
        assert!(parse_verify(r#"{"status":"active","master":true,"counted":true}"#).counted);
        assert!(!parse_verify(r#"{"status":"ended","email_ok":true}"#).email_ok);
    }

    #[test]
    fn a_demo_answer_without_times_is_no_answer() {
        assert_eq!(parse_demo(r#"{"status":"none","server_time":5}"#), Some(None));
        assert_eq!(
            parse_demo(r#"{"status":"ok","demo_started_at":1,"server_time":5}"#),
            Some(Some(Demo { started_at: 1, server_time: 5 }))
        );
        assert_eq!(parse_demo(r#"{"status":"ok"}"#), None);
        assert_eq!(parse_demo(r#"{"status":"error"}"#), None);
        assert_eq!(parse_demo(""), None);
    }
}
