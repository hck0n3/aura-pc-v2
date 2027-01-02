//! Every song checked against the request, one by one. Port of `MusicRequestStyleGate.kt`.

use super::intent::{mentions_excluded, Intent};
use super::song::Song;
use crate::artist_popularity::is_unknown_artist;
use crate::artist_style_memory::{self as memory, Memory};
use crate::genre_lane::{self, Genres};
use crate::music_style;
use crate::style_continuity::{
    list_denied, listed_text_style, select, verdict, Candidate, Said, Target, Verdict,
};
use crate::title_language;
use std::collections::{HashMap, HashSet};

/// What is stored about the artists.
#[derive(Debug, Clone, Default)]
pub struct Knowledge {
    pub genres: Genres,
    pub tags: HashMap<String, String>,
    pub memory: Memory,
    pub listeners: HashMap<String, i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub kept: Vec<String>,
    /// The songs proven to be what was asked, not just not proven otherwise.
    pub confirmed: HashSet<String>,
    pub matched: usize,
    pub unknown: usize,
    pub off: usize,
    pub unpopular: usize,
    pub excluded: usize,
    pub relaxed: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popularity {
    Strict,
    KnownLowOnly,
    Off,
}

/// Fewer songs than this is too thin an answer.
pub const MIN_RESULT: usize = 5;

/// What the songs are judged with.
pub struct Check<'a> {
    pub intent: &'a Intent,
    /// They came from a list whose title says the style asked for.
    pub verified: &'a HashSet<String>,
    /// Never dropped: the very song or artist asked for.
    pub protected: &'a HashSet<String>,
    pub knowledge: &'a Knowledge,
    pub said: &'a Said,
}

fn only_confirmed(o: &Outcome) -> Outcome {
    let kept = o.kept.iter().filter(|id| o.confirmed.contains(*id)).cloned().collect();
    Outcome { kept, ..o.clone() }
}

/// [`judge`], relaxed a step at a time until there is enough.
pub fn judge_with_fallback(check: &Check, songs: &[Song], target: usize) -> Outcome {
    let enough = target.clamp(1, MIN_RESULT);
    let steps = [
        (Popularity::Strict, target),
        (Popularity::KnownLowOnly, target),
        (Popularity::KnownLowOnly, usize::MAX),
        (Popularity::Off, usize::MAX),
    ];
    let styled = !check.intent.styles.is_empty();
    let mut outcomes: Vec<Outcome> = Vec::new();
    for (i, (popularity, min_matches)) in steps.into_iter().enumerate() {
        let o = Outcome { relaxed: i, ..judge(check, songs, min_matches, popularity) };
        if styled && o.confirmed.len() >= enough {
            return only_confirmed(&o);
        }
        if !styled && o.kept.len() >= enough {
            return o;
        }
        outcomes.push(o);
    }
    // Worship is told from other Christian music by few titles ("Mi día" says nothing), and every
    // song of a Christian request is checked for its faith after this. Two songs would be no answer.
    let worship = check.intent.christian
        && check.intent.styles.iter().all(|s| s == genre_lane::STYLE_WORSHIP);
    if styled && !worship {
        let best = outcomes.iter().map(|o| o.confirmed.len()).max().unwrap_or(0);
        if let Some(o) = outcomes.iter().find(|o| best > 0 && o.confirmed.len() == best) {
            return only_confirmed(o);
        }
    }
    let at = outcomes.iter().position(|o| o.kept.len() >= enough).unwrap_or(outcomes.len() - 1);
    outcomes.swap_remove(at)
}

/// Last.fm's tag for the artist, or what their titles have said.
pub fn artist_style(k: &Knowledge, artist: Option<&str>) -> Option<String> {
    let tag = memory::key(artist).and_then(|key| k.tags.get(&key).cloned());
    tag.or_else(|| memory::style_of(&k.memory, artist))
}

pub fn judge(check: &Check, songs: &[Song], min_matches: usize, popularity: Popularity) -> Outcome {
    let Check { intent, verified, protected, knowledge: k, said } = check;
    let target = Target {
        styles: intent.styles.clone(),
        language: intent.language.map(String::from),
        christian: intent.christian,
        ..Target::default()
    };
    let mut out = Outcome::default();
    let mut kept: Vec<String> = Vec::new();
    let mut verdicts = Vec::new();
    for song in songs {
        if protected.contains(&song.id) {
            kept.push(song.id.clone());
            verdicts.push(Verdict::Match);
            continue;
        }
        let primary = song.primary();
        let text = song.text();
        let in_list = verified.contains(&song.id);
        let own = music_style::from_text(&text);
        let text_style = if in_list { listed_text_style(own, &text, &intent.styles) } else { own };
        let itunes = genre_lane::lookup_genre(&k.genres, primary);
        let genre = music_style::from_genre(itunes);
        let learned = artist_style(k, primary).or_else(|| {
            let nothing = genre.style.is_none() && genre.family.is_none();
            nothing.then(|| music_style::from_artist_name(primary)).flatten()
        });
        let known = text_style.or(learned.as_deref()).or(genre.style);
        let everything = format!("{text} {}", song.names().join(" "));
        if known.is_some_and(|s| intent.excluded_styles.contains(s))
            || mentions_excluded(intent, &everything)
            || (intent.secular && itunes.is_some_and(genre_lane::is_christian_genre))
        {
            out.excluded += 1;
            continue;
        }
        let strict = popularity == Popularity::Strict;
        if popularity != Popularity::Off && is_unknown_artist(&k.listeners, primary, strict) {
            out.unpopular += 1;
            continue;
        }
        let denied = in_list && {
            let known = known.is_some() || genre.family.is_some();
            let titles = memory::key(primary).and_then(|key| said.get(&key));
            let none = HashMap::new();
            list_denied(&intent.styles, primary, &text, known, Some(titles.unwrap_or(&none)))
        };
        verdicts.push(verdict(
            &target,
            &Candidate {
                text_style: text_style.map(String::from),
                learned_style: learned,
                genre,
                language: title_language::detect(&text).map(String::from),
                from_search: in_list && !denied,
                ..Candidate::default()
            },
        ));
        kept.push(song.id.clone());
    }
    let of = |v: Verdict| verdicts.iter().filter(|x| **x == v).count();
    out.matched = of(Verdict::Match);
    out.unknown = of(Verdict::Unknown);
    out.off = of(Verdict::Off);
    let sure = kept.iter().zip(&verdicts).filter(|(_, v)| **v == Verdict::Match);
    out.confirmed = sure.map(|(id, _)| id.clone()).collect();
    out.kept = select(&kept, &verdicts, min_matches, min_matches);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::intent;
    use crate::request::song::Artist;

    fn kept(prompt: &str) -> usize {
        let song = |id: &str, title: &str| Song {
            id: id.into(),
            title: title.into(),
            artists: vec![Artist { name: "Alguien".into(), id: None }],
            ..Song::default()
        };
        let songs = [
            song("1", "Alabanza y adoración"),
            song("2", "Mi día"),
            song("3", "Que sería de mí"),
            song("4", "Al taller del maestro"),
        ];
        let none = HashSet::new();
        let check = Check {
            intent: &intent::parse(prompt, 2026),
            verified: &none,
            protected: &none,
            knowledge: &Knowledge::default(),
            said: &Said::default(),
        };
        judge_with_fallback(&check, &songs, 6).kept.len()
    }

    #[test]
    fn worship_is_not_only_what_says_so() {
        assert_eq!(kept("alabanza para empezar el día"), 4);
    }
}
