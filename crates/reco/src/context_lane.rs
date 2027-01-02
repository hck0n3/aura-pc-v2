//! Which songs keep a queue in its lane: language, faith and family of styles, on top of the exact
//! style. Port of `reco/ContextLane.kt`.

use std::collections::{BTreeSet, HashSet};

use unicode_normalization::UnicodeNormalization;

use crate::music_style::Styles;
use crate::rx;
use crate::style_continuity::{Verdict, COLLECTION_MIN_KNOWN};
use crate::title_language::{self, EN, ES, PT};
use crate::types::{counts, largest};

/// Written in another alphabet: the language is unknown, but it is none of ours.
pub const OTHER_SCRIPT: &str = "x";
pub const DOMINANT_SHARE: f64 = 0.8;
pub const MIN_DECIDED_COLLECTION: usize = 2;
const FAMILY_FLOOR: f64 = 0.15;
pub const MAX_TIER: u8 = 4;

#[rustfmt::skip]
const ES_EXTRA: &[&str] = &[
    "ya", "pa", "pal", "pero", "vamos", "tengo", "tienes", "tiene", "hacer", "hago", "dime", "dejame",
    "deja", "vuelve", "vuelvo", "libre", "libres", "guerrero", "guerreros", "fuego", "verdad", "camino",
    "fuerza", "bendicion", "bendecido", "bendito", "perdon", "milagro", "milagros", "esperanza",
    "testimonio", "sueno", "suenos", "tiempo", "calle", "calles", "barrio", "hermano", "hermanos", "hijo",
    "hija", "madre", "nadie", "fue", "fuimos", "noches", "luna", "tierra", "lluvia", "viento", "creo",
    "creer", "cancion", "canciones", "rimas", "barras", "libertad", "nuevo", "nueva", "viejo", "vieja",
    "primero", "confio", "confia", "sigo", "sigue", "alla", "alli", "aca", "asi", "entonces", "despues",
    "bajo", "hasta", "hacia", "cristiano", "cristiana", "cristianos", "cristianas", "escucha", "escuchame",
    "mirame", "ayuda", "ayudame", "salvame", "salvacion", "resucito", "resurreccion", "sanidad", "sanar",
    "cadenas", "cadena", "sangre", "cordero", "promesa", "promesas", "palabra", "tuyo", "tuya", "tuyos",
    "vivir", "vivire", "mujer", "hombre", "hombres", "nino", "ninos", "ojos", "manos", "nombre", "oye",
    "oyeme", "dale", "manana", "ayer", "jamas", "puedo", "puedes", "puede", "podemos", "sabes", "peligro",
    "miedo", "dolor", "lagrimas", "llorar", "sonrisa", "beso", "besos", "piel", "gracias", "bendiciones",
    "predica", "iglesia", "pueblo",
];

#[rustfmt::skip]
const EN_EXTRA: &[&str] = &[
    "gods", "god's", "still", "new", "free", "war", "fire", "light", "truth", "power", "blessed", "miracle",
    "miracles", "hope", "peace", "money", "girl", "boy", "back", "get", "got", "gonna", "wanna", "gotta",
    "ain't", "aint", "yeah", "street", "streets", "hood", "city", "town", "kids", "man", "men", "woman",
    "women", "mother", "father", "brother", "sister", "family", "home", "house", "world", "time", "day",
    "days", "dream", "dreams", "story", "death", "dead", "alive", "believe", "faith", "fear", "pain",
    "tears", "cry", "sing", "song", "songs", "rise", "fall", "fallen", "stand", "run", "fly", "higher",
    "highest", "savior", "saviour", "cross", "blood", "lamb", "throne", "kingdom", "promise", "promises",
    "word", "name", "heaven", "hell", "devil", "sins", "saved", "save", "redeemed", "chains", "broken",
    "healing", "healer", "mighty", "glory", "thank", "thanks", "thankful", "testimony", "anthem", "wake",
    "sleep", "walk", "walking", "talk", "talking", "church", "people", "freedom", "victory", "warrior",
    "warriors",
];

pub fn language_of_text(raw: &str) -> Option<&'static str> {
    if raw.trim().is_empty() {
        return None;
    }
    if is_other_script(raw) {
        return Some(OTHER_SCRIPT);
    }
    if let Some(l) = title_language::detect(raw) {
        return Some(l);
    }
    let lower = raw.to_lowercase();
    if lower.contains(['ñ', '¿', '¡']) || lower.contains("ción") || lower.contains("sión") {
        return Some(ES);
    }
    if lower.contains(['ã', 'õ']) || lower.contains("ção") || lower.contains("ões") {
        return Some(PT);
    }
    let plain: String =
        lower.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect();
    let plain = rx!(r"\((?:feat|ft|with|con)[^)]*\)").replace_all(&plain, " ");
    let plain = rx!(r"\[(?:feat|ft|with|con)[^\]]*\]").replace_all(&plain, " ");
    let (mut es, mut en) = (0, 0);
    for w in plain.split(|c: char| !(c.is_ascii_lowercase() || c == '\'')).filter(|w| w.len() > 1) {
        if ES_EXTRA.contains(&w) {
            es += 1;
        } else if EN_EXTRA.contains(&w) {
            en += 1;
        }
    }
    match (es, en) {
        (1.., 0) => Some(ES),
        (0, 1..) => Some(EN),
        _ => None,
    }
}

