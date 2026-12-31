//! The player's side of [`crate::smart_queue`]: when the queue needs more songs, putting them where
//! they go, and telling the engine how each song ended.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use aura_reco::session_moment::Moment;
use aura_reco::style_continuity::Override;
use innertube::SongItem;
use rand::seq::SliceRandom;
use tauri::{Emitter, Manager};
use tokio::sync::mpsc::UnboundedReceiver;

use super::repeats::{Present, Same};
use super::{
    is_mix, merge_radio, play_next_index, retain_upcoming, shuffle_upcoming, trim_played, AppState,
    QueueState, RepeatMode, KEEP_PLAYED,
};
use crate::discover::live_radio::is_station;
use crate::podcast::is_url_id;
use crate::request::targets::{self, Aim};
use crate::smart_queue::{
    tempo, Chip, Ended, Event, Found, How, Mood, Origin, QueueMemory, Steering, View, Wanted,
    RESERVE,
};

/// A radio's next page is asked for with this many songs left.
const PAGE_AHEAD: usize = 5;
/// Taste changes and skips come in bursts: the queue is put in order once they pause.
const REORDER_AFTER: Duration = Duration::from_millis(1_500);
/// The queue ended with nothing new to play: look again after these.
const ENDED_RETRIES: [Duration; 3] =
    [Duration::from_secs(15), Duration::from_secs(60), Duration::from_secs(180)];

/// Times more of the user's own music is looked for behind theirs, before a stream is.
const OWN_ROUNDS: usize = 20;

/// The song has to be more than a glimpse, and its own loading long over.
const MEASURE_AFTER: Duration = Duration::from_secs(20);
pub(super) const MEASURED_SECS: std::ops::RangeInclusive<f64> = 60.0..=1_200.0;
pub(super) static MEASURING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A song's radio, already fetched.
pub(crate) struct SongRadio {
    pub items: Vec<SongItem>,
    pub playlist: String,
    pub token: Option<String>,
    pub title: Option<String>,
}

/// How badly more songs are needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Need {
    /// To have some ready, if the end is near.
    Early,
    /// Nothing is left to play.
    Now,
}

/// Why the playing song is about to give way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Leaving {
    /// Another queue took its place.
    #[default]
    Replaced,
    Finished,
    Next,
    /// The listener went to another song of the queue.
    Chosen,
    /// The app moved on by itself.
    Error,
}

impl AppState {
    /// The first reason given counts, until the next song starts.
    pub(super) fn leave_as(&self, why: Leaving) {
        let mut leaving = self.leaving.lock().unwrap();
        if *leaving == Leaving::Replaced {
            *leaving = why;
        }
    }

    pub(super) fn forget_leaving(&self) {
        *self.leaving.lock().unwrap() = Leaving::Replaced;
    }

