//! What a device is playing, as it travels through the room, and the rules that decide which device
//! is shown and controlled. The port of `NowSync.kt` and the pure half of `RemotePlayback.kt`: both
//! ends have to agree, or two devices fight over who plays.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A playing device must have spoken within this long (it reports every 20 s).
pub const FRESH_MS: i64 = 70_000;
/// How long a paused device stays controllable from here after the last order sent to it.
pub const CONTROL_HOLD_MS: i64 = 10 * 60_000;
/// After pausing here, a *paused* remote does not take over the bar for this long.
pub const LOCAL_PAUSE_GRACE_MS: i64 = 10 * 60_000;
/// How long an order waits for the report that proves it was obeyed.
pub const ANSWER_WAIT_MS: i64 = 5_000;
/// An order received this recently explains a start here: it is not the user's own.
pub const COMMAND_GRACE_MS: i64 = 5_000;
/// How long a press on Play still explains the start that follows it.
pub const USER_START_WINDOW_MS: i64 = 30_000;
/// A position this far from where it should be is a seek, not playback.
const DRIFT_TOLERANCE_MS: i64 = 2_500;

pub const WINDOW_BEHIND: usize = 5;
pub const WINDOW_AHEAD: usize = 60;
/// A queue handed over travels whole up to here.
pub const TAKE_AHEAD: usize = 1_000;
/// The room drops a report over 24 K and a message over 128 K without a word.
pub const NOW_ITEMS_CHARS: usize = 22_000;
pub const TAKE_ITEMS_CHARS: usize = 100_000;

/// One song: enough to show it and to play it from its id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NowItem {
    pub id: String,
    #[serde(rename = "t", default)]
    pub title: String,
    #[serde(rename = "a", default)]
    pub artist: String,
    #[serde(rename = "c", default)]
    pub cover: String,
}