/// At least two letters, and half of the text, outside the Latin alphabet.
fn is_other_script(raw: &str) -> bool {
    let letters: Vec<char> = raw.chars().filter(|c| c.is_alphabetic()).collect();
    let latin = rx!(r"[\p{Latin}\p{Common}\p{Inherited}]");
    let mut buf = [0; 4];
    let foreign = letters
        .iter()
        .filter(|c| !c.is_ascii() && !crate::text::hit(latin, c.encode_utf8(&mut buf)))
        .count();
    foreign >= 2 && foreign * 2 >= letters.len()
}

/// `strong`: read in a title or learned from the artist's titles, not guessed from a genre.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LangEvidence {
    pub code: Option<String>,
    pub strong: bool,
}

pub fn candidate_language(
    title: Option<&str>,
    artist: Option<&str>,
    spanish_hint: bool,
) -> LangEvidence {
    match title.or(artist) {
        Some(code) => LangEvidence { code: Some(code.into()), strong: true },
        None if spanish_hint => LangEvidence { code: Some(ES.into()), strong: false },
        None => LangEvidence::default(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextLanguage {
    pub code: Option<String>,
    pub mixed: bool,
    pub weak: bool,
}

pub fn context_language(evidence: &[LangEvidence], min_decided: usize) -> ContextLanguage {
    let decided: Vec<String> =
        evidence.iter().filter(|e| e.strong).filter_map(|e| e.code.clone()).collect();
    let total = decided.len();
    if total >= min_decided && total > 0 {
        let Some((code, n)) = largest(&counts(decided)) else { return ContextLanguage::default() };
        return if code == OTHER_SCRIPT {
            ContextLanguage::default()
        } else if n as f64 / total as f64 >= DOMINANT_SHARE {
            ContextLanguage { code: Some(code), ..Default::default() }
        } else {
            ContextLanguage { mixed: true, ..Default::default() }
        };
    }
    let hints = evidence.iter().filter(|e| !e.strong && e.code.as_deref() == Some(ES)).count();
    if total == 0 && hints >= min_decided.max(1) && hints * 2 >= evidence.len() {
        return ContextLanguage { code: Some(ES.into()), mixed: false, weak: true };
    }
    ContextLanguage::default()
}

/// One or two songs of a short list say the style when they agree and are at least half of it.
pub fn few_known_styles(tracks: &[Option<String>]) -> Styles {
    let known: Vec<&String> = tracks.iter().flatten().collect();
    let agree = known.windows(2).all(|w| w[0] == w[1]);
    if known.is_empty()
        || known.len() >= COLLECTION_MIN_KNOWN
        || known.len() * 2 < tracks.len()
        || !agree
    {
        return Styles::new();
    }
    Styles::from([known[0].clone()])
}

pub type Families = BTreeSet<String>;

/// The families of a context whose exact style is unknown.
pub fn family_hint(styles: &Styles, tracks: &[Option<String>]) -> Families {
    let known: Vec<String> = tracks.iter().flatten().cloned().collect();
    if !styles.is_empty() || known.is_empty() || known.len() * 2 < tracks.len() {
        return Families::new();
    }
    let total = known.len() as f64;
    counts(known)
        .into_iter()
        .filter(|(_, n)| *n as f64 / total >= FAMILY_FLOOR)
        .map(|(f, _)| f)
        .collect()
}

/// The family most of the songs by the seed's own circle belong to.
pub fn circle_families(
    songs: &[(Vec<String>, Option<String>)],
    circle: &HashSet<String>,
    window: usize,
    min_known: usize,
    share: f64,
) -> Families {
    let known: Vec<String> = songs
        .iter()
        .filter(|(artists, _)| artists.iter().any(|a| circle.contains(&crate::types::key(a))))
        .take(window)
        .filter_map(|(_, f)| f.clone())
        .collect();
    let total = known.len();
    if total < min_known {
        return Families::new();
    }
    largest(&counts(known))
        .filter(|(_, n)| *n as f64 / total as f64 >= share)
        .map(|(f, _)| Families::from([f]))
        .unwrap_or_default()
}

/// What a queue holds on to.
#[derive(Debug, Clone, Default)]
pub struct Lane {
    pub language: Option<String>,
    pub mixed: bool,
    pub christian: bool,
    pub families: Families,
    pub styles_known: bool,
    pub family_from_seed: bool,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub verdict: Verdict,
    pub language: LangEvidence,
    pub family: Option<String>,
    pub christian: bool,
    /// Found by a search that named no style, and its family is unknown.
    pub generic_unknown: bool,
    /// Only its language matched.
    pub language_only: bool,
}

/// How far a song is from the lane: 0 fits in all, 4 barely, `None` does not belong.
pub fn tier(lane: &Lane, c: &Candidate) -> Option<u8> {
    if c.verdict == Verdict::Off {
        return None;
    }
    let same_language = c.language.code == lane.language;
    if lane.language.is_some() && c.language.code.is_some() && !same_language && c.language.strong {
        return None;
    }
    let family_in = c.family.as_ref().map(|f| lane.families.contains(f));
    if !lane.families.is_empty() && family_in == Some(false) {
        return None;
    }
    if lane.christian && !c.christian {
        return None;
    }
    let family_same = family_in == Some(true) && !lane.styles_known;
    let language_alone = c.language_only
        && c.family.is_none()
        && lane.family_from_seed
        && !lane.families.is_empty()
        && !lane.styles_known;
    let matched = c.verdict == Verdict::Match && !c.generic_unknown && !language_alone;
    let language_proven = lane.language.is_none() || same_language;
    Some(match (matched || family_same, language_proven) {
        (true, true) => u8::from(!matched && !lane.family_from_seed),
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    })
}

/// Songs that are not proven only fill up to `enough`.
pub fn cap_unproven<T>(kept: Vec<T>, tier_of: impl Fn(&T) -> Option<u8>, enough: usize) -> Vec<T> {
    let proven = |t: &T| tier_of(t).unwrap_or(0) <= 1;
    let mut room = enough.saturating_sub(kept.iter().filter(|t| proven(t)).count());
    kept.into_iter()
        .filter(|t| {
            proven(t) || {
                let fits = room > 0;
                room = room.saturating_sub(1);
                fits
            }
        })
        .collect()
}

/// With a known style only its songs stay, or those vouched for from the start.
pub fn keep_style<T: Clone>(
    kept: Vec<T>,
    tier_of: impl Fn(&T) -> Option<u8>,
    from_start: impl Fn(&T) -> bool,
    spare: &[T],
    hold_empty: bool,
) -> Vec<T> {
    let right: Vec<T> =
        kept.iter().filter(|t| tier_of(t).unwrap_or(0) <= 1 || from_start(t)).cloned().collect();
    if !right.is_empty() {
        return right;
    }
    let vouched: Vec<T> =
        spare.iter().filter(|t| from_start(t)).take(kept.len().max(1)).cloned().collect();
    if !vouched.is_empty() || hold_empty {
        vouched
    } else {
        kept
    }
}

/// The weakest of the doubtful songs, which leave while enough others stay.
pub fn weakest_to_drop(
    steps: &[u8],
    family_fit: &[bool],
    staying: usize,
    enough: usize,
) -> HashSet<usize> {
    let mut order: Vec<usize> = (0..steps.len()).collect();
    order.sort_by_key(|i| (steps[*i], !family_fit[*i]));
    order.into_iter().skip(enough.saturating_sub(staying)).collect()
}

/// The nearest songs, opening one step at a time until there are `enough`.
pub fn choose(tiers: &[Option<u8>], christian_first: &[bool], enough: usize) -> Vec<usize> {
    let mut cutoff = 0;
    let mut count = 0;
    for step in 0..=MAX_TIER {
        count += tiers.iter().filter(|t| **t == Some(step)).count();
        cutoff = step;
        if count >= enough {
            break;
        }
    }
    let mut kept: Vec<usize> =
        (0..tiers.len()).filter(|i| tiers[*i].is_some_and(|t| t <= cutoff)).collect();
    kept.sort_by_key(|i| (tiers[*i], !christian_first[*i]));
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lane() -> Lane {
        Lane {
            language: Some(ES.into()),
            styles_known: true,
            family_from_seed: true,
            ..Default::default()
        }
    }

    fn song(verdict: Verdict, code: Option<&str>) -> Candidate {
        Candidate {
            verdict,
            language: candidate_language(code, None, false),
            family: None,
            christian: false,
            generic_unknown: false,
            language_only: false,
        }
    }

    #[test]
    fn another_language_never_enters_and_an_unknown_one_waits_behind() {
        assert_eq!(tier(&lane(), &song(Verdict::Match, Some(ES))), Some(0));
        assert_eq!(tier(&lane(), &song(Verdict::Match, None)), Some(1));
        assert_eq!(tier(&lane(), &song(Verdict::Unknown, Some(ES))), Some(2));
        assert_eq!(tier(&lane(), &song(Verdict::Match, Some(EN))), None);
        assert_eq!(tier(&lane(), &song(Verdict::Off, Some(ES))), None);
    }

    #[test]
    fn opens_only_as_far_as_needed() {
        let tiers = [Some(2), Some(0), None, Some(1), Some(0)];
        assert_eq!(choose(&tiers, &[false; 5], 2), [1, 4]);
        assert_eq!(choose(&tiers, &[false; 5], 3), [1, 4, 3]);
    }

    #[test]
    fn reads_the_language_of_short_titles() {
        assert_eq!(language_of_text("Corazón de Niño"), Some(ES));
        assert_eq!(language_of_text("Ночь и день"), Some(OTHER_SCRIPT));
        assert_eq!(language_of_text("Broken Chains"), Some(EN));
        assert_eq!(language_of_text("X"), None);
    }
}
