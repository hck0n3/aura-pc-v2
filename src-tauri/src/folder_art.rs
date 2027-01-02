//! Which of the pictures in a folder of songs is their cover, as Aura for Android picks it: the names
//! people and players give it, then any other that is not the back, the disc, the booklet or a photo
//! of the artist.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const NAMES: [&str; 6] = ["cover", "folder", "front", "album", "albumart", "albumartlarge"];
const LIKELY: [&str; 6] = ["cover", "front", "folder", "portada", "caratula", "carátula"];
const NOT_FRONT: [&str; 20] = [
    "back",
    "rear",
    "trasera",
    "contra",
    "contraportada",
    "contratapa",
    "contracara",
    "inlay",
    "inside",
    "interior",
    "booklet",
    "tray",
    "disc",
    "disk",
    "cd",
    "label",
    "artist",
    "logo",
    "scan",
    "spine",
];
/// Words that say nothing of which picture it is.
const NEUTRAL: [&str; 27] = [
    "cover", "front", "page", "side", "of", "the", "portada", "caratula", "art", "artwork", "dpi",
    "hi", "res", "high", "large", "small", "hq", "photo", "image", "img", "pic", "picture", "foto",
    "imagen", "big", "full", "size",
];

/// How good a cover the picture `name` is, 0 the best. `None` when it is not one.
pub fn rank(name: &str) -> Option<usize> {
    let (stem, ext) = name.rsplit_once('.')?;
    if !["jpg", "jpeg", "png", "webp"].contains(&ext.to_ascii_lowercase().as_str())
        || name.starts_with("._")
    {
        return None;
    }
    let stem = stem.to_lowercase();
    if let Some(at) = NAMES.iter().position(|n| *n == stem) {
        return Some(at);
    }
    // Words, not letters: "Discovery" and "Back in Black" are covers; "back", "Album - back",
    // "CD1" and "disc 2" are not.
    let mut words = stem
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty() && !NEUTRAL.contains(w))
        .peekable();
    if words.peek().is_some() {
        let words: Vec<bool> = words.map(|w| NOT_FRONT.contains(&w)).collect();
        if words.last() == Some(&true) || words.iter().all(|w| *w) {
            return None;
        }
    }
    let likely = LIKELY.iter().any(|w| stem.contains(w));
    Some(NAMES.len() + usize::from(!likely))
}

/// The cover in a folder of this computer. The songs of a folder are read one after another, so it
/// is looked through once for all of them.
pub fn in_folder(dir: &Path) -> Option<String> {
    type Seen = Option<(PathBuf, Instant, Option<String>)>;
    thread_local!(static LAST: RefCell<Seen> = const { RefCell::new(None) });
    LAST.with_borrow_mut(|last| {
        let fresh = |(of, at, _): &&(PathBuf, Instant, _)| {
            of == dir && at.elapsed() < Duration::from_secs(30)
        };
        if let Some((.., found)) = last.as_ref().filter(fresh) {
            return found.clone();
        }
        let found = std::fs::read_dir(dir).ok().and_then(|files| {
            let ranked = files.flatten().filter_map(|f| {
                let name = f.file_name().to_string_lossy().into_owned();
                Some((rank(&name)?, name, f.path()))
            });
            ranked.min().map(|(.., path)| path.to_string_lossy().into_owned())
        });
        *last = Some((dir.to_owned(), Instant::now(), found.clone()));
        found
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_is_told_from_the_other_pictures() {
        for name in ["Cover.JPG", "Discovery.jpg", "Back in Black.png", "Mi portada.webp", "1.jpg"]
        {
            assert!(rank(name).is_some(), "{name}");
        }
        let not = ["back.jpg", "Album - back.jpg", "CD1.jpg", "disc 2.png", "back cover.jpg"];
        for name in not.into_iter().chain(["CD Art.jpg", "contra.jpg", "cover.txt", "._cover.jpg"])
        {
            assert!(rank(name).is_none(), "{name}");
        }
        assert!(rank("folder.jpg") < rank("Portada grande.jpg"));
        assert!(rank("Portada grande.jpg") < rank("IMG_2041.jpg"));
    }
}
