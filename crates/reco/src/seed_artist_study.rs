//! What an artist's own page says about their faith: biography, titles and lyrics. Port of the pure
//! part of `reco/SeedArtistStudy.kt`.

use crate::genre_lane;
use crate::rx;
use crate::text::{fold, hit};

pub const TTL_MS: i64 = 7 * crate::types::DAY_MS;
pub const FAITH_TTL_MS: i64 = 30 * crate::types::DAY_MS;

macro_rules! music_words {
    ($extra:literal) => {
        concat!(
            r"(musica|music|urbana|urbano|rap|rapero|rapera|rapper|hip hop|reggaeton|regueton|reguetonero|",
            r"trap|dembow|salsa|merengue|bachata|cumbia|rock|pop|cantante|singer|cantautor|cantautora|songwriter|artista|artist|",
            r"banda|band|grupo|group|musico|musician",
            $extra,
            r")"
        )
    };
}

fn christian_bio_words() -> &'static fancy_regex::Regex {
    rx!(concat!(
        r"\b",
        music_words!("|ministerio|ministry"),
        r"s?\s+(cristian[oa]s?|gospel)\b|\b(christian|gospel)\s+",
        music_words!("|ministerio|ministry"),
        r"s?\b"
    ))
}

fn secular_music() -> &'static fancy_regex::Regex {
    rx!(concat!(r"\b", music_words!(""), r"s?\b"))
}

fn devotion(folded: &str) -> bool {
    hit(
        rx!(concat!(
            r"\b(glorifi|exalt|alab|ador)\p{L}*\s+(a\s+|al\s+)(nuestro\s+)?(senor\s+)?((jesucristo|jesus|cristo|dios|deus)\b|senor(?=\s*(?:[.,;:)]|$|y\b)))|",
            r"\bglorif(y|ies|ying)\s+(god|jesus|christ|the\s+lord)\b"
        )),
        folded,
    )
}

