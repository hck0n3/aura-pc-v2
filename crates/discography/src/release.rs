//! A release as a store lists it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::titles::{is_live, store_title, ReleaseKind};

/// `sp:` and `dz:` say which store's id follows; Apple's carry the storefront, `ap:us:`.
pub const APPLE: &str = "ap:";
pub const SPOTIFY: &str = "sp:";
pub const DEEZER: &str = "dz:";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub id: String,
    pub title: String,
    pub year: Option<i32>,
    /// ISO day, when the store gives one.
    pub date: Option<String>,
    pub artwork: Option<String>,
    pub kind: Option<ReleaseKind>,
    /// Who it is credited to; only on a guest record.
    pub credit: Option<String>,
    /// That credit artist by artist, when the store separates them.
    pub lead: Option<Vec<String>>,
}

impl Release {
    pub fn new(id: String, title: &str, year: Option<i32>) -> Self {
        Self {
            id,
            title: title.trim().to_owned(),
            year,
            date: None,
            artwork: None,
            kind: None,
            credit: None,
            lead: None,
        }
    }

    pub fn is_live(&self) -> bool {
        is_live(&self.title)
    }

    /// Its title as iTunes writes it, so the one set of title rules covers every store.
    pub fn itunes_title(&self) -> String {
        store_title(&self.title, self.kind)
    }

    pub fn store(&self) -> &str {
        self.id.split_once(':').map_or("", |(s, _)| s)
    }

    /// When it came out, as far as is known; sorts as text.
    pub fn when(&self) -> Option<String> {
        self.date.clone().or_else(|| self.year.map(|y| y.to_string()))
    }
}

/// One track of a store's release.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub title: String,
    pub artists: Vec<String>,
    pub ms: Option<u64>,
}

// --- reading their JSON ----------------------------------------------------------------------

pub(crate) fn text(v: &Value, pointer: &str) -> Option<String> {
    let s = match v.pointer(pointer)? {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

pub(crate) fn number(v: &Value, pointer: &str) -> Option<u64> {
    text(v, pointer)?.parse().ok()
}

pub(crate) fn rows<'a>(v: &'a Value, pointer: &str) -> &'a [Value] {
    v.pointer(pointer).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// The year an ISO date starts with.
pub(crate) fn year(date: &str) -> Option<i32> {
    date.get(..4)?.parse().ok().filter(|y| *y > 0)
}

pub(crate) fn distinct<T, K: std::hash::Hash + Eq>(items: Vec<T>, key: impl Fn(&T) -> K) -> Vec<T> {
    let mut seen = std::collections::HashSet::new();
    items.into_iter().filter(|i| seen.insert(key(i))).collect()
}
