//! Whether an artist sings Christian music, voted by everything that is known about them. Port of
//! `reco/ArtistFaith.kt`.

use std::collections::HashMap;

use crate::artist_style_memory as style_memory;
use crate::genre_lane::{self, Genres, STYLE_WORSHIP};

/// What each source says; `None` when it does not know.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Evidence {
    pub itunes_albums: Option<bool>,
    pub itunes_artist: Option<bool>,
    pub study: Option<bool>,
    pub music_brainz: Option<bool>,
    /// The listener corrected it by hand.
    pub user: Option<bool>,
}

impl Evidence {
    /// iTunes proves the Christian ones; its other genres are only a hint.
    fn strong(&self) -> [Option<bool>; 4] {
        let yes = |v: Option<bool>| v.filter(|v| *v);
        [yes(self.itunes_albums), yes(self.itunes_artist), self.study, self.music_brainz]
    }

    fn secular_hint(&self) -> bool {
        self.itunes_albums == Some(false) || self.itunes_artist == Some(false)
    }

    pub fn vote(&self) -> Option<bool> {
        if self.user.is_some() {
            return self.user;
        }
        let strong = self.strong();
        match (strong.contains(&Some(true)), strong.contains(&Some(false))) {
            (true, true) => None,
            (true, false) => Some(true),
            (false, true) => Some(false),
            (false, false) => self.secular_hint().then_some(false),
        }
    }

    pub fn only_hints(&self) -> bool {
        self.user.is_none() && self.strong().iter().all(Option::is_none)
    }

    pub fn strong_conflict(&self) -> bool {
        self.strong().contains(&Some(true)) && self.strong().contains(&Some(false))
    }

    /// A Christian search is not believed about this artist.
    pub fn search_vouch_revoked(&self, itunes_genre: Option<&str>) -> bool {
        const URBAN: &[&str] =
            &["hip-hop", "hip hop", "rap", "urban", "urbano", "reggaeton", "reggaetón", "trap"];
        if self.vote() != Some(false) {
            return false;
        }
        if !self.only_hints() {
            return true;
        }
        // iTunes files Christian rap under plain rap.
        itunes_genre
            .map(str::to_lowercase)
            .filter(|g| !g.trim().is_empty())
            .is_some_and(|g| !URBAN.iter().any(|w| g.contains(w)))
    }
}

pub fn from_genre(genre: Option<&str>) -> Option<bool> {
    let genre = genre.filter(|g| !g.trim().is_empty())?;
    if genre_lane::is_christian_genre(genre) {
        return Some(true);
    }
    (genre_lane::style_family(genre).as_deref() != Some(STYLE_WORSHIP)).then_some(false)
}

/// What the artists around someone say about them.
pub fn of_circle(circle: &[Evidence]) -> Option<bool> {
    const MIN: usize = 3;
    let christian = circle.iter().filter(|e| e.vote() == Some(true)).count();
    let secular = circle.iter().filter(|e| e.vote() == Some(false)).count();
    let proven_secular =
        circle.iter().filter(|e| e.vote() == Some(false) && !e.only_hints()).count();
    if christian >= MIN && christian * 3 >= circle.len() && proven_secular * 3 <= christian {
        Some(true)
    } else if christian == 0 && secular >= MIN && proven_secular > 0 {
        Some(false)
    } else {
        None
    }
}

/// The stored answers, by artist key.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub itunes_albums: Genres,
    pub itunes_artist: Genres,
    pub study: HashMap<String, bool>,
    pub music_brainz: HashMap<String, bool>,
    pub user: HashMap<String, bool>,
}

impl Sources {
    pub fn evidence(&self, artist: Option<&str>) -> Evidence {
        let Some(key) = style_memory::key(artist) else { return Evidence::default() };
        Evidence {
            itunes_albums: from_genre(genre_lane::lookup_genre(&self.itunes_albums, artist)),
            itunes_artist: from_genre(genre_lane::lookup_genre(&self.itunes_artist, artist)),
            study: self.study.get(&key).copied(),
            music_brainz: self.music_brainz.get(&key).copied(),
            user: self.user.get(&key).copied(),
        }
    }

    pub fn of(&self, artist: Option<&str>) -> Option<bool> {
        self.evidence(artist).vote()
    }

    /// The genres, with the artists known to be Christian marked so.
    pub fn lane_genres(&self, artists: &[String], anchor: Option<&str>) -> Genres {
        const MARK: &str = "Christian & Gospel";
        let mut out = self.itunes_albums.clone();
        for name in artists.iter().map(String::as_str).chain(anchor) {
            if name.trim().is_empty() || self.of(Some(name)) != Some(true) {
                continue;
            }
            let genre = genre_lane::lookup_genre(&self.itunes_albums, Some(name));
            let marked = match genre {
                Some(g) if genre_lane::is_christian_genre(g) => continue,
                Some(g) if Some(name) != anchor => format!("{g} · {MARK}"),
                _ => MARK.to_string(),
            };
            out.insert(crate::types::key(name), marked);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_never_beats_a_proof_and_two_proofs_against_each_other_say_nothing() {
        let hint = Evidence { itunes_albums: Some(false), ..Default::default() };
        assert_eq!(hint.vote(), Some(false));
        assert!(hint.only_hints());
        let proof = Evidence { music_brainz: Some(true), ..hint };
        assert_eq!(proof.vote(), Some(true));
        let conflict = Evidence { study: Some(false), ..proof };
        assert_eq!(conflict.vote(), None);
        assert_eq!(Evidence { user: Some(false), ..conflict }.vote(), Some(false));
    }

    #[test]
    fn a_rapper_filed_as_plain_rap_still_counts_in_a_christian_search() {
        let hint = Evidence { itunes_albums: Some(false), ..Default::default() };
        assert!(!hint.search_vouch_revoked(Some("Hip-Hop/Rap")));
        assert!(hint.search_vouch_revoked(Some("Salsa y Tropical")));
    }
}
