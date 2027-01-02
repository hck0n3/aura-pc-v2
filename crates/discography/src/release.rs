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

/// Whether a release dated `date` can be heard today: the stores list albums months before they are
/// out. One with no day is taken as out.
pub(crate) fn is_out(date: Option<&str>) -> bool {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    is_out_on(date, now.map_or(0, |d| d.as_secs() / 86_400))
}

fn is_out_on(date: Option<&str>, today: u64) -> bool {
    date.and_then(|d| d.get(..10)).is_none_or(|d| d <= iso_day(today).as_str())
}

/// The ISO date `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn iso_day(days: u64) -> String {
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{month:02}-{day:02}", yoe + era * 400 + u64::from(month <= 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_album_announced_for_later_is_not_out() {
        assert_eq!((iso_day(0).as_str(), iso_day(11_016).as_str()), ("1970-01-01", "2000-02-29"));
        let today = 20_811; // 2026-12-24
        assert_eq!(iso_day(today), "2026-12-24");
        assert!(!is_out_on(Some("2027-02-12T08:00:00Z"), today));
        assert!(is_out_on(Some("2026-12-24T08:00:00Z"), today));
        assert!(is_out_on(Some("2027"), today) && is_out_on(None, today));
    }
}
