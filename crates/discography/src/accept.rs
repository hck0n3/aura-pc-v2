//! Which YouTube Music album or playlist IS the release a store lists. Aura for Android's rules
//! (`ArtistExtraSources`, `ArtistItemsViewModel`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use innertube::SongItem;
use regex::Regex;

use crate::apple::Shelves;
use crate::item::{seconds, Artist, Item};
use crate::quality::{is_complete, Quality};
use crate::release::{Release, Track};
use crate::titles::*;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant")
}

// --- albums ----------------------------------------------------------------------------------

/// The same recording under the same name, at most a year apart (a store's reissue date slips).
pub fn same_release(store: &Release, yt: &Item) -> bool {
    if !same_title(&store.title, &yt.title) || store.is_live() != is_live(&yt.title) {
        return false;
    }
    let (mut a, mut b) = (version_markers(&store.title), version_markers(&yt.title));
    if let (Some(x), Some(y)) = (store.year, yt.year) {
        if x.abs_diff(y) > 1 {
            return false;
        }
        // The year settles it: whether the title spells out its guests says nothing then.
        a.remove("feat");
        b.remove("feat");
    }
    a == b
}

/// `unique` lets a title the artist released only once match a later-dated copy: YouTube dates a
/// re-upload by the upload.
pub fn pick_release<'a>(
    store: &Release,
    found: &'a [Item],
    artist: &Artist,
    unique: bool,
) -> Option<&'a Item> {
    if let Some(hit) = found.iter().find(|y| same_release(store, y) && artist.owns(&y.credits)) {
        return Some(hit);
    }
    let year = store.year.filter(|_| unique)?;
    let key = album_key(&store.title);
    let markers = |t: &str| {
        let mut m = version_markers(t);
        m.remove("feat");
        m
    };
    let mut later = found.iter().filter(|y| {
        !key.is_empty()
            && album_key(&y.title) == key
            && is_live(&y.title) == store.is_live()
            && y.year.is_some_and(|y| y > year)
            && markers(&y.title) == markers(&store.title)
            && artist.owns(&y.credits)
    });
    let first = later.next()?;
    later.all(|y| y.id == first.id).then_some(first)
}

fn same_live(store: &Release, yt: &Item) -> bool {
    same_title(&store.title, &yt.title)
        && match (store.year, yt.year) {
            (Some(a), Some(b)) => a.abs_diff(b) <= 1,
            _ => store.is_live() && is_live(&yt.title),
        }
}

/// A live album. When nothing in either title says so, only a sole candidate that shares its name
/// with no studio album counts. `artist` is `None` for the artist's own albums, which name nobody.
pub fn pick_live<'a>(
    store: &Release,
    found: &'a [Item],
    artist: Option<&Artist>,
    studio: &HashSet<String>,
) -> Option<&'a Item> {
    let same: Vec<&Item> = found
        .iter()
        .filter(|y| same_live(store, y) && artist.is_none_or(|a| a.owns(&y.credits)))
        .collect();
    if let Some(live) = same.iter().find(|y| is_live(&y.title)) {
        return Some(live);
    }
    if store.is_live() || studio.contains(&album_key(&store.title)) {
        return None;
    }
    let only = *same.first()?;
    let one = same.iter().all(|y| fold(&y.title) == fold(&only.title));
    let single = is_ep_or_single(&only.title) && !is_ep_or_single(&store.title);
    (one && !single).then_some(only)
}

const VARIOUS: [&str; 3] = ["various artists", "varios artistas", "varios interpretes"];

fn is_various(names: &BTreeSet<String>) -> bool {
    names.iter().any(|n| VARIOUS.contains(&n.as_str()))
}

/// Who a guest record is by.
pub fn lead_names(r: &Release) -> BTreeSet<String> {
    let mut names = match &r.lead {
        Some(lead) => lead.iter().map(|n| fold(n)).chain([fold(&lead.join(" "))]).collect(),
        None => credit_names(r.credit.as_deref().unwrap_or_default()),
    };
    names.remove("");
    names
}

fn credited_by_name(item: &Item, names: &BTreeSet<String>) -> bool {
    item.credits.iter().any(|c| {
        names.contains(&fold(&c.text))
            || (c.id.is_none()
                && credit_parts(&c.text).first().is_some_and(|f| names.contains(&fold(f))))
    })
}

