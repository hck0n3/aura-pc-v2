//! What this listener has told Aura about their taste, on this computer: likes, «Not interested»,
//! «Recommend less», the artists they pinned or asked to forget, and what they played. The rules
//! that turn it into a profile live in `aura-reco`; this reads and writes it.

use std::collections::{BTreeSet, HashMap, HashSet};

use aura_reco::affinity_engine::{self, Inputs, TasteProfile};
use aura_reco::artist_taste_edits::Edits;
use aura_reco::dislikes::{Disliked, Kind};
use aura_reco::types::{key, Artist, Play, Song};
use aura_reco::{quick_skip_log, soft_like_log};
use innertube::models::metadata::SongItem;
use serde::{Deserialize, Serialize};

use crate::blocked::{self, BlockedArtist};
use crate::db::Db;
use crate::devicesync::registers;
use crate::music_facts::{self, now_ms};
use crate::{liked_genres, listenbrainz_taste};

const DISLIKES: &str = "dislikes";
const HIDDEN_NAMES: &str = "hidden_names";
const ARTIST_DROPS: &str = "artist_drops";
const TASTE_EDITS: &str = "artist_taste_edits";
const FOLLOWED: &str = "followed_artists";
const SYNC_TAPS: &str = "sync_taps";
const QUICK_SKIPS: &str = "quick_skip_log";
const SOFT_LIKES: &str = "soft_like_log";
/// These memories are one text each, under this key.
const WHOLE: &str = "all";

/// How many plays the taste is read from.
const TASTE_PLAYS: usize = 3000;

/// The engine's own view of a queue row.
pub fn song_of(item: &SongItem) -> Song {
    Song {
        id: item.video_id.clone(),
        title: item.title.clone(),
        artists: artists_of(item),
        album_id: item.album_id.clone(),
        album_title: item.album.clone(),
        duration_secs: item.duration.as_deref().map_or(0, seconds),
        liked: item.rating == Some(innertube::models::metadata::Rating::Like),
        saved_at_ms: None,
    }
}

fn artists_of(item: &SongItem) -> Vec<Artist> {
    // The runs carry the separators too (" & ", ", "); only the linked ones are artists.
    let linked: Vec<Artist> = item
        .artist_runs
        .iter()
        .filter(|r| r.id.is_some() && !r.text.trim().is_empty())
        .map(|r| Artist { id: r.id.clone(), name: r.text.trim().to_owned() })
        .collect();
    if !linked.is_empty() {
        return linked;
    }
    let name = item.artists.trim();
    if name.is_empty() {
        return Vec::new();
    }
    if item.artist_id.is_some() {
        return vec![Artist { id: item.artist_id.clone(), name: name.to_owned() }];
    }
    item.artist_names().into_iter().map(|n| Artist { id: None, name: n.to_owned() }).collect()
}

/// "3:47" or "1:02:03".
pub fn seconds(text: &str) -> i64 {
    text.split(':')
        .try_fold(0, |sum, part| Some(sum * 60 + part.trim().parse::<i64>().ok()?))
        .unwrap_or(0)
}

/// Two uploads of the same song share this.
pub fn same_song(title: &str, artist: Option<&str>) -> Option<String> {
    let artist = artist.filter(|a| !a.trim().is_empty() && !title.trim().is_empty())?;
    Some(aura_reco::no_repeat_key::version_of(title, Some(artist)))
}

/// What was played on this computer, newest first.
pub fn plays(db: &Db, limit: usize) -> Vec<Play> {
    let rows = db.recent_listens(limit);
    let mut songs: HashMap<String, Option<Song>> = HashMap::new();
    let mut out = Vec::with_capacity(rows.len());
    for (id, at, secs) in rows {
        let song = songs.entry(id).or_insert_with_key(|id| {
            let item: SongItem = serde_json::from_str(&db.listened_song(id)?).ok()?;
            (!item.is_episode).then(|| song_of(&item))
        });
        if let Some(song) = song {
            out.push(Play { song: song.clone(), at_ms: at * 1000, play_ms: secs * 1000 });
        }
    }
    out
}

