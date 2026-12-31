//! What is kept for the DJ mix ([`crate::state`]'s side of it asks for the measuring).

use aura_reco::music_style::family_of;
use innertube::SongItem;
use player::dj::{Facts, Genre};

use super::SmartQueue;
use crate::music_facts::now_ms;

const STORE: &str = "dj_facts";
const SONGS_KEPT: usize = 401;

impl SmartQueue {
    /// Whether a song takes hard effects or only gentle ones, and whether it is dance music, made
    /// to be mixed.
    pub fn dj_genre(&self, item: &SongItem) -> (Genre, bool) {
        let style = self.facts().style_or_learned(&crate::taste::song_of(item));
        let family = style.as_deref().and_then(family_of);
        (Genre::of(style.as_deref(), family), family == Some("electronica"))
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
