//! What «like», «dislike», «not interested» and «less of this» do. Port of `toggleLike`,
//! `dislikeCurrentSong` and `skipNotRecommendedArtist` in Android's `MusicService.kt`, and of
//! `dislike/ArtistDrop.kt` and `SoftDislikeUndo.kt`.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use aura_reco::dislikes::{soft_artist_key, Kind};
use aura_reco::soft_like_log::{self, Source};
use innertube::models::metadata::Rating;
use innertube::{BlockList, SongItem};
use serde::Serialize;
use tauri::Emitter;

use super::{next_index, AppState, Leaving, QueueState, RepeatMode};
use crate::account_push::{self, Op};
use crate::blocked::{self, BlockedArtist};
use crate::db::Db;
use crate::discover::radar;
use crate::music_facts::now_ms;
use crate::taste::{self, HiddenName, Like};

/// Shown by the interface in the user's language.
const ARTIST_IS_HIDDEN: &str = "not_recommended_blocked";
const ACCOUNT_NOT_TOLD: &str = "account_push_gave_up";
/// A list of only that artist says it once.
const SAY_IT_AGAIN_MS: i64 = 3_000;

/// A row of the list of hidden things.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HiddenItem {
    pub kind: Kind,
    pub id: String,
    /// `None` when all that is known of it is its id.
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub thumbnail: Option<String>,
}

/// What one «Less of this» marked: only that is taken back.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LessOf {
    pub song: Option<String>,
    pub artist: Option<String>,
    pub artist_name: Option<String>,
}

impl AppState {
    // --- like and dislike --------------------------------------------------------------------

    /// Rate a song. All of it happens on this computer; the account is told behind it, now or when
    /// there is a connection.
    pub async fn set_rating(self: &Arc<Self>, song: SongItem, rating: Rating) {
        let song = self.whole_song(song).await;
        let id = song.video_id.clone();
        // Before the write: a `refresh_from_next` already on its way was asked before this.
        self.rate_epoch.fetch_add(1, Ordering::SeqCst);
        let was = rating_here(&self.db, &song);
        let is_current = self.current_item().await.is_some_and(|c| c.video_id == id);
        rate_here(&self.db, &song, rating, now_ms());
        self.refresh_filter();
        self.tell_account(&[(
            match rating {
                Rating::Like => Op::Like,
                Rating::Dislike => Op::Dislike,
                Rating::Indifferent => Op::Unlike,
            },
            &id,
        )]);
        if is_current && was != Some(rating) && rating != Rating::Indifferent {
            self.smart.strong_sign(&id, rating == Rating::Like);
        }
        self.show_rating(&id, rating).await;
        self.taste_changed_here();
        if crate::local::is_local_song(&id) || !self.db.files_of(&id).is_empty() {
            crate::own::marks_changed(&self.app);
        }
        if rating == Rating::Dislike {
            self.drop_disliked(&song, is_current).await;
        }
    }

    /// The like button on the song that is playing.
    pub async fn like_current(self: &Arc<Self>) {
        self.toggle_current(Rating::Like).await;
    }

    /// The dislike button on the song that is playing.
    pub async fn dislike_current(self: &Arc<Self>) {
        self.toggle_current(Rating::Dislike).await;
    }

    async fn toggle_current(self: &Arc<Self>, want: Rating) {
        let Some(song) = self.current_item().await else { return };
        let undo = rating_here(&self.db, &song) == Some(want);
        self.set_rating(song, if undo { Rating::Indifferent } else { want }).await;
    }

    /// The rating of a row as it was read, corrected by what was done here since.
    pub(super) fn shown_rating(&self, song: &SongItem) -> Option<Rating> {
        rating_here(&self.db, song).or_else(|| {
            let old = self.account_push.knows_better(&self.db, &song.video_id);
            if old {
                Some(Rating::Indifferent)
            } else {
                song.rating
            }
        })
    }

    /// What to show for the song now that YouTube has said what it knows.
    pub(super) fn settle_rating(&self, song: &SongItem, youtube: Option<Rating>) -> Option<Rating> {
        let old = self.account_push.knows_better(&self.db, &song.video_id);
        settle(&self.db, song, youtube, old)
    }

