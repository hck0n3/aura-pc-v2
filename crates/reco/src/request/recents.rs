//! What requests served in the last 45 minutes: asking the same thing again brings other songs. Port of
//! `MusicRequestRecents.kt`.

use std::collections::{HashSet, VecDeque};

const TTL_MS: i64 = 45 * 60 * 1000;
const MAX_TRACKED: usize = 300;

#[derive(Debug, Default)]
pub struct Recents {
    entries: VecDeque<(String, i64)>,
}

impl Recents {
    fn prune(&mut self, now_ms: i64) {
        while self.entries.len() > MAX_TRACKED
            || self.entries.front().is_some_and(|(_, at)| now_ms - at > TTL_MS)
        {
            self.entries.pop_front();
        }
    }

    pub fn mark_served<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>, now_ms: i64) {
        for id in ids {
            if !self.entries.iter().any(|(e, _)| e == id) {
                self.entries.push_back((id.to_string(), now_ms));
            }
        }
        self.prune(now_ms);
    }

    pub fn release_except(&mut self, keep: &HashSet<String>) {
        self.entries.retain(|(id, _)| keep.contains(id));
    }

    pub fn is_recent(&mut self, id: &str, now_ms: i64) -> bool {
        self.prune(now_ms);
        self.entries.iter().any(|(e, _)| e == id)
    }
}
