//! «Mi gusto» by hand: artists the listener pinned, and artists whose history was forgotten. Port of
//! `reco/ArtistTasteEdits.kt`.

use crate::types::{non_blank, Prefs};

const KEY_PINS: &str = "pins";
const KEY_FORGOTTEN: &str = "forgotten";
pub const MAX_PINS: usize = 20;
pub const MAX_FORGOTTEN: usize = 300;
const MAX_NAME_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: Option<String>,
    pub name: String,
    pub at_ms: i64,
}

impl Entry {
    pub fn matches(&self, id: Option<&str>, name: Option<&str>) -> bool {
        if let (Some(mine), Some(theirs)) = (&self.id, non_blank(id)) {
            return mine == theirs;
        }
        name_key(name).is_some_and(|k| Some(k) == name_key(Some(&self.name)))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Edits {
    pub pins: Vec<Entry>,
    pub forgotten: Vec<Entry>,
}

impl Edits {
    pub fn read(prefs: &Prefs) -> Self {
        Self {
            pins: decode(prefs.get(KEY_PINS).map_or("", String::as_str)),
            forgotten: decode(prefs.get(KEY_FORGOTTEN).map_or("", String::as_str)),
        }
    }

    pub fn write(&self, prefs: &mut Prefs) {
        prefs.insert(KEY_PINS.into(), encode(&self.pins));
        prefs.insert(KEY_FORGOTTEN.into(), encode(&self.forgotten));
    }

    pub fn is_pinned(&self, id: Option<&str>, name: Option<&str>) -> bool {
        self.pins.iter().any(|p| p.matches(id, name))
    }

    pub fn forgotten_at(&self, id: Option<&str>, name: Option<&str>) -> Option<i64> {
        let id = non_blank(id);
        let by_id = self.forgotten.iter().filter(|e| id.is_some() && e.id.as_deref() == id);
        if let Some(at) = by_id.map(|e| e.at_ms).max() {
            return Some(at);
        }
        let k = name_key(name)?;
        let named =
            || self.forgotten.iter().filter(|e| name_key(Some(&e.name)).as_ref() == Some(&k));
        let at = named().map(|e| e.at_ms).max()?;
        (id.is_none() || named().any(|e| e.id.is_none())).then_some(at)
    }

    /// A play, like or skip from before the artist was forgotten no longer counts.
    pub fn forgets(&self, id: Option<&str>, name: Option<&str>, at_ms: i64) -> bool {
        self.forgotten_at(id, name).is_some_and(|f| at_ms < f)
    }

    pub fn forgets_undated(&self, id: Option<&str>, name: Option<&str>) -> bool {
        self.forgotten_at(id, name).is_some()
    }

    /// `None` when all the pins are taken.
    pub fn pinned(&self, id: Option<&str>, name: &str, now_ms: i64) -> Option<Edits> {
        let clean = clean_name(name);
        let id = clean_id(id);
        if (clean.is_empty() && id.is_none()) || self.is_pinned(id.as_deref(), Some(&clean)) {
            return Some(self.clone());
        }
        if self.pins.len() >= MAX_PINS {
            return None;
        }
        let mut next = self.clone();
        next.forgotten.retain(|e| !e.matches(id.as_deref(), Some(&clean)));
        next.pins.push(Entry { id, name: clean, at_ms: now_ms });
        Some(next)
    }

    pub fn unpinned(&self, id: Option<&str>, name: &str) -> Edits {
        let mut next = self.clone();
        next.pins.retain(|e| !e.matches(id, Some(name)));
        next
    }

    pub fn forgot(&self, id: Option<&str>, name: &str, now_ms: i64) -> Edits {
        let clean = clean_name(name);
        let id = clean_id(id);
        if clean.is_empty() && id.is_none() {
            return self.clone();
        }
        let mut next = self.clone();
        next.pins.retain(|e| !e.matches(id.as_deref(), Some(&clean)));
        next.forgotten.retain(|e| !e.matches(id.as_deref(), Some(&clean)));
        next.forgotten.push(Entry { id, name: clean, at_ms: now_ms });
        next.forgotten.sort_by_key(|e| e.at_ms);
        let drop = next.forgotten.len().saturating_sub(MAX_FORGOTTEN);
        next.forgotten.drain(..drop);
        next
    }
}

pub fn name_key(name: Option<&str>) -> Option<String> {
    let k = name?.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    (!k.is_empty()).then_some(k)
}

fn clean_name(name: &str) -> String {
    let flat =
        name.split(['\t', '\r', '\n']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    flat.trim().chars().take(MAX_NAME_CHARS).collect()
}

fn clean_id(id: Option<&str>) -> Option<String> {
    let id = id?.replace(['\t', '\r', '\n'], "").trim().to_owned();
    (!id.is_empty()).then_some(id)
}

fn encode(entries: &[Entry]) -> String {
    entries
        .iter()
        .map(|e| format!("{}\t{}\t{}", e.id.as_deref().unwrap_or(""), clean_name(&e.name), e.at_ms))
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|line| {
            let p: Vec<&str> = line.split('\t').collect();
            if p.len() != 3 {
                return None;
            }
            let at_ms = p[2].parse().ok()?;
            let id = non_blank(Some(p[0])).map(str::to_owned);
            if id.is_none() && p[1].trim().is_empty() {
                return None;
            }
            Some(Entry { id, name: p[1].into(), at_ms })
        })
        .collect()
}