    /// Every other copy of the song leaves what is coming, under any other id too, and the song
    /// itself gives way if it is playing.
    async fn drop_disliked(self: &Arc<Self>, song: &SongItem, is_current: bool) {
        let key = same_song(song);
        self.drop_upcoming(|i| {
            i.video_id == song.video_id || (key.is_some() && same_song(i) == key)
        })
        .await;
        let still = self.current_item().await.is_some_and(|c| c.video_id == song.video_id);
        if is_current && still && !self.player.is_idle() {
            // The app moves on, not the listener: the engine has already been told what they think.
            self.leave_as(Leaving::Error);
            self.next_in_queue_here().await;
        }
    }

    /// Put the rating on every copy in the queue and tell the interface.
    async fn show_rating(&self, id: &str, rating: Rating) {
        {
            let mut q = self.queue.lock().await;
            let q = &mut *q;
            let rows = q.items.iter_mut().chain(q.shuffle_orig.iter_mut().flatten());
            rows.filter(|i| i.video_id == id).for_each(|i| i.rating = Some(rating));
        }
        let _ = self.app.emit("rating", serde_json::json!({ "videoId": id, "rating": rating }));
    }

    /// The song with all that is known of it: a button can send little more than its id.
    async fn whole_song(&self, song: SongItem) -> SongItem {
        let q = self.queue.lock().await;
        if let Some(queued) = q.items.iter().find(|i| i.video_id == song.video_id) {
            return queued.clone();
        }
        drop(q);
        let bare = song.duration.is_none() && song.artist_id.is_none();
        let heard = || serde_json::from_str(&self.db.listened_song(&song.video_id)?).ok();
        bare.then(heard).flatten().unwrap_or(song)
    }

    // --- not interested ----------------------------------------------------------------------

    /// Hide an album or a playlist from what is recommended.
    pub fn hide(&self, kind: Kind, id: &str, name: &HiddenName) {
        taste::remember_name(&self.db, kind, id, name);
        taste::edit_dislikes(&self.db, |d| d.add(kind, id));
        self.refresh_filter();
        self.taste_changed_here();
    }

    /// How many likes hiding this artist would take away.
    pub fn likes_of_artist(&self, id: Option<&str>, name: &str) -> usize {
        taste::likes_by(&self.db, id, name).len()
    }

    /// Hide an artist for good: out of the queue and of everything recommended, their likes and
    /// saved albums taken away, and no longer followed. [`Self::unhide`] gives it all back.
    pub async fn hide_artist(self: &Arc<Self>, id: Option<String>, name: String) {
        let hidden = HiddenName { title: name.clone(), ..HiddenName::default() };
        match &id {
            Some(id) => {
                taste::remember_name(&self.db, Kind::Artist, id, &hidden);
                taste::edit_dislikes(&self.db, |d| d.add(Kind::Artist, id));
            }
            None => {
                blocked::block(&self.db, BlockedArtist { id: None, name: name.clone() });
            }
        }
        self.refresh_filter();
        self.purge_blocked(&blocked::block_list(&self.db)).await;
        self.taste_changed_here();
        let me = self.clone();
        tauri::async_runtime::spawn(async move { me.take_from_artist(id, name).await });
    }

