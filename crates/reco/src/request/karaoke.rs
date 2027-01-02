//! A backing track to sing on: of a song, of an artist or of a style. Port of `MusicRequestKaraoke.kt`.

use super::ranking::spaced_by_artist;
use super::song::Song;
use super::{instrumental, intent, moods, query};
use crate::live_version::split;
use crate::rx;
use crate::tables::karaoke as t;
use crate::text::{distinct, fold, has_any, padded, squeeze, take, words};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A closed list: the track and its alternatives.
    Song,
    Artist,
    Style,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub subject: String,
    pub words: Vec<String>,
    pub instrumental: bool,
    pub style_only: bool,
}

impl Ask {
    pub fn query(&self) -> String {
        format!("{} {}", self.subject, if self.instrumental { "instrumental" } else { "karaoke" })
    }

    pub fn alt_query(&self) -> String {
        format!("{} {}", self.subject, if self.instrumental { "karaoke" } else { "instrumental" })
    }

    pub fn backing_query(&self) -> String {
        format!("{} backing track", self.subject)
    }
}

fn at(w: &[&str], i: usize, phrase: &[&str]) -> bool {
    w.len() >= i + phrase.len() && w[i..i + phrase.len()] == *phrase
}

fn find(w: &[&str], phrase: &[&str]) -> Option<usize> {
    (0..w.len()).find(|i| at(w, *i, phrase))
}

/// The longest phrase of `list` that starts at `i`; the first listed among equals.
fn longest(w: &[&str], i: usize, list: &[&'static str]) -> Option<Vec<&'static str>> {
    let mut best: Option<Vec<&str>> = None;
    for phrase in list {
        let p: Vec<&str> = phrase.split(' ').collect();
        if at(w, i, &p) && best.as_ref().is_none_or(|b| p.len() > b.len()) {
            best = Some(p);
        }
    }
    best
}

fn is_edge(w: &str) -> bool {
    t::EDGE.contains(&w)
}

/// `None` when the request is not for a backing track.
pub fn parse(prompt: &str, current_year: i32) -> Option<Ask> {
    let folded = fold(prompt);
    let tokens = words(&folded);
    let says = |phrase: &str| find(&tokens, &words(phrase)).is_some();
    let has_trigger = tokens.iter().any(|w| t::TRIGGERS.contains(w))
        || ["backing track", "backing tracks", "minus one", "sin voz"].iter().any(|p| says(p));
    let has_pista = backing_pista(&tokens);
    let has_instrumental = tokens.windows(2).any(|p| {
        ["instrumental", "instrumentales"].contains(&p[0]) && ["de", "del", "of"].contains(&p[1])
    });
    let has_sing =
        tokens.iter().any(|w| ["cantar", "cantarla", "cantarlo", "cantando"].contains(w))
            || says("to sing")
            || says("sing along");
    if !has_trigger && !has_pista && !has_instrumental && !has_sing {
        return None;
    }
    let mut kept: Vec<String> = Vec::new();
    for clause in prompt.split([',', ';', '.', '!', '?', '\n']) {
        let text = fold(clause);
        let text = rx!(r"\b\d{1,3}\s+(karaokes|pistas|canciones|temas|cantos)\b")
            .replace_all(&text, "$1")
            .into_owned();
        let text = rx!(r"\b(pon|ponme|dame|quiero|busca)\s+\d{1,3}\b")
            .replace_all(&text, "$1")
            .into_owned();
        kept.extend(clause_subject(&words(&text)).into_iter().map(String::from));
    }
    let lead = kept.iter().take_while(|w| is_edge(w)).count();
    let mut subject: Vec<&str> = kept[lead..].iter().map(String::as_str).collect();
    let trim_end = |s: &mut Vec<&str>| {
        while s.last().is_some_and(|w| is_edge(w)) {
            s.pop();
        }
    };
    trim_end(&mut subject);
    for tail in t::TAIL_COURTESY {
        let tail = words(tail);
        if subject.len() > tail.len() && subject.ends_with(&tail) {
            subject.truncate(subject.len() - tail.len());
        }
    }
    trim_end(&mut subject);
    let framing = |w: &&str| t::FRAMING.contains(w);
    let only_sing = !has_trigger && !has_pista && !has_instrumental;
    if subject.iter().all(framing) || (only_sing && subject.iter().any(framing)) {
        return None;
    }
    let text = subject.join(" ");
    let asked = intent::parse(&text, current_year);
    let names_a_theme = !asked.styles.is_empty()
        || asked.christian
        || asked.language.is_some()
        || asked.era.is_some()
        || asked.era_range.is_some()
        || moods::has_moment(&text);
    Some(Ask {
        words: subject.iter().map(|w| w.to_string()).collect(),
        instrumental: has_instrumental && !has_trigger && !has_pista,
        style_only: names_a_theme && query::is_theme_only(&text),
        subject: text,
    })
}

/// One clause of the request without the words that only ask for the track.
fn clause_subject<'a>(w: &[&'a str]) -> Vec<&'a str> {
    let mut kept = Vec::new();
    let mut i = 0;
    while i < w.len() {
        if let Some(marker) = longest(w, i, t::MARKERS) {
            i += marker.len();
            continue;
        }
        if t::TRIGGERS.contains(&w[i]) {
            i += 1;
            continue;
        }
        if kept.is_empty() {
            let next = |k: usize| w.get(k).copied().unwrap_or("");
            if t::DESIRE.contains(&w[i]) && t::DESIRE_NEXT.contains(&next(i + 1)) {
                i += 1;
                continue;
            }
            if let Some(lead) = longest(w, i, t::LEADS) {
                // "La canción de ..." may be the title itself.
                let noun = t::NOUN_LEADS.contains(&lead[0]);
                if !(noun && ["de", "del"].contains(&next(i + lead.len()))) {
                    i += lead.len();
                    continue;
                }
            }
        }
        kept.push(w[i]);
        i += 1;
    }
    kept
}

