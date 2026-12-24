//! "Your year in Aura" and "Your month": the numbers behind the recap's cards, from the plays this
//! computer has counted. Which cards there are, and what they say, is the page's
//! (`ui/src/lib/wrapped.ts`). Nothing here touches the network.

use std::collections::HashSet;

use innertube::SongItem;
use serde::Serialize;

use crate::db::Db;
use crate::stats::{self, TopAlbum, TopArtist, TopSong};
use crate::{cloud, local};

/// The playable list under the recap.
const TOP_SONGS: usize = 50;

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recap {
    pub secs: i64,
    pub plays: i64,
    pub songs: usize,
    pub artists: usize,
    /// Seconds per local day (`2026-10-17`), oldest first, days with nothing left out.
    pub days: Vec<(String, i64)>,
    /// Seconds per local weekday (0 = Sunday) and hour: `hours[day * 24 + hour]`.
    pub hours: Vec<i64>,
    /// Most played first.
    pub top_songs: Vec<TopSong>,
    pub top_artists: Vec<TopArtist>,
    pub top_albums: Vec<TopAlbum>,
    /// Artists with no play before the window, and the one of them heard most.
    pub new_artists: usize,
    pub top_new_artist: Option<TopArtist>,
    /// What the window opened with, and when (unix secs).
    pub first_song: Option<(SongItem, i64)>,
    /// Seconds from files on this computer, from the user's clouds, and from YouTube Music.
    pub sources: [i64; 3],
    /// Seconds and plays of the stretch it is compared with.
    pub before: (i64, i64),
    /// The oldest play on record.
    pub first_at: Option<i64>,
}

pub fn recap(db: &Db, since: i64, until: i64, before: (i64, i64)) -> Recap {
    let raw = db.listening(since, until);
    let (mut songs, mut sources) = (Vec::new(), [0; 3]);
    for (s, _) in stats::parse(raw.songs.clone()) {
        let source = match local::song_path(&s.song.video_id) {
            Some(path) if path.starts_with(cloud::SCHEME) => 1,
            Some(_) => 0,
            None => 2,
        };
        sources[source] += s.secs;
        if stats::is_song(&s.song) {
            songs.push(s);
        }
    }
    songs.sort_by(|a, b| b.secs.cmp(&a.secs).then(b.plays.cmp(&a.plays)));

    // Who had been heard before: by channel and by name, the two ways a credit names an artist.
    let known: HashSet<String> = stats::parse(db.listened_songs(0, since))
        .iter()
        .filter(|(s, _)| stats::is_song(&s.song))
        .flat_map(|(s, _)| stats::credits(&s.song))
        .flat_map(|(id, name)| id.into_iter().chain([name.to_lowercase()]))
        .collect();
    let mut fresh: Vec<TopArtist> = stats::tally_artists(&songs)
        .into_iter()
        .filter(|a| !known.contains(&a.name.to_lowercase()))
        .filter(|a| a.id.as_ref().is_none_or(|id| !known.contains(id)))
        .collect();
    fresh.sort_by(|a, b| b.secs.cmp(&a.secs).then(b.plays.cmp(&a.plays)));

    let first_song = db
        .first_listens(since, until, 20)
        .into_iter()
        .filter_map(|(json, at)| Some((serde_json::from_str::<SongItem>(&json).ok()?, at)))
        .find(|(s, _)| stats::is_song(s));

    songs.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.secs.cmp(&a.secs)));
    songs.truncate(TOP_SONGS);
    let shaped = stats::shape(raw, true);
    Recap {
        secs: shaped.secs,
        plays: shaped.plays,
        songs: shaped.songs as usize,
        artists: shaped.artists as usize,
        days: shaped.days,
        hours: shaped.hours,
        top_songs: songs,
        top_artists: shaped.top_artists,
        top_albums: shaped.top_albums,
        new_artists: fresh.len(),
        top_new_artist: fresh.into_iter().next(),
        first_song,
        sources,
        before: db.heard(before.0, before.1),
        first_at: shaped.first_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_told_apart_from_what_came_before() {
        let dir = std::env::temp_dir().join(format!("aura-wrapped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("t.db")).unwrap();
        let play = |id: &str, artist: &str, at: i64, secs: i64| {
            let song =
                SongItem { video_id: id.into(), artists: artist.into(), ..Default::default() };
            db.record_listen(id, &serde_json::to_string(&song).unwrap(), at, secs);
        };
        play("old", "Ana", 100, 60);
        play("LOCAL:/m/a.mp3", "Ana", 1_000, 100);
        play("LOCAL:aura-cloud://aura-dropbox/ab", "Beto", 1_100, 200);
        play("yt", "Carla", 1_200, 90);
        play("yt", "Carla", 1_400, 90);
        play("later", "Dani", 5_000, 500);

        let r = recap(&db, 1_000, 2_000, (0, 1_000));
        assert_eq!((r.secs, r.plays, r.songs, r.artists), (480, 4, 3, 3));
        assert_eq!(r.sources, [100, 200, 180]);
        assert_eq!(r.new_artists, 2, "Ana was heard before");
        assert_eq!(r.top_new_artist.unwrap().name, "Beto");
        assert_eq!(r.first_song.unwrap().1, 1_000);
        assert_eq!(r.top_songs[0].song.video_id, "yt", "by plays");
        assert_eq!((r.before, r.first_at), ((60, 1), Some(100)));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