    /// Their likes, saved albums and follow, written down first so they can be given back.
    async fn take_from_artist(self: &Arc<Self>, id: Option<String>, name: String) {
        let _one_at_a_time = self.artist_drops.lock().await;
        let row = id.clone().unwrap_or_else(|| name.clone());
        // Taken back before this began.
        if !blocked::list(&self.db).iter().any(|b| b.key() == row) {
            return;
        }
        let account = account_push::account(&self.db, &self.it);
        let likes = taste::likes_by(&self.db, id.as_deref(), &name);
        taste::remember_drop(&self.db, &row, |drop| {
            // What came from another account is only given back on this computer.
            if drop.account != account {
                drop.albums.clear();
            }
            drop.account = account.clone();
            drop.likes.retain(|l| likes.iter().all(|n| n.song.video_id != l.song.video_id));
            drop.likes.extend(likes.iter().cloned());
        });
        let mut actions = Vec::new();
        for Like { song, .. } in &likes {
            unlike_here(&self.db, &song.video_id);
            self.show_rating(&song.video_id, Rating::Indifferent).await;
            actions.push((Op::Unlike, song.video_id.clone()));
        }
        self.tell_account_all(&actions);
        self.taste_changed_here();

        let followed_here = id.as_deref().is_some_and(|id| taste::follows(&self.db, id));
        let Some((_, client)) = account.zip(self.clients.get(innertube::METADATA_CLIENT)) else {
            if let Some(id) = id.filter(|_| followed_here) {
                taste::remember_drop(&self.db, &row, |drop| drop.followed = true);
                taste::set_followed_one(&self.db, &id, None);
                taste::note_follow(&self.db, &id, &name, "", false);
            }
            return;
        };
        let theirs = |card: &innertube::models::browse::BrowseItem| {
            card.artist_runs.iter().any(|r| match (&r.id, &id) {
                (Some(a), Some(b)) => a == b,
                _ => r.text.trim().eq_ignore_ascii_case(name.trim()),
            })
        };
        let saved = self.it.library_albums(client).await.unwrap_or_default();
        for card in saved.into_iter().filter(theirs) {
            let Ok(page) = self.it.album(client, &card.id).await else { continue };
            if let Some(playlist) = page.playlist_id {
                taste::remember_drop(&self.db, &row, |drop| {
                    if !drop.albums.contains(&playlist) {
                        drop.albums.push(playlist.clone());
                    }
                });
                self.tell_account(&[(Op::UnsaveAlbum, &playlist)]);
            }
        }
        let Some(id) = id else { return };
        // Their page and what its button subscribes are usually two different ids.
        let (channel, subscribed) = match self.it.artist(client, &id).await {
            Ok(page) => (page.channel_id, page.subscribed),
            Err(_) => (id.clone(), false),
        };
        if followed_here || subscribed {
            taste::remember_drop(&self.db, &row, |drop| {
                drop.followed = true;
                drop.channel = Some(channel.clone());
            });
            for id in [&id, &channel] {
                taste::set_followed_one(&self.db, id, None);
            }
            taste::note_follow(&self.db, &channel, &name, "", false);
            self.tell_account(&[(Op::Unfollow, &channel)]);
        }
    }

    /// Take back anything in the list of hidden things.
    pub async fn unhide(self: &Arc<Self>, kind: Kind, id: &str) {
        match kind {
            Kind::Artist => {
                let _one_at_a_time = self.artist_drops.lock().await;
                taste::edit_dislikes(&self.db, |d| d.remove(Kind::Artist, id));
                // One known only by its name.
                blocked::unblock(&self.db, id);
                self.give_back(id).await;
            }
            Kind::Song => {
                taste::edit_dislikes(&self.db, |d| d.remove(Kind::Song, id));
                self.rate_epoch.fetch_add(1, Ordering::SeqCst);
                self.tell_account(&[(Op::Unlike, id)]);
                self.show_rating(id, Rating::Indifferent).await;
            }
            _ => taste::edit_dislikes(&self.db, |d| d.remove(kind, id)),
        }
        self.refresh_filter();
        self.taste_changed_here();
    }

    /// What hiding the artist took: never something the listener has hidden by itself meanwhile.
    async fn give_back(&self, row: &str) {
        let Some(drop) = taste::artist_drop(&self.db, row) else { return };
        let disliked = taste::dislikes(&self.db);
        let mut actions = Vec::new();
        for Like { song, at_ms } in &drop.likes {
            if disliked.song_disliked(&song.video_id, same_song(song).as_deref()) {
                continue;
            }
            taste::like(&self.db, song, *at_ms);
            self.show_rating(&song.video_id, Rating::Like).await;
            actions.push((Op::Like, song.video_id.clone()));
        }
        actions.extend(drop.albums.iter().map(|id| (Op::SaveAlbum, id.clone())));
        if drop.followed {
            let name = taste::hidden_name(&self.db, Kind::Artist, row).unwrap_or_default().title;
            let channel = drop.channel.as_deref().unwrap_or(row);
            taste::set_followed_one(&self.db, channel, Some(&name));
            taste::note_follow(&self.db, channel, &name, "", true);
            actions.push((Op::Follow, channel.to_owned()));
        }
        // Another account never had them.
        if drop.account.is_some() && drop.account == account_push::account(&self.db, &self.it) {
            self.tell_account_all(&actions);
        }
        taste::forget_drop(&self.db, row);
    }

