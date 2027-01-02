//! Whether a suggestion belongs with a list, a song or the listener's own taste. Port of
//! `reco/SuggestionFit.kt`; its `Knowledge` is [`Facts`].

use std::collections::HashSet;

use crate::artist_language_memory::language_of;
use crate::exact_style::Facts;
use crate::genre_lane::{lane_of, lookup_genre, CHRISTIAN};
use crate::music_style::{self, Styles};
use crate::rx;
use crate::seed_artist_study::own_words_christian;
use crate::style_continuity::{self as continuity, Candidate, Target, Verdict};
use crate::title_language;
use crate::types::{counts, key, largest, Song};

pub const MIN_SONGS: usize = 4;
const STYLE_SHARE: f64 = 0.25;
const LANGUAGE_SHARE: f64 = 0.7;
const CHRISTIAN_SHARE: f64 = 0.6;
const FAITH_MIN_KNOWN: usize = 3;
/// A taste is wider than a list: a style or a language counts from this share of the songs.
const TASTE_SHARE: f64 = continuity::COLLECTION_STYLE_FLOOR;
pub const TASTE_FAITH_SHARE: f64 = 0.9;

/// What a suggestion has to respect.
#[derive(Debug, Clone, Default)]
pub struct Profile {
    /// Its `secular` stays unset: [`Profile::secular`] asks for proof.
    pub target: Target,
    pub own_artists: HashSet<String>,
    /// Leaves out the artists proven Christian.
    pub secular: bool,
    /// The languages of a whole taste.
    pub languages: Option<HashSet<String>>,
}

impl Profile {
    pub fn active(&self) -> bool {
        !self.target.styles.is_empty()
            || self.target.language.is_some()
            || self.target.christian
            || self.languages.is_some()
    }

    fn judges(&self) -> bool {
        self.active() || self.secular
    }

    /// The same without its own language.
    pub fn without_language(&self) -> Self {
        let target = Target { language: None, ..self.target.clone() };
        Self { target, languages: None, ..self.clone() }
    }

    /// Only the faith.
    pub fn faith_only(&self) -> Self {
        let target = Target { christian: self.target.christian, ..Target::default() };
        Self { target, languages: None, ..self.clone() }
    }

    /// This song's own profile, or the listener's faith and language when the song says nothing.
    pub fn or_taste(self, taste: &Self) -> Self {
        if self.active() {
            return self;
        }
        Self {
            target: Target {
                language: taste.target.language.clone(),
                christian: !self.secular && taste.target.christian,
                ..Target::default()
            },
            secular: self.secular || (taste.secular && !taste.target.christian),
            languages: taste.languages.clone(),
            own_artists: self.own_artists,
        }
    }
}

fn artists(song: &Song) -> impl Iterator<Item = String> + '_ {
    song.artists.iter().map(|a| key(&a.name)).filter(|a| !a.is_empty())
}

/// What a list asks of a suggestion.
pub fn of_list(facts: &Facts, songs: &[Song], name: Option<&str>) -> Profile {
    profile_of(facts, songs, name, false)
}

/// What the songs a listener plays most ask of a suggestion.
pub fn of_taste(facts: &Facts, songs: &[Song]) -> Profile {
    profile_of(facts, songs, None, true)
}

