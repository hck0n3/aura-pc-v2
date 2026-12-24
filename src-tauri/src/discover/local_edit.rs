//! The playlist edits this computer understands without asking any AI: what most people ask for,
//! said the usual way in Spanish or English. A wish is only read when every word of it is
//! accounted for. Anything else is left to the AI, because half an edit is a wrong edit.

use std::collections::{HashMap, HashSet};

use aura_reco::live_version::is_live;
use aura_reco::request::instrumental::is_instrumental;
use aura_reco::text::fold;
use innertube::SongItem;

/// Songs added when the wish doesn't say how many.
const SOME: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub enum Add {
    /// So many songs of an artist.
    Of(String, usize),
    /// So many that go with the list.
    Alike(usize),
    /// One song: its title and its artist.
    Song(String, String),
}

#[derive(Debug, Default, PartialEq)]
pub struct Edit {
    pub remove: Vec<usize>,
    pub add: Vec<Add>,
}

const REMOVE: &[&str] = &[
    "quita",
    "quitar",
    "quitame",
    "quitale",
    "elimina",
    "eliminar",
    "eliminame",
    "borra",
    "borrar",
    "borrame",
    "saca",
    "sacar",
    "sacame",
    "remove",
    "delete",
    "drop",
];
const ADD: &[&str] = &[
    "anade", "anadir", "anademe", "anadele", "agrega", "agregar", "agregame", "agregale", "pon",
    "poner", "ponme", "ponle", "mete", "meteme", "metele", "suma", "sumale", "incluye", "add",
    "include",
];
const KEEP: &[&str] =
    &["deja solo", "deja solamente", "deja unicamente", "solo deja", "keep only", "only keep"];
const POLITE: &[&str] = &["por favor", "please", "porfa"];
/// Words that say nothing about which songs.
const FILLER: &[&str] = &[
    "el",
    "la",
    "los",
    "las",
    "lo",
    "todo",
    "toda",
    "todos",
    "todas",
    "que",
    "sean",
    "son",
    "esten",
    "estan",
    "cancion",
    "canciones",
    "tema",
    "temas",
    "version",
    "versiones",
    "musica",
    "the",
    "all",
    "any",
    "song",
    "songs",
    "track",
    "tracks",
    "versions",
    "that",
    "are",
    "is",
];
const NUMBERS: &[(&str, usize)] = &[
    ("un", 1),
    ("una", 1),
    ("one", 1),
    ("dos", 2),
    ("two", 2),
    ("tres", 3),
    ("three", 3),
    ("cuatro", 4),
    ("four", 4),
    ("cinco", 5),
    ("five", 5),
    ("seis", 6),
    ("six", 6),
    ("siete", 7),
    ("seven", 7),
    ("ocho", 8),
    ("eight", 8),
    ("nueve", 9),
    ("nine", 9),
    ("diez", 10),
    ("ten", 10),
    ("quince", 15),
    ("veinte", 20),
    ("twenty", 20),
];
const ALIKE: &[&str] = &[
    "parecidas",
    "parecidos",
    "similares",
    "como estas",
    "como esas",
    "como las de la lista",
    "parecidas a estas",
    "similares a estas",
    "del mismo estilo",
    "del estilo",
    "que encajen",
    "like these",
    "like this",
    "similar",
    "similar to these",
    "that fit",
];

/// `None`: not something said here, or not all of it.
pub fn read(wish: &str, songs: &[SongItem], most: usize) -> Option<Edit> {
    let mut edit = Edit::default();
    let mut gone = HashSet::new();
    for clause in clauses(wish)? {
        match clause {
            Clause::Remove(what) => gone.extend(which(&what, songs)?),
            Clause::Keep(what) => {
                let kept: HashSet<usize> = which(&what, songs)?.into_iter().collect();
                gone.extend((0..songs.len()).filter(|i| !kept.contains(i)));
            }
            Clause::Add(what) => edit.add.push(wanted(&what, most)?),
        }
    }
    edit.remove = gone.into_iter().collect();
    edit.remove.sort_unstable();
    Some(edit)
}

#[derive(Debug, PartialEq)]
enum Clause {
    Remove(String),
    Keep(String),
    Add(String),
}