    /// Everything hidden or softened, songs first.
    pub fn hidden_items(&self) -> Vec<HiddenItem> {
        hidden_items(&self.db)
    }

    // --- less of this ------------------------------------------------------------------------

    /// Recommend less of a song and its artist. The song stays where it is, and stays liked.
    pub fn less_of(&self, song: &SongItem) -> LessOf {
        let marked = mark_less(&self.db, song);
        self.taste_changed_here();
        marked
    }

    // --- signs that are not a like, but say as much --------------------------------------------

    /// One song added to a playlist, downloaded, shared, replayed, its lyrics opened or its volume
    /// raised. The strongest of them also teach the queue at once.
    pub fn soft_like(&self, song: &SongItem, source: Source) {
        if song.is_episode || !account_push::is_video_id(&song.video_id) {
            return;
        }
        if taste::record_soft_like(&self.db, &taste::song_of(song), source) {
            if source.strong() {
                self.smart.strong_sign(&song.video_id, true);
            }
            self.smart.taste_changed();
        }
    }

    /// [`Self::soft_like`] for a button that only knows the id.
    pub async fn soft_like_id(&self, id: &str, source: Source) {
        let song = SongItem { video_id: id.to_owned(), ..SongItem::default() };
        let song = self.whole_song(song).await;
        if !song.title.is_empty() {
            self.soft_like(&song, source);
        }
    }

    /// The listener moved along the song that is playing: back to its start is hearing it again.
    pub(super) async fn note_replay(&self, from_secs: f64, to_secs: f64) {
        let ms = |secs: f64| (secs * 1000.0) as i64;
        if soft_like_log::is_user_replay(false, true, ms(from_secs), ms(to_secs)) {
            if let Some(song) = self.current_item().await {
                self.soft_like(&song, Source::Replay);
            }
        }
    }

    /// The listener moved the volume. Turning it up says something, once per song.
    pub async fn note_volume(&self, before: i64, now: i64) {
        let heard = (self.current_position() * 1000.0) as i64;
        let raised = before > 0 && now > before && self.is_playing.load(Ordering::Relaxed);
        if !raised || heard < soft_like_log::VOLUME_MIN_HEARD_MS {
            return;
        }
        let Some(song) = self.current_item().await else { return };
        {
            // A drag of the slider calls this for every step of it.
            let mut counted = self.volume_counted.lock().unwrap();
            if *counted == song.video_id {
                return;
            }
            counted.clone_from(&song.video_id);
        }
        self.soft_like(&song, Source::Volume);
    }

    // --- from the listener's other devices -----------------------------------------------------

    /// A hidden thing that came from, or was taken back on, another device. The account is not
    /// told: that device already did.
    pub fn apply_remote_dislike(self: &Arc<Self>, kind: Kind, id: &str, on: bool) {
        let song = self.db.listened_song(id).and_then(|j| serde_json::from_str(&j).ok());
        let song = song.filter(|_| kind == Kind::Song);
        taste::edit_dislikes(&self.db, |d| match (&song, on) {
            (Some(song), true) => d.dislike_song(id, same_song(song)),
            (_, true) => d.add(kind, id),
            (_, false) => d.remove(kind, id),
        });
        if kind == Kind::Song && on {
            unlike_here(&self.db, id);
        }
        self.rate_epoch.fetch_add(1, Ordering::SeqCst);
        self.refresh_filter();
        self.smart.taste_changed();
        let _ = self.app.emit("hidden-changed", ());
        let (me, id) = (self.clone(), id.to_owned());
        tauri::async_runtime::spawn(async move { me.follow_remote_dislike(kind, &id, on).await });
    }

    async fn follow_remote_dislike(self: &Arc<Self>, kind: Kind, id: &str, on: bool) {
        match kind {
            Kind::Song => {
                let rating = if on { Rating::Dislike } else { Rating::Indifferent };
                self.show_rating(id, rating).await;
                if on {
                    let playing = self.current_item().await.filter(|c| c.video_id == id);
                    let is_current = playing.is_some();
                    if is_current {
                        self.smart.strong_sign(id, false);
                    }
                    let song = SongItem { video_id: id.to_owned(), ..SongItem::default() };
                    self.drop_disliked(&playing.unwrap_or(song), is_current).await;
                }
            }
            Kind::Artist if on => {
                self.purge_blocked(&blocked::block_list(&self.db)).await;
                self.name_hidden_artist(id).await;
            }
            _ => {}
        }
    }

