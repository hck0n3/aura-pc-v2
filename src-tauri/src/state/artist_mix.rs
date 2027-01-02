//! The radio of an artist, as on Android: one of their best known songs for every two of the
//! artists YouTube calls similar, instead of the radio as it comes.

use std::collections::HashMap;
use std::time::Duration;

use aura_reco::artist_radio_mix::{mix, PER_ARTIST, SIMILAR};
use innertube::models::browse::ArtistPage;
use innertube::{BrowseItem, SongItem};

use super::AppState;
use crate::db::now_secs;
use crate::taste::{self, song_of};

/// How long the similar artists may hold the music; the radio alone will do without them.
const SIMILAR_WAIT: Duration = Duration::from_secs(4);
/// Songs of similar artists heard this recently are not new.
const HEARD_SECS: i64 = 30 * 24 * 3600;

/// The shelf of an artist's page that holds other artists.
fn similar_artists(page: &ArtistPage) -> Vec<&BrowseItem> {
    let of_artists = |s: &&innertube::ArtistCarousel| {
        !s.items.is_empty() && s.items.iter().all(|i| i.kind == "artist")
    };
    page.sections.iter().find(of_artists).map(|s| s.items.iter().collect()).unwrap_or_default()
}

impl AppState {
    /// `radio` mixed with what `page` says of the artist. Never empty unless `radio` was.
    pub async fn artist_mix(&self, page: &ArtistPage, radio: Vec<SongItem>) -> Vec<SongItem> {
        let (Some(name), Some(client)) =
            (page.name.as_deref(), self.clients.get(innertube::METADATA_CLIENT))
        else {
            return radio;
        };
        let disliked = taste::dislikes(&self.db);
        let wanted = |s: &SongItem| {
            let song = song_of(s);
            !disliked.hides(&song, taste::same_song(&song.title, song.primary()).as_deref())
        };
        let heard: HashMap<String, i64> =
            self.db.last_played(now_secs() - HEARD_SECS).into_iter().collect();
        let similar = similar_artists(page)
            .into_iter()
            .filter(|a| !disliked.artists.contains(&a.id) && a.id != page.channel_id)
            .take(SIMILAR)
            .map(|a| self.it.artist(client, &a.id));
        let asked = futures_util::future::join_all(similar);
        let similar = tokio::time::timeout(SIMILAR_WAIT, asked).await.unwrap_or_default();

        let fallback = radio.clone();
        let mut rest = vec![radio.into_iter().filter(wanted).collect::<Vec<_>>()];
        rest.extend(similar.into_iter().flatten().map(|page| {
            let new = |s: &SongItem| wanted(s) && !heard.contains_key(&s.video_id);
            page.top_songs.into_iter().filter(new).take(PER_ARTIST).collect()
        }));
        let own = page.top_songs.iter().filter(|s| wanted(s)).cloned().collect();
        let mixed = mix(name, own, rest, song_of, |s| s.is_video);
        if mixed.is_empty() {
            fallback
        } else {
            mixed
        }
    }
}