    /// Called with the queue already on the new song.
    pub(super) fn song_changed(&self, q: &QueueState, heard_secs: f64) {
        let next = q.items.get(q.current).cloned();
        self.smart_memory(q);
        if let Some(song) = next.clone().filter(is_music) {
            let app = self.app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(MEASURE_AFTER).await;
                let state = app.state::<Arc<AppState>>().inner().clone();
                let playing = song.video_id.clone();
                state.measure_tempo(song).await;
                state.match_ahead(&playing).await;
            });
        }
        self.tell_engine(q.duration, heard_secs, next, q.shuffle_orig.is_some());
    }

    /// Measure how fast the song playing goes, once ever, so the queue can put songs that go well
    /// together side by side. The song is read again on the side: what is heard is not touched.
    async fn measure_tempo(&self, song: SongItem) {
        if !self.autoplay_enabled() || !self.smart.wants_tempo(&song.video_id) {
            return;
        }
        let stream = {
            let q = self.queue.lock().await;
            let playing = q.items.get(q.current).is_some_and(|i| i.video_id == song.video_id);
            q.karaoke_cur.clone().filter(|s| playing && s.video_id == song.video_id)
        };
        let Some(stream) = stream else { return };
        if !stream.expected_secs.is_some_and(|s| MEASURED_SECS.contains(&s)) {
            return; // a broadcast, a jingle or a mix
        }
        let artist = crate::taste::song_of(&song).primary().unwrap_or_default().to_owned();
        if let Some(ends) = self.smart.edges_of(&song.video_id) {
            self.smart.measured(&song.video_id, &artist, ends);
            return;
        }
        let _one_at_a_time = MEASURING.lock().await;
        let measured =
            tokio::task::spawn_blocking(move || tempo::measure(&stream.url, &stream.headers));
        match measured.await {
            Ok(Ok(ends)) => {
                self.smart.measured(&song.video_id, &artist, ends);
                tracing::debug!(video_id = %song.video_id, ?ends, "tempo measured");
            }
            Ok(Err(e)) => tracing::debug!(error = %e, "the tempo could not be measured"),
            Err(_) => {}
        }
    }

    fn tell_engine(
        &self,
        duration_secs: f64,
        heard_secs: f64,
        next: Option<SongItem>,
        shuffled: bool,
    ) {
        let leaving = std::mem::take(&mut *self.leaving.lock().unwrap());
        let ended = Ended {
            heard_ms: (heard_secs * 1000.0) as i64,
            duration_ms: (duration_secs * 1000.0) as i64,
            how: match leaving {
                Leaving::Finished => How::Natural,
                Leaving::Next | Leaving::Chosen | Leaving::Error => How::Skip,
                Leaving::Replaced => How::Other,
            },
            app_moved_on: leaving == Leaving::Error,
            in_order: leaving == Leaving::Next,
        };
        let next = next.filter(|i| !is_station(&i.video_id) && !is_url_id(&i.video_id));
        let smart = self.smart.clone();
        // Off the queue's lock: it reads and writes several memories.
        tauri::async_runtime::spawn_blocking(move || {
            smart.song_changed(Some(ended), next.as_ref(), shuffled);
        });
    }

    /// What the engine remembers of the queue that is playing.
    pub(super) fn smart_memory(&self, q: &QueueState) -> Arc<QueueMemory> {
        let known = self.smart_epoch.load(Ordering::SeqCst) == q.epoch;
        match self.smart.memory().filter(|_| known) {
            Some(memory) => memory,
            None => self.begin_from(q),
        }
    }

    /// The queue is this song's radio from now on.
    pub(super) fn begin_song_radio(&self, q: &QueueState, seed: &SongItem) -> Arc<QueueMemory> {
        self.smart_epoch.store(q.epoch, Ordering::SeqCst);
        self.smart.begin(Origin { anchor: Some(seed.clone()), ..Origin::default() })
    }

    /// Work out what a queue is about from what is in it: a list, or a radio.
    fn begin_from(&self, q: &QueueState) -> Arc<QueueMemory> {
        self.smart_epoch.store(q.epoch, Ordering::SeqCst);
        let mut pool = list_of(q);
        let single_radio = q.source_id.is_none()
            && q.source_name.as_deref().is_some_and(|name| name.ends_with(" Radio"));
        let radio = q.radio || single_radio || is_mix(q.source_id.as_deref());
        let anchor = (radio || pool.len() == 1).then(|| pool.first().cloned()).flatten();
        if anchor.is_some() {
            pool.clear();
        }
        let list = !pool.is_empty();
        let memory = self.smart.begin(Origin {
            anchor,
            pool,
            title: q.source_name.clone().filter(|_| list),
            context_id: q.source_id.clone().filter(|_| list),
            wanted: q.source_id.as_deref().and_then(targets::get).map(wanted).unwrap_or_default(),
        });
        let upcoming = q.items.iter().skip(q.current + 1);
        let aura = upcoming.filter(|i| i.autoplay || (radio && !i.queued && !i.queued_end));
        memory.were_smart(aura.map(|i| i.video_id.clone()));
        memory
    }

    /// The songs behind the one that was just chosen, from its radio.
    pub(super) async fn land_song_radio(
        self: &Arc<Self>,
        memory: &Arc<QueueMemory>,
        mut seed: SongItem,
        radio: SongRadio,
    ) {
        let SongRadio { mut items, playlist, token, .. } = radio;
        credit(memory, &mut seed, &items);
        items.retain(|i| i.video_id != seed.video_id);
        self.smart.continue_radio(memory, &seed.video_id, &playlist, token);
        let songs = self.smart.first_songs(memory, &seed, items).await;
        {
            let mut q = self.queue.lock().await;
            if memory.is_replaced() {
                return;
            }
            // Against the queue as it is: a carried manual add can be in the radio too, and it
            // stays where the user put it.
            let mut fresh = songs;
            let mut present = Present::new(self.same_in_radio(), &q.items);
            fresh.retain(|s| present.admits(s));
            q.items.extend(fresh);
            // The radio is part of the queue: snapshot it as the "original" order, then shuffle
            // the upcoming tracks. Before the lookahead is primed, so nothing stale is in mpv.
            if q.shuffle_orig.is_some() {
                q.shuffle_orig = Some(q.items.clone());
                let cur = q.current;
                shuffle_upcoming(&mut q.items, cur, self.shuffle_whole_queue());
            }
        }
        self.emit_queue().await;
        self.persist_queue().await;
    }

    /// More of the same singer, right after the song that was chosen and the user's own adds.
    pub(super) async fn land_singers_songs(self: &Arc<Self>, memory: &Arc<QueueMemory>) {
        if !self.autoplay_enabled() {
            return;
        }
        let queue = self.queue.lock().await.items.clone();
        let mut songs = self.smart.singers_songs(memory, &queue).await;
        {
            let mut q = self.queue.lock().await;
            let mut present = Present::new(self.same_in_radio(), &q.items);
            songs.retain(|s| present.admits(s));
            if songs.is_empty() || memory.is_replaced() {
                return;
            }
            if let Some(orig) = q.shuffle_orig.as_mut() {
                orig.extend(songs.iter().cloned());
                songs.shuffle(&mut rand::thread_rng());
            }
            let mut at = play_next_index(&q.items, q.current);
            while q.items.get(at).is_some_and(|i| i.queued_end) {
                at += 1;
            }
            q.items.splice(at..at, songs);
            if q.lookahead_loaded.take().is_some() {
                let _ = self.player.clear_playlist();
            }
        }
        self.queue_changed().await;
    }

    /// What the endless queue takes for a song it already has.
    pub(super) fn same_in_radio(&self) -> Same {
        Same::in_radio(self.smart.focus())
    }

    async fn queue_changed(self: &Arc<Self>) {
        self.emit_queue().await;
        self.persist_queue().await;
        self.prime_lookahead(self.generation.load(Ordering::SeqCst)).await;
    }

    /// Look for more songs when the queue is running out. Returns how many are left to play.
    /// Nothing is looked for with autoplay off or under repeat, which never runs out.
    pub(super) async fn extend_queue(self: &Arc<Self>, need: Need) -> usize {
        if let Some(left) = self.more_of_own().await {
            return left;
        }
        if !self.autoplay_enabled() {
            return 0;
        }
        let memory = {
            let q = self.queue.lock().await;
            if !self.is_running_out(&q, need) {
                return left(&q);
            }
            self.smart_memory(&q)
        };
        let _turn = memory.turn().await;
        let own_after;
        let view = {
            let q = self.queue.lock().await;
            // Whoever had the turn may have brought enough.
            if memory.is_replaced() || !self.is_running_out(&q, need) {
                return left(&q);
            }
            memory.grow(list_of(&q));
            let heard = q.items.iter().take(q.current + 1);
            let last = heard.rev().find(|i| is_own(i)).filter(|_| is_all_own(&q)).cloned();
            own_after = last.filter(|_| !self.smart.steered(&memory)).map(|i| (q.epoch, i));
            View {
                items: q.items.clone(),
                at: q.current,
                parked: need == Need::Now,
                reserve: need == Need::Early && left(&q) > 0,
                shuffled: q.shuffle_orig.is_some(),
            }
        };
        let mut found = Found::default();
        if let Some((epoch, song)) = own_after {
            found.songs = self.own_songs_after(epoch, &song).await;
        }
        let from_own = !found.songs.is_empty();
        if !from_own {
            found = self.smart.hunt(&memory, view).await;
        }
        let (added, trimmed, left) = {
            let mut q = self.queue.lock().await;
            // Switched off meanwhile: `autoplay_changed` has already cleared the tail, and this
            // would put back what the switch just took away.
            if memory.is_replaced() || !self.autoplay_enabled() {
                return left(&q);
            }
            // Against the queue as it is *now*: a playlist fill or a manual add can have appended
            // something meanwhile.
            let added = merge_radio(&mut q.items, found.songs, self.same_in_radio());
            if let Some(title) = found.title.filter(|_| added > 0) {
                q.source_name = Some(title);
            }
            // Not while shuffle is on: `shuffle_orig` is a parallel clone of the list and rebasing
            // both consistently is a bigger change than this one. Deliberate, see plan 039.
            let trimmed = if added > 0 && q.shuffle_orig.is_none() {
                let cur = q.current;
                let dropped = trim_played(&mut q.items, cur, KEEP_PLAYED);
                q.current -= dropped;
                // Only ever set to `current` or `current + 1`, so this never underflows.
                q.lookahead_loaded = q.lookahead_loaded.map(|i| i.saturating_sub(dropped));
                dropped
            } else {
                0
            };
            (added, trimmed, left(&q))
        };
        if added == 0 {
            return left;
        }
        tracing::info!(added, trimmed, from_own, "autoplay extended the queue");
        if found.left_the_style {
            self.emit_notice(STYLE_RAN_OUT);
        }
        if trimmed == 0 {
            self.emit_queue_appended(added).await;
        } else {
            self.emit_queue().await; // the front moved, so indices shifted: send the truth
        }
        self.persist_queue().await;
        // Appending at the tail never touches a primed lookahead slot; this covers the "current
        // was last, nothing was primed" case.
        self.prime_lookahead(self.generation.load(Ordering::SeqCst)).await;
        left
    }

    /// More of the user's own music, behind a queue made only of it.
    async fn own_songs_after(self: &Arc<Self>, epoch: u64, last: &SongItem) -> Vec<SongItem> {
        let of = |id: &str| match crate::local::song_path(id) {
            Some(path) => Some(path.to_owned()),
            None => self.db.files_of(id).into_iter().next(),
        };
        let Some(path) = of(&last.video_id) else { return Vec::new() };
        // A few times: those of a round can all be in the queue already.
        for _ in 0..OWN_ROUNDS {
            let songs = self.own.after(self, epoch, path.clone()).await;
            if songs.is_empty() {
                break;
            }
            let q = self.queue.lock().await;
            if q.epoch != epoch {
                break;
            }
            let mut present = Present::new(self.same_in_radio(), &q.items);
            let fresh: Vec<SongItem> = songs.into_iter().filter(|s| present.admits(s)).collect();
            if !fresh.is_empty() {
                return fresh;
            }
        }
        Vec::new()
    }

    /// The next songs of a list of the user's own music that is too long to be queued whole
    /// (own.rs). They come with autoplay off and under repeat too: it is the list they asked for.
    /// `None` when the queue is from no such list, or all of it has come.
    async fn more_of_own(self: &Arc<Self>) -> Option<usize> {
        let (epoch, ahead, shuffled) = {
            let q = self.queue.lock().await;
            (q.epoch, left(&q), q.shuffle_orig.is_some())
        };
        let me = self.clone();
        let more = move || me.own.more(&me.db, epoch, ahead, shuffled);
        let songs = tokio::task::spawn_blocking(more).await.ok()?;
        if songs.is_empty() {
            return None;
        }
        let ahead = {
            let mut q = self.queue.lock().await;
            if q.epoch != epoch {
                return None;
            }
            self.append_to_list(&mut q, songs);
            // The page is sent the queue whole, so it doesn't grow for as long as the music plays.
            if q.shuffle_orig.is_none() && q.repeat == RepeatMode::Off {
                let cur = q.current;
                let dropped = trim_played(&mut q.items, cur, KEEP_PLAYED);
                q.current -= dropped;
                q.lookahead_loaded = q.lookahead_loaded.map(|i| i.saturating_sub(dropped));
            }
            left(&q)
        };
        self.queue_changed().await;
        Some(ahead)
    }

    fn is_running_out(&self, q: &QueueState, need: Need) -> bool {
        if q.items.is_empty() || q.repeat != RepeatMode::Off {
            return false;
        }
        // A station plays for as long as it is on air, and nothing follows it.
        if q.items.last().is_some_and(|i| is_station(&i.video_id)) {
            return false;
        }
        let left = left(q);
        if need == Need::Now {
            return left == 0;
        }
        if left <= 1 {
            return true;
        }
        if left > PAGE_AHEAD {
            return false;
        }
        let memory = self.smart_memory(q);
        // What the listener added is no list of its own: more songs go behind it.
        let ours = |i: &SongItem| i.queued || i.queued_end || memory.is_smart(&i.video_id);
        let all_smart = || q.items[q.current + 1..].iter().all(ours);
        memory.has_next_page() || (left <= RESERVE && all_smart())
    }

    /// The last song ended. More are looked for, a few times if need be; a list is never repeated.
    pub(super) async fn queue_ran_out(self: &Arc<Self>) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let memory = {
            let q = self.queue.lock().await;
            self.tell_engine(q.duration, self.end_listen(), None, q.shuffle_orig.is_some());
            self.smart_memory(&q)
        };
        for wait in std::iter::once(None).chain(ENDED_RETRIES.map(Some)) {
            if let Some(wait) = wait {
                tokio::time::sleep(wait).await;
            }
            if self.generation.load(Ordering::SeqCst) != gen || memory.is_replaced() {
                return; // something else is playing
            }
            if self.extend_queue(Need::Now).await > 0 {
                if self.generation.load(Ordering::SeqCst) != gen {
                    return;
                }
                {
                    let mut q = self.queue.lock().await;
                    let next = q.current + 1; // the first appended track
                    q.seek_to(next);
                    q.lookahead_loaded = None; // start_current's loadfile replaces mpv's playlist
                }
                if self.start_current(gen).await {
                    self.prime_lookahead(gen).await;
                }
                return;
            }
            if wait.is_some() {
                continue;
            }
            tracing::info!("queue exhausted");
            // Nothing comes after the song the sleep timer was waiting on: it did its job.
            let asleep = self.sleep.take_after_song(None);
            if asleep {
                self.emit_sleep_timer();
            }
            let _ = self.app.emit("playback-state", "paused");
            // mpv goes idle without flipping its pause flag, so no Paused event will fire — tell
            // the OS widget ourselves or they show "playing" forever past the last song.
            self.media_set_playing(false);
            let repeat = self.queue.lock().await.repeat;
            if asleep || !self.autoplay_enabled() || repeat != RepeatMode::Off {
                return;
            }
            self.emit_notice(NO_NEW_SONGS);
        }
    }

    /// Follow what the engine learns about songs that are already queued.
    pub async fn follow_engine(self: Arc<Self>, mut events: UnboundedReceiver<Event>) {
        while let Some(event) = events.recv().await {
            let mut refit = Vec::new();
            let mut reorder = false;
            let mut steering = false;
            let mut sort = |event| match event {
                Event::Refit(memory) => refit.push(memory),
                Event::Reorder => reorder = true,
                Event::Steering => steering = true,
            };
            sort(event);
            while let Ok(more) = events.try_recv() {
                sort(more);
            }
            for memory in refit.into_iter().filter(|m| !m.is_replaced()) {
                self.drop_what_no_longer_fits(&memory).await;
            }
            if steering {
                self.emit_steering();
            }
            if reorder {
                tokio::time::sleep(REORDER_AFTER).await;
                self.reorder_tail().await;
            }
        }
    }

    async fn drop_what_no_longer_fits(self: &Arc<Self>, memory: &Arc<QueueMemory>) {
        let upcoming: Vec<SongItem> = {
            let q = self.queue.lock().await;
            q.items.iter().skip(q.current + 1).cloned().collect()
        };
        let (smart, of) = (self.smart.clone(), memory.clone());
        let out = tokio::task::spawn_blocking(move || smart.no_longer_fit(&of, &upcoming)).await;
        let Some(out) = out.ok().filter(|out| !out.is_empty() && !memory.is_replaced()) else {
            return;
        };
        tracing::info!(songs = out.len(), "queued songs that turned out not to fit are leaving");
        self.drop_upcoming(|i| !i.queued && !i.queued_end && out.contains(&i.video_id)).await;
        self.extend_queue(Need::Early).await;
    }

    fn emit_steering(&self) {
        let _ = self.app.emit("queue-steering", ());
    }

    /// The memory of the queue, if there is one, and what is playing.
    async fn steered_queue(&self) -> Option<(Arc<QueueMemory>, View)> {
        let q = self.queue.lock().await;
        if q.items.get(q.current).is_none() {
            return None;
        }
        let view = View {
            items: q.items.clone(),
            at: q.current,
            parked: false,
            reserve: true,
            shuffled: q.shuffle_orig.is_some(),
        };
        Some((self.smart_memory(&q), view))
    }

    /// What the queue follows. `None`: there is nothing to steer.
    pub async fn steering(&self) -> Option<Steering> {
        if !self.autoplay_enabled() {
            return None;
        }
        let (memory, view) = self.steered_queue().await?;
        if !is_music(&view.items[view.at]) {
            return None;
        }
        let smart = self.smart.clone();
        tokio::task::spawn_blocking(move || smart.steering(&memory)).await.ok()
    }

    /// The radios the queue can be turned to.
    pub async fn queue_chips(&self) -> Vec<Chip> {
        let playing = {
            let q = self.queue.lock().await;
            q.items.get(q.current).filter(|i| is_music(i)).map(|i| i.video_id.clone())
        };
        match playing.filter(|_| self.autoplay_enabled()) {
            Some(id) => self.smart.chips(&id).await,
            None => Vec::new(),
        }
    }

    pub fn set_mood(&self, mood: Option<Mood>) {
        self.smart.set_mood(mood);
    }

    pub fn choose_moment(&self, moment: Option<Moment>) {
        self.smart.choose_moment(moment);
        self.emit_steering();
    }

    /// Turn the queue to another radio: its songs replace what was coming, but not what the
    /// listener added. `false`: it had nothing for this queue, which stays as it was.
    pub async fn turn_queue(self: &Arc<Self>, chip: Chip) -> bool {
        let Some((memory, _)) = self.steered_queue().await else { return false };
        let _turn = memory.turn().await;
        let Some((current, view)) = self.steered_queue().await else { return false };
        if !Arc::ptr_eq(&memory, &current) {
            return false;
        }
        let name = chip.radio.is_some().then(|| format!("{} Radio", chip.label));
        let by_hand = |i: &SongItem| i.queued || i.queued_end;
        let kept = view.items[view.at + 1..].iter().filter(|i| by_hand(i)).cloned().collect();
        let songs = self.smart.turn_to(&memory, &view, kept, chip).await;
        self.emit_steering();
        let Some(songs) = songs else { return false };
        {
            let mut q = self.queue.lock().await;
            if memory.is_replaced() {
                return false;
            }
            retain_upcoming(&mut q, by_hand);
            merge_radio(&mut q.items, songs, self.same_in_radio());
            if let Some(name) = name {
                q.source_name = Some(name);
            }
            if q.lookahead_loaded.take().is_some() {
                let _ = self.player.clear_playlist();
            }
        }
        self.queue_changed().await;
        true
    }

    /// The listener corrected the style the queue follows.
    pub async fn say_queue_style(self: &Arc<Self>, said: Option<Override>) {
        let Some((memory, view)) = self.steered_queue().await else { return };
        self.smart.say_style(&memory, view.items.get(view.at), said);
        self.judge_again(&memory).await;
    }

    /// The listener corrected whether the queue is Christian.
    pub async fn say_queue_faith(self: &Arc<Self>, christian: bool) {
        let Some((memory, _)) = self.steered_queue().await else { return };
        self.smart.say_faith(&memory, christian);
        self.judge_again(&memory).await;
    }

    async fn judge_again(self: &Arc<Self>, memory: &Arc<QueueMemory>) {
        self.emit_steering();
        let Some((_, view)) = self.steered_queue().await else { return };
        let upcoming = &view.items[view.at + 1..];
        let out = self.smart.unfit(memory, &view.items[view.at], upcoming).await;
        self.emit_steering();
        self.let_go(memory, |i| out.contains(&i.video_id)).await;
    }

    /// The queue again, with Christian music only or without any.
    pub async fn rebuild_queue_faith(self: &Arc<Self>, christian: bool) {
        let Some((memory, _)) = self.steered_queue().await else { return };
        self.smart.rebuild_for(&memory, christian);
        self.emit_steering();
        self.let_go(&memory, |i| memory.is_smart(&i.video_id)).await;
    }

    /// These leave the queue, unless the listener added them, and others are looked for if few
    /// are left.
    async fn let_go(self: &Arc<Self>, memory: &Arc<QueueMemory>, out: impl Fn(&SongItem) -> bool) {
        if memory.is_replaced() {
            return;
        }
        self.drop_upcoming(|i| !i.queued && !i.queued_end && out(i)).await;
        self.extend_queue(Need::Early).await;
        self.emit_steering();
    }

    async fn reorder_tail(self: &Arc<Self>) {
        for _ in 0..3 {
            let (memory, view) = {
                let q = self.queue.lock().await;
                if q.items.is_empty() {
                    return;
                }
                let view = View {
                    items: q.items.clone(),
                    at: q.current,
                    parked: false,
                    reserve: true,
                    shuffled: q.shuffle_orig.is_some(),
                };
                (self.smart_memory(&q), view)
            };
            let Some(plan) = self.smart.reorder(&memory, &view).await else { return };
            {
                let mut q = self.queue.lock().await;
                let ids = |items: &[SongItem]| -> Vec<String> {
                    items.iter().map(|i| i.video_id.clone()).collect()
                };
                if memory.is_replaced() || q.current != view.at || ids(&q.items) != ids(&view.items)
                {
                    continue; // it moved meanwhile: look again
                }
                let next = view.at + 1;
                if plan.target.get(next) != Some(&next) && q.lookahead_loaded.take().is_some() {
                    let _ = self.player.clear_playlist();
                }
                let items: Vec<SongItem> =
                    plan.target.iter().map(|i| q.items[*i].clone()).collect();
                let stay: std::collections::HashSet<String> = ids(&items).into_iter().collect();
                retain_upcoming(&mut q, |i| stay.contains(&i.video_id));
                q.items = items;
            }
            tracing::info!(dropped = plan.dropped, "the queue was put in order again");
            self.queue_changed().await;
            self.extend_queue(Need::Early).await;
            return;
        }
    }
}