/// "pista" of a song, not of dancing or of ice.
fn backing_pista(w: &[&str]) -> bool {
    let get = |i: usize| w.get(i).copied().unwrap_or("");
    (0..w.len()).filter(|i| ["pista", "pistas"].contains(&w[*i])).any(|i| {
        let (next, after) = (get(i + 1), get(i + 2));
        let place = |x: &str| t::NOT_A_BACKING_TRACK.contains(&x);
        !place(next)
            && !(next == "de" && place(after))
            && [
                "de",
                "del",
                "para",
                "karaoke",
                "musical",
                "musicales",
                "instrumental",
                "con",
                "sin",
            ]
            .contains(&next)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tier {
    Karaoke,
    Instrumental,
    Other,
}

fn tier_of(song: &Song) -> Option<Tier> {
    let text = padded(&song.text());
    let by = padded(&song.names().join(" "));
    let any = |markers: &[&str]| has_any(&text, markers) || has_any(&by, markers);
    if any(t::KARAOKE_MARKERS) {
        Some(Tier::Karaoke)
    } else if any(t::INSTRUMENTAL_MARKERS) {
        Some(Tier::Instrumental)
    } else if any(t::OTHER_MARKERS) {
        Some(Tier::Other)
    } else {
        instrumental::is_instrumental(&song.title, song.album.as_deref(), &song.names())
            .then_some(Tier::Instrumental)
    }
}

/// A karaoke title taken apart: the song's words, who it is credited to, and each side of a dash.
struct Parts {
    song: Vec<String>,
    credit: HashSet<String>,
    segments: Vec<Vec<String>>,
}

fn without_brackets(title: &str) -> String {
    rx!(r"[(\[][^)\]]*[)\]]").replace_all(title, " ").into_owned()
}

fn parts_of(song: &Song) -> Parts {
    let inside: Vec<String> = rx!(r"[(\[]([^)\]]*)[)\]]")
        .captures_iter(&song.title)
        .flatten()
        .map(|c| c[1].to_string())
        .collect();
    let bare = without_brackets(&song.title);
    let mut parts = Parts { song: Vec::new(), credit: HashSet::new(), segments: Vec::new() };
    let mut credit = |list: &[&str]| parts.credit.extend(list.iter().map(|w| w.to_string()));
    for segment in split(rx!(r"\s[-–—|:]\s"), &bare) {
        let folded = fold(segment);
        let w = words(&folded);
        let mut cut = w.len();
        for lead in t::CREDIT_LEAD {
            if let Some(i) = find(&w, lead).filter(|i| *i < cut) {
                cut = i;
                credit(&w[i + lead.len()..]);
            }
        }
        let head: Vec<String> = w[..cut]
            .iter()
            .filter(|x| !t::WRAPPER_WORDS.contains(x))
            .map(|x| x.to_string())
            .collect();
        parts.song.extend(head.iter().cloned());
        if !head.is_empty() {
            parts.segments.push(head);
        }
    }
    if parts.segments.len() > 1 {
        parts
            .segments
            .iter()
            .for_each(|s| credit(&s.iter().map(String::as_str).collect::<Vec<_>>()));
    } else {
        parts.segments.clear();
    }
    let others = [inside.join(" "), song.album.clone().unwrap_or_default(), song.names().join(" ")];
    others.iter().for_each(|text| credit(&words(&fold(text))));
    parts
}

fn significant<S: AsRef<str>>(list: &[S]) -> Vec<&str> {
    let all: Vec<&str> = list.iter().map(AsRef::as_ref).collect();
    let kept: Vec<&str> = all.iter().filter(|w| !t::STOP.contains(w)).copied().collect();
    if kept.is_empty() {
        all
    } else {
        kept
    }
}

/// 1: the very song; 2: the song with credits; 3: probably; 0: another one.
fn song_tier(ask: &[String], parts: &Parts) -> u8 {
    let s = significant(ask);
    let of = |song: &Vec<String>| -> u8 {
        let b = significant(song);
        if s.is_empty() || b.is_empty() {
            0
        } else if b == s {
            1
        } else if let Some(i) = find(&s, &b) {
            let mut rest = s[..i].iter().chain(&s[i + b.len()..]);
            if rest.all(|w| parts.credit.contains(*w)) {
                2
            } else if b.len() >= 2 || b.len() as f64 / s.len() as f64 >= 0.6 {
                3
            } else {
                0
            }
        } else if find(&b, &s).is_some() && b.len() - s.len() <= 3 {
            2
        } else {
            0
        }
    };
    // Kotlin takes the largest number, not the best tier; kept so both apps choose the same.
    parts.segments.iter().map(of).chain([of(&parts.song)]).max().unwrap_or(0)
}

pub const SONG_LIST_MAX: usize = 8;

struct Scored {
    index: usize,
    tier: Tier,
    song_tier: u8,
    credit_all: bool,
    base_key: String,
    channel: String,
    score: f64,
}

/// The backing tracks among the songs found, as positions, best first. `None`: there is none.
pub fn select(ask: &Ask, songs: &[Song], target: usize) -> Option<(Kind, Vec<usize>)> {
    let asked = significant(&ask.words);
    let scored: Vec<Scored> = songs
        .iter()
        .enumerate()
        .filter_map(|(index, song)| {
            let tier = tier_of(song)?;
            let parts = parts_of(song);
            let song_tier = song_tier(&ask.words, &parts);
            let track = match (tier, ask.instrumental) {
                (Tier::Karaoke, false) | (Tier::Instrumental, true) => 4.0,
                (Tier::Karaoke, true) => 3.0,
                (Tier::Instrumental, false) => 2.0,
                (Tier::Other, _) => 0.0,
            };
            let title = [0.0, 12.0, 9.0, 3.0][usize::from(song_tier)];
            let lyrics = parts.credit.contains("lyrics") || parts.credit.contains("letra");
            let lyrics = if lyrics { 0.5 } else { 0.0 };
            Some(Scored {
                index,
                tier,
                song_tier,
                credit_all: !asked.is_empty() && asked.iter().all(|w| parts.credit.contains(*w)),
                base_key: parts.song.join(" "),
                channel: fold(song.primary().unwrap_or("")),
                score: title + track + lyrics - index as f64 * 0.01,
            })
        })
        .collect();
    if scored.is_empty() {
        return None;
    }
    let artist_songs = distinct(scored.iter().filter(|s| s.credit_all).map(|s| &s.base_key)).len();
    let kind = if ask.style_only {
        Kind::Style
    } else if scored.iter().any(|s| (1..=2).contains(&s.song_tier)) {
        Kind::Song
    } else if artist_songs >= 2 {
        Kind::Artist
    } else if scored.iter().any(|s| s.song_tier > 0) {
        Kind::Song
    } else {
        return None;
    };
    let fits = |s: &&Scored| match kind {
        Kind::Song => s.song_tier > 0,
        Kind::Artist => s.credit_all,
        Kind::Style => true,
    };
    let all: Vec<&Scored> = scored.iter().filter(fits).collect();
    let real: Vec<&Scored> = all.iter().filter(|s| s.tier != Tier::Other).copied().collect();
    let real_enough = match kind {
        Kind::Song => real.len() >= 2,
        Kind::Artist => true,
        Kind::Style => !real.is_empty(),
    };
    let mut accepted = if real_enough { real } else { all };
    accepted.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut seen = HashSet::new();
    accepted.retain(|s| {
        seen.insert(match kind {
            Kind::Song => format!("{}|{}|{:?}", s.base_key, s.channel, s.tier),
            _ if s.base_key.is_empty() => s.channel.clone(),
            _ => s.base_key.clone(),
        })
    });
    let channel = |s: &&Scored| Some(s.channel.clone());
    let ordered = if kind == Kind::Song {
        let rest = accepted.split_off(1.min(accepted.len()));
        accepted.extend(spaced_by_artist(rest, channel));
        accepted
    } else {
        spaced_by_artist(accepted, channel)
    };
    let cap = if kind == Kind::Song { target.min(SONG_LIST_MAX) } else { target }.max(1);
    Some((kind, ordered.into_iter().take(cap).map(|s| s.index).collect()))
}

/// "Karaoke: Amor eterno".
pub fn label(ask: &Ask, kind: Kind, best_title: Option<&str>, max: usize) -> String {
    let title = best_title.filter(|_| kind == Kind::Song).map(pretty_title).unwrap_or_default();
    let name = if title.is_empty() { title_case(&ask.subject) } else { title };
    let what = if ask.instrumental { "Instrumental" } else { "Karaoke" };
    take(&format!("{what}: {name}"), max)
}

fn pretty_title(title: &str) -> String {
    let bare = without_brackets(title);
    let noise = rx!(
        r"(?i)\b(karaoke|karaok[eé]|instrumental|versi[oó]n|version|with lyrics|lyrics|backing track|minus one|playback|pista|in the style of.*|originally performed by.*|made famous by.*)\b"
    );
    split(rx!(r"\s[-–—|:]\s"), &bare)
        .into_iter()
        .map(|s| squeeze(&noise.replace_all(s, " ")).trim_matches([' ', '-', ',', '.']).to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

fn title_case(text: &str) -> String {
    let cap = |w: &str| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    };
    words(text).into_iter().map(cap).collect::<Vec<_>>().join(" ")
}