/// A record of somebody else's, by whoever it is credited to. "Various Artists" fits anything, so
/// such a compilation must match by year as well.
pub fn pick_guest<'a>(record: &Release, found: &'a [Item], artist: &str) -> Option<&'a Item> {
    let key = album_key(&record.title);
    if key.is_empty() {
        return None;
    }
    let mut names = lead_names(record);
    if names.is_empty() {
        names.insert(fold(artist));
    }
    let various = is_various(&names);
    if various {
        names.extend(VARIOUS.map(str::to_owned));
    }
    found.iter().find(|y| {
        album_key(&y.title) == key
            && is_live(&y.title) == record.is_live()
            && credited_by_name(y, &names)
            && (!various
                || matches!((record.year, y.year), (Some(a), Some(b)) if a.abs_diff(b) <= 1))
    })
}

pub fn guest_query(record: &Release, artist: &str) -> String {
    let lead = match &record.lead {
        Some(lead) => lead.first().map(String::as_str),
        None => record.credit.as_deref().and_then(|c| credit_parts(c).first().copied()),
    };
    let lead = lead.map(str::trim).filter(|l| !l.is_empty()).unwrap_or(artist);
    format!("{lead} {}", record.title)
}

/// Apple files some studio albums and singles under compilations too.
pub fn own_compilations(s: &Shelves) -> Vec<Release> {
    let ids: HashSet<&str> = s.albums.iter().chain(&s.singles).map(|r| r.id.as_str()).collect();
    s.compilations
        .iter()
        .filter(|c| {
            let key = album_key(&c.title);
            !ids.contains(c.id.as_str())
                && !s.albums.iter().any(|a| {
                    !key.is_empty()
                        && key == album_key(&a.title)
                        && c.is_live() == a.is_live()
                        && c.year.zip(a.year).is_none_or(|(x, y)| x.abs_diff(y) <= 1)
                })
        })
        .cloned()
        .collect()
}

/// The hit is a single, and the release searched for is an album.
pub fn single_for_album(hit: &Item, album_release: bool) -> bool {
    album_release && hit.typed_single()
}

/// Of the albums an album search brought: the first known to be whole, else the first not read yet.
/// `None` when every one of them was read and failed.
pub fn pick_edition<'a>(
    found: &'a [Item],
    floor: Option<u32>,
    target: &str,
    album_release: bool,
    quality: impl Fn(&str) -> Option<Quality>,
) -> Option<&'a Item> {
    let mut ordered: Vec<(&Item, Option<Quality>)> = found
        .iter()
        .filter(|h| !single_for_album(h, album_release))
        .map(|h| (h, quality(&h.id)))
        .collect();
    ordered.sort_by_key(|(h, q)| {
        std::cmp::Reverse((normalize_title(&h.title) == target, q.map_or(0, |q| q.songs)))
    });
    ordered
        .iter()
        .find(|(_, q)| is_complete(*q, floor))
        .or_else(|| ordered.iter().find(|(_, q)| q.is_none()))
        .map(|(h, _)| *h)
}

static VERSION_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(remix(?:es)?|sped[\s-]*up|speed[\s-]*up|slowed|reverb|nightcore|8d|a\s*cappella|acapella|karaoke|instrumental)\b",
    )
});

/// `found` is the same release as the `failing` album, so it may stand in for it.
pub fn replaces(failing: &Item, found: &Item) -> bool {
    let versions = |t: &str| -> BTreeSet<String> {
        VERSION_WORDS
            .find_iter(t)
            .map(|m| {
                let w: String =
                    m.as_str().to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
                w.strip_suffix("es").map(str::to_owned).unwrap_or(w)
            })
            .collect()
    };
    let title = normalize_title(&failing.title);
    failing.id != found.id
        && !title.is_empty()
        && title == normalize_title(&found.title)
        && is_live(&failing.title) == is_live(&found.title)
        && versions(&failing.title) == versions(&found.title)
        && failing.year.zip(found.year).is_none_or(|(a, b)| a.abs_diff(b) <= 1)
}

// --- playlists -------------------------------------------------------------------------------

static LIST_TITLE_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\s*[|•:]\s*|\s+[-–—]\s+|\s+by\s+"));
static LIST_TITLE_BRACKETS: LazyLock<Regex> = LazyLock::new(|| re(r"[(\[{][^)\]}]*[)\]}]"));

