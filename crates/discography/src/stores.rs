//! What Apple, Spotify and Deezer list, as one catalogue: Apple's page first, then what the others
//! have that it lacks (`ArtistExtraSources.withStoreReleases`, `withSpotifyAppearsOn`,
//! `withoutOwnStoreGuests`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::accept::lead_names;
use crate::apple::Shelves;
use crate::itunes::CAP;
use crate::release::{distinct, Release};
use crate::titles::*;

#[derive(Default)]
pub struct Sources {
    pub apple: Shelves,
    pub spotify: Vec<Release>,
    pub spotify_guests: Vec<Release>,
    pub deezer: Vec<Release>,
}

pub fn combine(s: Sources, artist: &str) -> Shelves {
    let mut out = s.apple;
    add(&mut out, s.spotify, artist, false);
    // Deezer dates a re-upload by the upload, so there a title already known is known at any year.
    add(&mut out, s.deezer, artist, true);
    add_guests(&mut out, s.spotify_guests, artist);
    without_own_guests(&mut out, artist);
    out
}

static EDITION_SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*(?::|\+|\s[-–—]\s)\s*").expect("a constant"));

/// A title without the artist's name around it ("Alex Campos: Momentos"), live editions apart.
fn key(title: &str, artist: &str) -> (String, bool) {
    let full = album_key(&display_title(title));
    let live = is_live(title);
    if artist.is_empty() {
        return (full, live);
    }
    let bare = full
        .strip_prefix(&format!("{artist} s "))
        .or_else(|| full.strip_prefix(&format!("{artist} ")))
        .unwrap_or(&full);
    let bare = bare.strip_suffix(&format!(" {artist}")).unwrap_or(bare).trim();
    (if bare.is_empty() { full.clone() } else { bare.to_owned() }, live)
}

fn is_edition(title: &str) -> bool {
    fold(title).split(' ').any(|w| EDITION_WORDS.contains(&w))
}

fn whole(title: &str) -> String {
    fold(&display_title(title))
}

/// Nothing was dropped from the title to make its key.
fn plain(title: &str) -> bool {
    whole(title) == album_key(&display_title(title))
}

fn near(a: Option<i32>, b: Option<i32>) -> bool {
    a.zip(b).is_none_or(|(a, b)| a.abs_diff(b) <= 1)
}

struct Known<'a> {
    artist: &'a str,
    any_year: bool,
    releases: Vec<&'a Release>,
    singles: HashSet<&'a str>,
}

impl Known<'_> {
    fn has(&self, r: &Release) -> bool {
        let title = whole(&r.title);
        let full: Vec<&&Release> =
            self.releases.iter().filter(|k| whole(&k.title) == title).collect();
        if !full.is_empty() && (!plain(&r.title) || full.iter().any(|k| !plain(&k.title))) {
            return true;
        }
        let (bare, live) = key(&r.title, self.artist);
        let version = store_version(&r.title);
        let same: Vec<&&Release> = self
            .releases
            .iter()
            .filter(|k| {
                key(&k.title, self.artist) == (bare.clone(), live)
                    && store_version(&k.title) == version
            })
            .collect();
        if same.iter().any(|k| near(k.year, r.year)) || (self.any_year && !same.is_empty()) {
            return true;
        }
        // A reissue of an album under the year it was reissued.
        let reissue = is_edition(&r.title)
            || r.kind == Some(ReleaseKind::Compilation)
            || looks_like_compilation(&r.title);
        if let [only] = same[..] {
            if (reissue || is_edition(&only.title)) && !self.singles.contains(only.id.as_str()) {
                return true;
            }
        }
        // "Momentos: 15 Años" is known when "Momentos" of that year is.
        !bare.is_empty()
            && self.releases.iter().any(|k| {
                let (other, other_live) = key(&k.title, self.artist);
                let Some(rest) = other.strip_prefix(&format!("{bare} ")) else { return false };
                let title = display_title(&k.title);
                let head = EDITION_SEPARATOR.splitn(&title, 2).next().unwrap_or_default();
                other_live == live
                    && near(k.year, r.year)
                    && (key(head, self.artist).0 == bare
                        || rest.split(' ').any(|w| EDITION_WORDS.contains(&w)))
            })
    }
}

fn add(out: &mut Shelves, found: Vec<Release>, artist: &str, any_year: bool) {
    let name = album_key(artist);
    let known = Known {
        artist: &name,
        any_year,
        releases: out.own().collect(),
        singles: out.singles.iter().map(|r| r.id.as_str()).collect(),
    };
    let new: Vec<Release> = found
        .into_iter()
        .filter(|r| {
            !album_key(&r.title).is_empty()
                && !names_guest(&r.title, artist)
                && !is_instrumental_edition(&r.title)
                && !known.has(r)
        })
        .collect();
    for r in distinct(new, |r| (key(&r.title, &name), store_version(&r.title), r.year)) {
        let shelf = match r.kind {
            Some(ReleaseKind::Single | ReleaseKind::Ep) => &mut out.singles,
            Some(ReleaseKind::Compilation) => &mut out.compilations,
            _ if r.is_live() => &mut out.live,
            _ => &mut out.albums,
        };
        shelf.push(r);
    }
}

const VARIOUS: &str = "various artists";