// --- likes ---------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Like {
    pub song: SongItem,
    pub at_ms: i64,
}

/// Newest first.
pub fn likes(db: &Db) -> Vec<Like> {
    db.liked_songs()
        .into_iter()
        .filter_map(|(json, at_ms)| Some(Like { song: serde_json::from_str(&json).ok()?, at_ms }))
        .collect()
}

pub fn like(db: &Db, song: &SongItem, at_ms: i64) {
    // What the queue knows about a row means nothing in the list of likes.
    let song = SongItem {
        rating: Some(innertube::models::metadata::Rating::Like),
        queued: false,
        queued_end: false,
        queued_from: None,
        autoplay: false,
        set_video_id: None,
        ..song.clone()
    };
    if let Ok(json) = serde_json::to_string(&song) {
        db.set_liked(&song.video_id, Some((&json, at_ms)));
    }
}

/// Bring in what the account's Liked Music holds. `known` is what it held at the last look, so a
/// song unliked on another device leaves here, while one liked only on this computer stays.
pub fn sync_account_likes(db: &Db, account: &[SongItem], known: &BTreeSet<String>, complete: bool) {
    let here = db.liked_ids();
    let now = now_ms();
    // The list has no dates of its own: its order is newest first.
    for (i, song) in account.iter().enumerate().filter(|(_, s)| !here.contains(&s.video_id)) {
        like(db, song, song.added_at.map_or(now - i as i64 * 1000, |at| at * 1000));
    }
    if complete {
        let there: BTreeSet<&String> = account.iter().map(|s| &s.video_id).collect();
        for id in here.iter().filter(|id| known.contains(*id) && !there.contains(id)) {
            db.set_liked(id, None);
        }
    }
}

// --- dislikes ------------------------------------------------------------------------------

/// Everything hidden or softened. The artists blocked from Settings count as «Not interested».
pub fn dislikes(db: &Db) -> Disliked {
    let mut d = Disliked::parse(db.reco_get(DISLIKES, WHOLE).as_deref());
    d.artists.extend(blocked::list(db).into_iter().filter_map(|b| b.id));
    d
}

/// What the YouTube client leaves out: blocked artists wherever YouTube chooses the songs, and
/// everything else that is hidden from Home.
pub fn hidden_from_home(db: &Db) -> innertube::BlockList {
    let d = dislikes(db);
    let playlists = d.playlists.iter().flat_map(|id| {
        let bare = id.strip_prefix("VL").unwrap_or(id);
        [bare.to_owned(), format!("VL{bare}")]
    });
    let items: Vec<String> = playlists.chain(d.songs).chain(d.albums).collect();
    blocked::block_list(db).hiding(items)
}

/// Change the list, and keep the blocked artists (what the YouTube client filters by) in step.
pub fn edit_dislikes<T>(db: &Db, edit: impl FnOnce(&mut Disliked) -> T) -> T {
    crate::devicesync::library_changed();
    let (out, before, after) = db.reco_edit(DISLIKES, |rows| {
        let before = dislikes(db);
        let mut after = before.clone();
        let out = edit(&mut after);
        rows.insert(WHOLE.into(), after.to_json());
        (out, before, after)
    });
    for id in before.artists.difference(&after.artists) {
        blocked::unblock(db, id);
    }
    for id in after.artists.difference(&before.artists) {
        // Until its name is known the id stands in for it, which no artist line can match.
        let name = hidden_name(db, Kind::Artist, id).map_or_else(|| id.clone(), |h| h.title);
        blocked::block(db, BlockedArtist { id: Some(id.clone()), name });
    }
    out
}

/// What a hidden thing is called, for the list that lets the listener take it back.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HiddenName {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
}

pub fn name_row(kind: Kind, id: &str) -> String {
    // A song or an artist is called the same, softened or hidden.
    let kind = match kind {
        Kind::Song | Kind::SoftSong => "song",
        Kind::Artist | Kind::SoftArtist => "artist",
        Kind::Album => "album",
        Kind::Playlist => "playlist",
    };
    format!("{kind}:{id}")
}