impl NowItem {
    /// Cut to what the phone sends, so a report stays inside the room's limit.
    pub fn trimmed(mut self) -> Self {
        let cut = |s: &mut String, n: usize| {
            if let Some((at, _)) = s.char_indices().nth(n) {
                s.truncate(at);
            }
        };
        cut(&mut self.title, 120);
        cut(&mut self.artist, 120);
        // A cover on this computer's disk means nothing anywhere else, and a cut URL is a broken one.
        if !self.cover.starts_with("http") || self.cover.len() > 220 {
            self.cover.clear();
        }
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NowState {
    pub items: Vec<NowItem>,
    pub index: usize,
    pub position_ms: i64,
    /// 0 while the player does not know it yet.
    pub duration_ms: i64,
    pub playing: bool,
    /// 0..=1000, `None` when the device did not say.
    pub volume: Option<i64>,
    pub shuffle: Option<bool>,
    /// The list it plays from (`PL:…`, `OL:…`, `AL:…`).
    pub context_id: Option<String>,
    /// Something sounds after `items`.
    pub more: bool,
    pub device_id: String,
    pub device_name: String,
    /// The room's clock when it was published.
    pub at_ms: i64,
}

impl NowState {
    pub fn current(&self) -> Option<&NowItem> {
        self.items.get(self.index)
    }

    /// Where the song is now, if it kept playing since it was published.
    pub fn estimated_position(&self, server_now: i64) -> i64 {
        let moved = if self.playing { (server_now - self.at_ms).max(0) } else { 0 };
        let pos = (self.position_ms + moved).max(0);
        if self.duration_ms > 0 {
            pos.min(self.duration_ms)
        } else {
            pos
        }
    }

    pub fn parse(v: &Value, server_now: i64) -> Option<Self> {
        let items: Vec<NowItem> = v["items"]
            .as_array()?
            .iter()
            .filter_map(|i| serde_json::from_value::<NowItem>(i.clone()).ok())
            .filter(|i| !i.id.is_empty())
            .collect();
        if items.is_empty() {
            return None;
        }
        let int = |k: &str| v[k].as_i64().or_else(|| v[k].as_f64().map(|f| f as i64));
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        Some(Self {
            index: (int("index").unwrap_or(0).max(0) as usize).min(items.len() - 1),
            items,
            position_ms: int("positionMs").unwrap_or(0),
            duration_ms: int("durationMs").unwrap_or(0),
            playing: v["playing"].as_bool().unwrap_or(false),
            volume: int("vol").map(|x| x.clamp(0, 1000)),
            shuffle: v["shuf"].as_bool(),
            context_id: v["ctx"].as_str().filter(|c| c.len() <= 120).map(str::to_owned),
            more: v["more"].as_bool().unwrap_or(true),
            device_id: text("deviceId"),
            device_name: text("deviceName"),
            at_ms: int("at").unwrap_or(server_now),
        })
    }

    /// The report as the room and the phone read it.
    pub fn to_wire(&self) -> Value {
        let mut v = json!({
            "items": self.items,
            "index": self.index,
            "positionMs": self.position_ms,
            "playing": self.playing,
            "at": self.at_ms,
            "more": self.more,
        });
        if self.duration_ms > 0 {
            v["durationMs"] = json!(self.duration_ms);
        }
        if let Some(vol) = self.volume {
            v["vol"] = json!(vol);
        }
        if let Some(s) = self.shuffle {
            v["shuf"] = json!(s);
        }
        if let Some(c) = &self.context_id {
            v["ctx"] = json!(c);
        }
        v
    }

    /// Everything whose change is worth telling at once. The position has [`jumped`].
    pub fn signature(&self) -> String {
        let ids: Vec<&str> = self.items.iter().map(|i| i.id.as_str()).collect();
        format!(
            "{}|{}|{:?}|{}|{:?}|{}",
            self.index,
            self.playing,
            self.shuffle,
            self.more,
            self.volume,
            ids.join(",")
        )
    }
}

/// The songs around `current` that fit in `max_chars` of JSON, and where the current one is among
/// them. Everything up to the current song always goes. The flag: whether any was left out behind.
pub fn window(
    items: &[NowItem],
    current: usize,
    ahead: usize,
    max_chars: usize,
) -> (Vec<NowItem>, usize, bool) {
    let first = current.saturating_sub(WINDOW_BEHIND);
    let last = (current + ahead + 1).min(items.len());
    let mut chars = 0;
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate().take(last).skip(first) {
        let size = serde_json::to_string(item).map_or(0, |s| s.encode_utf16().count() + 1);
        chars += size;
        if i > current && chars > max_chars {
            break;
        }
        out.push(item.clone());
    }
    let more = first + out.len() < items.len();
    (out, current - first, more)
}

/// Did the position move by something other than playback (a seek)?
pub fn jumped(last_pos: i64, last_at: i64, was_playing: bool, pos: i64, now: i64) -> bool {
    let expected = if was_playing { last_pos + (now - last_at).max(0) } else { last_pos };
    (pos - expected).abs() > DRIFT_TOLERANCE_MS
}

/// The other device to show: the one that plays (the newest if several do), else the newest report.
pub fn pick_remote<'a>(
    states: impl Iterator<Item = &'a NowState>,
    this_device: &str,
    server_now: i64,
) -> Option<&'a NowState> {
    states
        .filter(|s| !s.device_id.is_empty() && s.device_id != this_device)
        .max_by_key(|s| (s.playing && server_now - s.at_ms <= FRESH_MS, s.at_ms))
}

/// What [`should_show`] and [`should_pause_other`] look at.
#[derive(Debug, Clone, Copy)]
pub struct Situation {
    pub handoff: bool,
    pub connected: bool,
    pub local_playing: bool,
    /// Already shown right now.
    pub active: bool,
    pub since_control_ms: i64,
    pub since_local_played_ms: i64,
    pub server_now: i64,
}

