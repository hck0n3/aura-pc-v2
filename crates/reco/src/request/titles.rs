//! Finding the one song a request names. Port of the title helpers of `AiPlaylistGenerator.kt`.

use super::query;
use super::song::Song;
use crate::rx;
use crate::tables::generator::VERSION_WORDS;
use crate::text::{distinct, has_word, squeeze, tokens, unaccent, Edge};

fn without_brackets(title: &str) -> String {
    rx!(r"[(\[][^)\]]*[)\]]").replace_all(title, " ").into_owned()
}

/// The same song from two uploads gives the same key.
pub fn dedup_key(title: &str, primary_artist: Option<&str>) -> String {
    let title = without_brackets(&title.to_lowercase());
    let title = squeeze(&rx!(r"[^\p{L}\p{N}\s]").replace_all(&title, " "));
    format!("{title}|{}", primary_artist.unwrap_or("").to_lowercase().trim())
}

/// The artist of at least half the songs.
pub fn dominant_artist(songs: &[Song]) -> Option<String> {
    let names: Vec<&str> = songs.iter().filter_map(Song::primary).collect();
    let mut best: Option<(&str, usize)> = None;
    for name in distinct(names.iter().copied()) {
        let n = names.iter().filter(|x| **x == name).count();
        if best.is_none_or(|(_, b)| n > b) {
            best = Some((name, n));
        }
    }
    best.filter(|(_, n)| n * 2 >= songs.len()).map(|(name, _)| name.to_string())
}

/// Whether these words ask for a version (remix, live, cover...).
pub fn wants_version(text: &str) -> bool {
    tokens(text).iter().any(|w| VERSION_WORDS.contains(w))
}

pub fn is_version_title(title: &str) -> bool {
    let plain = unaccent(title);
    VERSION_WORDS.iter().any(|w| has_word(&plain, w, Edge::Both))
}

/// The song the words name, by title and artist; the original before its versions.
pub fn best_specific_match(residual: &str, candidates: &[Song]) -> Option<usize> {
    let residual = unaccent(residual);
    let wanted: Vec<&str> =
        tokens(&residual).into_iter().filter(|w| w.chars().count() > 2).collect();
    if wanted.is_empty() {
        return None;
    }
    let version = wanted.iter().any(|w| VERSION_WORDS.contains(w));
    let named = query::residual_words(&residual);
    let naming: Vec<&str> =
        if named.is_empty() { wanted.clone() } else { named.iter().map(String::as_str).collect() };
    let mut best: Option<(usize, f64)> = None;
    for (i, song) in candidates.iter().enumerate() {
        let title = unaccent(&song.title);
        let artists = unaccent(&song.names().join(" "));
        let in_title = |w: &&str| has_word(&title, w, Edge::Both);
        let hits =
            wanted.iter().filter(|w| in_title(w) || has_word(&artists, w, Edge::Both)).count();
        let coverage = hits as f64 / wanted.len() as f64;
        if !wanted.iter().any(|w| in_title(w))
            || (hits < wanted.len() && !naming.iter().any(|w| in_title(w)))
            || coverage < 0.6
        {
            continue;
        }
        let penalty = if !version && is_version_title(&song.title) { 5.0 } else { 0.0 };
        let score = coverage * 10.0 - i as f64 * 0.01 - penalty;
        if best.is_none_or(|(_, b)| score > b) {
            best = Some((i, score));
        }
    }
    best.map(|(i, _)| i)
}

/// For a single word next to a genre: only a song with exactly that title.
pub fn exact_title_match(residual: &str, candidates: &[Song]) -> Option<usize> {
    let wanted = unaccent(residual).trim().to_string();
    if wanted.is_empty() {
        return None;
    }
    let same: Vec<usize> =
        (0..candidates.len()).filter(|i| base_title_key(&candidates[*i].title) == wanted).collect();
    let original = same.iter().find(|i| !is_version_title(&candidates[**i].title));
    let any = same.first();
    if wants_version(&wanted) { any } else { original.or(any) }.copied()
}

/// The title without version words, credits or subtitles.
pub fn base_title_key(title: &str) -> String {
    let plain = without_brackets(&unaccent(title));
    let plain = plain.split(" - ").next().unwrap_or("");
    let plain = rx!(r"\b(feat|ft|featuring)\b.*$").replace(plain, " ").into_owned();
    let all = tokens(&plain);
    let base: Vec<&str> =
        all.iter().filter(|w| !VERSION_WORDS.contains(w) && **w != "en").copied().collect();
    if base.is_empty() { all } else { base }.join(" ")
}

/// Which search hit is this title by this artist: the exact title first, then one it starts.
pub fn pick_search_hit(songs: &[Song], title: &str, artist: &str) -> Option<usize> {
    let wanted = unaccent(title.trim());
    if wanted.is_empty() {
        return None;
    }
    let by = |s: &Song| {
        artist.trim().is_empty()
            || s.names().iter().any(|n| super::artist::artist_matches(n, artist))
    };
    let close = |s: &Song| {
        let a = unaccent(s.title.trim());
        let (short, long) =
            if a.chars().count() <= wanted.chars().count() { (&a, &wanted) } else { (&wanted, &a) };
        short.chars().count() >= 6
            && long
                .strip_prefix(short.as_str())
                .is_some_and(|r| !r.chars().next().is_some_and(crate::text::is_word))
    };
    songs
        .iter()
        .position(|s| unaccent(s.title.trim()) == wanted && by(s))
        .or_else(|| songs.iter().position(|s| close(s) && by(s)))
}