pub fn remember_name(db: &Db, kind: Kind, id: &str, name: &HiddenName) {
    if let Ok(json) = serde_json::to_string(name) {
        db.reco_put(HIDDEN_NAMES, &[(name_row(kind, id), json)]);
    }
}

pub fn hidden_name(db: &Db, kind: Kind, id: &str) -> Option<HiddenName> {
    db.reco_get(HIDDEN_NAMES, &name_row(kind, id)).and_then(|j| serde_json::from_str(&j).ok())
}

/// What hiding an artist took away, so taking it back gives it all again.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtistDrop {
    pub likes: Vec<Like>,
    /// The saved albums' audio playlists (`OLAK5uy_…`).
    pub albums: Vec<String>,
    pub followed: bool,
    /// The account they were taken from; they are only given back to that one.
    pub account: Option<String>,
    /// What their button subscribes, when it is not the id of their page.
    pub channel: Option<String>,
}

pub fn artist_drop(db: &Db, id: &str) -> Option<ArtistDrop> {
    db.reco_get(ARTIST_DROPS, id).and_then(|j| serde_json::from_str(&j).ok())
}

/// Merges with what an earlier, interrupted run already took.
pub fn remember_drop(db: &Db, id: &str, take: impl FnOnce(&mut ArtistDrop)) {
    db.reco_edit(ARTIST_DROPS, |rows| {
        let mut drop: ArtistDrop =
            rows.get(id).and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
        take(&mut drop);
        rows.insert(id.to_owned(), serde_json::to_string(&drop).unwrap_or_default());
    });
}

pub fn forget_drop(db: &Db, id: &str) {
    db.reco_edit(ARTIST_DROPS, |rows| rows.remove(id));
}

/// The liked songs an artist's page shows as theirs: by their channel or by their name. One artist
/// has several channels, and most likes come with none at all.
pub fn likes_shown_for(db: &Db, id: Option<&str>, name: &str) -> Vec<Like> {
    let name = key(name);
    likes(db)
        .into_iter()
        .filter(|l| {
            song_of(&l.song)
                .artists
                .iter()
                .any(|a| (id.is_some() && a.id.as_deref() == id) || key(&a.name) == name)
        })
        .collect()
}

/// The liked songs this artist sings on.
pub fn likes_by(db: &Db, id: Option<&str>, name: &str) -> Vec<Like> {
    let name = key(name);
    likes(db)
        .into_iter()
        .filter(|l| {
            song_of(&l.song).artists.iter().any(|a| match (id, &a.id) {
                (Some(id), Some(theirs)) => id == theirs,
                _ => key(&a.name) == name,
            })
        })
        .collect()
}

// --- the rest of the taste -----------------------------------------------------------------

pub fn edits(db: &Db) -> Edits {
    Edits::read(&db.reco(TASTE_EDITS))
}

pub fn set_edits(db: &Db, edits: &Edits) {
    db.reco_edit(TASTE_EDITS, |rows| edits.write(rows));
}

/// The artists followed on YouTube, as last seen: id, name and when it was first seen here.
pub fn set_followed(db: &Db, artists: &[(String, String)]) {
    let now = now_ms();
    db.reco_edit(FOLLOWED, |rows| {
        rows.retain(|id, _| artists.iter().any(|(a, _)| a == id));
        for (id, name) in artists {
            rows.entry(id.clone()).or_insert_with(|| format!("{now}|{name}"));
        }
    });
}

pub fn set_followed_one(db: &Db, id: &str, name: Option<&str>) {
    db.reco_edit(FOLLOWED, |rows| match name {
        Some(name) => {
            rows.entry(id.to_owned()).or_insert_with(|| format!("{}|{name}", now_ms()));
        }
        None => {
            rows.remove(id);
        }
    });
}

/// The follows and saved albums tapped on any of the user's devices, as they travel between them:
/// register key and value, taken back or not. Apart from [`FOLLOWED`], which copies the
/// account's own list and can lag behind a tap.
pub fn taps(db: &Db) -> HashMap<String, String> {
    db.reco(SYNC_TAPS).into_iter().collect()
}