/// Should this computer show and control `remote` instead of its own player?
pub fn should_show(remote: &NowState, this_device: &str, s: Situation) -> bool {
    if !s.handoff || !s.connected || s.local_playing {
        return false;
    }
    if remote.device_id.is_empty() || remote.device_id == this_device || remote.current().is_none()
    {
        return false;
    }
    if remote.playing {
        return s.server_now - remote.at_ms <= FRESH_MS;
    }
    // Paused: only while it is being controlled from here, and never over the song this computer
    // itself was playing a moment ago.
    let held_back = !s.active && (0..LOCAL_PAUSE_GRACE_MS).contains(&s.since_local_played_ms);
    !held_back && (0..CONTROL_HOLD_MS).contains(&s.since_control_ms)
}

/// Only one device sounds. True when the user just started this one while another was playing.
pub fn should_pause_other(
    remote: &NowState,
    this_device: &str,
    s: Situation,
    since_order_here_ms: i64,
    since_user_start_ms: i64,
) -> bool {
    s.local_playing
        && s.handoff
        && s.connected
        && !remote.device_id.is_empty()
        && remote.device_id != this_device
        && remote.playing
        && s.server_now - remote.at_ms <= FRESH_MS
        && since_order_here_ms > COMMAND_GRACE_MS
        && (0..=USER_START_WINDOW_MS).contains(&since_user_start_ms)
}

/// Puts a long queue order back together. It is applied whole: chunk by chunk, the first one to
/// reach an empty player would start a new queue. A chunk out of turn drops the order.
#[derive(Default)]
pub struct Chunks {
    order: Option<String>,
    expected: usize,
    items: Vec<NowItem>,
}

