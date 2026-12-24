//! Moments ("para estudiar", "de fiesta"), wide genres and faith. Port of `MusicRequestMoods.kt`.

use super::query::Parsed;
use super::{matching, region};
use crate::genre_lane;
use crate::music_style;
use crate::rx;
use crate::tables::moods as t;
use crate::text::{self, distinct, has_word, owned, unaccent, Edge};
use fancy_regex::{Captures, Regex};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const STEM_MIN_PREFIX: usize = 6;

fn fold(value: &str) -> String {
    unaccent(value.trim())
}

/// "menos movida" asks for calm.
fn with_less_energy(folded: &str) -> String {
    rx!(r"(?<![\p{L}\p{N}])menos (?:movid|rapid)(?:o|a|os|as)(?![\p{L}\p{N}])")
        .replace_all(folded, "tranquilo")
        .into_owned()
}

fn stem_matches(token: &str, stem: &str) -> bool {
    token == stem || (stem.chars().count() >= STEM_MIN_PREFIX && token.starts_with(stem))
}

fn trigger_hits(folded: &str, tokens: &[&str], trigger: &str) -> bool {
    if trigger.contains(' ') {
        has_word(folded, trigger, Edge::Both)
    } else {
        tokens.iter().any(|w| stem_matches(w, trigger))
    }
}

/// The moment families a text names.
fn families_in(folded: &str) -> Vec<&'static (&'static [&'static str], &'static [&'static str])> {
    let tokens = text::tokens(folded);
    t::FAMILIES
        .iter()
        .filter(|(triggers, _)| triggers.iter().any(|w| trigger_hits(folded, &tokens, w)))
        .collect()
}

pub fn has_moment(text: &str) -> bool {
    !families_in(&with_less_energy(&fold(text))).is_empty()
}

/// "corazon roto", "buena vibra"...: the triggers of several words, longest first.
pub static MOMENT_PHRASES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let all = t::FAMILIES.iter().flat_map(|(triggers, _)| triggers.iter());
    let mut list = distinct(all.filter(|w| w.contains(' ')).map(|w| fold(w)));
    list.sort_by_key(|p| std::cmp::Reverse(p.chars().count()));
    list
});

/// The words a list for this moment may carry in its title.
pub fn moment_words(text: &str) -> Vec<String> {
    let folded = with_less_energy(&fold(text));
    let tokens = text::tokens(&folded);
    let mut out = Vec::new();
    for (triggers, concepts) in families_in(&folded) {
        let single = |w: &&&str| triggers.iter().any(|s| !s.contains(' ') && stem_matches(w, s));
        out.extend(tokens.iter().filter(single).map(|w| fold(w)));
        out.extend(triggers.iter().chain(*concepts).map(|w| fold(w)));
    }
    distinct(out)
}

/// Words of one piece that name a moment or a wide genre, for the spelling check.
pub static VOCABULARY_WORDS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    t::FAMILIES
        .iter()
        .chain(t::GENRE_FAMILIES)
        .flat_map(|(triggers, _)| triggers.iter())
        .filter(|w| !w.contains(' '))
        .map(|w| fold(w))
        .collect()
});

pub fn is_moment_word(word: &str) -> bool {
    t::FAMILIES
        .iter()
        .any(|(list, _)| list.iter().any(|s| !s.contains(' ') && stem_matches(word, s)))
}

/// "Christian Nodal" is a person; "christian rock" and "cristiana de" are not.
pub fn without_faith_names(folded: &str) -> String {
    let names = rx!(r"(?<![\p{L}\p{N}])(?:christian|cristian)(?=\s+(\p{L}+)(?:\s+(\p{L}+))?)");
    blank_faith_names(names, folded)
}

/// The same for an artist's name, where "Jesús ..." is a first name too.
pub fn without_artist_faith_names(folded: &str) -> String {
    let names =
        rx!(r"(?<![\p{L}\p{N}])(?:christian|cristian|jesus)(?=\s+(\p{L}+)(?:\s+(\p{L}+))?)");
    blank_faith_names(names, &genre_lane::without_cristiano_name(folded))
}

fn blank_faith_names(names: &Regex, folded: &str) -> String {
    let text = genre_lane::without_cristiano_full_name(folded);
    names
        .replace_all(&text, |c: &Captures| {
            let next = c.get(1).map_or("", |m| m.as_str());
            let after = c.get(2).map_or("", |m| m.as_str());
            let faith = t::FAITH_FRAME_NEXT.contains(&next)
                || music_style::names_a_style(next)
                || (!after.is_empty()
                    && !music_style::names_a_style(after)
                    && music_style::names_a_style(&format!("{next} {after}")));
            if faith {
                c[0].to_string()
            } else {
                " ".to_string()
            }
        })
        .into_owned()
}

