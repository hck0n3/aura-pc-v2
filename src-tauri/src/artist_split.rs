//! Who a song is by, out of the one line a file's tag has for it. Port of Android's
//! `localmedia/LocalArtistSplit.kt`: the same separators, the same names that are one act, and the
//! same two settings.

use std::sync::{LazyLock, OnceLock, RwLock};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::db::Db;

const SEPARATORS_SETTING: &str = "local_artist_separators";
const NAMES_SETTING: &str = "local_artist_names";

/// `(what is stored, how it is written, on from the start)`. "&" is off: many bands have it in
/// their name.
const SEPARATORS: [(&str, &str, bool); 7] = [
    ("semicolon", ";", true),
    ("slash", " / ", true),
    ("feat", " feat. ", true),
    ("ft", " ft. ", true),
    ("ampersand", " & ", false),
    ("comma", ", ", true),
    ("x", " x ", true),
];

/// Names that are one act, whatever they have in them.
const ONE_ACT: [&str; 30] = [
    "AC/DC",
    "Simon & Garfunkel",
    "Earth, Wind & Fire",
    "Crosby, Stills, Nash & Young",
    "Crosby, Stills & Nash",
    "Peter, Paul and Mary",
    "Tyler, The Creator",
    "Hall & Oates",
    "Daryl Hall & John Oates",
    "Mumford & Sons",
    "Iron & Wine",
    "Belle & Sebastian",
    "Above & Beyond",
    "Chase & Status",
    "Angus & Julia Stone",
    "Brooks & Dunn",
    "Sonny & Cher",
    "Sam & Dave",
    "Ike & Tina Turner",
    "Eric B. & Rakim",
    "Years & Years",
    "Chloe x Halle",
    "Wisin & Yandel",
    "Zion & Lennox",
    "Jesse & Joy",
    "Alexis & Fido",
    "Héctor & Tito",
    "Ángel & Khriz",
    "Jowell & Randy",
    "Andy & Lucas",
];

struct Rules {
    on: Vec<String>,
    names: Vec<(String, Regex)>,
    featuring: Option<Regex>,
}