pub fn remember_tap(db: &Db, key: &str, value: &str) {
    db.reco_put(SYNC_TAPS, &[(key.to_owned(), value.to_owned())]);
}

/// A follow tapped here, or taken back. `channel` is what the button subscribes.
pub fn note_follow(db: &Db, channel: &str, name: &str, cover: &str, on: bool) {
    if !channel.starts_with("UC") || !registers::syncable(channel) {
        return;
    }
    let value = registers::encode_follow(name, cover, on, now_ms());
    remember_tap(db, &format!("fo:{channel}"), &value);
    crate::devicesync::library_changed();
}

/// A follow tapped lately, on any of the user's devices, or taken back.
#[derive(Debug, Clone, PartialEq)]
pub struct Tap {
    pub channel: String,
    pub name: String,
    pub on: bool,
    pub at_ms: i64,
}

/// For this long the account's own list can lag behind a tap.
const TAP_KNOWS_BETTER_MS: i64 = 24 * 60 * 60_000;

/// When the account in use last changed: taps from before were another's.
const TAPS_SINCE: &str = "follow_taps_since";

pub fn account_changed(db: &Db) {
    db.set_setting(TAPS_SINCE, &now_ms().to_string());
}

/// Oldest first.
pub fn recent_follows(db: &Db) -> Vec<Tap> {
    let changed = db.get_setting(TAPS_SINCE).and_then(|s| s.parse().ok()).unwrap_or(0);
    let since = changed.max(now_ms() - TAP_KNOWS_BETTER_MS);
    let tap = |(key, value): (String, String)| {
        let channel = key.strip_prefix("fo:")?.to_owned();
        let (name, on) = registers::decode_follow(&value)?;
        let at_ms = registers::follow_tapped_at(&value)?;
        (at_ms >= since).then_some(Tap { channel, name, on, at_ms })
    };
    let mut out: Vec<Tap> = taps(db).into_iter().filter_map(tap).collect();
    out.sort_by_key(|t| t.at_ms);
    out
}

/// The account's list (id, name) with what was tapped lately put right in it.
pub fn with_recent_follows(db: &Db, artists: &mut Vec<(String, String)>) {
    let channels = db.radar_channels();
    for tap in &recent_follows(db) {
        let theirs = |id: &str| id == tap.channel || channels.get(id) == Some(&tap.channel);
        if !tap.on {
            artists.retain(|(id, _)| !theirs(id));
        } else if !artists.iter().any(|(id, _)| theirs(id)) {
            artists.push((tap.channel.clone(), tap.name.clone()));
        }
    }
}

/// An album saved here (title, cover, audio playlist and how many songs), or taken out.
pub fn note_album(db: &Db, id: &str, album: Option<(&str, &str, &str, usize)>) {
    if !id.starts_with("MPRE") || !registers::syncable(id) {
        return;
    }
    if let Some((title, cover, playlist, songs)) = album {
        let about = registers::encode_album(title, cover, playlist, songs);
        remember_tap(db, &format!("ag:{id}"), &about);
    }
    let value = if album.is_some() { registers::ON } else { registers::OFF };
    remember_tap(db, &format!("ab:{id}"), value);
    crate::devicesync::library_changed();
}

pub fn follows(db: &Db, id: &str) -> bool {
    db.reco_get(FOLLOWED, id).is_some()
}

pub fn followed(db: &Db) -> Vec<affinity_engine::Followed> {
    db.reco(FOLLOWED)
        .into_iter()
        .filter_map(|(id, v)| {
            let (at, name) = v.split_once('|')?;
            let artist = Artist { id: Some(id), name: name.to_owned() };
            Some(affinity_engine::Followed { artist, at_ms: at.parse().ok() })
        })
        .collect()
}

