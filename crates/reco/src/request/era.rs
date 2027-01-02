//! The years a request names: "de los 80", "del 2010 al 2015", "antes de 1990". Port of
//! `MusicRequestEra.kt`.

use crate::rx;
use crate::tables::era as t;
use crate::text::{captures, fold, hit};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub from: i32,
    pub to: i32,
}

impl Range {
    pub fn contains(&self, year: i32) -> bool {
        (self.from..=self.to).contains(&year)
    }

    pub fn single_year(&self) -> bool {
        self.from == self.to
    }

    pub fn search_word(&self) -> String {
        if self.single_year() {
            self.from.to_string()
        } else {
            format!("{}s", self.from / 10 * 10)
        }
    }
}

/// The years, and which words of the request said them and nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub range: Range,
    pub drop_indexes: BTreeSet<usize>,
}

#[derive(Clone, Copy)]
struct Element {
    from: i32,
    to: i32,
    index: usize,
    is_year: bool,
}

fn two_digit_decade(digit: i32, current_year: i32) -> i32 {
    if 2000 + digit * 10 > current_year {
        1900 + digit * 10
    } else {
        2000 + digit * 10
    }
}

fn element_at(
    folded: &[String],
    blocked: &[bool],
    i: usize,
    chained: bool,
    current_year: i32,
) -> Option<Element> {
    if i >= folded.len() || blocked[i] {
        return None;
    }
    let word = folded[i].as_str();
    let prev = i.checked_sub(1).map(|p| folded[p].as_str()).unwrap_or("");
    let next = folded.get(i + 1).map(String::as_str).unwrap_or("");
    let after_cue = t::DECADE_CUES.contains(&prev);
    let decade =
        |start: i32| Some(Element { from: start, to: start + 9, index: i, is_year: false });
    if hit(rx!(r"^(19[5-9]\d|20[0-4]\d)$"), word) {
        let y: i32 = word.parse().ok()?;
        if y % 10 == 0 && after_cue {
            return decade(y);
        }
        return Some(Element { from: y, to: y, index: i, is_year: true });
    }
    if let Some(c) = captures(rx!(r"^(\d)0s$|^(19[5-9]0|20[0-4]0)s$"), word) {
        let start = match c.get(2) {
            Some(full) => full.as_str().parse().ok()?,
            None => two_digit_decade(c[1].parse().ok()?, current_year),
        };
        return decade(start);
    }
    if let Some(c) = captures(rx!(r"^(\d)0$"), word) {
        if t::QUANTITY_NEXT.contains(&next) {
            return None;
        }
        let del = prev == "del" && next != "de" && !t::MONTHS.contains(&next);
        if chained || after_cue || del {
            return decade(two_digit_decade(c[1].parse().ok()?, current_year));
        }
    }
    if let Some((_, digit)) = t::DECADE_WORDS.iter().find(|(w, _)| *w == word) {
        if t::QUANTITY_NEXT.contains(&next) {
            return None;
        }
        if chained || after_cue || prev == "del" || word.ends_with('s') {
            return decade(1900 + digit * 10);
        }
    }
    None
}

/// `folded`: the words of the request; `blocked`: the ones already read as something else.
pub fn find(folded: &[String], blocked: &[bool], current_year: i32) -> Option<Hit> {
    let at = |i, chained| element_at(folded, blocked, i, chained, current_year);
    let first = (0..folded.len()).find_map(|i| at(i, false))?;
    let mut elements = vec![first];
    let mut consumed = BTreeSet::from([first.index]);
    let mut last = first;
    loop {
        let conn = last.index + 1;
        if conn >= folded.len() || blocked[conn] || !t::CONNECTORS.contains(&folded[conn].as_str())
        {
            break;
        }
        let mut k = conn + 1;
        while k < folded.len()
            && !blocked[k]
            && t::FILLERS.contains(&folded[k].as_str())
            && at(k, true).is_none()
        {
            k += 1;
        }
        let Some(next) = at(k, !last.is_year).filter(|n| n.is_year == last.is_year) else { break };
        consumed.extend(conn..=next.index);
        elements.push(next);
        last = next;
    }
    let is_cue =
        |w: &str| t::CUES.contains(&w) || t::AFTER_CUES.contains(&w) || t::BEFORE_CUES.contains(&w);
    let cues: Vec<usize> =
        (0..first.index).rev().take_while(|c| !blocked[*c] && is_cue(&folded[*c])).collect();
    let cued = |list: &[&str]| cues.iter().any(|c| list.contains(&folded[*c].as_str()));
    if elements.len() >= 2 {
        let from = elements.iter().map(|e| e.from).min()?;
        let to = elements.iter().map(|e| e.to).max()?;
        consumed.extend(&cues);
        return Some(Hit { range: Range { from, to }, drop_indexes: consumed });
    }
    if !first.is_year {
        let range = Range { from: first.from, to: first.to };
        return Some(Hit { range, drop_indexes: BTreeSet::new() });
    }
    let y = first.from;
    let range = if cued(t::AFTER_CUES) && y <= current_year {
        Range { from: y, to: current_year }
    } else if cued(t::BEFORE_CUES) {
        let upper = if cued(&["antes", "before"]) { y - 1 } else { y };
        Range { from: upper.min(1950), to: upper }
    } else {
        return Some(Hit { range: Range { from: y, to: y }, drop_indexes: consumed });
    };
    consumed.extend(&cues);
    Some(Hit { range, drop_indexes: consumed })
}

/// "1990-1999", "80's" and "80-90" written the way [`find`] reads them.
pub fn normalize(prompt: &str) -> String {
    let s = rx!(r"(\d{4})\s*[-–—]\s*(\d{4})").replace_all(prompt, "$1 a $2").into_owned();
    let s = rx!(r"\b(\d0)'?s\b").replace_all(&s, "${1}s").into_owned();
    rx!(r"\b(\d0)s?\s*[-–—/]\s*(\d0)s?\b").replace_all(&s, "${1}s a ${2}s").into_owned()
}

pub const ENOUGH_VERIFIED: usize = 8;

/// The songs inside the years; the ones of unknown year only while there are too few. Protected ones stay.
pub fn select<T: Clone>(
    items: &[T],
    year_of: impl Fn(&T) -> Option<i32>,
    range: Range,
    is_protected: impl Fn(&T) -> bool,
) -> Vec<T> {
    let mut sure = Vec::new();
    let mut unknown = Vec::new();
    for item in items {
        match year_of(item) {
            _ if is_protected(item) => sure.push(item.clone()),
            Some(y) if range.contains(y) => sure.push(item.clone()),
            Some(_) => {}
            None => unknown.push(item.clone()),
        }
    }
    if sure.len() < ENOUGH_VERIFIED {
        sure.extend(unknown);
    }
    sure
}

/// A greatest-hits album says when it was put together, not when its songs came out.
pub fn trustworthy_album_year(album_title: Option<&str>, year: Option<i32>) -> Option<i32> {
    let title = fold(album_title.unwrap_or(""));
    year.filter(|_| !title.split(' ').any(|w| t::COMPILATION_WORDS.contains(&w)))
}