    /// Another device sends only the id of an artist; the name is what the list shows, and what
    /// rows without a link are recognised by.
    async fn name_hidden_artist(&self, id: &str) {
        if taste::hidden_name(&self.db, Kind::Artist, id).is_some() {
            return;
        }
        let Some(client) = self.clients.get(innertube::METADATA_CLIENT) else { return };
        let Ok(page) = self.it.artist(client, id).await else { return };
        let Some(title) = page.name else { return };
        let name = HiddenName { title, thumbnail: page.avatar, ..HiddenName::default() };
        taste::remember_name(&self.db, Kind::Artist, id, &name);
        if taste::dislikes(&self.db).artists.contains(id) {
            blocked::unblock(&self.db, id);
            blocked::block(&self.db, BlockedArtist { id: Some(id.to_owned()), name: name.title });
            self.refresh_filter();
            let _ = self.app.emit("hidden-changed", ());
        }
    }

    /// A like that came from, or was taken back on, another device.
    pub fn apply_remote_like(self: &Arc<Self>, song: SongItem, at_ms: i64, on: bool) {
        let rating = if on { Rating::Like } else { Rating::Indifferent };
        self.rate_epoch.fetch_add(1, Ordering::SeqCst);
        if on {
            rate_here(&self.db, &song, rating, at_ms);
        } else {
            unlike_here(&self.db, &song.video_id);
        }
        self.smart.taste_changed();
        let me = self.clone();
        tauri::async_runtime::spawn(async move { me.show_rating(&song.video_id, rating).await });
    }

    /// An artist followed, or no longer followed, on another device, which already told the account.
    pub fn apply_remote_follow(&self, channel: &str, name: &str, on: bool) {
        taste::set_followed_one(&self.db, channel, on.then_some(name));
        self.smart.taste_changed();
        radar::follow_tapped(&self.app, channel, name, on);
        let what = serde_json::json!({ "channelId": channel, "name": name, "on": on });
        let _ = self.app.emit("followed", what);
    }

    /// The same for an album. The account's own list is what this app shows, and it catches up later.
    pub fn apply_remote_album(&self, id: &str, title: &str, cover: &str, on: bool) {
        let what = serde_json::json!({ "id": id, "title": title, "cover": cover, "on": on });
        let _ = self.app.emit("album-saved", what);
    }

    // --- the account ---------------------------------------------------------------------------

    pub fn tell_account(&self, actions: &[(Op, &str)]) {
        // The user's own files mean nothing to it.
        let theirs: Vec<(Op, &str)> =
            actions.iter().filter(|(_, id)| !crate::local::off_youtube(id)).copied().collect();
        let Some(account) = account_push::account(&self.db, &self.it) else { return };
        if !theirs.is_empty() {
            self.account_push.submit(&self.db, &account, &theirs);
        }
    }

    fn tell_account_all(&self, actions: &[(Op, String)]) {
        let actions: Vec<(Op, &str)> = actions.iter().map(|(op, id)| (*op, id.as_str())).collect();
        self.tell_account(&actions);
    }

    /// Follow an artist or stop following.
    pub fn set_followed(&self, id: &str, name: Option<&str>, cover: Option<&str>, on: bool) {
        let known = taste::hidden_name(&self.db, Kind::Artist, id).map(|n| n.title);
        let name = name.map(str::to_owned).or(known).unwrap_or_default();
        taste::set_followed_one(&self.db, id, on.then_some(name.as_str()));
        if !on {
            // The page of an artist and what its button subscribes can be two channels.
            for (page, _) in self.db.radar_channels().iter().filter(|(_, c)| *c == id) {
                taste::set_followed_one(&self.db, page, None);
            }
        }
        taste::note_follow(&self.db, id, &name, cover.unwrap_or_default(), on);
        self.taste_changed_here();
        radar::follow_tapped(&self.app, id, &name, on);
    }

