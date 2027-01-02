//! Which of the lists YouTube found answers the request. Port of `MusicRequestMatch.kt`.

use super::query::Parsed;
use crate::tables::matching as t;
use crate::text::{distinct, has_word, unaccent, Edge};

fn contains(folded: &str, token: &str) -> bool {
    !token.trim().is_empty() && has_word(folded, token, Edge::Both)
}

fn any(folded: &str, list: &[&str]) -> bool {
    list.iter().any(|w| contains(folded, w))
}

/// Every way a title writes a decade.
pub fn decade_tokens(decade: &str) -> Vec<String> {
    let two = if decade.len() == 4 { &decade[2..] } else { decade };
    let four = if decade.len() == 4 {
        decade.to_string()
    } else if two.parse::<i32>().is_ok_and(|n| n >= 20) {
        format!("19{two}")
    } else {
        format!("20{two}")
    };
    let words: &[&str] = match two {
        "60" => &["sesenta", "sixties"],
        "70" => &["setenta", "seventies"],
        "80" => &["ochenta", "eighties"],
        "90" => &["noventa", "nineties"],
        _ => &[],
    };
    let digits = [
        format!("{two}s"),
        format!("{two}'s"),
        two.to_string(),
        four.clone(),
        format!("{four}s"),
        format!("{four}'s"),
    ];
    digits.into_iter().chain(words.iter().map(|w| w.to_string())).collect()
}

fn content_words(query: &str) -> Vec<String> {
    distinct(query.split([' ', '-', ',']).map(|w| unaccent(w.trim())).filter(|w| {
        w.chars().count() > 2 && !t::STOP_WORDS.contains(&w.as_str()) && w.parse::<i32>().is_err()
    }))
}

/// `None`: this list does not answer it.
pub fn score(title: &str, parsed: &Parsed, groups: &[Vec<String>]) -> Option<i32> {
    let title = unaccent(title.trim());
    if title.is_empty() {
        return None;
    }
    let mut score = 0;
    if let Some(decade) = &parsed.decade {
        if !decade_tokens(decade).iter().any(|d| contains(&title, d)) {
            return None;
        }
        score += 3;
    }
    match parsed.language {
        Some("en") if any(&title, t::ENGLISH_MARKERS) => score += 2,
        Some("en") if any(&title, t::EN_TITLE_WORDS) && !any(&title, t::ES_TITLE_WORDS) => {
            score += 1
        }
        Some("es") if any(&title, t::SPANISH_MARKERS) => score += 2,
        Some("en" | "es") => return None,
        _ => {}
    }
    let named = |group: &[String]| group.iter().any(|w| contains(&title, w));
    if groups.len() >= 2 {
        if !groups.iter().all(|g| named(g)) {
            return None;
        }
        score += groups.len() as i32;
    } else {
        let hits = content_words(&parsed.query).iter().filter(|w| contains(&title, w)).count();
        let group_hit = groups.first().is_some_and(|g| named(g));
        if parsed.decade.is_none() && hits == 0 && !group_hit {
            return None;
        }
        score += if hits == 0 && group_hit { 1 } else { hits.min(3) as i32 };
    }
    Some(score + i32::from(any(&title, t::COMPILATION_WORDS)))
}

/// The lists that answer, best first.
pub fn ranked_indices(titles: &[&str], parsed: &Parsed, groups: &[Vec<String>]) -> Vec<usize> {
    let mut found: Vec<(usize, i32)> = titles
        .iter()
        .enumerate()
        .filter_map(|(i, title)| Some((i, score(title, parsed, groups)?)))
        .collect();
    found.sort_by_key(|(_, s)| std::cmp::Reverse(*s));
    found.into_iter().map(|(i, _)| i).collect()
}