/// The wish cut where a new order starts. "y" alone cuts nothing: it is in artists' names.
fn clauses(wish: &str) -> Option<Vec<Clause>> {
    let tidy = wish.replace([',', ';', '.', '\n', '!', '¡'], " , ");
    let mut words: Vec<&str> = tidy.split_whitespace().collect();
    for polite in POLITE {
        let said: Vec<&str> = polite.split(' ').collect();
        while let Some(at) =
            words.windows(said.len()).position(|w| w.iter().zip(&said).all(|(a, b)| fold(a) == *b))
        {
            words.drain(at..at + said.len());
        }
    }
    let plain: Vec<String> = words.iter().map(|w| fold(w)).collect();
    let order = |i: usize| {
        let pair = format!("{} {}", plain[i], plain.get(i + 1).map_or("", String::as_str));
        if KEEP.contains(&pair.as_str()) {
            return Some(('k', 2));
        }
        let word = plain[i].as_str();
        let remove = REMOVE.contains(&word).then_some(('r', 1));
        remove.or_else(|| ADD.contains(&word).then_some(('a', 1)))
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if ["y", "and", "e", "luego", "then", ","].contains(&words[i]) {
            i += 1;
            continue;
        }
        let (kind, length) = order(i)?;
        let from = i + length;
        // The next order starts after a comma or an "y": "pon" may well be a word of a title.
        let next = (from..words.len())
            .find(|&k| k > from && ["y", "and", ","].contains(&words[k - 1]) && order(k).is_some());
        let to = next.unwrap_or(words.len());
        let mut said = &words[from..to];
        while let Some((last, rest)) = said.split_last() {
            if !["y", "and", ","].contains(last) {
                break;
            }
            said = rest;
        }
        // A comma inside an order is a list of things: too much to guess at.
        if said.is_empty() || said.contains(&",") {
            return None;
        }
        let said = said.join(" ");
        out.push(match kind {
            'k' => Clause::Keep(said),
            'r' => Clause::Remove(said),
            _ => Clause::Add(said),
        });
        i = to;
    }
    (!out.is_empty()).then_some(out)
}

fn credits(song: &SongItem) -> impl Iterator<Item = String> + '_ {
    song.artists.split([',', '&']).map(fold).map(|a| a.trim().to_owned()).filter(|a| !a.is_empty())
}

fn number(word: &str) -> Option<usize> {
    let said = NUMBERS.iter().find(|(name, _)| *name == word).map(|(_, n)| *n);
    said.or_else(|| word.parse().ok()).filter(|n| *n > 0)
}

/// Places of the songs the words speak of. `None` when it isn't known, or there are none.
fn which(what: &str, songs: &[SongItem]) -> Option<Vec<usize>> {
    let said = fold(what);
    let said = said.trim();
    let picked = |keep: &dyn Fn(&SongItem) -> bool| -> Vec<usize> {
        songs.iter().enumerate().filter(|(_, s)| keep(s)).map(|(i, _)| i).collect()
    };
    // A song of the list by its whole title goes before anything its words could also mean.
    let mut found = picked(&|s| fold(&s.title).trim() == said);
    if !found.is_empty() {
        return Some(found);
    }
    let all: Vec<&str> = said.split_whitespace().collect();
    let words: Vec<&str> = all.iter().copied().filter(|w| !FILLER.contains(w)).collect();
    let has = |song: &SongItem, words: &[&str]| {
        let title = fold(&song.title);
        title.split(|c: char| !c.is_alphanumeric()).any(|w| words.contains(&w))
    };
    found = match words.as_slice() {
        ["en" | "in", "vivo" | "directo" | "concierto"] | ["live"] => {
            picked(&|s| is_live(&s.title, s.album.as_deref()))
        }
        ["remix" | "remixes" | "remezclas"] => {
            picked(&|s| has(s, &["remix", "remixes", "rmx", "remezcla"]))
        }
        ["karaoke" | "karaokes"] => picked(&|s| has(s, &["karaoke"])),
        ["cover" | "covers"] => picked(&|s| has(s, &["cover", "covers"])),
        ["acusticas" | "acusticos" | "acustico" | "acustica" | "acoustic"] => {
            picked(&|s| has(s, &["acustico", "acustica", "acoustic", "unplugged"]))
        }
        ["instrumental" | "instrumentales" | "instrumentals"] => {
            let is = |s: &SongItem| {
                let artists: Vec<&str> = s.artists.split(',').map(str::trim).collect();
                is_instrumental(&s.title, s.album.as_deref(), &artists)
            };
            picked(&is)
        }
        ["explicitas" | "explicitos" | "explicit"] => picked(&|s| s.explicit),
        ["repetidas" | "repetidos" | "duplicadas" | "duplicados" | "duplicates" | "duplicate"
        | "repeated"] => again(songs, |s| {
            format!("{}|{}", fold(&s.title).trim(), credits(s).next().unwrap_or_default())
        }),
        ["artistas", "repetidos"] | ["repeated" | "duplicate", "artists"] => {
            again(songs, |s| credits(s).next().unwrap_or_default())
        }
        [side, rest @ ..] | [rest @ .., side]
            if [
                "primera", "primeras", "primeros", "first", "ultima", "ultimas", "ultimos", "last",
            ]
            .contains(side)
                && rest.len() <= 1 =>
        {
            let one = ["primera", "ultima", "first", "last"].contains(side);
            let n = match rest {
                [n] => number(n)?,
                _ if one => 1,
                _ => return None,
            };
            let n = n.min(songs.len());
            if side.starts_with('p') || *side == "first" {
                (0..n).collect()
            } else {
                (songs.len() - n..songs.len()).collect()
            }
        }
        _ => {
            // "las de Queen": the artist, once the words before the name are gone.
            let name = after_of(&all);
            let by = picked(&|s| credits(s).any(|a| a == name) || fold(&s.artists).trim() == name);
            if by.is_empty() {
                one_song(&all, songs)
            } else {
                by
            }
        }
    };
    (!found.is_empty()).then_some(found)
}