impl Chunks {
    pub fn offer(
        &mut self,
        order: String,
        index: usize,
        of: usize,
        items: Vec<NowItem>,
    ) -> Option<Vec<NowItem>> {
        if of <= 1 {
            *self = Self::default();
            return Some(items);
        }
        if index == 0 {
            *self = Self { order: Some(order), ..Self::default() };
        } else if self.order.as_ref() != Some(&order) || index != self.expected {
            *self = Self::default();
            return None;
        }
        self.items.extend(items);
        self.expected = index + 1;
        if self.expected < of {
            return None;
        }
        Some(std::mem::take(self).items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str) -> NowItem {
        NowItem { id: id.into(), title: id.into(), ..Default::default() }
    }

    fn remote(playing: bool, at: i64) -> NowState {
        NowState {
            items: vec![item("a")],
            playing,
            device_id: "phone".into(),
            at_ms: at,
            ..Default::default()
        }
    }

    const IDLE: Situation = Situation {
        handoff: true,
        connected: true,
        local_playing: false,
        active: false,
        since_control_ms: i64::MAX,
        since_local_played_ms: i64::MAX,
        server_now: 100_000,
    };

    #[test]
    fn a_report_reads_back_as_it_was_sent() {
        let mut s = remote(true, 5);
        s.duration_ms = 9_000;
        s.volume = Some(400);
        s.shuffle = Some(true);
        s.context_id = Some("OL:PLx".into());
        let mut wire = s.to_wire();
        wire["deviceId"] = json!("phone");
        assert_eq!(NowState::parse(&wire, 0), Some(s));
        assert_eq!(NowState::parse(&json!({"items": []}), 0), None);
    }

    #[test]
    fn the_position_moves_on_while_it_plays_and_stops_at_the_end() {
        let mut s = remote(true, 1_000);
        s.position_ms = 500;
        assert_eq!(s.estimated_position(3_000), 2_500);
        s.duration_ms = 2_000;
        assert_eq!(s.estimated_position(3_000), 2_000);
        s.playing = false;
        assert_eq!(s.estimated_position(3_000), 500);
    }

    #[test]
    fn the_window_keeps_the_current_song_and_says_whether_more_follows() {
        let items: Vec<NowItem> = (0..100).map(|i| item(&format!("song{i}"))).collect();
        let (w, at, more) = window(&items, 50, 10, NOW_ITEMS_CHARS);
        assert_eq!((w.len(), at, more), (16, 5, true));
        assert_eq!(w[at].id, "song50");
        let (w, at, more) = window(&items, 99, 10, NOW_ITEMS_CHARS);
        assert_eq!((w[at].id.as_str(), more), ("song99", false));
        // A budget too small for anything still carries the current song.
        let (w, at, more) = window(&items, 50, 10, 1);
        assert_eq!((w.len(), at, more), (6, 5, true));
    }

    #[test]
    fn a_seek_is_told_from_playback() {
        assert!(!jumped(1_000, 0, true, 6_000, 5_000));
        assert!(jumped(1_000, 0, true, 60_000, 5_000));
        assert!(!jumped(1_000, 0, false, 1_000, 5_000));
        assert!(jumped(9_000, 0, false, 0, 5_000));
    }

    #[test]
    fn the_device_that_plays_wins_over_a_newer_paused_one() {
        let mut playing = remote(true, 90_000);
        playing.device_id = "tv".into();
        let paused = remote(false, 99_000);
        let me = NowState { device_id: "me".into(), ..remote(true, 100_000) };
        let all = [playing, paused, me];
        assert_eq!(pick_remote(all.iter(), "me", 100_000).unwrap().device_id, "tv");
        // Gone quiet: the paused one is newer.
        assert_eq!(pick_remote(all.iter(), "me", 170_000).unwrap().device_id, "phone");
    }

    #[test]
    fn a_playing_device_is_shown_only_while_this_one_is_silent() {
        assert!(should_show(&remote(true, 90_000), "me", IDLE));
        assert!(!should_show(
            &remote(true, 90_000),
            "me",
            Situation { local_playing: true, ..IDLE }
        ));
        assert!(!should_show(&remote(true, 90_000), "me", Situation { handoff: false, ..IDLE }));
        assert!(!should_show(&remote(true, 90_000), "phone", IDLE));
        assert!(!should_show(&remote(true, 20_000), "me", IDLE), "gone quiet");
    }

    #[test]
    fn a_paused_device_is_shown_only_while_it_is_controlled_from_here() {
        let r = remote(false, 0);
        assert!(!should_show(&r, "me", IDLE));
        let controlled = Situation { since_control_ms: 1_000, ..IDLE };
        assert!(should_show(&r, "me", controlled));
        let paused_here = Situation { since_local_played_ms: 1_000, ..controlled };
        assert!(!should_show(&r, "me", paused_here));
        assert!(should_show(&r, "me", Situation { active: true, ..paused_here }));
    }

    #[test]
    fn only_the_users_own_start_silences_the_other_device() {
        let s = Situation { local_playing: true, ..IDLE };
        let r = remote(true, 90_000);
        assert!(should_pause_other(&r, "me", s, i64::MAX, 100));
        assert!(!should_pause_other(&r, "me", s, 1_000, 100), "it was told to play");
        assert!(!should_pause_other(&r, "me", s, i64::MAX, i64::MAX), "nobody pressed play");
        assert!(!should_pause_other(&remote(false, 90_000), "me", s, i64::MAX, 100));
    }

    #[test]
    fn a_long_order_is_applied_whole_and_in_turn() {
        let mut c = Chunks::default();
        assert_eq!(c.offer("1".into(), 0, 1, vec![item("a")]).unwrap().len(), 1);
        assert_eq!(c.offer("2".into(), 0, 2, vec![item("a")]), None);
        let whole = c.offer("2".into(), 1, 2, vec![item("b")]).unwrap();
        assert_eq!(whole.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(c.offer("3".into(), 0, 3, vec![item("a")]), None);
        assert_eq!(c.offer("3".into(), 2, 3, vec![item("c")]), None, "one went missing");
        assert_eq!(c.offer("3".into(), 1, 3, vec![item("b")]), None);
    }
}