/// Who a guest record is by, the artist aside: what tells two of the same title apart.
fn by(r: &Release, artist: &str) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = lead_names(r)
        .into_iter()
        .flat_map(|n| credit_names(&n))
        .map(|n| match n.as_str() {
            "varios artistas" | "varios interpretes" => VARIOUS.to_owned(),
            _ => n,
        })
        .collect();
    names.remove(artist);
    names
}

fn add_guests(out: &mut Shelves, found: Vec<Release>, artist: &str) {
    let me = fold(artist);
    let mut have: HashMap<String, Vec<(BTreeSet<String>, Option<i32>)>> = HashMap::new();
    for r in &out.appears_on {
        have.entry(album_key(&r.title)).or_default().push((by(r, &me), r.year));
    }
    let mut added = 0;
    for r in found {
        let title = album_key(&r.title);
        let first = r.lead.as_ref().and_then(|l| l.first()).map(|n| fold(n));
        if title.is_empty() || (!me.is_empty() && first.as_deref() == Some(me.as_str())) {
            continue;
        }
        let names = by(&r, &me);
        let same = |(other, year): &(BTreeSet<String>, Option<i32>)| {
            let various = other.contains(VARIOUS) && names.contains(VARIOUS);
            (!various || near(*year, r.year))
                && (other.is_empty() || names.is_empty() || !other.is_disjoint(&names))
        };
        let list = have.entry(title).or_default();
        if list.iter().any(same) || added == CAP {
            continue;
        }
        list.push((names, r.year));
        added += 1;
        out.appears_on.push(r);
    }
}

/// A store lists a joint single of the artist's both as theirs and as a guest spot: it is theirs.
fn without_own_guests(out: &mut Shelves, artist: &str) {
    let me = fold(artist);
    let own: Vec<Release> = out.own().cloned().collect();
    let ids: HashSet<&str> = own.iter().map(|r| r.id.as_str()).collect();
    out.appears_on.retain(|g| {
        if ids.contains(g.id.as_str()) {
            return false;
        }
        let title = album_key(&display_title(&g.title));
        let cuts: Vec<&Release> = own
            .iter()
            .filter(|r| {
                !title.is_empty()
                    && album_key(&display_title(&r.title)) == title
                    && r.is_live() == g.is_live()
                    && store_version(&r.title) == store_version(&g.title)
            })
            .collect();
        let leads = match &g.lead {
            Some(lead) => lead.iter().any(|n| fold(n) == me),
            None => credit_parts(credit_head(g.credit.as_deref().unwrap_or_default()))
                .iter()
                .any(|n| fold(n) == me),
        };
        // The same store having both under two ids says they are two records.
        let his = !cuts.is_empty()
            && !me.is_empty()
            && !cuts.iter().any(|r| r.store() == g.store())
            && leads
            && !names_guest(&g.title, artist)
            && cuts.iter().any(|r| near(r.year, g.year));
        !his
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(id: &str, title: &str, year: i32, kind: ReleaseKind) -> Release {
        let mut r = Release::new(id.into(), title, Some(year));
        r.kind = Some(kind);
        r
    }

    fn titles(l: &[Release]) -> Vec<&str> {
        l.iter().map(|r| r.title.as_str()).collect()
    }

    #[test]
    fn only_what_apple_lacks_is_added_each_on_its_shelf() {
        let apple = Shelves {
            albums: vec![r("ap:us:1", "Momentos", 2015, ReleaseKind::Album)],
            singles: vec![r(
                "ap:us:2",
                "Me Robaste el Corazón - Single",
                2010,
                ReleaseKind::Single,
            )],
            ..Shelves::default()
        };
        let spotify = vec![
            r("sp:1", "Momentos (Deluxe)", 2016, ReleaseKind::Album),
            r("sp:2", "Me Robaste el Corazón", 2010, ReleaseKind::Single),
            r("sp:3", "Vuelve", 2020, ReleaseKind::Single),
            r("sp:4", "Lenguaje de Amor (En Vivo)", 2012, ReleaseKind::Album),
            r("sp:5", "Sólo Tú (feat. Alex Campos)", 2020, ReleaseKind::Single),
        ];
        let deezer = vec![r("dz:1", "Vuelve", 2023, ReleaseKind::Single)];
        let out = combine(Sources { apple, spotify, deezer, ..Sources::default() }, "Alex Campos");
        assert_eq!(titles(&out.albums), ["Momentos"]);
        assert_eq!(titles(&out.singles), ["Me Robaste el Corazón - Single", "Vuelve"]);
        assert_eq!(titles(&out.live), ["Lenguaje de Amor (En Vivo)"]);
    }

    #[test]
    fn a_joint_release_of_their_own_is_no_guest_spot() {
        let mut guest = r("sp:9", "Juntos", 2020, ReleaseKind::Single);
        guest.lead = Some(vec!["Otro".into(), "Funky".into()]);
        let mut real = r("sp:8", "Ajeno", 2020, ReleaseKind::Single);
        real.lead = Some(vec!["Otro".into()]);
        let apple = Shelves {
            singles: vec![r("ap:us:1", "Juntos - Single", 2020, ReleaseKind::Single)],
            ..Shelves::default()
        };
        let s = Sources { apple, spotify_guests: vec![guest, real], ..Sources::default() };
        assert_eq!(titles(&combine(s, "Funky").appears_on), ["Ajeno"]);
    }
}