/// The artists the listener follows or likes, by channel, and those known only by name.
pub fn own_artists(db: &Db) -> (HashSet<String>, HashSet<String>) {
    let (mut ids, mut names) = (HashSet::new(), HashSet::new());
    let liked = likes(db).into_iter().flat_map(|l| artists_of(&l.song));
    for artist in followed(db).into_iter().map(|f| f.artist).chain(liked) {
        match artist.id {
            Some(id) => ids.insert(id),
            None => names.insert(key(&artist.name)),
        };
    }
    (ids, names)
}

pub fn quick_skips(db: &Db) -> Vec<quick_skip_log::Entry> {
    quick_skip_log::read(&db.reco_get(QUICK_SKIPS, WHOLE).unwrap_or_default())
}

pub fn record_quick_skip(db: &Db, entry: quick_skip_log::Entry) {
    db.reco_edit(QUICK_SKIPS, |rows| {
        let text = rows.entry(WHOLE.into()).or_default();
        *text = quick_skip_log::appended(text, entry);
    });
}

fn soft_likes(db: &Db) -> Vec<soft_like_log::Entry> {
    soft_like_log::read(&db.reco_get(SOFT_LIKES, WHOLE).unwrap_or_default())
}

/// Something that is not a like but says as much: adding to a playlist, downloading, replaying.
/// `false` when the same sign was already noted today.
pub fn record_soft_like(db: &Db, song: &Song, source: soft_like_log::Source) -> bool {
    let artist = song.artists.first();
    let entry = soft_like_log::Entry {
        song_id: song.id.clone(),
        artist_id: artist.and_then(|a| a.id.clone()),
        artist_name: artist.map(|a| a.name.clone()),
        at_ms: now_ms(),
        source,
    };
    let clock = clock(db);
    db.reco_edit(SOFT_LIKES, |rows| {
        let text = rows.entry(WHOLE.into()).or_default();
        soft_like_log::appended(text, entry, clock).map(|t| *text = t).is_some()
    })
}

/// Now, in this computer's own time zone.
pub fn clock(db: &Db) -> aura_reco::types::Clock {
    aura_reco::types::Clock { now_ms: now_ms(), offset_ms: db.local_offset_secs() * 1000 }
}