    /// Keep the account up to date with what is done here, for as long as the app runs.
    pub async fn push_to_account(self: Arc<Self>) {
        let Some(client) = self.clients.get(innertube::METADATA_CLIENT) else { return };
        let gave_up = || self.emit_notice(ACCOUNT_NOT_TOLD);
        self.account_push.run(&self.db, &self.it, client, gave_up).await;
    }

    /// The account's Liked Music, just read. What was done here and has not reached it yet is put
    /// right in `songs` too.
    pub fn sync_likes(&self, songs: &mut Vec<SongItem>, complete: bool) {
        let waiting = |id: &str| self.account_push.knows_better(&self.db, id);
        songs.retain(|s| !waiting(&s.video_id) || self.db.is_liked(&s.video_id));
        let known = self.db.playlist_tracks(crate::commands::LIKED_MUSIC_ID);
        let known = known.into_iter().filter(|id| !waiting(id)).collect();
        taste::sync_account_likes(&self.db, songs, &known, complete);
    }

    /// The artists the account follows, just read.
    pub fn sync_followed(&self, cards: Vec<innertube::models::browse::BrowseItem>) {
        let hidden = taste::dislikes(&self.db).artists;
        let mut artists: Vec<(String, String)> = cards
            .into_iter()
            .filter(|c| c.id.starts_with("UC") && !hidden.contains(&c.id))
            .map(|c| (c.id, c.title))
            .collect();
        taste::with_recent_follows(&self.db, &mut artists);
        taste::set_followed(&self.db, &artists);
        let _ = self.app.emit("follows-read", ());
    }

    // --- shared --------------------------------------------------------------------------------

    /// What the YouTube client leaves out of what it brings.
    fn refresh_filter(&self) {
        // A like comes through here too, and reading a big collection again takes seconds.
        if self.it.set_blocked(taste::hidden_from_home(&self.db)) {
            crate::own::hidden_changed(&self.app);
        }
    }

    /// The queue and the interface follow what was just changed.
    pub fn taste_changed_here(&self) {
        self.smart.taste_changed();
        let _ = self.app.emit("hidden-changed", ());
    }

    /// A song by a hidden artist never plays, not even when it is chosen: the queue goes on to the
    /// next song by anyone else. `false` when there is none.
    pub(super) fn step_past_hidden(&self, q: &mut QueueState) -> bool {
        let hidden = blocked::block_list(&self.db);
        if hidden.is_empty() || !q.items.get(q.current).is_some_and(|i| hidden.blocks_song(i)) {
            return true;
        }
        self.say_artist_is_hidden();
        let repeat = if q.repeat == RepeatMode::One { RepeatMode::Off } else { q.repeat };
        let next = next_allowed(&q.items, q.current, repeat, &hidden);
        if let Some(next) = next {
            q.seek_to(next);
            q.lookahead_loaded = None;
        }
        next.is_some()
    }

    pub(super) fn say_artist_is_hidden(&self) {
        let now = now_ms();
        let said = self.said_hidden_at.swap(now, Ordering::SeqCst);
        if now - said > SAY_IT_AGAIN_MS {
            self.emit_notice(ARTIST_IS_HIDDEN);
        }
    }
}

/// The store's side of a rating.
fn rate_here(db: &Db, song: &SongItem, rating: Rating, at_ms: i64) {
    let key = same_song(song);
    taste::edit_dislikes(db, |d| match rating {
        Rating::Dislike => d.dislike_song(&song.video_id, key),
        _ => d.undislike_same_song(&song.video_id, key.as_deref()),
    });
    if rating == Rating::Like {
        taste::like(db, song, at_ms);
    } else {
        unlike_here(db, &song.video_id);
        // Also under the name it had while it was only a file.
        for path in db.files_of(&song.video_id) {
            db.set_liked(&format!("{}{path}", crate::local::SONG_PREFIX), None);
        }
    }
    if rating == Rating::Dislike {
        taste::remember_name(db, Kind::Song, &song.video_id, &name_of(song));
    }
}

/// Also out of the index of the account's Liked Music, which is only read again hours later.
fn unlike_here(db: &Db, id: &str) {
    db.set_liked(id, None);
    db.remove_playlist_track(crate::commands::LIKED_MUSIC_ID, id);
}