/// "Título de Artista", of the list.
fn one_song(all: &[&str], songs: &[SongItem]) -> Vec<usize> {
    let cut = |at: usize| {
        let (title, artist) = (all[..at].join(" "), all[at + 1..].join(" "));
        let is = |s: &SongItem| fold(&s.title).trim() == title && credits(s).any(|a| a == artist);
        songs.iter().enumerate().filter(|(_, s)| is(s)).map(|(i, _)| i).collect::<Vec<_>>()
    };
    let places = (1..all.len().max(1)).filter(|&i| ["de", "by"].contains(&all[i]));
    places.map(cut).find(|v| !v.is_empty()).unwrap_or_default()
}

/// What is left after "las canciones de", "songs by", or the words themselves.
fn after_of(all: &[&str]) -> String {
    let lead = all.iter().take_while(|w| FILLER.contains(w)).count();
    match all.get(lead) {
        Some(&"de" | &"by" | &"del") => all[lead + 1..].join(" "),
        _ => all.join(" "),
    }
}

/// Every song but the first of each kind.
fn again(songs: &[SongItem], kind: impl Fn(&SongItem) -> String) -> Vec<usize> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for (i, song) in songs.iter().enumerate() {
        if *seen.entry(kind(song)).or_insert(i) != i {
            out.push(i);
        }
    }
    out
}

