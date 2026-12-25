//! The genres someone says they like before they have played anything. They are a start for the
//! taste engine, which learns genres under iTunes' names. Port of `reco/OnboardingGenres.kt`, but
//! for where its artists come from: YouTube Music's own playlists of each genre. Searching artists
//! by a genre's name finds the ones called like it ("Classic Rock", with a thousand followers).

use std::collections::HashSet;

/// How many of them artists are looked for, and how many artists are offered.
const MAX_ARTIST_SEARCHES: usize = 3;
const MAX_SUGGESTED_ARTISTS: usize = 30;

struct Genre {
    id: &'static str,
    /// What finds its artists on YouTube.
    search: &'static str,
    itunes: &'static str,
}

const fn genre(id: &'static str, search: &'static str, itunes: &'static str) -> Genre {
    Genre { id, search, itunes }
}

/// In the order they are offered.
const GENRES: [Genre; 24] = [
    genre("pop", "Pop", "Pop"),
    genre("rock", "Rock", "Rock"),
    genre("hip_hop", "Hip-Hop Rap", "Hip-Hop/Rap"),
    genre("rnb", "R&B", "R&B/Soul"),
    genre("electronic", "Electrónica", "Electronic"),
    genre("reggaeton", "Reggaetón", "Latin"),
    genre("latin", "Latina", "Latin"),
    genre("trap", "Trap", "Hip-Hop/Rap"),
    genre("kpop", "K-Pop", "K-Pop"),
    genre("indie", "Indie", "Alternative"),
    genre("jazz", "Jazz", "Jazz"),
    genre("classical", "Clásica", "Classical"),
    genre("country", "Country", "Country"),
    genre("metal", "Metal", "Metal"),
    genre("christian", "Cristiana Gospel", "Christian & Gospel"),
    genre("salsa", "Salsa", "Latin"),
    genre("bachata", "Bachata", "Latin"),
    genre("banda", "Banda Regional", "Latin"),
    genre("blues", "Blues", "Blues"),
    genre("folk", "Folk", "Singer/Songwriter"),
    genre("punk", "Punk", "Alternative"),
    genre("soul", "Soul", "R&B/Soul"),
    genre("funk", "Funk", "R&B/Soul"),
    genre("lofi", "Lo-fi", "Electronic"),
];

fn picked<'a>(ids: &'a [String]) -> impl Iterator<Item = &'static Genre> + 'a {
    ids.iter().filter_map(|id| GENRES.iter().find(|g| g.id == id))
}

pub fn offered() -> Vec<&'static str> {
    GENRES.iter().map(|g| g.id).collect()
}

/// The ones chosen, as the taste engine knows them.
pub fn itunes_genres(ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    picked(ids).map(|g| g.itunes).filter(|g| seen.insert(*g)).map(str::to_owned).collect()
}

/// What to search for to offer artists of the ones chosen.
pub fn artist_searches(ids: &[String]) -> Vec<&'static str> {
    let mut seen = HashSet::new();
    picked(ids).map(|g| g.search).filter(|s| seen.insert(*s)).take(MAX_ARTIST_SEARCHES).collect()
}

/// The playlists to look for, for what [`artist_searches`] gives, where its words alone find
/// another thing: Turkish pop, Bollywood folk, phonk.
pub fn playlist_search(search: &str) -> &str {
    match search {
        "Pop" => "Pop éxitos",
        "Latina" => "Éxitos latinos",
        "Cristiana Gospel" => "Música cristiana",
        "Folk" => "Folk esencial",
        "Punk" => "Pop punk",
        "Soul" => "Soul clásico",
        "Funk" => "Classic funk",
        other => other,
    }
}

/// Who the songs of a playlist credit most, most first and otherwise in the playlist's order.
pub fn most_credited(credits: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    let mut artists: Vec<((String, String), usize)> = Vec::new();
    for artist in credits {
        match artists.iter_mut().find(|((id, _), _)| *id == artist.0) {
            Some((_, times)) => *times += 1,
            None => artists.push((artist, 1)),
        }
    }
    artists.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
    artists.into_iter().map(|(artist, _)| artist).collect()
}

/// One from each genre's artists in turn, so that every genre is at the top, each artist once.
pub fn interleave<T: Clone>(lists: &[Vec<T>], id: impl Fn(&T) -> &str) -> Vec<T> {
    let mut seen = HashSet::new();
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    (0..longest)
        .flat_map(|i| lists.iter().filter_map(move |l| l.get(i)))
        .filter(|item| seen.insert(id(item).to_owned()))
        .take(MAX_SUGGESTED_ARTISTS)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_engine_gets_each_genre_once_under_its_own_name() {
        assert_eq!(
            itunes_genres(&ids(&["salsa", "bachata", "lofi", "?"])),
            ["Latin", "Electronic"]
        );
        assert!(itunes_genres(&[]).is_empty());
    }

    #[test]
    fn artists_are_looked_for_in_three_genres_at_most() {
        let all = ids(&["christian", "?", "pop", "pop", "rock", "jazz"]);
        assert_eq!(artist_searches(&all), ["Cristiana Gospel", "Pop", "Rock"]);
    }

    #[test]
    fn who_is_credited_most_goes_first() {
        let credit = |id: &str| (id.to_owned(), format!("The {id}"));
        let found = most_credited(["a", "b", "c", "b", "c"].map(credit));
        assert_eq!(found, ["b", "c", "a"].map(credit));
    }

    #[test]
    fn every_genre_is_at_the_top() {
        let lists = [ids(&["a", "b", "c"]), ids(&["d", "a"]), vec![]];
        assert_eq!(interleave(&lists, |s| s), ["a", "d", "b", "c"]);
        let many: Vec<String> = (0..50).map(|i| i.to_string()).collect();
        assert_eq!(interleave(&[many], |s| s).len(), 30);
    }
}