/// The playlist is the artist's own, or its title names them whole ("Morat | Album").
pub fn credits_list(list: &Item, artist: &Artist) -> bool {
    let name = fold(&artist.name);
    artist.owns(&list.credits)
        || (!name.is_empty()
            && LIST_TITLE_SPLIT
                .split(&list.title)
                .any(|p| fold(&LIST_TITLE_BRACKETS.replace_all(p, " ")) == name))
}

/// At least 70 % of the songs are the artist's (or name them), and covers and karaoke are no more
/// than half: a mix that only carries the title in its name is not the record.
pub fn mostly_artist_songs(songs: &[SongItem], artist: &Artist, allow_alt: bool) -> bool {
    let name = fold(&artist.name);
    let own =
        songs.iter().filter(|s| artist.owns_song(s) || has_words(&fold(&s.title), &name)).count();
    let alt = songs.iter().filter(|s| is_alt_version(&s.title)).count();
    !songs.is_empty() && own * 10 >= songs.len() * 7 && (allow_alt || alt * 2 <= songs.len())
}

pub fn playlist_may_be(title: &str, list: &Item) -> bool {
    has_words(&fold(&list.title), &album_key(&display_title(title)))
        && is_live(&list.title) == is_live(title)
        && (is_alt_version(title) || !is_alt_version(&list.title))
}

/// How far a song's length may be from the track's: 8 s, or 4 % of a long one.
pub(crate) fn close(ms: u64, seconds: u32) -> bool {
    ms.abs_diff(u64::from(seconds) * 1000) <= (ms / 25).max(8_000)
}

/// How many of `tracks` are among `songs`, and how many of those by length too. Each song counts
/// once, the closest in length first.
pub fn matched_tracks(release: &str, tracks: &[Track], songs: &[SongItem]) -> (usize, usize) {
    let release = fold(&display_title(release));
    let mut pairs: Vec<(u64, bool, usize, usize)> = Vec::new();
    let folded: Vec<(String, Option<u32>)> =
        songs.iter().map(|s| (fold(&s.title), seconds(s.duration.as_deref()))).collect();
    for (t, track) in tracks.iter().enumerate() {
        let key = album_key(&track.title);
        for (s, (title, secs)) in folded.iter().enumerate() {
            let timed = track.ms.zip(*secs);
            let diff = timed.map(|(ms, secs)| ms.abs_diff(u64::from(secs) * 1000));
            let named = has_words(title, &key) && timed.is_none_or(|(ms, secs)| close(ms, secs));
            let whole =
                !release.is_empty() && *title == release && diff.is_some_and(|d| d <= 3_000);
            if named || whole {
                pairs.push((diff.unwrap_or(u64::MAX), diff.is_some(), t, s));
            }
        }
    }
    pairs.sort_by_key(|p| p.0);
    let (mut used_tracks, mut used_songs) = (HashSet::new(), HashSet::new());
    let mut timed = 0;
    for (_, by_length, t, s) in pairs {
        if used_tracks.contains(&t) || used_songs.contains(&s) {
            continue;
        }
        used_tracks.insert(t);
        used_songs.insert(s);
        timed += usize::from(by_length);
    }
    (used_tracks.len(), timed)
}

/// Under this many tracks a playlist is not evidence of a release.
pub const PLAYLIST_MIN_TRACKS: usize = 4;

/// The playlist holds the release: about as many songs, 70 % of its tracks among them, and either
/// credited to the artist or of the right lengths.
pub fn accept_playlist(
    title: &str,
    tracks: &[Track],
    artist: &Artist,
    list: &Item,
    songs: &[SongItem],
) -> bool {
    let n = tracks.len();
    if n < PLAYLIST_MIN_TRACKS || !playlist_may_be_title(title, list) {
        return false;
    }
    let live_of =
        |titles: Vec<&str>| titles.iter().filter(|t| is_live(t)).count() * 2 > titles.len();
    let wanted = is_live(title) || live_of(tracks.iter().map(|t| t.title.as_str()).collect());
    let has = is_live(&list.title) || live_of(songs.iter().map(|s| s.title.as_str()).collect());
    let alt = songs.iter().filter(|s| is_alt_version(&s.title)).count();
    if wanted != has
        || (!is_alt_version(title) && (is_alt_version(&list.title) || alt * 2 > songs.len()))
        || songs.len() * 10 < n * 7
        || songs.len() * 10 > n * 15
    {
        return false;
    }
    let (found, timed) = matched_tracks(title, tracks, songs);
    let own = songs.iter().filter(|s| artist.owns_song(s)).count();
    found * 10 >= n * 7 && (own * 2 > songs.len() || timed * 10 >= n * 7)
}