/// The rating this computer knows of.
fn rating_here(db: &Db, song: &SongItem) -> Option<Rating> {
    if taste::dislikes(db).song_disliked(&song.video_id, same_song(song).as_deref()) {
        return Some(Rating::Dislike);
    }
    let liked = |path: String| db.is_liked(&format!("{}{path}", crate::local::SONG_PREFIX));
    let here = db.is_liked(&song.video_id) || db.files_of(&song.video_id).into_iter().any(liked);
    here.then_some(Rating::Like)
}

/// The rating to show for a song, given what YouTube says. What was done here wins; a like
/// made or taken back on another device is learned on the way.
fn settle(
    db: &Db,
    song: &SongItem,
    youtube: Option<Rating>,
    youtube_is_late: bool,
) -> Option<Rating> {
    let id = song.video_id.as_str();
    let here = rating_here(db, song);
    if here == Some(Rating::Dislike) || youtube_is_late {
        return here.or(Some(Rating::Indifferent));
    }
    match (here, youtube) {
        (None, Some(Rating::Like)) => {
            taste::like(db, song, now_ms());
            youtube
        }
        // The account had it as liked and no longer does. One it never had was liked here,
        // signed out: that like stays.
        (Some(Rating::Like), Some(now)) if now != Rating::Like => {
            if db.playlist_has(crate::commands::LIKED_MUSIC_ID, id) {
                unlike_here(db, id);
                return youtube;
            }
            here
        }
        _ => here.or(youtube),
    }
}

/// Everything hidden or softened, songs first.
fn hidden_items(db: &Db) -> Vec<HiddenItem> {
    let disliked = taste::dislikes(db);
    let by_name = blocked::list(db).into_iter().filter(|b| b.id.is_none());
    let by_name: Vec<HiddenItem> = by_name
        .map(|b| HiddenItem {
            kind: Kind::Artist,
            id: b.name.clone(),
            title: Some(b.name),
            subtitle: None,
            thumbnail: None,
        })
        .collect();
    let mut out = Vec::new();
    for kind in
        [Kind::Song, Kind::Artist, Kind::Album, Kind::Playlist, Kind::SoftSong, Kind::SoftArtist]
    {
        out.extend(disliked.set(kind).iter().map(|id| {
            let name = taste::hidden_name(db, kind, id).or_else(|| {
                let json = db.listened_song(id)?;
                Some(name_of(&serde_json::from_str(&json).ok()?))
            });
            let name = name.unwrap_or_default();
            HiddenItem {
                kind,
                id: id.clone(),
                title: Some(name.title).filter(|t| !t.is_empty() && t != id),
                subtitle: name.subtitle,
                thumbnail: name.thumbnail,
            }
        }));
        if kind == Kind::Artist {
            out.extend(by_name.iter().cloned());
        }
    }
    out
}

/// Marks a song and its artist, and says which of the two were not marked before.
fn mark_less(db: &Db, song: &SongItem) -> LessOf {
    let artist = taste::song_of(song).artists.into_iter().next();
    let channel = |id: &String| id.starts_with("UC");
    let artist_id = artist.as_ref().and_then(|a| a.id.clone()).filter(channel);
    let artist_name = artist.map(|a| a.name);
    let artist = soft_artist_key(artist_id.as_deref(), artist_name.as_deref());
    taste::remember_name(db, Kind::SoftSong, &song.video_id, &name_of(song));
    if let Some((key, name)) = artist.as_ref().zip(artist_name.clone()) {
        let name = HiddenName { title: name, ..HiddenName::default() };
        taste::remember_name(db, Kind::SoftArtist, key, &name);
    }
    taste::edit_dislikes(db, |d| {
        let marked = LessOf {
            song: Some(song.video_id.clone()).filter(|id| !d.soft_songs.contains(id)),
            artist: artist.clone().filter(|key| !d.soft_artists.contains(key)),
            artist_name,
        };
        d.add(Kind::SoftSong, &song.video_id);
        if let Some(key) = &artist {
            d.add(Kind::SoftArtist, key);
        }
        marked
    })
}

/// The next song nobody hidden sings, in the order the queue plays.
fn next_allowed(
    items: &[SongItem],
    current: usize,
    repeat: RepeatMode,
    hidden: &BlockList,
) -> Option<usize> {
    let after = std::iter::successors(Some(current), |at| next_index(items.len(), *at, repeat));
    after.skip(1).take(items.len()).find(|i| !hidden.blocks_song(&items[*i]))
}

