//! A request that is a song's own name and who sings it ("Despacito de Luis Fonsi"): which song found is
//! that very one, and not a cover, another version or something else of the artist's. Mirrored in
//! `MusicRequestNamed.kt` of Aura for Android.

use super::song::Song;
use super::titles::base_title_key;
use super::{query, spelling};
use crate::music_style;
use crate::tables::generator::VERSION_WORDS;
use crate::tables::query as t;
use crate::text::{tokens, unaccent};

/// Said around a name, and never missed in the song found.
const AROUND: &[&str] = &[
    "cancion",
    "tema",
    "rola",
    "oficial",
    "official",
    "original",
    "audio",
    "video",
    "letra",
    "llamada",
    "llamado",
    "titulada",
    "cantante",
    "artista",
    "grupo",
    "song",
    "con",
    "por",
    "by",
    "ft",
    "feat",
    "featuring",
    "x",
    "e",
];
/// What a song is called in a request, not its name.
const LABELS: &[&str] =
    &["cancion", "tema", "rola", "oficial", "official", "llamada", "titulada", "song"];
/// In the name of who sings other people's songs.
const BORROWED: &[&str] = &[
    "tribute",
    "tributo",
    "cover",
    "covers",
    "karaoke",
    "homenaje",
    "originally",
    "famous",
    "instrumental",
    "lullaby",
];
/// Another recording of the song, besides the version words.
const TAKES: &[&str] =
    &["take", "outtake", "rehearsal", "ensayo", "session", "sessions", "sesion", "sesiones"];
/// The same recording, only sounding better.
const REMASTERS: &[&str] = &["remaster", "remastered", "remasterizado", "remasterizada"];
/// Several songs are asked for, unless the title has the word.
const SEVERAL: &[&str] = &[
    "canciones",
    "musica",
    "temas",
    "rolas",
    "exitos",
    "mejores",
    "playlist",
    "lista",
    "songs",
    "music",
    "hits",
    "discografia",
    "album",
    "disco",
];
const ARTICLES: &[&str] = &["la", "el", "los", "las", "lo", "the", "un", "una"];
/// Longer than any title with its singers.
const MAX_WORDS: usize = 14;

fn is_joint(w: &str) -> bool {
    t::CONNECTOR_WORDS.contains(&w)
}

fn folded(text: &str) -> Vec<String> {
    tokens(&unaccent(text)).into_iter().map(String::from).collect()
}

fn asked_words(request: &str) -> Vec<String> {
    folded(&query::without_lead_in(request))
}

fn needed(asked: &[String]) -> Vec<&str> {
    let all = asked.iter().map(String::as_str);
    all.filter(|w| !is_joint(w) && !AROUND.contains(w)).collect()
}

/// What to have YouTube complete to find the song: the names without what joins them, since it
/// completes "despacito luis fonsi" to that song and "despacito de luis fonsi" to another of his, and
/// then the title alone. Empty when the request is too short or too long to name a song and a singer.
pub fn lookups(request: &str) -> Vec<String> {
    let asked = asked_words(request);
    if asked.len() < 2 || asked.len() > MAX_WORDS || needed(&asked).is_empty() {
        return Vec::new();
    }
    let label = |w: &&String| LABELS.contains(&w.as_str());
    let said: Vec<&String> = asked.iter().skip_while(|w| ARTICLES.contains(&w.as_str())).collect();
    // "La canción X", but "La Bachata".
    let said = if said.first().is_some_and(label) { said } else { asked.iter().collect() };
    let said: Vec<&str> = said.into_iter().filter(|w| !label(w)).map(String::as_str).collect();
    let joined = |w: &&str| ["de", "del", "by"].contains(w);
    let names: Vec<&str> = said.iter().copied().filter(|w| !joined(w)).collect();
    let mut out = vec![names.join(" ")];
    if let Some(at) = said.iter().rposition(|w| joined(&w)).filter(|at| *at > 0) {
        out.push(said[..at].join(" "));
    }
    out.retain(|x| !x.is_empty());
    out
}

/// How far a word heard or typed is from the one written: none, only its spelling, or its sound too.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Off {
    No,
    Spelling,
    Sound,
}

