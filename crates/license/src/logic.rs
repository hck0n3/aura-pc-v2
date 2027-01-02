//! The licensing rules, a port of Android's `LicenseLogic.kt`. Keep the two in step: a buyer moves
//! between both apps with one key. All times are Unix milliseconds.

use serde::{Deserialize, Serialize};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

pub const DEMO_DURATION_MS: i64 = 3 * DAY_MS;
/// How long the app keeps working without a fresh successful verification.
pub const OFFLINE_GRACE_MS: i64 = 3 * DAY_MS;
/// Small tolerance so a clock correction doesn't lock a legitimate user; day-scale rollbacks do.
const CLOCK_ROLLBACK_TOLERANCE_MS: i64 = 5 * 60 * 1000;

/// What is stored on this machine. Zero means "never".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub has_key: bool,
    pub last_verified_at: i64,
    pub demo_started_at: i64,
    pub last_seen_at: i64,
    /// A master key: once activated it asks for no connection again.
    pub permanent: bool,
}

/// What an online verification concluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Active,
    Ended,
    DeviceMismatch,
    Unverified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppState {
    FirstRun,
    Demo,
    DemoExpired,
    Active,
    Expired,
    NeedsConnection,
    DeviceBlocked,
}

impl AppState {
    /// Whether the app opens and plays in this state.
    pub fn entitled(self) -> bool {
        matches!(self, AppState::Demo | AppState::Active)
    }
}

impl Stored {
    pub fn touch(&mut self, now: i64) {
        self.last_seen_at = self.last_seen_at.max(now);
    }

    pub fn verified(&mut self, now: i64) {
        self.last_verified_at = now;
        self.touch(now);
    }

    /// Take the server's record of this machine's demo. Only an earlier start wins, so nothing can
    /// restart or extend a demo that is already recorded.
    pub fn merge_demo(&mut self, started_at: i64, server_time: i64, now: i64) {
        let start = now - (server_time - started_at).max(0);
        self.demo_started_at =
            if self.demo_started_at > 0 { self.demo_started_at.min(start) } else { start };
        self.touch(now);
    }

    fn clock_ok(&self, now: i64) -> bool {
        now + CLOCK_ROLLBACK_TOLERANCE_MS >= self.last_seen_at
    }

    pub fn demo_active(&self, now: i64) -> bool {
        self.demo_started_at > 0
            && self.clock_ok(now)
            && now < self.demo_started_at + DEMO_DURATION_MS
    }

    pub fn demo_days_left(&self, now: i64) -> i64 {
        if !self.demo_active(now) {
            return 0;
        }
        (self.demo_started_at + DEMO_DURATION_MS - now + DAY_MS - 1) / DAY_MS
    }

    fn within_grace(&self, now: i64) -> bool {
        self.last_verified_at > 0
            && self.clock_ok(now)
            && now - self.last_verified_at <= OFFLINE_GRACE_MS
    }

    pub fn resolve(&self, outcome: Outcome, now: i64) -> AppState {
        if self.has_key {
            return match outcome {
                Outcome::Active => AppState::Active,
                Outcome::Ended => AppState::Expired,
                Outcome::DeviceMismatch => AppState::DeviceBlocked,
                Outcome::Unverified if self.permanent || self.within_grace(now) => AppState::Active,
                Outcome::Unverified => AppState::NeedsConnection,
            };
        }
        if self.demo_active(now) {
            AppState::Demo
        } else if self.demo_started_at > 0 {
            AppState::DemoExpired
        } else {
            AppState::FirstRun
        }
    }

    /// The state to assume before the server answers: the stored one, except that a key last seen
    /// expired or blocked stays so. Otherwise going offline would hand a cancelled subscription the
    /// grace window.
    pub fn resolve_offline(&self, last: Option<AppState>, now: i64) -> AppState {
        match last {
            Some(s @ (AppState::Expired | AppState::DeviceBlocked)) if self.has_key => s,
            _ => self.resolve(Outcome::Unverified, now),
        }
    }
}

