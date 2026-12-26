//! One song, once in the queue. YouTube has the same song under several ids (the album's, the
//! single's, the video's), and a history or a playlist can hold one id many times: on Android none
//! of that comes back as another row (`NoRepeatKey.kt`, the load of `MusicService.playQueue`).

use std::collections::HashSet;

use aura_reco::no_repeat_key;
use aura_reco::ranking::Focus;
use innertube::{BlockList, SongItem};

use super::is_mix;

/// What makes two rows the same song.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Same {
    /// The same id. A playlist or an album is played as its owner made it, live versions, second
    /// recordings and all.
    Id,
    /// Any upload of it, but a live version or a remix is another song.
    Version,
    /// Any upload or version of it: what Aura and YouTube choose.
    Song,
}

impl Same {
    /// For a queue that starts from these rows. Without a source they are a history, a shelf of
    /// Home or the like.
    pub(super) fn in_queue_of(source_id: Option<&str>) -> Self {
        match source_id {
            None => Self::Version,
            id if is_mix(id) => Self::Song,
            Some(_) => Self::Id,
        }
    }

    /// For what the endless queue adds.
    pub(super) fn in_radio(focus: Focus) -> Self {
        if focus == Focus::Discover {
            Self::Version
        } else {
            Self::Song
        }
    }

    fn key(self, song: &SongItem) -> Option<String> {
        let key = match self {
            Self::Id => return None,
            Self::Version => no_repeat_key::version_of,
            Self::Song => no_repeat_key::queue_of,
        };
        // Two files can share a title, and a station or an episode is no song.
        if song.is_episode || crate::local::off_youtube(&song.video_id) {
            return None;
        }
        let artist = song.artist_names().into_iter().next()?;
        Some(key(&song.title, Some(&artist))).filter(|k| !k.starts_with('|') && !k.ends_with('|'))
    }
}

/// The songs a queue has.
pub(super) struct Present {
    same: Same,
    ids: HashSet<String>,
    keys: HashSet<String>,
}

impl Present {
    pub(super) fn new<'a>(same: Same, songs: impl IntoIterator<Item = &'a SongItem>) -> Self {
        let mut present = Self { same, ids: HashSet::new(), keys: HashSet::new() };
        for song in songs {
            present.ids.insert(song.video_id.clone());
            present.keys.extend(same.key(song));
        }
        present
    }

    /// Whether the song is new here. From then on it is not.
    pub(super) fn admits(&mut self, song: &SongItem) -> bool {
        if self.ids.contains(&song.video_id) {
            return false;
        }
        if let Some(key) = self.same.key(song) {
            if !self.keys.insert(key) {
                return false;
            }
        }
        self.ids.insert(song.video_id.clone())
    }
}

/// Leave out what is marked «Not interested», but the row to start on. A list of nothing else was
/// opened on purpose and stays as it is. Returns where the start is now.
pub(super) fn without_hidden(
    items: &mut Vec<SongItem>,
    start: Option<usize>,
    hidden: &BlockList,
) -> Option<usize> {
    if items.iter().all(|song| hidden.leaves_out(song)) {
        return start;
    }
    let gone = |(at, song): (usize, &SongItem)| start != Some(at) && hidden.leaves_out(song);
    let before = items.iter().enumerate().take(start.unwrap_or(0)).filter(|r| gone(*r)).count();
    let mut at = 0;
    items.retain(|song| {
        at += 1;
        !gone((at - 1, song))
    });
    start.map(|s| s - before)
}

/// Leave each song once: the row to start on, or else its first row. What the listener added by
/// hand stays. Returns where the start is now.
pub(super) fn once_each(items: &mut Vec<SongItem>, start: Option<usize>, same: Same) -> usize {
    let start = start.filter(|i| *i < items.len());
    let mut present = Present::new(same, start.map(|i| &items[i]));
    let (mut at, mut now) = (0, 0);
    let mut kept = 0;
    items.retain(|song| {
        let is_start = start == Some(at);
        at += 1;
        let keep = is_start || song.queued || song.queued_end || present.admits(song);
        if is_start {
            now = kept;
        }
        kept += usize::from(keep);
        keep
    });
    now
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, title: &str, artist: &str) -> SongItem {
        SongItem {
            video_id: id.into(),
            title: title.into(),
            artists: artist.into(),
            ..SongItem::default()
        }
    }

    fn ids(items: &[SongItem]) -> Vec<&str> {
        items.iter().map(|i| i.video_id.as_str()).collect()
    }

    #[test]
    fn what_is_hidden_stays_out_unless_it_is_all_there_is() {
        let hidden = BlockList::new([(None, "Ana".to_owned())]);
        let list = || {
            vec![song("a", "Uno", "Ana"), song("b", "Dos", "Leo"), song("c", "Tres", "Leo y Ana")]
        };
        let mut from_leo = list();
        assert_eq!(without_hidden(&mut from_leo, Some(1), &hidden), Some(0));
        assert_eq!(ids(&from_leo), ["b"]);
        // Chosen by hand: the queue itself says why it doesn't play.
        let mut from_ana = list();
        assert_eq!(without_hidden(&mut from_ana, Some(2), &hidden), Some(1));
        assert_eq!(ids(&from_ana), ["b", "c"]);
        let mut hers = vec![song("a", "Uno", "Ana"), song("d", "Seis", "Ana")];
        assert_eq!(without_hidden(&mut hers, None, &hidden), None);
        assert_eq!(hers.len(), 2);
    }

    #[test]
    fn a_history_plays_each_song_once_from_the_one_chosen() {
        let mut items = vec![
            song("a", "Uno", "Ana"),
            song("b", "Dos", "Ana"),
            song("a", "Uno", "Ana"),
            song("a2", "Uno (Official Video)", "AnaVEVO"),
            song("live", "Uno (En Vivo)", "Ana"),
            song("c", "Tres", "Ana"),
            song("a", "Uno", "Ana"),
        ];
        let at = once_each(&mut items, Some(2), Same::in_queue_of(None));
        assert_eq!((ids(&items), at), (vec!["b", "a", "live", "c"], 1));
    }

    #[test]
    fn a_playlist_keeps_its_versions_and_a_mix_does_not() {
        let list = vec![
            song("a", "Uno", "Ana"),
            song("a2", "Uno (Official Video)", "Ana"),
            song("live", "Uno (En Vivo)", "Ana"),
            song("a", "Uno", "Ana"),
        ];
        let mut own = list.clone();
        assert_eq!(once_each(&mut own, None, Same::in_queue_of(Some("PLx"))), 0);
        assert_eq!(ids(&own), ["a", "a2", "live"]);
        let mut mix = list;
        once_each(&mut mix, Some(1), Same::in_queue_of(Some("RDCLAK5uy_x")));
        assert_eq!(ids(&mix), ["a2"]);
    }

    #[test]
    fn what_was_added_by_hand_stays_and_files_go_by_their_id() {
        let mut items = vec![
            song("a", "Uno", "Ana"),
            SongItem { queued: true, ..song("a", "Uno", "Ana") },
            song("LOCAL:1", "Intro", "Ana"),
            song("LOCAL:2", "Intro", "Ana"),
        ];
        once_each(&mut items, Some(0), Same::Version);
        assert_eq!(items.len(), 4);
    }
}
