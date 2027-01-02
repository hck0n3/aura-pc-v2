//! Which part of what is being typed is a name to suggest. Port of `MusicRequestTypeAhead.kt`. Positions
//! are byte offsets into the text.

use crate::live_version::fold_marks as fold;
use crate::rx;
use crate::tables::type_ahead as t;
use crate::text::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fragment {
    pub start: usize,
    pub text: String,
}

const MIN_CHARS: usize = 2;
const MAX_WHOLE_WORDS: usize = 5;

/// As Android counts it: an emoji is two.
fn typed_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn is_break(c: char) -> bool {
    c.is_whitespace() || ",;.!?".contains(c)
}

fn typed_words(text: &str, from: usize) -> Vec<(usize, String)> {
    let found = rx!(r"[^\s,;.!?]+").find_iter(&text[from..]).flatten();
    found.map(|m| (from + m.start(), fold(m.as_str()))).collect()
}

/// `picked_end`: where the last picked name ends, zero when none was.
pub fn candidates(text: &str, picked_end: usize) -> Vec<Fragment> {
    if text.chars().next_back().is_none_or(is_break) {
        return Vec::new();
    }
    let base = if text.is_char_boundary(picked_end) { picked_end.min(text.len()) } else { 0 };
    let all = typed_words(text, base);
    let joins = |w: &str| t::JOINS.contains(&w);
    let request = |w: &str| t::REQUEST_WORDS.contains(&w);
    if all.last().is_none_or(|(_, w)| typed_len(w) < MIN_CHARS || joins(w)) {
        return Vec::new();
    }
    let mut out: Vec<Fragment> = Vec::new();
    let mut add = |from: usize| {
        let named: Vec<_> =
            all[from..].iter().skip_while(|(_, w)| request(w) || joins(w)).collect();
        let names = named.iter().any(|(_, w)| {
            !t::ARTICLES.contains(&w.as_str())
                && !request(w)
                && !joins(w)
                && w.chars().any(char::is_alphabetic)
        });
        let Some((start, _)) = named.first().filter(|_| names) else { return };
        let name = text[*start..].trim();
        if typed_len(name) >= MIN_CHARS && !out.iter().any(|f| f.start == *start) {
            out.push(Fragment { start: *start, text: name.to_string() });
        }
    };
    if base > 0 {
        if all.len() > 1 && t::ADD_NAME.contains(&all[0].1.as_str()) {
            add(1);
        }
        return out;
    }
    if all.iter().filter(|(_, w)| !request(w)).count() <= MAX_WHOLE_WORDS {
        add(0);
    }
    if let Some(join) = all.iter().position(|(_, w)| joins(w)) {
        add(join + 1);
    }
    out
}

/// The text with the fragment replaced by the picked name.
pub fn insert(text: &str, fragment: &Fragment, name: &str) -> String {
    let from = if text.is_char_boundary(fragment.start) { fragment.start } else { text.len() };
    let folded = fold(name);
    let wanted = words(&folded);
    let starts_name = |at: usize| {
        let typed = fold(&text[at..]);
        let typed: Vec<&str> = typed.split(is_break).filter(|w| !w.is_empty()).collect();
        !typed.is_empty()
            && typed.len() <= wanted.len()
            && typed.iter().zip(&wanted).enumerate().all(|(i, (a, b))| {
                if i + 1 == typed.len() {
                    b.starts_with(a)
                } else {
                    a == b
                }
            })
    };
    let found = typed_words(text, from).into_iter().map(|(at, _)| at).find(|at| starts_name(*at));
    format!("{}{} ", &text[..found.unwrap_or(from)], name.trim())
}