impl Rules {
    fn new(on: Vec<String>, own: &[String]) -> Rules {
        let mut names: Vec<String> = ONE_ACT.iter().map(|n| n.to_lowercase()).collect();
        names.extend(own.iter().map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty()));
        // The longest first: "Crosby, Stills, Nash & Young" has shorter ones inside.
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        names.dedup();
        let names = names.into_iter().filter_map(|n| {
            let r = Regex::new(&format!("(?i){}", regex::escape(&n))).ok()?;
            Some((n, r))
        });
        let has = |key: &str| on.iter().any(|k| k == key);
        let words: Vec<&str> =
            [has("feat").then_some(r"feat\.?|featuring"), has("ft").then_some(r"ft\.?")]
                .into_iter()
                .flatten()
                .collect();
        let featuring = (!words.is_empty()).then(|| {
            Regex::new(&format!(r"(?i)(?:\s+|\s*[(\[]\s*)(?:{})\s+", words.join("|"))).unwrap()
        });
        Rules { names: names.collect(), featuring, on }
    }

    fn has(&self, key: &str) -> bool {
        self.on.iter().any(|k| k == key)
    }

    fn split<'a>(&self, raw: &'a str) -> Vec<&'a str> {
        static SLASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+/\s+").unwrap());
        static X: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s+x\s+").unwrap());
        static AND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+&\s+").unwrap());
        static SEMICOLON: LazyLock<Regex> = LazyLock::new(|| Regex::new(";").unwrap());
        static COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r",\s+").unwrap());
        static BAND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&|\band\b").unwrap());

        let mut whole: Vec<(usize, usize)> = Vec::new();
        if raw.contains(['&', '/', ',']) || self.names.len() > ONE_ACT.len() || raw.contains(" x ")
        {
            let lower = raw.to_lowercase();
            for (name, r) in self.names.iter().filter(|(n, _)| lower.contains(n.as_str())) {
                for m in r.find_iter(raw) {
                    let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
                    let inside = letter(raw[..m.start()].chars().next_back())
                        || letter(raw[m.end()..].chars().next());
                    let taken = whole.iter().any(|(a, b)| m.start() < *b && *a < m.end());
                    if !inside && !taken {
                        debug_assert!(!name.is_empty());
                        whole.push((m.start(), m.end()));
                    }
                }
            }
        }
        let free = |a: usize, b: usize| !whole.iter().any(|(from, to)| a < *to && *from < b);
        let cut = |parts: Vec<(usize, usize)>, by: &Regex, bands: bool| {
            let mut out = Vec::new();
            for (from, to) in parts {
                let mut at = from;
                for m in by.find_iter(&raw[from..to]) {
                    let (a, b) = (from + m.start(), from + m.end());
                    // "Kool & the Gang" is one band.
                    let band = bands
                        && raw[b..to].get(..4).is_some_and(|w| w.eq_ignore_ascii_case("the "));
                    if free(a, b) && !band {
                        out.push((at, a));
                        at = b;
                    }
                }
                out.push((at, to));
            }
            out
        };
        let mut parts = vec![(0, raw.len())];
        for (key, by) in [("semicolon", &*SEMICOLON), ("slash", &*SLASH)] {
            if self.has(key) {
                parts = cut(parts, by, false);
            }
        }
        if let Some(by) = &self.featuring {
            parts = cut(parts, by, false);
        }
        if self.has("x") {
            parts = cut(parts, &X, false);
        }
        if self.has("ampersand") {
            parts = cut(parts, &AND, true);
        }
        if self.has("comma") {
            parts = parts
                .into_iter()
                .flat_map(|(from, to)| {
                    // "A, B & C" can be a band, and "Tyler, The Creator" is one person.
                    let joined = BAND.find_iter(&raw[from..to]);
                    let joined = joined.into_iter().any(|m| free(from + m.start(), from + m.end()));
                    let pieces = cut(vec![(from, to)], &COMMA, false);
                    let the = |(a, b): &(usize, usize)| {
                        raw[*a..*b].get(..4).is_some_and(|w| w.eq_ignore_ascii_case("the "))
                    };
                    match joined || pieces.iter().any(the) {
                        true => vec![(from, to)],
                        false => pieces,
                    }
                })
                .collect();
        }
        let mut out: Vec<&str> =
            parts.into_iter().map(|(a, b)| bare(&raw[a..b])).filter(|p| !p.is_empty()).collect();
        if out.is_empty() {
            out.push(raw.trim());
        }
        out
    }
}

/// Without the bracket left of "(feat. Ana)".
fn bare(part: &str) -> &str {
    let part = part.trim();
    match part.chars().next_back() {
        Some(')') if !part.contains('(') => part[..part.len() - 1].trim(),
        Some(']') if !part.contains('[') => part[..part.len() - 1].trim(),
        _ => part,
    }
}

static RULES: OnceLock<RwLock<Rules>> = OnceLock::new();

fn rules() -> &'static RwLock<Rules> {
    let on = SEPARATORS.iter().filter(|(.., on)| *on).map(|(key, ..)| (*key).to_owned());
    RULES.get_or_init(|| RwLock::new(Rules::new(on.collect(), &[])))
}

/// Everyone a song is by, the one it is filed under first.
pub fn artists(raw: &str) -> Vec<&str> {
    rules().read().unwrap().split(raw)
}

// --- the settings -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Separator {
    key: &'static str,
    label: &'static str,
    on: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    separators: Vec<Separator>,
    /// The user's own names that are one act, and the ones that come with Aura.
    names: Vec<String>,
    included: Vec<&'static str>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Choice {
    separators: Vec<String>,
    names: Vec<String>,
}

