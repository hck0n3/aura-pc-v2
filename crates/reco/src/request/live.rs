//! "en vivo" asked for or refused. Port of `MusicRequestLive.kt`.

use super::song::Song;
use crate::live_version::{fold_marks, is_live};
use crate::rx;
use crate::tables::live as t;
use crate::text::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Pref {
    Live,
    NoLive,
}

struct Hit {
    from: usize,
    to: usize,
    refused: bool,
    studio: bool,
}

const LOOK_BACK: usize = 7;

fn fold(s: &str) -> String {
    rx!(r"[^\p{L}\p{N}]+").replace_all(&fold_marks(s), "").into_owned()
}

fn ends_clause(token: &str) -> bool {
    token.ends_with([',', '.', ';'])
}

fn hits(tokens: &[&str]) -> Vec<Hit> {
    let f: Vec<String> = tokens.iter().map(|x| fold(x)).collect();
    let get = |i: usize| f.get(i).map(String::as_str).unwrap_or("");
    let before = |i: usize| i.checked_sub(1).map_or("", get);
    let phrase = |i: usize, list: &[&'static str]| {
        list.iter()
            .copied()
            .find(|p| p.split(' ').enumerate().all(|(k, w)| i + k < f.len() && f[i + k] == w))
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < f.len() {
        let studio = phrase(i, t::STUDIO_PHRASES);
        let Some(said) = studio.or_else(|| phrase(i, t::LIVE_PHRASES)) else {
            i += 1;
            continue;
        };
        let mut from = i;
        let mut refused = false;
        for k in (0..i).rev().take(LOOK_BACK) {
            if ends_clause(tokens[k]) {
                break;
            }
            let w = get(k);
            // "pon Jamás (en vivo)": the refusing word is the title.
            let title = t::TITLE_PRONE.contains(&w) && t::REQUEST_VERBS.contains(&before(k));
            if t::NEGATIONS.contains(&w) && !title {
                refused = true;
                from = k;
            } else if !t::FILLER.contains(&w) {
                break;
            }
        }
        let mut to = i + said.split(' ').count();
        if !ends_clause(tokens[to - 1]) {
            let pair = get(to) == "para" && get(to + 1) == "nada";
            let after = to + if pair { 2 } else { 1 };
            if (t::AFTER_NO.contains(&get(to)) || pair)
                && (after >= f.len()
                    || ends_clause(tokens[after - 1])
                    || t::CLAUSE_OPENERS.contains(&get(after)))
            {
                refused = true;
                to = after;
            }
        }
        if studio.is_some() {
            out.push(Hit { from, to, refused: !refused, studio: true });
        } else {
            let counts = match said {
                "vivo" | "vivos" => refused && ["de", "sin", "ni", "cero"].contains(&before(i)),
                "live" if !refused => {
                    to == f.len()
                        || ends_clause(tokens[to - 1])
                        || t::LIVE_FRAMING.contains(&get(to))
                        || t::LIVE_FRAMING.contains(&before(i))
                }
                _ => true,
            };
            if counts {
                out.push(Hit { from, to, refused, studio: false });
            }
        }
        i = to;
    }
    out
}

pub fn preference(prompt: &str) -> Option<Pref> {
    let found = hits(&words(prompt));
    if found.iter().any(|h| h.refused) {
        Some(Pref::NoLive)
    } else {
        (!found.is_empty()).then_some(Pref::Live)
    }
}

/// The request without the live words it refuses: they must not be searched for.
pub fn search_prompt(prompt: &str) -> String {
    dropping(prompt, |h| h.refused || h.studio)
}

pub fn without_live_words(prompt: &str) -> String {
    dropping(prompt, |_| true)
}

fn dropping(prompt: &str, which: impl Fn(&Hit) -> bool) -> String {
    let tokens = words(prompt);
    let mut drop = vec![false; tokens.len()];
    hits(&tokens).iter().filter(|h| which(h)).for_each(|h| drop[h.from..h.to].fill(true));
    if !drop.contains(&true) {
        return prompt.to_string();
    }
    let mut kept: Vec<&str> =
        tokens.iter().zip(&drop).filter(|(_, d)| !**d).map(|(x, _)| *x).collect();
    while kept.last().is_some_and(|w| t::DANGLING.contains(&fold(w).as_str())) {
        kept.pop();
    }
    let kept = kept.join(" ");
    let kept = kept.trim_matches([',', '.', ';']).trim();
    if kept.is_empty() { "música" } else { kept }.to_string()
}

pub fn apply(pref: Option<Pref>, songs: Vec<Song>) -> Vec<Song> {
    let Some(pref) = pref else { return songs };
    let fits = |s: &Song| is_live(&s.title, s.album.as_deref()) == (pref == Pref::Live);
    songs.into_iter().filter(fits).collect()
}