/// The words as written, since names are searched for.
fn wanted(what: &str, most: usize) -> Option<Add> {
    let words: Vec<&str> = what.split_whitespace().collect();
    let plain: Vec<String> = words.iter().map(|w| fold(w)).collect();
    let count = number(&plain[0]);
    let mut at = usize::from(count.is_some());
    let songs = ["cancion", "canciones", "temas", "tema", "song", "songs", "musica", "mas", "more"];
    let vague = |w: &str| songs.contains(&w) || ["algunas", "unas", "some", "otras"].contains(&w);
    let named = at;
    while plain.get(at).is_some_and(|w| vague(w)) {
        at += 1;
    }
    let rest = plain[at..].join(" ");
    let some = count.unwrap_or(SOME).min(most);
    if ALIKE.contains(&rest.as_str()) {
        return Some(Add::Alike(some));
    }
    let of = |w: &str| ["de", "by"].contains(&w);
    if (count.is_some() || at > named) && plain.get(at).is_some_and(|w| of(w)) {
        let name = words[at + 1..].join(" ");
        // "de los 80", "de rock": a time or a style, not somebody.
        let first = plain.get(at + 1)?;
        let known = !["los", "las", "la", "el", "the"].contains(&first.as_str())
            && !name.chars().any(|c| c.is_ascii_digit());
        return known.then_some(Add::Of(name, some));
    }
    if count.is_some() || at > named {
        return None;
    }
    // "Bohemian Rhapsody de Queen". The last "de": titles have them more than names do.
    let cut = plain.iter().rposition(|w| of(w)).filter(|&i| i > 0 && i + 1 < words.len())?;
    Some(Add::Song(words[..cut].join(" "), words[cut + 1..].join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<SongItem> {
        [
            ("Bohemian Rhapsody", "Queen"),
            ("Love of My Life (Live at Wembley)", "Queen"),
            ("Live Forever", "Oasis"),
            ("Hello", "Adele"),
            ("Mi Gente (Remix)", "J Balvin, Willy William"),
            ("Hello", "Adele"),
            ("Este Corazón", "Ana y Jaime"),
        ]
        .iter()
        .enumerate()
        .map(|(i, (title, artists))| SongItem {
            video_id: format!("v{i}"),
            title: (*title).into(),
            artists: (*artists).into(),
            ..Default::default()
        })
        .collect()
    }

    fn removed(wish: &str) -> Option<Vec<usize>> {
        let edit = read(wish, &list(), 25)?;
        assert!(edit.add.is_empty(), "{wish}");
        Some(edit.remove)
    }

    #[test]
    fn takes_out_what_is_named() {
        for (wish, places) in [
            ("Quita las versiones en vivo", vec![1]),
            ("remove the live versions, please", vec![1]),
            ("Elimina los remixes", vec![4]),
            ("quita las repetidas", vec![5]),
            ("Quita los artistas repetidos", vec![1, 5]),
            ("borra las canciones de Queen", vec![0, 1]),
            ("quita a willy william", vec![]),
            ("quita las de Willy William", vec![4]),
            ("quita las de Ana y Jaime", vec![6]),
            ("quita live forever", vec![2]),
            ("quita Hello de Adele", vec![3, 5]),
            ("quita las últimas 2", vec![5, 6]),
            ("quita la primera", vec![0]),
            ("remove the first three songs", vec![0, 1, 2]),
            ("deja solo las de Queen", vec![2, 3, 4, 5, 6]),
            ("quita las de Queen y quita los remixes", vec![0, 1, 4]),
        ] {
            let expected = (!places.is_empty()).then_some(places);
            assert_eq!(removed(wish), expected, "{wish}");
        }
    }

    #[test]
    fn adds_what_is_named() {
        let added = |wish: &str| read(wish, &list(), 25).map(|e| e.add);
        let of = |name: &str, n| Some(vec![Add::Of(name.into(), n)]);
        assert_eq!(added("añade dos de Queen"), of("Queen", 2));
        assert_eq!(added("agrega 3 canciones de Ana y Jaime"), of("Ana y Jaime", 3));
        assert_eq!(added("add songs by The Beatles"), None, "could be anything after an article");
        assert_eq!(added("add some songs by Coldplay"), of("Coldplay", 5));
        assert_eq!(added("Añade cinco canciones parecidas"), Some(vec![Add::Alike(5)]));
        assert_eq!(added("Add five songs like these"), Some(vec![Add::Alike(5)]));
        assert_eq!(added("añade 90 parecidas"), Some(vec![Add::Alike(25)]));
        assert_eq!(
            added("pon Corazón de Piedra de Lola"),
            Some(vec![Add::Song("Corazón de Piedra".into(), "Lola".into())])
        );
    }

    #[test]
    fn does_both() {
        let edit = read("Quita las de Adele y añade dos de Queen", &list(), 25).unwrap();
        assert_eq!(edit, Edit { remove: vec![3, 5], add: vec![Add::Of("Queen".into(), 2)] });
    }

    #[test]
    fn what_isnt_understood_whole_is_not_done_in_part() {
        for wish in [
            "quita las lentas",
            "quita las lentas y añade dos de Queen",
            "quita las de Queen que sean tristes",
            "añade canciones de los 80",
            "añade 5 canciones de 1990",
            "hazla más alegre",
            "quita las de Queen, Adele",
            "quita",
            "",
        ] {
            assert_eq!(read(wish, &list(), 25), None, "{wish}");
        }
    }
}
