//! Whether the name in a request is an artist, and whose songs are whose. Port of
//! `MusicRequestArtist.kt`, `RequestArtistTargets.kt` and the solo checks of `AiPlaylistGenerator.kt`.

use super::song::Artist;
use crate::rx;
use crate::text::{squeeze, unaccent};

pub const MIN_CONFIRMATIONS: usize = 2;
const MAX_PRIMARY_CREDITS: usize = 2;

fn normalize_name(value: &str) -> String {
    let plain = unaccent(value.trim());
    let bare = squeeze(&rx!(r"[^\p{L}\p{N}\s]").replace_all(&plain, ""));
    bare.strip_prefix("the ").unwrap_or(&bare).trim().to_string()
}

/// The artist's name as YouTube writes it, when at least two songs found are theirs.
pub fn confirm(residual: &str, primary_artists: &[Option<&str>]) -> Option<String> {
    let wanted = normalize_name(residual);
    if wanted.chars().count() < 2 {
        return None;
    }
    let mut same = primary_artists.iter().flatten().filter(|n| normalize_name(n) == wanted);
    let first = same.next()?.trim().to_string();
    (1 + same.count() >= MIN_CONFIRMATIONS).then_some(first)
}

pub fn same_name(a: &str, b: &str) -> bool {
    let name = normalize_name(a);
    !name.is_empty() && name == normalize_name(b)
}

/// The same name, or one that holds the other as whole words ("Bad Bunny" in "Bad Bunny & Friends").
pub fn artist_matches(candidate: &str, expected: &str) -> bool {
    let (a, b) = (unaccent(candidate.trim()), unaccent(expected.trim()));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let (short, long) = if a.chars().count() <= b.chars().count() { (a, b) } else { (b, a) };
    let Some(i) = long.find(&short).filter(|_| short.chars().count() >= 4) else { return false };
    let touches = |c: Option<char>| c.is_some_and(crate::text::is_word);
    !touches(long[..i].chars().next_back()) && !touches(long[i + short.len()..].chars().next())
}

/// The artist is one of the song's main credits, not a guest in a long list.
pub fn solo_primary_match(names: &[&str], solo: Option<&str>) -> bool {
    let Some(solo) = solo.filter(|s| !s.trim().is_empty()) else { return true };
    let main =
        if names.len() <= MAX_PRIMARY_CREDITS + 1 { names.len() } else { MAX_PRIMARY_CREDITS };
    names[..main].iter().any(|n| artist_matches(n, solo))
}

/// Two artists can share a name; the channel tells them apart when both are known.
pub fn solo_id_match(credits: &[Artist], solo: Option<&str>, solo_id: Option<&str>) -> bool {
    let known = |s: Option<&str>| s.is_some_and(|s| !s.trim().is_empty());
    let (Some(name), true) = (solo, known(solo) && known(solo_id)) else { return true };
    let mut named = credits.iter().filter(|c| artist_matches(&c.name, name)).peekable();
    named.peek().is_none() || named.any(|c| c.id.is_none() || c.id.as_deref() == solo_id)
}

/// The one artist a request is for: every song of it and of the queue after it is theirs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    pub name: String,
    pub id: Option<String>,
}

pub fn admits(lock: Option<&Lock>, credits: &[Artist]) -> bool {
    let Some(lock) = lock else { return true };
    let names: Vec<&str> = credits.iter().map(|c| c.name.as_str()).collect();
    solo_primary_match(&names, Some(&lock.name))
        && solo_id_match(credits, Some(&lock.name), lock.id.as_deref())
}
