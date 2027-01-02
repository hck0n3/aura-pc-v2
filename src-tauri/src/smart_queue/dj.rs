//! What is kept for the DJ mix ([`crate::state`]'s side of it asks for the measuring).

use aura_reco::music_style::{self, family_of};
use innertube::SongItem;
use player::dj::{Facts, Genre, Kind};

use super::SmartQueue;
use crate::music_facts::now_ms;

const STORE: &str = "dj_facts";
const SONGS_KEPT: usize = 401;

impl SmartQueue {
    /// Whether a song takes hard effects or only gentle ones, and what music it is.
    pub fn dj_genre(&self, item: &SongItem) -> (Genre, Kind) {
        let (song, facts) = (crate::taste::song_of(item), self.facts());
        let style = facts.style_or_learned(&song);
        let genre = Genre::of(style.as_deref(), style.as_deref().and_then(family_of));
        let family = facts.family(&song, style.as_deref());
        let family =
            music_style::ALL.iter().map(|s| s.family).find(|f| Some(*f) == family.as_deref());
        let style = style.as_deref().and_then(music_style::style).map(|s| s.id);
        (genre, Kind { style, family })
    }

    pub fn dj_facts(&self, id: &str) -> Option<Facts> {
        let row = self.db.reco_get(STORE, id)?;
        Facts::decode(row.split_once('\t')?.1)
    }

    pub fn keep_dj_facts(&self, id: &str, facts: &Facts) {
        let row = format!("{}\t{}", now_ms(), facts.encode());
        self.db.reco_put(STORE, &[(id.to_owned(), row)]);
        self.forget_oldest(STORE, SONGS_KEPT);
    }
}