fn compare(said: &str, written: &str) -> Option<Off> {
    if said == written {
        return Some(Off::No);
    }
    let n = said.chars().count().min(written.chars().count());
    if n < 4 || said.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let (a, b) = (spelling::key(said), spelling::key(written));
    if a == b {
        return Some(Off::Spelling);
    }
    (distance(&a, &b) <= if n < 7 { 1 } else { 2 }).then_some(Off::Sound)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let change = corner + usize::from(x != *y);
            corner = row[j + 1];
            row[j + 1] = change.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

fn closest(said: &str, written: &[String]) -> Option<Off> {
    let all = written.iter().filter_map(|w| compare(said, w));
    all.min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
}

/// "salsa", "lo mejor", "éxitos": with an artist they ask for his music, though he may have a song
/// with that name.
fn is_no_title(base: &[String]) -> bool {
    let content: Vec<&str> = base.iter().map(String::as_str).filter(|w| !is_joint(w)).collect();
    // "Lento" by Julieta Venegas is a song; "lento" and "suave" together are a mood.
    let soft = content.len() > 1;
    let empty = |w: &&str| {
        t::FILLER_WORDS.contains(w)
            || (soft && t::SOFT_WORDS.contains(w))
            || t::NAME_LEAD_WORDS.contains(w)
            || AROUND.contains(w)
            || ["mejor", "mejores", "musica", "canciones", "temas", "mix"].contains(w)
    };
    match content.as_slice() {
        // "La La La" is one; "lo mejor" is not.
        [] => base.len() < 2 || base.iter().any(|w| empty(&w.as_str())),
        [one] if base.len() == 1 => empty(one) || music_style::names_a_style(one),
        all => all.iter().all(empty) && base.len() < 3,
    }
}

/// How well `song` is the one asked for; `None` when something asked is not in it, or its title says
/// something not asked.
fn score(
    asked: &[String],
    names: &[&str],
    several: &[String],
    song: &Song,
    exactly: bool,
) -> Option<f64> {
    let title = folded(&song.title);
    if several.iter().any(|w| !title.contains(w)) {
        return None;
    }
    let base = folded(&base_title_key(&song.title));
    if base.is_empty() || is_no_title(&base) {
        return None;
    }
    let said = |w: &String| {
        let best = asked.iter().filter_map(|a| compare(a, w));
        best.min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    };
    let only_joints = base.iter().all(|w| is_joint(w));
    let title_said = |w: &String| (is_joint(w) && !only_joints) || said(w).is_some();
    if !base.iter().all(title_said) {
        return None;
    }
    let artists: Vec<Vec<String>> = song.names().into_iter().map(folded).collect();
    let credits = artists.concat();
    let (mut spelling, mut sound, mut by_artist) = (0, 0, false);
    for word in names {
        let (in_title, in_credits) = (closest(word, &title), closest(word, &credits));
        by_artist |= in_credits.is_some() && in_title.is_none();
        let off = match (in_title, in_credits) {
            (Some(a), Some(b)) => {
                if a <= b {
                    a
                } else {
                    b
                }
            }
            (a, b) => a.or(b)?,
        };
        spelling += usize::from(off == Off::Spelling);
        sound += usize::from(off == Off::Sound);
    }
    if !by_artist || (exactly && spelling + sound > 0) || sound * 2 > names.len() {
        return None;
    }
    let borrowed = |w: &String| BORROWED.contains(&w.as_str()) && said(w).is_none();
    let another = another_version(asked, &song.title);
    if credits.iter().any(borrowed) || (exactly && another) {
        return None;
    }
    let whole =
        |a: &Vec<String>| !a.is_empty() && a.iter().all(|w| is_joint(w) || said(w).is_some());
    let remaster = title.iter().any(|w| REMASTERS.contains(&w.as_str()));
    let same = |w: &String| {
        remaster && (REMASTERS.contains(&w.as_str()) || w.chars().all(|c| c.is_ascii_digit()))
    };
    let extra = title.iter().filter(|w| !is_joint(w) && !same(w) && said(w).is_none()).count();
    let mut score = 10.0 - sound as f64 - 0.5 * spelling as f64 - 0.5 * extra.min(4) as f64;
    if !artists.iter().any(whole) {
        score -= 1.0;
    } else if artists.first().is_some_and(whole) {
        score += 0.4;
    }
    if another {
        score -= 5.0;
    }
    Some(score)
}

/// Not the recording asked for: a version nobody asked for, or not the version that was.
fn another_version(asked: &[String], title: &str) -> bool {
    let version = |w: &String| {
        let w = w.as_str();
        (VERSION_WORDS.contains(&w) && !REMASTERS.contains(&w)) || TAKES.contains(&w)
    };
    folded(title).iter().any(version) != asked.iter().any(version)
}

/// The song the request names with its singer. `exactly`: the one asked for and written as it is, not
/// only alike or another version of it.
pub fn find(request: &str, songs: &[Song], exactly: bool) -> Option<usize> {
    let asked = asked_words(request);
    let names = needed(&asked);
    if !(2..=MAX_WORDS).contains(&names.len()) {
        return None;
    }
    let mut several = folded(request);
    several.retain(|w| SEVERAL.contains(&w.as_str()));
    let mut best: Option<(usize, f64)> = None;
    for (i, song) in songs.iter().enumerate() {
        // The order they were found in settles the rest: the best known comes first.
        let Some(score) =
            score(&asked, &names, &several, song, exactly).map(|s| s - i as f64 * 0.01)
        else {
            continue;
        };
        if best.is_none_or(|(_, b)| score > b) {
            best = Some((i, score));
        }
    }
    best.map(|(i, _)| i)
}

/// Whether a suggestion has every word typed; the last may be only begun.
pub fn covers(typed: &str, song: &Song) -> bool {
    let typed = folded(typed);
    let written = folded(&format!("{} {}", song.title, song.names().join(" ")));
    let last = typed.len().saturating_sub(1);
    !typed.is_empty()
        && typed.iter().enumerate().all(|(i, w)| {
            is_joint(w) || written.iter().any(|x| if i == last { x.starts_with(w) } else { x == w })
        })
}

/// What was dictated, with the song or the artist it names as they are really written, when one of
/// `found` sounds like it. `None`: it is fine as it was heard.
pub fn heard(text: &str, found: &[Song]) -> Option<String> {
    if find(text, found, true).is_some() {
        return None;
    }
    if let Some(at) = find(text, found, false) {
        let song = &found[at];
        if another_version(&asked_words(text), &song.title) {
            return None;
        }
        return Some(match song.primary() {
            Some(artist) => format!("{} de {artist}", song.title),
            None => song.title.clone(),
        });
    }
    let asked = asked_words(text);
    let bare: Vec<&String> = asked.iter().skip_while(|w| ARTICLES.contains(&w.as_str())).collect();
    // An artist alone: a card without a title.
    let artist =
        found.iter().filter(|s| s.title.is_empty()).filter_map(Song::primary).find(|a| {
            let name: Vec<String> =
                folded(a).into_iter().skip_while(|w| ARTICLES.contains(&w.as_str())).collect();
            let alike = |(a, b): (&&String, &String)| compare(a, b).is_some();
            bare.len() == name.len() && bare.len() > 1 && bare.iter().zip(&name).all(alike)
        })?;
    let same = folded(artist) == asked;
    (!same).then(|| artist.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::song::Artist;
    use super::*;

    fn song(title: &str, artists: &[&str]) -> Song {
        let artists = artists.iter().map(|a| Artist { name: a.to_string(), id: None }).collect();
        Song { id: title.into(), title: title.into(), artists, ..Song::default() }
    }

    /// What YouTube Music answered on 2026-12-29, the official one moved down.
    fn despacito() -> Vec<Song> {
        vec![
            song("Échame La Culpa", &["Luis Fonsi", "Demi Lovato"]),
            song("Despacito", &["Kezayal"]),
            song("Luis Fonsi & Daddy Yankee Despacito", &["ASTIYAN"]),
            song("Despacito", &["Luis Fonsi Tribute Band"]),
            song("Despacito (Versión Banda)", &["Luis Fonsi", "Banda Clave Nueva"]),
            song("Despacito (Remix) (con Justin Bieber)", &["Luis Fonsi", "Daddy Yankee"]),
            song("Despacito", &["Luis Fonsi", "Daddy Yankee"]),
            song("Despacito", &["Luis Fonsi"]),
        ]
    }

    #[test]
    fn the_official_song_goes_before_every_other_one_with_its_name() {
        let found = despacito();
        for asked in [
            "Despacito de Luis Fonsi",
            "pon Despacito de Luis Fonsi",
            "ponme la canción despacito luis fonsi",
            "luis fonsi despacito",
            "Despacito de Luis Fonsi y Daddy Yankee",
            "despacito fonsi",
            "Despacito oficial de Luis Fonsi",
        ] {
            assert_eq!(find(asked, &found, true), Some(6), "{asked}");
        }
        assert_eq!(find("despacito remix luis fonsi", &found, true), Some(5));
        assert_eq!(
            find("Despacito (Remix) (con Justin Bieber) de Luis Fonsi", &found, true),
            Some(5)
        );
        assert_eq!(find("Despacito de Luis Fonsi", &found[..3], false), None);
    }

    #[test]
    fn the_same_recording_goes_before_another_one() {
        let found = [
            song("Yesterday", &["Made famous by The Beatles"]),
            song("Yesterday (Take 1)", &["The Beatles"]),
            song("Yesterday (Remastered 2009)", &["The Beatles"]),
        ];
        assert_eq!(find("Yesterday the beatles", &found, true), Some(2));
        assert_eq!(find("Yesterday the beatles", &found[..2], true), None);
        assert_eq!(find("Yesterday the beatles", &found[..2], false), Some(1));
        assert_eq!(heard("Yesterday the beatles", &found[..2]), None);
    }

    #[test]
    fn titles_with_words_of_a_style_or_a_refusal_are_titles() {
        for (asked, title, artist) in [
            ("Bachata Rosa de Juan Luis Guerra", "Bachata Rosa", "Juan Luis Guerra"),
            ("La Bachata de Manuel Turizo", "La Bachata", "Manuel Turizo"),
            ("Sin Pijama de Becky G", "Sin Pijama", "Becky G"),
            ("No Me Doy Por Vencido de Luis Fonsi", "No Me Doy Por Vencido", "Luis Fonsi"),
            ("feliz navidad de josé feliciano", "Feliz Navidad", "José Feliciano"),
            ("Lento de Julieta Venegas", "Lento", "Julieta Venegas"),
            ("perdon nicky jam", "El Perdón", "Nicky Jam"),
            ("un año sebastian yatra", "Un Año", "Sebastián Yatra"),
            ("la mejor versión de mí natti natasha", "La Mejor Versión de Mi", "Natti Natasha"),
            ("bohemian rhapsody by queen", "Bohemian Rhapsody", "Queen"),
        ] {
            assert_eq!(find(asked, &[song(title, &[artist])], true), Some(0), "{asked}");
        }
    }

    #[test]
    fn asking_for_an_artists_music_is_not_asking_for_a_song() {
        for (asked, title, artist) in [
            ("reggaeton de J Balvin", "Reggaeton", "J Balvin"),
            ("lo mejor de Luis Miguel", "Lo Mejor", "Luis Miguel"),
            ("musica de Queen", "Música", "Queen"),
            ("Luis Miguel", "Luis Miguel", "Luis Miguel"),
            ("salsa para bailar de Marc Anthony", "Bailar", "Marc Anthony"),
            ("canciones de amor de Marc Anthony", "Amor", "Marc Anthony"),
            ("pon música de amor de Marc Anthony", "Amor", "Marc Anthony"),
            ("parecido a Bad Bunny", "Baticano", "Bad Bunny"),
        ] {
            assert_eq!(find(asked, &[song(title, &[artist])], false), None, "{asked}");
        }
    }

    #[test]
    fn what_was_misheard_is_written_as_the_song_is() {
        let found = despacito();
        assert_eq!(
            heard("despasito de luis fonci", &found).as_deref(),
            Some("Despacito de Luis Fonsi")
        );
        assert_eq!(heard("Despacito de Luis Fonsi", &found), None);
        assert_eq!(heard("música para dormir", &found), None);
        let romeo = [song("", &["Romeo Santos"])];
        assert_eq!(heard("romeo zantos", &romeo).as_deref(), Some("Romeo Santos"));
        assert_eq!(heard("romeo zantos para bailar", &romeo), None);
        assert_eq!(heard("romeo santos", &romeo), None);
    }

    #[test]
    fn a_suggestion_has_what_was_typed() {
        let found = despacito();
        assert!(!covers("Despacito de Luis", &found[0]));
        assert!(covers("Despacito de Lui", &found[6]));
        assert!(!covers("Despaci Luis", &found[6]));
    }

    #[test]
    fn what_joins_the_names_is_not_looked_up() {
        let of = |asked| lookups(asked);
        assert_eq!(of("pon Despacito de Luis Fonsi"), ["despacito luis fonsi", "despacito"]);
        assert_eq!(
            of("la canción Un Año de Sebastián Yatra"),
            ["un ano sebastian yatra", "un ano"]
        );
        assert_eq!(of("La Bachata de Manuel Turizo"), ["la bachata manuel turizo", "la bachata"]);
        assert_eq!(of("perdon nicky jam"), ["perdon nicky jam"]);
        assert!(of("Despacito").is_empty());
    }
}