/// Who and what this listener likes, from everything above. A few tens of milliseconds of work on
/// a long history: callers on a hot path keep the answer.
pub fn profile(db: &Db) -> TasteProfile {
    let events = plays(db, TASTE_PLAYS);
    let library: Vec<Song> = likes(db)
        .into_iter()
        .take(affinity_engine::MAX_LIBRARY)
        .map(|l| Song { liked: true, saved_at_ms: Some(l.at_ms), ..song_of(&l.song) })
        .collect();
    let disliked = dislikes(db);
    let disliked_songs = disliked
        .songs
        .iter()
        .filter_map(|id| serde_json::from_str(&db.listened_song(id)?).ok())
        .map(|item: SongItem| song_of(&item))
        .collect();
    let inputs = Inputs {
        events: &events,
        disliked,
        artist_genres: music_facts::genres(db),
        library: &library,
        followed: followed(db),
        quick_skips: quick_skips(db),
        disliked_songs,
        soft_likes: soft_likes(db),
        edits: edits(db),
        onboarding_genres: liked_genres::for_taste(db),
        external_artist_weights: listenbrainz_taste::weights(db),
        ..Inputs::default()
    };
    affinity_engine::build_profile(inputs, clock(db))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        Db::open(std::path::Path::new(":memory:")).unwrap()
    }

    fn item(id: &str, title: &str, artist: (&str, &str)) -> SongItem {
        SongItem {
            video_id: id.into(),
            title: title.into(),
            artists: artist.1.into(),
            artist_id: Some(artist.0.into()),
            duration: Some("3:20".into()),
            ..SongItem::default()
        }
    }

    #[test]
    fn a_follow_just_tapped_survives_an_account_that_lags() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        note_follow(&db, "UCnew", "New", "", true);
        note_follow(&db, "UCgone", "Gone", "", false);
        let old = registers::encode_follow("Old", "", true, now_ms() - TAP_KNOWS_BETTER_MS - 1);
        remember_tap(&db, "fo:UCold", &old);
        db.radar_page_read("UCpage", true, 1);
        db.set_radar_channel("UCpage", "UCgone");
        let ids = ["UCgone", "UCpage", "UCkept"];
        let lagging: Vec<(String, String)> = ids.map(|id| (id.into(), "A".into())).to_vec();
        let right = || {
            let mut artists = lagging.clone();
            with_recent_follows(&db, &mut artists);
            artists.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        };
        assert_eq!(right(), ["UCkept", "UCnew"]);
        std::thread::sleep(std::time::Duration::from_millis(2));
        account_changed(&db);
        assert_eq!(right(), ids);
    }

    #[test]
    fn reads_a_queue_row() {
        let song = song_of(&item("a", "Cielo", ("UC1", "Barak")));
        assert_eq!((song.duration_secs, song.primary()), (200, Some("Barak")));
        assert_eq!(seconds("1:02:03"), 3723);
        assert_eq!(seconds("en vivo"), 0);
    }

    #[test]
    fn a_hidden_artist_is_blocked_and_comes_back_by_either_door() {
        let db = db();
        let name = HiddenName { title: "Barak".into(), ..Default::default() };
        remember_name(&db, Kind::Artist, "UC1", &name);
        edit_dislikes(&db, |d| d.add(Kind::Artist, "UC1"));
        assert_eq!(blocked::list(&db)[0].name, "Barak");
        assert!(dislikes(&db).artists.contains("UC1"));
        edit_dislikes(&db, |d| d.remove(Kind::Artist, "UC1"));
        assert!(blocked::list(&db).is_empty());
        assert!(dislikes(&db).is_empty());
    }

    #[test]
    fn the_accounts_likes_join_the_ones_of_this_computer() {
        let db = db();
        like(&db, &item("here", "Solo aquí", ("UC1", "Uno")), 5);
        like(&db, &item("gone", "Ya no", ("UC2", "Dos")), 6);
        let account = [item("new", "Nueva", ("UC3", "Tres"))];
        sync_account_likes(&db, &account, &BTreeSet::from(["gone".to_owned()]), true);
        let ids = db.liked_ids();
        assert!(ids.contains("here") && ids.contains("new") && !ids.contains("gone"));
        assert_eq!(likes_by(&db, Some("UC3"), "Tres").len(), 1);
    }

    #[test]
    fn an_artists_page_shows_the_likes_of_all_their_channels() {
        let db = db();
        like(&db, &item("page", "Una", ("UC1", "Barak")), 1);
        like(&db, &item("topic", "Dos", ("UC1topic", "Barak")), 2);
        like(&db, &item("renamed", "Tres", ("UC1", "Grupo Barak")), 3);
        let text = SongItem {
            artists: "Otra, Barak".into(),
            video_id: "text".into(),
            ..Default::default()
        };
        like(&db, &text, 4);
        like(&db, &item("other", "Cinco", ("UC9", "Otra")), 5);
        let shown = likes_shown_for(&db, Some("UC1"), "Barak");
        let ids: Vec<_> = shown.iter().map(|l| l.song.video_id.as_str()).collect();
        assert_eq!(ids, ["text", "renamed", "topic", "page"]);
        // Hiding an artist takes likes away, so there it stays strict.
        assert_eq!(likes_by(&db, Some("UC1"), "Barak").len(), 3);
    }

    #[test]
    fn plays_and_likes_shape_the_profile() {
        let db = db();
        let song = item("a", "Cielo", ("UC1", "Barak"));
        let now = now_ms() / 1000;
        for i in 0..6 {
            let json = serde_json::to_string(&song).unwrap();
            db.record_listen("a", &json, now - i * 3600, 200);
        }
        like(&db, &song, now_ms());
        let p = profile(&db);
        assert!(p.is_known_artist("Barak"));
        assert!(p.score(&song_of(&song)) > 0.0);
        edit_dislikes(&db, |d| d.dislike_song("a", None));
        assert!(profile(&db).score(&song_of(&song)) <= affinity_engine::AVOID / 2.0);
    }
}