fn same_song(song: &SongItem) -> Option<String> {
    let artist = taste::song_of(song).artists.into_iter().next();
    taste::same_song(&song.title, artist.as_ref().map(|a| a.name.as_str()))
}

fn name_of(song: &SongItem) -> HiddenName {
    HiddenName {
        title: song.title.clone(),
        subtitle: Some(song.artists.clone()).filter(|a| !a.is_empty()),
        thumbnail: song.thumbnail.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        Db::open(std::path::Path::new(":memory:")).unwrap()
    }

    fn song(id: &str, title: &str, artist: &str) -> SongItem {
        SongItem {
            video_id: id.into(),
            title: title.into(),
            artists: artist.into(),
            artist_id: Some(format!("UC{artist}")),
            ..SongItem::default()
        }
    }

    #[test]
    fn a_dislike_takes_the_like_away_and_reaches_other_uploads() {
        let db = db();
        let one = song("a", "Hello", "Adele");
        rate_here(&db, &one, Rating::Like, 5);
        assert_eq!(rating_here(&db, &one), Some(Rating::Like));
        rate_here(&db, &one, Rating::Dislike, 6);
        assert!(!db.is_liked("a"));
        assert_eq!(rating_here(&db, &song("b", "Hello", "Adele")), Some(Rating::Dislike));
        rate_here(&db, &song("b", "Hello", "Adele"), Rating::Indifferent, 7);
        assert_eq!(rating_here(&db, &one), None);
    }

    #[test]
    fn learns_likes_of_other_devices_without_losing_its_own() {
        let db = db();
        let (here, phone) = (song("a", "One", "U2"), song("b", "Two", "U2"));
        rate_here(&db, &here, Rating::Like, 5);
        // Liked signed out: the account never had it.
        let unrated = Some(Rating::Indifferent);
        assert_eq!(settle(&db, &here, unrated, false), Some(Rating::Like));
        assert_eq!(settle(&db, &phone, Some(Rating::Like), false), Some(Rating::Like));
        assert!(db.is_liked("b"));
        // The account had it and no longer does.
        db.add_playlist_track(crate::commands::LIKED_MUSIC_ID, "b");
        assert_eq!(settle(&db, &phone, unrated, true), Some(Rating::Like));
        assert_eq!(settle(&db, &phone, unrated, false), unrated);
        assert!(!db.is_liked("b"));
    }

    #[test]
    fn less_of_this_takes_back_only_what_it_marked() {
        let db = db();
        let first = mark_less(&db, &song("a", "One", "U2"));
        assert_eq!((first.song.as_deref(), first.artist.as_deref()), (Some("a"), Some("UCU2")));
        let second = mark_less(&db, &song("b", "Two", "U2"));
        assert_eq!((second.song.as_deref(), second.artist), (Some("b"), None));
        assert_eq!(second.artist_name.as_deref(), Some("U2"));
    }

    #[test]
    fn lists_what_is_hidden_with_its_name() {
        let db = db();
        mark_less(&db, &song("a", "One", "U2"));
        rate_here(&db, &song("b", "Two", "Cher"), Rating::Dislike, 1);
        blocked::block(&db, BlockedArtist { id: None, name: "Nobody".into() });
        let rows = hidden_items(&db);
        let seen: Vec<_> = rows.iter().map(|r| (r.kind, r.title.as_deref().unwrap())).collect();
        assert_eq!(
            seen,
            [
                (Kind::Song, "Two"),
                (Kind::Artist, "Nobody"),
                (Kind::SoftSong, "One"),
                (Kind::SoftArtist, "U2"),
            ]
        );
    }

    #[test]
    fn a_hidden_artist_is_stepped_over() {
        let hidden = BlockList::new([(Some("UCBad".to_owned()), "Bad".to_owned())]);
        let queue = [song("a", "1", "Bad"), song("b", "2", "Bad"), song("c", "3", "Good")];
        assert_eq!(next_allowed(&queue, 0, RepeatMode::Off, &hidden), Some(2));
        assert_eq!(next_allowed(&queue[..2], 0, RepeatMode::Off, &hidden), None);
        assert_eq!(next_allowed(&queue[..2], 0, RepeatMode::All, &hidden), None);
    }
}