/// Sentences, without cutting after an abbreviation ("St.", "Dr.").
fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for piece in rx!(r"(?<=[.!?])\s+|\n+").split(text.trim()).flatten() {
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(piece);
        if !hit(rx!(r"(?:^|[\s(])\p{L}{1,3}\.$"), &current) {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

/// The sentence that says who they are ("X is a singer…"), folded.
fn defining_sentence(description: &str) -> Option<String> {
    let defining = rx!(
        r"\b(es|fue|son|fueron|is|was|are|were)\s+(un|una|uno|unos|unas|a|an|the|el|la|los|las|one\s+of)\b"
    );
    sentences(description).iter().take(3).map(|s| fold(s)).find(|s| hit(defining, s))
}

pub fn christian_bio(description: Option<&str>) -> bool {
    const PHRASES: &[&str] = &[
        "musica de adoracion",
        "alabanza y adoracion",
        "tematica cristiana",
        "salmista",
        "de corte cristiano",
        "contemporary christian",
    ];
    let Some(description) = description.filter(|d| !d.trim().is_empty()) else { return false };
    let defining = defining_sentence(description);
    let secular_act = defining.as_deref().filter(|d| hit(secular_music(), d));
    if devotion(secular_act.unwrap_or(&fold(description))) {
        return true;
    }
    let Some(defining) = defining else {
        let start: Vec<String> = sentences(description).into_iter().take(3).collect();
        let text = fold(&start.join(" "));
        let said = christian_bio_words().find_iter(&text).flatten();
        return said.filter(|m| !m.as_str().contains("gospel")).count() >= 2;
    };
    let other_than_gospel =
        rx!(r"(?<!\p{L})(soul|blues|r b|rnb|jazz|country|rock|pop|funk|disco)(?!\p{L})");
    let said = christian_bio_words()
        .find_iter(&defining)
        .flatten()
        .any(|m| !m.as_str().contains("gospel") || !hit(other_than_gospel, &defining));
    said || crate::text::has_any(&format!(" {defining} "), PHRASES)
}

pub fn secular_bio(description: Option<&str>, titles: &[String]) -> bool {
    let Some(text) = description.filter(|d| !d.trim().is_empty()) else { return false };
    if christian_bio(description) || devotion(&fold(text)) {
        return false;
    }
    let Some(defining) = defining_sentence(text) else { return false };
    hit(secular_music(), &defining)
        && !genre_lane::says_christian(&[Some(&format!(" {} ", without_names(&defining)))])
        && !titles.iter().any(|t| own_words_christian(t))
}

/// At least two records named "salsa cristiana", "christian rap"…
pub fn christian_labels(catalogue: &[(String, Option<String>)]) -> bool {
    let label = rx!(concat!(
        r"(?<!\p{L})(musica|salsa|merengue|bachata|cumbia|vallenato|balada|ranchera|corridos?|nortena|banda|mariachi|reggaeton|regueton|rap|trap|",
        r"dembow|urbano|rock|pop|adoracion|alabanza)s?\s?cristian[oa]s?(?!\p{L})|(?<!\p{L})christian\s?(music|rap|hip\s?hop|rock|pop|worship)(?!\p{L})"
    ));
    let labels = catalogue.iter().filter_map(|(title, album)| {
        let said = album.iter().chain([title]).find(|t| hit(label, &fold(t)))?;
        Some(fold(&rx!(r"[(\[][^)\]]*[)\]]").replace_all(said, " ")))
    });
    crate::text::distinct(labels).len() >= 2
}

/// Half of the titles, of four or more.
pub fn christian_catalogue(titles: &[String]) -> bool {
    titles.len() >= 4
        && titles.iter().filter(|t| own_words_christian(t)).count() * 2 >= titles.len()
}

fn faith_words() -> &'static fancy_regex::Regex {
    rx!(concat!(
        r"(?<!\p{L})(jesucristo|cristo|esp[ií]ritu santo|rey de reyes|jehov[aá]|yahweh|yahv[eé]|evangelio|calvario|",
        r"gloria a dios|alabanza|alabar[eé]?|holy spirit|jesus christ|praise the lord|lord of lords|my savior|my saviour)(?!\p{L})"
    ))
}

fn christian_lyric(lyrics: &str) -> bool {
    let text = lyrics.to_lowercase();
    let faith: Vec<&str> = faith_words().find_iter(&text).flatten().map(|m| m.as_str()).collect();
    let ambiguous =
        rx!(r"(?<!\p{L})(jes[uú]s|aleluya|hallelujah|el se[nñ]or|mi se[nñ]or|salvador)(?!\p{L})");
    crate::text::distinct(faith.iter()).len() >= 2
        && faith.len() + ambiguous.find_iter(&text).flatten().count() >= 4
}

/// Two songs about faith, and at least half of the ones read.
pub fn christian_lyrics(lyrics: &[String]) -> bool {
    let read: Vec<&String> = lyrics.iter().filter(|l| !l.trim().is_empty()).collect();
    let faith = read.iter().filter(|l| christian_lyric(l)).count();
    faith >= 2 && faith * 2 >= read.len()
}

pub fn plainly_faith(text: &str) -> bool {
    hit(faith_words(), &without_credits(&text.to_lowercase()))
}

/// The words themselves are Christian: not a guest's credit, and not someone called Cristian.
pub fn own_words_christian(text: &str) -> bool {
    let own = without_credits(&text.to_lowercase());
    genre_lane::says_christian(&[Some(&format!(" {}", without_names(&own)))])
}

fn without_names(text: &str) -> String {
    let names = rx!(
        r"\b(christian|cristian|cristobal|cristóbal)\b(?!\s+(rap|hip hop|music|musica|música|rock|pop|worship|trap|reggaeton|songs?)\b)"
    );
    names.replace_all(text, " ").into_owned()
}

fn without_credits(text: &str) -> String {
    let credits = rx!(r"[(\[](?:feat|ft|with|con)\b[^)\]]*[)\]]");
    credits
        .replace_all(text, |c: &fancy_regex::Captures| {
            let said = format!(" {}", without_names(&c[0]));
            if genre_lane::says_christian(&[Some(&said)]) {
                c[0].to_string()
            } else {
                " ".into()
            }
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_biography_says_who_sings_for_god() {
        assert!(christian_bio(Some(
            "Ana Ruiz es una cantante cristiana de Honduras. Nació en 1990."
        )));
        assert!(!christian_bio(Some(
            "Ana Ruiz es una cantante de salsa. Creció oyendo música cristiana."
        )));
        assert!(secular_bio(Some("Ana Ruiz es una cantante de salsa."), &[]));
        assert!(!secular_bio(Some("Ana Ruiz nació en 1990."), &[]));
    }

    #[test]
    fn a_name_is_not_a_faith() {
        assert!(!own_words_christian("Adiós Amor (feat. Christian Nodal)"));
        assert!(own_words_christian("Alabanza a Dios"));
        assert!(own_words_christian("Rap cristiano mix"));
    }
}
