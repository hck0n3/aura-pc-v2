//! Choosing one song also asks for its singer: their own songs go first. Port of
//! `reco/SeedArtistFirst.kt`.

use crate::music_style::{self, Styles};
use crate::rx;
use crate::skip_memory::is_derivative;
use crate::text::{fold, hit};

pub fn is_backing_track(title: &str, album: Option<&str>) -> bool {
    let track_only = rx!(
        r"(?<![\p{L}\p{N}])(pistas?|playback|play back|minus one|accompaniment)(?![\p{L}\p{N}])"
    );
    is_derivative(&[Some(title), album]) || hit(track_only, &fold(&text(title, album)))
}

fn text(title: &str, album: Option<&str>) -> String {
    [Some(title), album].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// The style a song's own words name, when it can tell it apart from the seed's.
pub fn style_named(title: &str, album: Option<&str>, seed_styles: &Styles) -> Option<&'static str> {
    let named = music_style::from_text(&text(title, album))?;
    let native = music_style::style(named).is_some_and(|s| s.latin_native);
    let family = music_style::family_of(named);
    (native || seed_styles.iter().any(|s| music_style::family_of(s) == family)).then_some(named)
}

/// The songs of the seed's own style, those of the same kind (live or not, same years) first.
pub fn pick<T>(
    songs: Vec<T>,
    seed_styles: &Styles,
    style_of: impl Fn(&T) -> Option<&'static str>,
    same_kind: impl Fn(&T) -> bool,
    leave_out: impl Fn(&T) -> bool,
) -> Vec<T> {
    let fits = |s: &T| {
        !leave_out(s)
            && (seed_styles.is_empty() || style_of(s).is_none_or(|x| seed_styles.contains(x)))
    };
    let (same, other): (Vec<T>, Vec<T>) =
        songs.into_iter().filter(fits).partition(|s| same_kind(s));
    same.into_iter().chain(other).collect()
}