/// The radio's own row of its song names the singer that the card it was chosen from may lack, and
/// without the singer there is no style to follow.
pub(super) fn credit(memory: &QueueMemory, seed: &mut SongItem, radio: &[SongItem]) {
    if let Some(row) = radio.iter().find(|i| i.video_id == seed.video_id) {
        seed.adopt_credit(row);
        memory.credit(seed);
    }
}

/// Shown by the interface in the user's language.
const STYLE_RAN_OUT: &str = "smart_queue_style_ran_out";
const NO_NEW_SONGS: &str = "smart_queue_no_new_songs";

/// A podcast or a station says nothing about the music the listener likes.
pub(super) fn is_music(i: &SongItem) -> bool {
    !i.is_episode && !is_station(&i.video_id) && !is_url_id(&i.video_id)
}

fn left(q: &QueueState) -> usize {
    q.items.len().saturating_sub(q.current + 1)
}

/// What the queue behind a music request has to keep to. After the karaoke of one song, that is no
/// more karaoke: the radio of a backing track is made of them.
fn wanted(aim: Aim) -> Wanted {
    Wanted { style: aim.style, artist: aim.artist, originals_only: aim.closed }
}

/// Whether what the listener put on is only their own music. Once what they put on is long gone
/// from the queue, what followed it says so.
fn is_all_own(q: &QueueState) -> bool {
    let list = list_of(q);
    let songs = if list.is_empty() { &q.items } else { &list };
    !songs.is_empty() && songs.iter().all(is_own)
}

/// Picked in the user's files or their cloud.
fn is_own(song: &SongItem) -> bool {
    song.own || crate::local::is_local_song(&song.video_id)
}

/// The queue's own songs: neither added by hand nor by Aura.
fn list_of(q: &QueueState) -> Vec<SongItem> {
    let own = |i: &&SongItem| !i.autoplay && !i.queued && !i.queued_end;
    q.shuffle_orig.as_ref().unwrap_or(&q.items).iter().filter(own).cloned().collect()
}
