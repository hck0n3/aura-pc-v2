//! The request as a person types it, put into the words every other module reads: "q" is "que", "una hora
//! y media" is "90 minutos", "este año" is a number. Port of `MusicRequestWords.kt`.

use super::spelling;
use crate::tables::words as t;
use fancy_regex::{Captures, Regex};
use std::sync::LazyLock;

const L: &str = r"(?<![\p{L}\p{N}'’-])";
const R: &str = r"(?![\p{L}\p{N}'’.-])";

fn bounded(inner: &str) -> Regex {
    Regex::new(&format!("(?i){L}{inner}{R}")).expect("valid pattern")
}

static ABBREVIATIONS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    let exact = |s: &str| Regex::new(&format!("{L}{s}{R}")).expect("valid pattern");
    t::ABBREVIATIONS.iter().map(|(short, word)| (exact(short), *word)).collect()
});

static COUNTED: LazyLock<Regex> = LazyLock::new(|| {
    let mut numbers: Vec<&str> = t::UNITS.iter().map(|(w, _)| *w).collect();
    numbers.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    bounded(&format!(
        r"({})(?:\s+y\s+(un|una|uno|dos|tres|cuatro|cinco|seis|siete|ocho|nueve))?\s+(canciones|cancion|canción|temas|tema|minutos|minuto|horas|hora|songs|song|tracks|minutes|hours|hour)",
        numbers.join("|")
    ))
});

static SPANS: LazyLock<[(Regex, &str); 3]> = LazyLock::new(|| {
    [
        (bounded(r"(?:una\s+)?hora\s+y\s+media"), "90 minutos"),
        (bounded(r"media\s+hora"), "30 minutos"),
        (bounded(r"un\s+par\s+de\s+horas"), "2 horas"),
    ]
});

static THIS_YEAR: LazyLock<Regex> =
    LazyLock::new(|| bounded(r"(?:de\s+|del\s+)?(?:este\s+a[ñn]o|this\s+year)"));

static LAST_YEAR: LazyLock<Regex> =
    LazyLock::new(|| bounded(r"(?:de\s+|del\s+)?(?:el\s+)?(?:a[ñn]o\s+pasado|last\s+year)"));

fn unit(word: &str) -> Option<i32> {
    let w = word.to_lowercase();
    t::UNITS.iter().find(|(u, _)| *u == w).map(|(_, n)| *n)
}

pub fn normalize(prompt: &str, current_year: i32) -> String {
    let mut s = prompt.to_string();
    for (re, word) in ABBREVIATIONS.iter() {
        s = re.replace_all(&s, *word).into_owned();
    }
    s = spelling::correct(&s);
    for (re, span) in SPANS.iter() {
        s = re.replace_all(&s, *span).into_owned();
    }
    s = COUNTED
        .replace_all(&s, |c: &Captures| {
            let Some(tens) = unit(&c[1]) else { return c[0].to_string() };
            let n = tens + c.get(2).and_then(|m| unit(m.as_str())).unwrap_or(0);
            let noun = c[3].to_lowercase();
            if n == 1 && !noun.starts_with("hor") && !noun.starts_with("hour") {
                c[0].to_string()
            } else {
                format!("{n} {}", &c[3])
            }
        })
        .into_owned();
    s = THIS_YEAR.replace_all(&s, format!("de {current_year}")).into_owned();
    LAST_YEAR.replace_all(&s, format!("de {}", current_year - 1)).into_owned()
}
