//! What makes two titles the same release. Every key and rule here is Aura for Android's own
//! (`iTunesDiscography.normalizeTitle`, `ArtistDiscography.fold`, `reconKey`, `ArtistExtraSources`),
//! so both apps agree on which releases an artist already has and which are missing.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).expect("a constant"));
    };
}

/// Added to a live or acoustic edition's key: it is another recording, never the studio album.
pub const LIVE_MARKER: &str = "|live";

re!(MARKS, r"\p{Mn}+");
re!(NOT_WORD, r"[^\p{L}\p{N}]+");

/// Lowercase, without accents, every run of anything else as one space.
pub fn fold(text: &str) -> String {
    let nfd: String = text.to_lowercase().nfd().collect();
    NOT_WORD.replace_all(&MARKS.replace_all(&nfd, ""), " ").trim().to_owned()
}

re!(PARENTHETICAL, r"\(.*?\)");
re!(BRACKETED, r"\[.*?\]");
re!(
    EDITION_SUFFIX,
    r"\s*[-–—]\s*(ep|single|deluxe|remaster(ed)?|edition|expanded|bonus|version)\b.*$"
);
re!(NON_WORD, r"[^\p{L}\p{Nd} ]");
// A marker after a real separator (with a venue or a date behind it), or the multi-word Spanish
// forms with none, at the very end. A bare "live" is left alone: "Long Live" is a title.
re!(
    LIVE_EDITION_SUFFIX,
    concat!(
        r"([\p{L}\p{Nd}])(?:",
        r"(?:\s+[-–—]\s*|\s*[:,]\s*)",
        r"(?:en\s*vivo|en\s*directo|en\s*concierto|unplugged|ac[uú]stico|acoustic|live|directo)\b",
        r"(?:\s+(?:(?:desde|en|at|from|in|@)\b|\d).*)?",
        r"|\s+(?:en\s*vivo|en\s*directo|en\s*concierto)\b",
        r")\s*$"
    )
);