fn playlist_may_be_title(title: &str, list: &Item) -> bool {
    has_words(&fold(&list.title), &album_key(&display_title(title)))
}

/// "La Locura, Vol. 1" is YouTube's "La Locura" of the same year with the same tracks.
pub fn same_first_volume(store: &Release, yt: &Item, tracks: &[Track], songs: &[SongItem]) -> bool {
    let n = tracks.len();
    first_volume_of(store, yt)
        && n > 0
        && songs.len().abs_diff(n) <= (songs.len().max(n) * 3 / 10).max(3)
        && matched_tracks(&store.title, tracks, songs).0 * 10 >= n * 7
}

pub fn first_volume_of(store: &Release, yt: &Item) -> bool {
    without_first_volume(&store.title).is_some_and(|bare| {
        store.year.is_some()
            && store.year == yt.year
            && album_key(&yt.title) == album_key(&bare)
            && is_live(&yt.title) == store.is_live()
    })
}

// --- namesakes -------------------------------------------------------------------------------

/// The albums YouTube filed under this artist that are a namesake's: written in a script nothing
/// else of the artist's uses, few of the albums, and absent from a catalogue confirmed as theirs.
pub fn namesake_albums(
    albums: &[Item],
    others: &[String],
    catalogue: &[String],
) -> HashSet<String> {
    let marks: HashMap<&str, BTreeSet<&str>> =
        albums.iter().map(|a| (a.id.as_str(), writing_marks(&a.title))).collect();
    let norms: Vec<String> =
        catalogue.iter().map(|t| normalize_title(t)).filter(|t| !t.is_empty()).collect();
    if norms.len() < 5 || marks.values().all(BTreeSet::is_empty) {
        return HashSet::new();
    }
    let keys = |t: &mut dyn Iterator<Item = &String>| -> BTreeSet<String> {
        t.map(|t| album_key(&display_title(t))).filter(|k| !k.is_empty()).collect()
    };
    let own_titles: Vec<String> = albums.iter().map(|a| a.title.clone()).collect();
    let (source, own) = (keys(&mut catalogue.iter()), keys(&mut own_titles.iter()));
    let shared = source.intersection(&own).count();
    if shared < 2 && !(shared == 1 && source.len().min(own.len()) <= 3) {
        return HashSet::new();
    }
    let listed = |a: &Item| norms.iter().any(|n| title_match(&a.title, n));
    let mut his: BTreeSet<&str> =
        others.iter().chain(catalogue).flat_map(|t| writing_marks(t)).collect();
    his.extend(
        albums.iter().filter(|a| listed(a)).flat_map(|a| marks[a.id.as_str()].iter().copied()),
    );
    let suspects: HashSet<String> = albums
        .iter()
        .filter(|a| {
            let m = &marks[a.id.as_str()];
            !m.is_empty() && !listed(a) && m.is_disjoint(&his)
        })
        .map(|a| a.id.clone())
        .collect();
    if suspects.len() * 2 >= albums.len() {
        return HashSet::new();
    }
    suspects
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dedupe::tests::{album, playlist};
    use innertube::models::metadata::ArtistRun;

    fn by(mut i: Item, name: &str) -> Item {
        i.credits = vec![ArtistRun { text: name.into(), id: None }];
        i
    }

    fn song(title: &str, artist: &str, duration: &str) -> SongItem {
        serde_json::from_value(serde_json::json!({
            "video_id": title, "title": title, "artists": artist, "duration": duration,
        }))
        .unwrap()
    }

    fn rel(title: &str, year: i32) -> Release {
        Release::new("ap:us:1".into(), title, Some(year))
    }

    #[test]
    fn a_release_matches_by_title_version_and_year() {
        let me = Artist::new("", "Funky");
        let hits = [
            by(album("live", "Acceso Total (En Vivo)", Some(2009)), "Funky"),
            by(album("other", "Acceso Total", Some(2007)), "Someone"),
            by(album("ok", "Acceso Total", Some(2008)), "Funky"),
        ];
        assert_eq!(pick_release(&rel("Acceso Total", 2007), &hits, &me, false).unwrap().id, "ok");
        assert!(pick_release(&rel("Acceso Total", 2001), &hits, &me, false).is_none());
        // Released once: a copy YouTube dates by its upload is still it.
        assert_eq!(pick_release(&rel("Acceso Total", 2001), &hits, &me, true).unwrap().id, "ok");
        assert!(pick_release(&rel("Acceso Total (Remix)", 2007), &hits, &me, false).is_none());
    }

    #[test]
    fn a_live_request_is_not_answered_with_the_studio_album() {
        let studio = [by(album("s", "X", Some(2010)), "A")];
        let me = Artist::new("", "A");
        assert!(pick_live(&rel("X (En Vivo)", 2010), &studio, Some(&me), &HashSet::new()).is_none());
        let keys = HashSet::from(["x".to_owned()]);
        assert!(pick_live(&rel("X", 2010), &studio, Some(&me), &keys).is_none());
        assert!(pick_live(&rel("X", 2010), &studio, Some(&me), &HashSet::new()).is_some());
    }

    #[test]
    fn a_failed_edition_gives_way_to_one_that_passed() {
        let hits = [album("clips", "Look Up", Some(2023)), album("full", "Look Up", Some(2023))];
        let q = |id: &str| {
            Some(match id {
                "clips" => Quality { songs: 8, ok: false, clips: true },
                _ => Quality { songs: 12, ok: true, clips: false },
            })
        };
        assert_eq!(pick_edition(&hits, Some(12), "look up", true, q).unwrap().id, "full");
        assert!(pick_edition(&hits[..1], Some(12), "look up", true, q).is_none());
        let mut single = album("s", "Look Up", Some(2023));
        single.type_text = Some("Sencillo".into());
        assert!(pick_edition(&[single], Some(12), "look up", true, |_| None).is_none());
    }

    #[test]
    fn a_list_belongs_to_a_whole_name_only() {
        let mora = Artist::new("UCm", "Mora");
        assert!(credits_list(&playlist("p", "Mora - Estrella (Full Album)", "fan"), &mora));
        assert!(!credits_list(&playlist("p", "Morat - Estrella", "fan"), &mora));
    }

    #[test]
    fn a_playlist_of_covers_is_not_the_record() {
        let me = Artist::new("", "Kali");
        let tracks: Vec<Track> = ["Uno", "Dos", "Tres", "Cuatro"]
            .iter()
            .map(|t| Track { title: (*t).into(), artists: vec!["Kali".into()], ms: Some(200_000) })
            .collect();
        let list = playlist("p", "Kali - Isolation", "fan");
        let good: Vec<SongItem> =
            ["Uno", "Dos", "Tres", "Cuatro"].iter().map(|t| song(t, "Kali", "3:20")).collect();
        assert!(accept_playlist("Isolation", &tracks, &me, &list, &good));
        let covers: Vec<SongItem> = ["Uno", "Dos", "Tres", "Cuatro"]
            .iter()
            .map(|t| song(&format!("{t} (Cover)"), "x", "3:20"))
            .collect();
        assert!(!accept_playlist("Isolation", &tracks, &me, &list, &covers));
        assert!(!accept_playlist("Isolation", &tracks, &me, &list, &good[..2]));
    }

    #[test]
    fn a_namesakes_albums_are_told_by_their_writing() {
        let mut albums: Vec<Item> = ["Uno", "Dos", "Tres", "Cuatro", "Cinco"]
            .iter()
            .map(|t| album(t, t, Some(2020)))
            .collect();
        albums.push(album("ru", "Привет", Some(2020)));
        let catalogue: Vec<String> =
            ["Uno", "Dos", "Tres", "Cuatro", "Cinco"].map(str::to_owned).to_vec();
        let hidden = |others: &[String]| namesake_albums(&albums, others, &catalogue);
        assert_eq!(hidden(&["Kali".into()]).into_iter().collect::<Vec<_>>(), ["ru"]);
        assert!(hidden(&["Мой".into()]).is_empty());
        assert!(namesake_albums(&albums, &[], &[]).is_empty());
    }
}
