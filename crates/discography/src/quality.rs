//! Whether an album on YouTube Music is the record or a bundle of clips. Aura for Android's rules
//! (`AlbumQuality`, `isComplete`, `countsAsHave`).

use std::sync::LazyLock;

use innertube::SongItem;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::item::seconds;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quality {
    pub songs: u32,
    /// The median track is a real track and none of them is a cut.
    pub ok: bool,
    /// Mostly tracks of under a minute.
    pub clips: bool,
}

static SHORT_PIECE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(interlude|interludio|intro|outro|skit)\b").unwrap());

impl Quality {
    /// `None` for no songs at all: that is a page that didn't parse, not a verdict.
    pub fn of(songs: &[SongItem]) -> Option<Self> {
        Self::judge(
            &songs
                .iter()
                .map(|s| (seconds(s.duration.as_deref()).unwrap_or(0), s.title.as_str()))
                .collect::<Vec<_>>(),
        )
    }

    pub fn judge(songs: &[(u32, &str)]) -> Option<Self> {
        let count = songs.len() as u32;
        if count == 0 {
            return None;
        }
        if count < 2 {
            return Some(Self { songs: count, ok: false, clips: false });
        }
        let timed: Vec<(u32, &str)> = songs.iter().copied().filter(|s| s.0 > 0).collect();
        let median = median(timed.iter().map(|s| s.0).collect());
        // One cut track among normal ones: short by itself AND far below the rest of its album, and
        // not an interlude the record really has.
        let cut = timed.iter().any(|(s, t)| *s < 60 && *s < median / 2 && !SHORT_PIECE.is_match(t));
        let total: u32 = timed.iter().map(|s| s.0).sum();
        let short = timed.iter().filter(|s| s.0 < 65).count();
        let clips =
            timed.len() >= 2 && short * 4 >= timed.len() * 3 && total < timed.len() as u32 * 90;
        Some(Self { songs: count, ok: median >= 90 && !cut, clips })
    }

    pub fn better_than(self, other: Self) -> bool {
        if self.ok != other.ok {
            self.ok
        } else {
            self.songs > other.songs
        }
    }
}

pub(crate) fn median(mut v: Vec<u32>) -> u32 {
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

/// 60 % of the floor, rounded up.
fn enough(songs: u32, floor: Option<u32>) -> bool {
    floor.is_none_or(|f| songs >= (f * 3).div_ceil(5))
}

/// A whole album: it passed, and it has the songs the stores say it has.
pub fn is_complete(q: Option<Quality>, floor: Option<u32>) -> bool {
    q.is_some_and(|q| q.ok && enough(q.songs, floor))
}

/// A listed album counts as already there unless it was read and failed. One that couldn't be read
/// is not missing: supplementing the wrong things is worse than supplementing none.
pub fn counts_as_have(q: Option<Quality>, floor: Option<u32>) -> bool {
    q.is_none() || is_complete(q, floor)
}

/// A user's playlist can stand in for a release only with real durations and enough songs.
pub fn songs_look_complete(songs: &[SongItem], floor: Option<u32>) -> bool {
    let timed: Vec<u32> = songs.iter().filter_map(|s| seconds(s.duration.as_deref())).collect();
    songs.len() >= 2
        && !timed.is_empty()
        && median(timed) >= 90
        && enough(songs.len() as u32, floor)
}

/// Which of two editions of one release to show: passed, then unread, then failed.
pub fn edition_rank(q: Option<Quality>) -> u32 {
    match q {
        None => 1_000,
        Some(q) if q.ok => 2_000 + q.songs,
        Some(q) => q.songs.min(999),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(secs: &[u32]) -> Quality {
        Quality::judge(&secs.iter().map(|s| (*s, "Song")).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn a_bundle_of_clips_fails_and_an_album_passes() {
        let clips = q(&[23, 40, 64, 30, 55, 61, 45, 50]);
        assert!(!clips.ok && clips.clips);
        assert!(q(&[200, 210, 180]).ok);
        assert_eq!(Quality::judge(&[]), None);
        assert!(!q(&[200]).ok);
    }

    #[test]
    fn one_cut_track_fails_it_but_an_interlude_does_not() {
        assert!(!q(&[200, 210, 180, 30]).ok);
        let album = [(200, "A"), (210, "B"), (180, "C"), (53, "Interlude #1")];
        assert!(Quality::judge(&album).unwrap().ok);
    }

    #[test]
    fn a_truncated_upload_is_not_the_album() {
        assert!(!is_complete(Some(q(&[200, 210, 180])), Some(13)));
        assert!(is_complete(Some(q(&[200; 8])), Some(13)));
        assert!(!is_complete(Some(q(&[200; 7])), Some(13)));
        assert!(!counts_as_have(Some(q(&[200, 210, 180])), Some(13)));
        assert!(counts_as_have(None, Some(13)));
        assert!(is_complete(Some(q(&[200, 210])), None));
    }
}