fn profile_of(facts: &Facts, songs: &[Song], name: Option<&str>, taste: bool) -> Profile {
    let own_artists: HashSet<String> = songs.iter().flat_map(artists).collect();
    let name_style = name.filter(|name| {
        let name = key(name);
        !own_artists.iter().any(|a| a.chars().count() >= 3 && name.contains(a.as_str()))
    });
    let name_style: Styles =
        name_style.and_then(music_style::from_text).map(str::to_owned).into_iter().collect();
    if songs.len() < MIN_SONGS {
        let target = Target { styles: name_style, ..Target::default() };
        return Profile { target, own_artists, ..Profile::default() };
    }
    let styles = counts(songs.iter().filter_map(|s| facts.style_of(s)));
    let languages = counts(songs.iter().filter_map(|s| language(facts, s)));
    let faith: Vec<_> = songs
        .iter()
        .map(|s| (own_words_christian(&s.text()), facts.faith_of(s)))
        .map(|(says, artist)| if says { Some(true) } else { artist })
        .collect();
    let christian = faith.iter().filter(|f| **f == Some(true)).count();
    let not_christian = faith.iter().filter(|f| **f == Some(false)).count();

    let known = |list: &[(String, usize)]| list.iter().map(|(_, n)| n).sum::<usize>();
    let shared = |list: &[(String, usize)], share: f64| -> Vec<String> {
        let known = known(list);
        if known < MIN_SONGS {
            return Vec::new();
        }
        let enough = |n: usize| n >= 2 && n as f64 / known as f64 >= share;
        list.iter().filter(|(_, n)| enough(*n)).map(|(id, _)| id.clone()).collect()
    };
    let own_styles: Styles =
        shared(&styles, if taste { TASTE_SHARE } else { STYLE_SHARE }).into_iter().collect();
    let spoken = known(&languages);
    let one_language = largest(&languages)
        .filter(|(_, n)| {
            !taste && spoken >= MIN_SONGS && *n as f64 / spoken as f64 >= LANGUAGE_SHARE
        })
        .map(|(language, _)| language);
    let taste_languages: HashSet<String> =
        if taste { shared(&languages, TASTE_SHARE).into_iter().collect() } else { HashSet::new() };
    let share = if taste { TASTE_FAITH_SHARE } else { CHRISTIAN_SHARE };
    let is_christian = christian as f64 / songs.len() as f64 >= share;
    let known_faith = christian + not_christian;
    let secular = !is_christian
        && known_faith >= FAITH_MIN_KNOWN
        && not_christian * 2 > known_faith
        && (!taste || not_christian as f64 >= TASTE_FAITH_SHARE * known_faith as f64);
    Profile {
        target: Target {
            styles: if own_styles.is_empty() { name_style } else { own_styles },
            language: one_language,
            christian: is_christian,
            ..Target::default()
        },
        own_artists,
        secular,
        languages: (!taste_languages.is_empty()).then_some(taste_languages),
    }
}

/// What one song asks of the ones suggested because of it.
pub fn of_seed(facts: &Facts, seed: &Song) -> Profile {
    let faith = facts.faith_of(seed);
    let christian = own_words_christian(&seed.text()) || faith == Some(true);
    Profile {
        target: Target {
            styles: facts.style_of(seed).into_iter().collect(),
            language: title_says(seed).or_else(|| language_of(&facts.languages, seed.primary())),
            christian,
            ..Target::default()
        },
        own_artists: artists(seed).collect(),
        secular: !christian && faith == Some(false),
        languages: None,
    }
}

fn language(facts: &Facts, song: &Song) -> Option<String> {
    title_language::detect(&song.text())
        .map(str::to_owned)
        .or_else(|| language_of(&facts.languages, song.primary()))
}

fn plain_title(song: &Song) -> String {
    let plain = rx!(r"(?i)\((?:feat|ft|with|con)[^)]*\)").replace_all(&song.title, " ");
    rx!(r"(?i)\[(?:feat|ft|with|con)[^\]]*\]").replace_all(&plain, " ").into_owned()
}

/// The language of a title with at least two words of it.
fn title_says(song: &Song) -> Option<String> {
    let title = plain_title(song);
    let is = title_language::detect(&title)?;
    let words = title.split_whitespace().filter(|w| title_language::detect(w) == Some(is)).count();
    (words >= 2).then(|| is.to_owned())
}

/// The language nothing contradicts: one word of a title is not enough, and the artist's usual one
/// only counts when the title says nothing.
fn sure_language(facts: &Facts, song: &Song) -> Option<String> {
    match title_language::detect(&plain_title(song)) {
        Some(_) => title_says(song),
        None => language_of(&facts.languages, song.primary()),
    }
}

fn says_faith(song: &Song) -> bool {
    lane_of(&[Some(&song.title), song.album_title.as_deref()]) == Some(CHRISTIAN)
}