pub fn requires_christian_content(prompt: &str) -> bool {
    let plain = without_faith_names(&fold(prompt));
    t::CHRISTIAN_TRIGGERS.iter().any(|w| plain.contains(w))
}

pub fn looks_christian(text: &str) -> bool {
    let plain = without_faith_names(&fold(text));
    t::CHRISTIAN_CONCEPTS.iter().any(|w| has_word(&plain, w, Edge::Left))
}

pub fn looks_christian_artist(name: &str) -> bool {
    let plain = without_artist_faith_names(&fold(name));
    t::CHRISTIAN_CONCEPTS.iter().any(|w| has_word(&plain, w, Edge::Left))
}

static CONCEPTS_BY_STYLE: LazyLock<HashMap<String, &[&str]>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for (triggers, concepts) in t::GENRE_FAMILIES {
        for trigger in *triggers {
            for id in music_style::styles_in(trigger) {
                map.entry(id).or_insert(*concepts);
            }
        }
    }
    map
});

fn christian_group() -> Vec<String> {
    let row = t::GENRE_FAMILIES.iter().find(|(_, concepts)| concepts.contains(&"ccm"));
    row.map(|(_, concepts)| owned(concepts)).unwrap_or_default()
}

/// One group of answers per genre the request names; a list has to answer each group.
fn genre_groups_for(folded_prompt: &str) -> Vec<Vec<String>> {
    let folded = without_faith_names(folded_prompt);
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut push = |g: Vec<String>| {
        if !groups.contains(&g) {
            groups.push(g);
        }
    };
    let ids = distinct(music_style::phrases_in(&folded).into_iter().map(|(_, id)| id));
    if !ids.is_empty() {
        push(distinct(ids.iter().flat_map(|id| {
            let concepts = CONCEPTS_BY_STYLE.get(*id).copied().unwrap_or_default();
            concepts.iter().map(|w| w.to_string()).chain(owned(&music_style::names_of(id)))
        })));
    }
    let mut rows: Vec<_> = t::GENRE_FAMILIES.iter().collect();
    rows.sort_by_key(|(triggers, _)| {
        std::cmp::Reverse(triggers.iter().map(|w| w.chars().count()).max())
    });
    let mut rest = format!(" {} ", music_style::without_styles(&folded));
    for (triggers, concepts) in rows {
        let Some(found) = triggers.iter().find(|w| has_word(&rest, w, Edge::Plural)) else {
            continue;
        };
        push(owned(concepts));
        rest = text::replace_word(&rest, found, Edge::Plural, " ");
    }
    let christian = christian_group();
    if t::CHRISTIAN_TRIGGERS.iter().any(|w| has_word(&folded, w, Edge::Plural))
        && !groups.iter().any(|g| christian.iter().all(|w| g.contains(w)))
    {
        groups.push(christian);
    }
    groups
}

fn qualifier_groups(qualifiers: &[String]) -> Vec<Vec<String>> {
    distinct(qualifiers.iter().map(|q| fold(q)).filter(|q| !q.is_empty()))
        .iter()
        .map(|q| region::group(q))
        .collect()
}

/// What a list's title has to answer.
pub fn concept_groups_for(
    prompt: &str,
    parsed: &Parsed,
    qualifiers: &[String],
) -> Vec<Vec<String>> {
    let folded = fold(prompt);
    let mut groups = Vec::new();
    let genres = genre_groups_for(&folded);
    if genres.is_empty() && parsed.decade.is_none() {
        let moments = families_in(&with_less_energy(&folded));
        if !moments.is_empty() {
            groups
                .push(distinct(moments.iter().flat_map(|(_, c)| c.iter().map(|w| w.to_string()))));
        }
    }
    groups.extend(genres);
    groups.extend(parsed.decade.as_deref().map(matching::decade_tokens));
    groups.extend(qualifier_groups(qualifiers));
    distinct(groups)
}

/// The YouTube Music "moods and genres" category that answers the whole request, if one does.
pub fn pick_category(
    titles: &[&str],
    prompt: &str,
    parsed: &Parsed,
    qualifiers: &[String],
) -> Option<usize> {
    let groups = match &parsed.decade {
        Some(decade) => {
            let mut g = vec![matching::decade_tokens(decade)];
            g.extend(genre_groups_for(&fold(prompt)));
            g.extend(qualifier_groups(qualifiers));
            g
        }
        None => concept_groups_for(prompt, parsed, qualifiers),
    };
    if groups.is_empty() {
        return None;
    }
    let rank = |title: &str| -> Option<usize> {
        let title = fold(title);
        groups
            .iter()
            .map(|g| g.iter().position(|w| !w.is_empty() && has_word(&title, w, Edge::Left)))
            .sum()
    };
    let ranked = titles.iter().enumerate().filter_map(|(i, title)| Some((rank(title)?, i)));
    ranked.min().map(|(_, i)| i)
}