fn saved(db: &Db) -> (Vec<String>, Vec<String>) {
    let list =
        |key: &str| -> Option<Vec<String>> { serde_json::from_str(&db.get_setting(key)?).ok() };
    let on = || SEPARATORS.iter().filter(|(.., on)| *on).map(|(key, ..)| (*key).to_owned());
    (
        list(SEPARATORS_SETTING).unwrap_or_else(|| on().collect()),
        list(NAMES_SETTING).unwrap_or_default(),
    )
}

pub fn view(db: &Db) -> View {
    let (on, names) = saved(db);
    let separator = |(key, label, _): (&'static str, &'static str, bool)| Separator {
        key,
        label,
        on: on.iter().any(|k| k == key),
    };
    View {
        separators: SEPARATORS.into_iter().map(separator).collect(),
        names,
        included: ONE_ACT.to_vec(),
    }
}

pub fn choose(db: &Db, choice: Choice) {
    let known = |k: &String| SEPARATORS.iter().any(|(key, ..)| key == k);
    let on: Vec<String> = choice.separators.into_iter().filter(known).collect();
    let mut names: Vec<String> = Vec::new();
    for name in choice.names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        if !names.iter().any(|had| had.to_lowercase() == name.to_lowercase()) {
            names.push(name.to_owned());
        }
    }
    db.set_setting(SEPARATORS_SETTING, &serde_json::to_string(&on).unwrap_or_default());
    db.set_setting(NAMES_SETTING, &serde_json::to_string(&names).unwrap_or_default());
    apply(db);
}

/// Read the user's choice, and file the songs that are there already by it when it is another one
/// than last time.
pub fn apply(db: &Db) {
    let (on, names) = saved(db);
    // Its number goes up when the rules themselves change.
    let stamp = format!("1|{}|{}", on.join(","), names.join("|").to_lowercase());
    *rules().write().unwrap() = Rules::new(on, &names);
    if db.get_setting("local_artists_filed").as_deref() != Some(&stamp) {
        db.file_by_artist();
        db.set_setting("local_artists_filed", &stamp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(on: &[&str], own: &[&str], raw: &str) -> Vec<String> {
        let own: Vec<String> = own.iter().map(|s| (*s).to_owned()).collect();
        let rules = Rules::new(on.iter().map(|s| (*s).to_owned()).collect(), &own);
        rules.split(raw).into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn artists_come_apart_and_bands_stay_whole() {
        let said = |raw: &str| artists(raw).join("|");
        assert_eq!(said("Bad Bunny feat. Jhayco"), "Bad Bunny|Jhayco");
        assert_eq!(said("Karol G (feat. Nicki Minaj)"), "Karol G|Nicki Minaj");
        assert_eq!(said("Ana; Beto / Carla"), "Ana|Beto|Carla");
        assert_eq!(said("Ana, Beto"), "Ana|Beto");
        assert_eq!(said("Ozuna x Anuel"), "Ozuna|Anuel");
        assert_eq!(said("Tyler, The Creator"), "Tyler, The Creator");
        assert_eq!(said("Earth, Wind & Fire, Ana"), "Earth, Wind & Fire|Ana");
        assert_eq!(said("AC/DC"), "AC/DC");
        assert_eq!(said("Ángel & Khriz ft. Gocho"), "Ángel & Khriz|Gocho");
        assert_eq!(said("Malcom X"), "Malcom X");
        assert_eq!(said("Uno, Dos & Tres"), "Uno, Dos & Tres");
        assert_eq!(said(" ; "), ";");
        assert_eq!(said(""), "");
    }

    #[test]
    fn the_users_choice_counts() {
        assert_eq!(with(&["ampersand"], &[], "Ana & Beto, Carla"), ["Ana", "Beto, Carla"]);
        assert_eq!(with(&["ampersand"], &[], "Kool & the Gang"), ["Kool & the Gang"]);
        assert_eq!(with(&["ampersand"], &["ana & beto"], "Ana & Beto & C"), ["Ana & Beto", "C"]);
        assert_eq!(with(&[], &[], "Ana; Beto feat. C"), ["Ana; Beto feat. C"]);
    }
}