pub fn verdict(profile: &Profile, facts: &Facts, song: &Song) -> Verdict {
    if !profile.judges() {
        return Verdict::Unknown;
    }
    if artists(song).any(|a| profile.own_artists.contains(&a)) {
        return Verdict::Match;
    }
    let spoken = language(facts, song);
    let of_taste = match (&profile.languages, &spoken) {
        (Some(taste), Some(is)) if !taste.contains(is) => return Verdict::Off,
        (Some(_), Some(_)) => true,
        _ => false,
    };
    let target = &profile.target;
    let candidate = Candidate {
        text_style: music_style::from_text(&song.text()).map(str::to_owned),
        learned_style: facts.artist_style(song.primary()),
        genre: music_style::from_genre(lookup_genre(&facts.genres, song.primary())),
        language: spoken,
        ..Candidate::default()
    };
    let by_style = continuity::verdict(target, &candidate);
    if by_style == Verdict::Off {
        return Verdict::Off;
    }
    if let (Some(want), Some(is)) = (&target.language, sure_language(facts, song)) {
        if *want != is {
            return Verdict::Off;
        }
    }
    let mut verdict = if !target.styles.is_empty() || target.language.is_some() {
        by_style
    } else if of_taste {
        Verdict::Match
    } else {
        Verdict::Unknown
    };
    let proven = facts.faith_of(song);
    if target.christian && song.primary().is_some() {
        if proven == Some(false) && !says_faith(song) {
            return Verdict::Off;
        }
        if verdict == Verdict::Unknown && (says_faith(song) || proven == Some(true)) {
            verdict = Verdict::Match;
        }
    }
    if profile.secular && proven == Some(true) {
        return Verdict::Off;
    }
    verdict
}

/// Nothing says it does not belong.
pub fn fits(profile: &Profile, facts: &Facts, song: &Song) -> bool {
    verdict(profile, facts, song) != Verdict::Off
}

/// Something says it belongs.
pub fn surely_fits(profile: &Profile, facts: &Facts, song: &Song) -> bool {
    verdict(profile, facts, song) == Verdict::Match
        && (!profile.target.christian
            || artists(song).any(|a| profile.own_artists.contains(&a))
            || says_faith(song)
            || facts.faith_of(song) == Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Artist;

    fn song(title: &str, artist: &str) -> Song {
        let artists = vec![Artist { id: None, name: artist.into() }];
        Song { id: title.into(), title: title.into(), artists, ..Song::default() }
    }

    fn facts() -> Facts {
        let mut facts = Facts::default();
        for (artist, genre) in [
            ("grupo niche", "Salsa"),
            ("el gran combo", "Salsa"),
            ("metallica", "Metal"),
            ("barak", "Christian & Gospel"),
        ] {
            facts.genres.insert(artist.into(), genre.into());
        }
        facts.faith.itunes_albums = facts.genres.clone();
        facts
    }

    #[test]
    fn a_salsa_song_does_not_bring_metal() {
        let facts = facts();
        let seed = of_seed(&facts, &song("Cali Pachanguero", "Grupo Niche"));
        assert!(fits(&seed, &facts, &song("Brujería", "El Gran Combo")));
        assert!(!fits(&seed, &facts, &song("One", "Metallica")));
        assert!(fits(&seed, &facts, &song("Otra", "Nadie Conocido")));
    }

    #[test]
    fn a_christian_taste_keeps_to_its_faith() {
        let facts = facts();
        let heard: Vec<_> = (0..6).map(|i| song(&format!("s{i}"), "Barak")).collect();
        let taste = of_taste(&facts, &heard);
        assert!(taste.target.christian && !taste.secular);
        assert!(!fits(&taste, &facts, &song("One", "Metallica")));
        let of_nobody = of_seed(&facts, &song("x", "Nadie Conocido")).or_taste(&taste);
        assert!(of_nobody.target.christian);
        assert!(!fits(&of_nobody, &facts, &song("One", "Metallica")));
    }

    #[test]
    fn a_secular_taste_leaves_worship_out_and_too_few_songs_judge_nothing() {
        let facts = facts();
        let heard: Vec<_> = (0..6).map(|i| song(&format!("s{i}"), "Metallica")).collect();
        let taste = of_taste(&facts, &heard);
        assert!(taste.secular);
        assert!(!fits(&taste.faith_only(), &facts, &song("s", "Barak")));
        assert!(fits(&of_taste(&facts, &heard[..2]), &facts, &song("s", "Barak")));
    }

    #[test]
    fn a_title_in_another_language_does_not_fit() {
        let facts = Facts::default();
        let seed = of_seed(&facts, &song("Por eso te quiero con el alma", "Uno"));
        assert_eq!(seed.target.language.as_deref(), Some("es"));
        assert!(!fits(&seed, &facts, &song("The night you were with me", "Dos")));
        assert!(fits(&seed.without_language(), &facts, &song("The night you were with me", "Dos")));
    }
}