/// `text` when all of it is a license key as the store writes them: four groups of eight.
/// `clipboardLicenseKey` in the Android app.
pub fn license_key(text: &str) -> Option<&str> {
    let text = text.trim();
    let group = |g: &str| g.len() == 8 && g.bytes().all(|b| b.is_ascii_alphanumeric());
    (text.split('-').count() == 4 && text.split('-').all(group)).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn keyed(last_verified_at: i64) -> Stored {
        Stored {
            has_key: true,
            last_verified_at,
            last_seen_at: last_verified_at,
            ..Stored::default()
        }
    }

    #[test]
    fn a_fresh_machine_is_first_run_and_does_not_play() {
        let s = Stored::default().resolve(Outcome::Unverified, NOW);
        assert_eq!(s, AppState::FirstRun);
        assert!(!s.entitled());
    }

    #[test]
    fn the_demo_lasts_three_days_and_counts_down() {
        let s = Stored { demo_started_at: NOW, last_seen_at: NOW, ..Stored::default() };
        assert_eq!(s.demo_days_left(NOW), 3);
        assert_eq!(s.demo_days_left(NOW + 2 * DAY_MS + 1), 1);
        assert_eq!(s.resolve(Outcome::Unverified, NOW + DEMO_DURATION_MS - 1), AppState::Demo);
        assert_eq!(s.resolve(Outcome::Unverified, NOW + DEMO_DURATION_MS), AppState::DemoExpired);
    }

    #[test]
    fn a_demo_never_gets_newer() {
        let mut s = Stored::default();
        s.merge_demo(1_000, 1_000 + DAY_MS, NOW);
        assert_eq!(s.demo_started_at, NOW - DAY_MS);
        s.merge_demo(5_000, 5_000, NOW);
        assert_eq!(s.demo_started_at, NOW - DAY_MS);
    }

    #[test]
    fn turning_the_clock_back_ends_the_demo_and_the_grace() {
        let demo = Stored { demo_started_at: NOW, last_seen_at: NOW + DAY_MS, ..Stored::default() };
        assert_eq!(demo.resolve(Outcome::Unverified, NOW), AppState::DemoExpired);
        let mut key = keyed(NOW);
        key.touch(NOW + DAY_MS);
        assert_eq!(key.resolve(Outcome::Unverified, NOW), AppState::NeedsConnection);
    }

    #[test]
    fn a_verified_key_works_offline_for_three_days() {
        let s = keyed(NOW);
        assert_eq!(s.resolve(Outcome::Unverified, NOW + OFFLINE_GRACE_MS), AppState::Active);
        assert_eq!(
            s.resolve(Outcome::Unverified, NOW + OFFLINE_GRACE_MS + 1),
            AppState::NeedsConnection
        );
        assert_eq!(s.resolve(Outcome::Ended, NOW), AppState::Expired);
        assert_eq!(s.resolve(Outcome::DeviceMismatch, NOW), AppState::DeviceBlocked);
    }

    #[test]
    fn a_master_key_never_asks_for_a_connection_again() {
        let s = Stored { permanent: true, ..keyed(NOW) };
        assert_eq!(s.resolve_offline(Some(AppState::Active), NOW + 400 * DAY_MS), AppState::Active);
        // Nor with the clock set back.
        assert_eq!(s.resolve_offline(Some(AppState::Active), NOW - 400 * DAY_MS), AppState::Active);
        assert_eq!(s.resolve(Outcome::Ended, NOW), AppState::Expired);
        let refused = s.resolve_offline(Some(AppState::DeviceBlocked), NOW + 400 * DAY_MS);
        assert_eq!(refused, AppState::DeviceBlocked);
    }

    #[test]
    fn going_offline_does_not_revive_an_expired_or_blocked_key() {
        let s = keyed(NOW);
        assert_eq!(s.resolve_offline(Some(AppState::Expired), NOW), AppState::Expired);
        assert_eq!(s.resolve_offline(Some(AppState::DeviceBlocked), NOW), AppState::DeviceBlocked);
        assert_eq!(s.resolve_offline(Some(AppState::Active), NOW), AppState::Active);
        assert_eq!(s.resolve_offline(None, NOW), AppState::Active);
    }

    #[test]
    fn only_a_whole_key_counts_as_one() {
        let key = "0A1B2C3D-4E5F6A7B-8C9D0E1F-2A3B4C5D";
        assert_eq!(license_key(&format!(" {key}\r\n")), Some(key));
        for other in ["", "hola", &key[1..], &format!("{key}-0A1B2C3D"), &format!("clave: {key}")] {
            assert_eq!(license_key(other), None, "{other}");
        }
    }
}