fn squeeze(s: &str) -> String {
    NON_WORD.replace_all(s, " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "Privé - EP", "Privé (Deluxe)" and "Privé" all give one key.
pub fn normalize_title(raw: &str) -> String {
    let lower = raw.to_lowercase();
    let base = PARENTHETICAL.replace_all(&lower, " ");
    let base = BRACKETED.replace_all(&base, " ");
    let base = EDITION_SUFFIX.replace(&base, " ").into_owned();
    let stripped = squeeze(&LIVE_EDITION_SUFFIX.replace(&base, "$1 "));
    // A title that is nothing but a marker ("En Vivo") keeps it: an empty key would merge them all.
    if stripped.is_empty() {
        squeeze(&base)
    } else {
        stripped
    }
}

re!(
    LIVE_ACOUSTIC,
    concat!(
        r"(?i)\b(en\s*vivo|ao\s*vivo|en\s*directo|live|directo|unplugged|ac[uú]stico|acoustic|en\s*concierto)\b",
        r"|[-–—(\[]\s{0,2}el\s*concierto\b"
    )
);

/// The one key the whole completion uses: the normalized title, live editions apart.
pub fn recon_key(raw: &str) -> String {
    let base = normalize_title(raw);
    if LIVE_ACOUSTIC.is_match(raw) {
        base + LIVE_MARKER
    } else {
        base
    }
}

pub fn plain_key(key: &str) -> &str {
    key.strip_suffix(LIVE_MARKER).unwrap_or(key)
}

pub fn is_live(raw: &str) -> bool {
    LIVE_ACOUSTIC.is_match(raw)
}

/// The candidate is a live edition exactly when the release asked for (`requested_key`) is.
pub fn matches_liveness(candidate: &str, requested_key: &str) -> bool {
    is_live(candidate) == requested_key.ends_with(LIVE_MARKER)
}

/// `title` is the release `target` (a normalized title). Only long titles may contain each other:
/// a single "Amor" is not the album "Lenguaje de Amor".
pub fn title_match(title: &str, target: &str) -> bool {
    let yt = normalize_title(title);
    yt == target
        || (target.chars().count() >= 6
            && !yt.is_empty()
            && (yt.contains(target) || target.contains(&yt)))
}

re!(INSTRUMENTAL, r"(?i)\b(instrumental|karaoke|backing track|playback|pistas)\b");
re!(
    INSTRUMENTAL_EDITION_PART,
    concat!(
        r"(?i)(\s[-–—]\s*|:\s*)[^-–—:()\[\]]*\b(instrumental|karaoke|backing track|playback|pistas)\b[^-–—:()\[\]]*$",
        r"|[(\[][^()\[\]]*\b(instrumental|karaoke|backing track|playback|pistas)\b[^()\[\]]*[)\]]"
    )
);

pub fn is_instrumental(title: &str) -> bool {
    INSTRUMENTAL.is_match(title)
}

/// The instrumental EDITION of another release ("UNO (Pistas Originales)"), not a release that is
/// instrumental by itself ("Instrumental Worship, Vol. 3").
pub fn is_instrumental_edition(title: &str) -> bool {
    is_instrumental(title)
        && !is_instrumental(&normalize_title(&INSTRUMENTAL_EDITION_PART.replace_all(title, " ")))
}

re!(EP_OR_SINGLE, r"(?i)[-–—]\s*(ep|single)\b|\((?:ep|single)\)");

/// The store marks `title` as an EP or a single ("Privé - EP").
pub fn is_ep_or_single(title: &str) -> bool {
    EP_OR_SINGLE.is_match(title)
}

/// A Spotify or Deezer release under the name iTunes would give it.
pub fn store_title(name: &str, kind: Option<ReleaseKind>) -> String {
    match kind {
        _ if is_ep_or_single(name) => name.to_owned(),
        Some(ReleaseKind::Single) => format!("{name} - Single"),
        Some(ReleaseKind::Ep) => format!("{name} - EP"),
        _ => name.to_owned(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ReleaseKind {
    Album,
    Ep,
    Single,
    Compilation,
}

re!(SINGLE_OR_EP_SUFFIX, r"(?i)\s+-\s+(?:Single|EP)\s*$");

/// A store's title as YouTube Music writes it.
pub fn display_title(title: &str) -> String {
    SINGLE_OR_EP_SUFFIX.replace(title, "").trim().to_owned()
}

re!(RELEASE_TYPE_TAIL, r"(?i)\s*(?:[-–—]\s*(?:ep|single)|\((?:ep|single)\))\s*$");

/// The name a release is told by: "How Can It Be - EP" is the album "How Can It Be", and another
/// version ("X (Acoustic)") is another name.
pub fn release_name(title: &str) -> String {
    fold(&RELEASE_TYPE_TAIL.replace(title, ""))
}

pub fn album_key(raw: &str) -> String {
    fold(&normalize_title(raw))
}

/// The same title once edition words are dropped, or whole when the stores bracket it differently.
pub fn same_title(store: &str, yt: &str) -> bool {
    let key = album_key(store);
    if !key.is_empty() && key == album_key(yt) {
        return true;
    }
    let whole = fold(&display_title(store));
    !whole.is_empty() && whole == fold(yt)
}

re!(BRACKETED_PART, r"[(\[]([^)\]]*)[)\]]");
re!(VERSION_WORD, r"\b(?:version|remix|mix|edit|instrumental|acapella|karaoke|demo|sped|slowed)\b");
re!(CREDIT_WORD, r"^(?:feat|ft|featuring|with|con)\b");
re!(NUMBER, r"^\d+(?:st|nd|rd|th)?$");
pub(crate) const EDITION_WORDS: &[&str] = &[
    "deluxe",
    "edition",
    "edicion",
    "version",
    "remaster",
    "remastered",
    "remasterizado",
    "remasterizada",
    "expanded",
    "bonus",
    "track",
    "tracks",
    "anniversary",
    "aniversario",
    "special",
    "especial",
];

/// What a title's brackets say about WHICH recording it is: "(Versión Cumbia)", "[Remix]". Edition
/// words and liveness are no version.
pub fn version_markers(raw: &str) -> BTreeSet<String> {
    BRACKETED_PART
        .captures_iter(raw)
        .filter_map(|c| {
            let part = &c[1];
            let words = fold(part);
            if words.is_empty() || is_live(part) {
                None
            } else if CREDIT_WORD.is_match(&words) {
                Some("feat".to_owned())
            } else if !VERSION_WORD.is_match(&words)
                || words.split(' ').all(|w| EDITION_WORDS.contains(&w) || NUMBER.is_match(w))
            {
                None
            } else {
                Some(words)
            }
        })
        .collect()
}

re!(VERSION_PLURAL, r"(?i)\b(re)?(mix|edit|version)(?:e?s)\b");

/// [`version_markers`] with "Remixes" read as "Remix" and the guests aside.
pub(crate) fn store_version(title: &str) -> BTreeSet<String> {
    let mut v = version_markers(&VERSION_PLURAL.replace_all(title, "$1$2"));
    v.remove("feat");
    v
}

re!(
    ALT_VERSION,
    concat!(
        r"\b(?:karaoke|pistas?|playback|instrumental(?:es)?|covers?|tributo|tribute|homenaje|homenagem|8d|slowed|sped up|speed up|",
        r"reverb|nightcore|acapella|a cappella|minus one|sin voz|sem voz)\b"
    )
);

/// Karaoke, covers, slowed uploads: another version of the songs, not the record.
pub fn is_alt_version(title: &str) -> bool {
    ALT_VERSION.is_match(&fold(title))
}

pub(crate) fn has_words(text: &str, words: &str) -> bool {
    !words.is_empty() && format!(" {text} ").contains(&format!(" {words} "))
}

re!(FIRST_VOLUME, r"(?i)^(.*?)[\s,]*\(?\s*vol(?:ume|\.)?\s*(?:1|i|one)\s*\)?$");

/// "La Locura, Vol. 1" -> "La Locura"; `None` for any other title.
pub fn without_first_volume(title: &str) -> Option<String> {
    let title = display_title(title);
    let bare = FIRST_VOLUME.captures(&title)?[1].trim().to_owned();
    (!album_key(&bare).is_empty()).then_some(bare)
}

// --- whose release it is ---------------------------------------------------------------------

re!(CREDIT_SPLIT, r"(?i)\s*(?:,|&|\by\b|\band\b|\bx\b|\bwith\b|\bcon\b)\s*");

pub(crate) fn credit_parts(credit: &str) -> Vec<&str> {
    CREDIT_SPLIT.split(credit).collect()
}

/// Every artist one credit line names, folded, and the whole line.
pub fn credit_names(credit: &str) -> BTreeSet<String> {
    credit_parts(credit).into_iter().chain([credit]).map(fold).filter(|n| !n.is_empty()).collect()
}

re!(CO_CREDIT, r"(?i)\s*(?:[,&]|\b(?:y|and|x|with|con|feat|ft|featuring)\b\.?)\s*");

fn name_words(name: &str) -> Vec<String> {
    let folded = fold(name);
    let words: Vec<String> =
        folded.split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect();
    let mut kept = words.clone();
    while kept.last().is_some_and(|w| w.chars().all(|c| c.is_ascii_digit())) {
        kept.pop();
    }
    if kept.is_empty() {
        words
    } else {
        kept
    }
}

/// A store release credited to `credit` is `artist`'s own: the same name, or the name that leads a
/// joint credit. "Selena Gomez" is not "Selena". A credit naming nobody counts.
pub fn credited_to(credit: &str, artist: &str) -> bool {
    let credited = name_words(credit);
    if credited.is_empty() {
        return true;
    }
    let lead = |n: &str| name_words(CO_CREDIT.splitn(n, 2).next().unwrap_or(n));
    let wanted = name_words(artist);
    credited == wanted || lead(credit) == wanted || credited == lead(artist)
}

re!(GUEST_PART, r"(?i)[(\[]\s*(?:feat\.?|ft\.?|featuring)\s+([^)\]]+)[)\]]");

/// The title's "(feat. …)" names `artist`: a guest spot, not a release of theirs.
pub(crate) fn names_guest(title: &str, artist: &str) -> bool {
    let names: Vec<String> =
        [fold(artist), album_key(artist)].into_iter().filter(|n| !n.is_empty()).collect();
    GUEST_PART.captures_iter(title).any(|c| {
        let guests = fold(&c[1]);
        names.iter().any(|n| has_words(&guests, n))
    })
}

re!(GUEST_CREDIT, r"(?i)(?:\s+|\s*[(\[]\s*)(?:feat\.?|ft\.?|featuring|with|con)[\s.]");

/// A credit line up to where its guests start.
pub(crate) fn credit_head(credit: &str) -> &str {
    GUEST_CREDIT.find(credit).map_or(credit, |m| &credit[..m.start()])
}

re!(NO_PROOF_TITLE, r"^(?:intro|outro|interlude|interludio|skit)(?: \d+)?$");

/// A catalogue found by the artist's NAME is this artist's: it shares at least two titles with what
/// YouTube Music lists as theirs, not counting their own name or an intro. Namesakes share one by
/// chance; a discography that lacks something beats one with a stranger's records in it.
pub fn proven_same_artist<'a>(
    source: impl IntoIterator<Item = &'a str>,
    own: impl IntoIterator<Item = &'a str>,
    artist: &str,
) -> bool {
    let keys = |it: &mut dyn Iterator<Item = &'a str>| -> BTreeSet<String> {
        it.map(|t| album_key(&display_title(t))).filter(|k| !k.is_empty()).collect()
    };
    let source = keys(&mut source.into_iter());
    let own = keys(&mut own.into_iter());
    let name = album_key(artist);
    source.iter().filter(|k| own.contains(*k) && **k != name && !NO_PROOF_TITLE.is_match(k)).count()
        >= 2
}

re!(
    COMPILATION_TITLE,
    concat!(
        r"\b(?:best|greatest|hits|essential|essentials|collection|anthology|gold|complete|vol|volume|definitive|ultimate|",
        r"number ones|retrospective|classic|exitos|lo mejor|coleccion|antologia|grandes)\b|\bthe \w+ years\b"
    )
);

pub fn looks_like_compilation(title: &str) -> bool {
    COMPILATION_TITLE.is_match(&fold(title))
}

re!(
    SURE_COMPILATION_TITLE,
    concat!(
        r"\b(?:essentials?|esenciales|best of|greatest hits|grandes exitos|\d+ exitos|collection|coleccion|anthology|antologia)\b|",
        r"\bserie (?:platino|oro|gold|diamante)\b|\bthe \w+ years\b"
    )
);

pub fn is_compilation_title(title: &str, artist: &str) -> bool {
    let folded = fold(title);
    let artist = fold(artist);
    SURE_COMPILATION_TITLE.is_match(&folded)
        || (!artist.is_empty() && has_words(&folded, &format!("lo mejor de {artist}")))
}

/// The writings of `title` that tell a namesake's album apart: Cyrillic, Greek, Arabic, Hebrew,
/// Thai, the East Asian scripts (one mark) and the Baltic/Slavic Latin letters (one mark).
pub fn writing_marks(title: &str) -> BTreeSet<&'static str> {
    title
        .to_lowercase()
        .chars()
        .filter_map(|c| match c as u32 {
            _ if "ąčęėįšųūžłćńśźżřďěňťůĺľŕőűđăășşțţğıāēģīķļņ".contains(c) => {
                Some("latin-extended")
            }
            _ if !c.is_alphabetic() => None,
            0x0370..=0x03FF | 0x1F00..=0x1FFF => Some("greek"),
            0x0400..=0x052F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => {
                Some("cyrillic")
            }
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => Some("hebrew"),
            0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF => Some("arabic"),
            0x0E00..=0x0E7F => Some("thai"),
            0x1100..=0x11FF
            | 0x2E80..=0x2FDF
            | 0x3005..=0x3007
            | 0x3040..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7FF
            | 0xF900..=0xFAFF
            | 0xFF66..=0xFFDC
            | 0x20000..=0x323AF => Some(EAST_ASIAN),
            _ => None,
        })
        .collect()
}

pub const EAST_ASIAN: &str = "east-asian";

// --- track counts ----------------------------------------------------------------------------

/// What the stores know of a release's length, by normalized title.
#[derive(Default, Debug)]
pub struct TrackCounts {
    /// The fullest edition. Only ranks candidates.
    pub expected: HashMap<String, u32>,
    /// The smallest legitimate edition. What an upload is accepted against.
    pub floor: HashMap<String, u32>,
    /// Releases that are instrumental by themselves.
    pub instrumental: BTreeSet<String>,
    /// Titles a store lists as an album (not only as a single or an EP).
    pub albums: BTreeSet<String>,
}

impl TrackCounts {
    pub fn of<'a>(releases: impl IntoIterator<Item = (&'a str, u32)>) -> Self {
        let mut by: HashMap<String, Vec<u32>> = HashMap::new();
        let mut out = Self::default();
        for (title, count) in releases {
            let key = normalize_title(title);
            if key.is_empty() {
                continue;
            }
            if is_instrumental(&key) {
                out.instrumental.insert(key.clone());
            }
            if !is_ep_or_single(title) {
                out.albums.insert(key.clone());
            }
            by.entry(key).or_default().push(count);
        }
        for (key, counts) in by {
            let max = counts.iter().copied().max().unwrap_or(0);
            // A 1-track "X - Single" and a 4-track "X - EP" share the key of the album "X": only an
            // edition of more than one track, and at least half the fullest, may set the floor.
            let floor =
                counts.iter().copied().filter(|c| *c > 1 && c * 2 >= max).min().unwrap_or(max);
            out.expected.insert(key.clone(), max);
            out.floor.insert(key, floor);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editions_share_a_key_and_live_ones_do_not() {
        assert_eq!(normalize_title("Privé - EP"), "privé");
        assert_eq!(normalize_title("Privé (Deluxe)"), "privé");
        assert_eq!(normalize_title("Single Ladies"), "single ladies");
        assert_eq!(recon_key("Lenguaje de Amor"), "lenguaje de amor");
        assert_eq!(recon_key("Lenguaje de Amor (En Vivo)"), "lenguaje de amor|live");
        assert_eq!(recon_key("Lenguaje de Amor En Vivo"), "lenguaje de amor|live");
        assert_eq!(normalize_title("X: En Vivo 2019"), "x");
        assert_eq!(normalize_title("X - Live at the Apollo"), "x");
    }

    #[test]
    fn a_title_that_only_ends_like_a_marker_is_left_whole() {
        for t in ["long live", "mtv unplugged", "mtv unplugged in new york", "we live in time"] {
            assert_eq!(normalize_title(t), t);
        }
        assert_eq!(normalize_title("En Vivo"), "en vivo");
        assert_eq!(normalize_title("Directo al Corazón"), "directo al corazón");
        assert!(is_live("Gira (El Concierto)"));
        assert!(!is_live("Todo el Concierto"));
    }

    #[test]
    fn a_short_title_needs_an_exact_match() {
        assert!(!title_match("Lenguaje de Amor", "amor"));
        assert!(title_match("Lenguaje de Amor", "lenguaje de amor"));
        assert!(title_match("El Lenguaje de Amor", "lenguaje de amor"));
        assert!(!title_match("...", "lenguaje de amor"));
    }

    #[test]
    fn the_floor_is_the_smallest_legitimate_edition() {
        let floor = |r: &[(&str, u32)]| TrackCounts::of(r.iter().copied()).floor;
        assert_eq!(floor(&[("X - Single", 1), ("X", 13)])["x"], 13);
        assert_eq!(floor(&[("X - EP", 4), ("X", 12)])["x"], 12);
        assert_eq!(floor(&[("X", 13), ("X (Deluxe)", 24)])["x"], 13);
        assert_eq!(floor(&[("X - Single", 1)])["x"], 1);
        assert_eq!(TrackCounts::of([("X", 13), ("X (Deluxe)", 24)]).expected["x"], 24);
    }

    #[test]
    fn an_instrumental_edition_is_not_an_instrumental_release() {
        let t =
            TrackCounts::of([("Lenguaje de Amor (Instrumental)", 10), ("Instrumental Worship", 9)]);
        assert_eq!(t.instrumental.into_iter().collect::<Vec<_>>(), ["instrumental worship"]);
        assert!(is_instrumental_edition("UNO (Pistas Originales)"));
        assert!(is_instrumental_edition("Álbum - Instrumental"));
        assert!(!is_instrumental_edition("Instrumental Worship, Vol. 3"));
    }

    #[test]
    fn a_credit_is_read_by_whole_names() {
        assert!(credited_to("Bob Marley & The Wailers", "Bob Marley"));
        assert!(credited_to("Juan Luis Guerra 4.40", "Juan Luis Guerra"));
        assert!(credited_to("Héctor Lavoe", "Hector Lavoe"));
        assert!(!credited_to("Selena Gomez", "Selena"));
        assert!(!credited_to("X & Juan Luis Guerra", "Juan Luis Guerra"));
    }

    #[test]
    fn one_chance_title_proves_nothing() {
        let own = ["Runaway", "Cure for Me", "Intro", "AURORA"];
        assert!(!proven_same_artist(["Runaway", "Intro", "Aurora"], own, "Aurora"));
        assert!(proven_same_artist(["Runaway - Single", "Cure For Me"], own, "Aurora"));
    }

    #[test]
    fn versions_are_told_apart() {
        assert!(version_markers("Una Noche (Versión Cumbia)").contains("version cumbia"));
        assert!(version_markers("Red (Deluxe Version)").is_empty());
        assert_eq!(store_version("X [Remixes]"), store_version("X (Remix)"));
        assert_eq!(without_first_volume("La Locura, Vol. 1").as_deref(), Some("La Locura"));
        assert_eq!(without_first_volume("La Locura, Vol. 2"), None);
    }

    #[test]
    fn scripts_leave_a_mark_and_plain_latin_does_not() {
        assert!(writing_marks("Corazón español, São Paulo").is_empty());
        assert!(writing_marks("Любовь").contains("cyrillic"));
        assert!(writing_marks("Meilė ir džiaugsmas").contains("latin-extended"));
        assert_eq!(writing_marks("人生×僕 라일락").into_iter().collect::<Vec<_>>(), [EAST_ASIAN]);
    }

    #[test]
    fn a_release_is_told_by_its_name_whatever_its_type() {
        for t in
            ["How Can It Be", "How Can It Be - EP", "How can it be – Single", "How Can It Be (EP)"]
        {
            assert_eq!(release_name(t), "how can it be");
        }
        assert_ne!(release_name("X (Acoustic)"), release_name("X"));
    }
}
