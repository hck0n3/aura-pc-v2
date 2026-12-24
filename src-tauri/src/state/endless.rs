//! The player's side of [`crate::smart_queue`]: when the queue needs more songs, putting them where
//! they go, and telling the engine how each song ended.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use aura_reco::route_taste::Route;
use innertube::SongItem;
use tauri::Emitter;
use tokio::sync::mpsc::UnboundedReceiver;

use super::{
    is_mix, merge_radio, play_next_index, retain_upcoming, shuffle_upcoming, trim_played, AppState,
    QueueState, RepeatMode, KEEP_PLAYED,
};
use crate::request::targets::{self, Aim};
use crate::smart_queue::{Ended, Event, How, Origin, QueueMemory, View, Wanted, RESERVE};

/// A radio's next page is asked for with this many songs left.
const PAGE_AHEAD: usize = 5;
/// Taste changes and skips come in bursts: the queue is put in order once they pause.
const REORDER_AFTER: Duration = Duration::from_millis(1_500);
/// The queue ended with nothing new to play: look again after these.
const ENDED_RETRIES: [Duration; 3] =
    [Duration::from_secs(15), Duration::from_secs(60), Duration::from_secs(180)];

/// A song's radio, already fetched.
pub(super) struct SongRadio {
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
        self.tell_engine(q.duration, heard_secs, next, q.shuffle_orig.is_some());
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
        self.smart.set_route(self.listening_on());
        let smart = self.smart.clone();
        // Off the queue's lock: it reads and writes several memories.
        tauri::async_runtime::spawn_blocking(move || {
            smart.song_changed(Some(ended), next.as_ref(), shuffled);
        });
    }

    /// Headphones or speakers, as far as the name of the chosen output says.
    fn listening_on(&self) -> Option<Route> {
        let chosen =
            self.db.get_setting("audio_device").filter(|d| !d.is_empty() && d != "auto")?;
        let device = self.player.audio_devices().into_iter().find(|d| d.name == chosen)?;
        route_of(&device.description)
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
        seed: &SongItem,
        radio: SongRadio,
    ) {
        let SongRadio { mut items, playlist, token, .. } = radio;
        items.retain(|i| i.video_id != seed.video_id);
        self.smart.continue_radio(memory, &seed.video_id, &playlist, token);
        let songs = self.smart.first_songs(memory, seed, items).await;
        {
            let mut q = self.queue.lock().await;
            if memory.is_replaced() {
                return;
            }
            // Against the queue as it is: a carried manual add can be in the radio too, and it
            // stays where the user put it.
            let mut fresh = songs;
            fresh.retain(|s| !q.items.iter().any(|i| i.video_id == s.video_id));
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
            songs.retain(|s| !q.items.iter().any(|i| i.video_id == s.video_id));
            if songs.is_empty() || memory.is_replaced() {
                return;
            }
            if let Some(orig) = q.shuffle_orig.as_mut() {
                orig.extend(songs.iter().cloned());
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

    async fn queue_changed(self: &Arc<Self>) {
        self.emit_queue().await;
        self.persist_queue().await;
        self.prime_lookahead(self.generation.load(Ordering::SeqCst)).await;
    }

    /// Look for more songs when the queue is running out. Returns how many are left to play.
    /// Nothing is looked for with autoplay off or under repeat, which never runs out.
    pub(super) async fn extend_queue(self: &Arc<Self>, need: Need) -> usize {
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
        let view = {
            let q = self.queue.lock().await;
            // Whoever had the turn may have brought enough.
            if memory.is_replaced() || !self.is_running_out(&q, need) {
                return left(&q);
            }
            memory.grow(list_of(&q));
            View {
                items: q.items.clone(),
                at: q.current,
                parked: need == Need::Now,
                reserve: need == Need::Early && left(&q) > 0,
                shuffled: q.shuffle_orig.is_some(),
            }
        };
        let found = self.smart.hunt(&memory, view).await;
        let (added, trimmed, left) = {
            let mut q = self.queue.lock().await;
            // Switched off meanwhile: `autoplay_changed` has already cleared the tail, and this
            // would put back what the switch just took away.
            if memory.is_replaced() || !self.autoplay_enabled() {
                return left(&q);
            }
            // Against the queue as it is *now*: a playlist fill or a manual add can have appended
            // something meanwhile.
            let existing = q.items.iter().map(|i| i.video_id.clone()).collect();
            let added = merge_radio(&mut q.items, found.songs, existing, usize::MAX);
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
        tracing::info!(added, trimmed, "autoplay extended the queue");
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

    fn is_running_out(&self, q: &QueueState, need: Need) -> bool {
        if q.items.is_empty() || q.repeat != RepeatMode::Off {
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
        let all_smart = || q.items[q.current + 1..].iter().all(|i| memory.is_smart(&i.video_id));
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
            let _ = self.app.emit("playback-state", "paused");
            // mpv goes idle without flipping its pause flag, so no Paused event will fire — tell
            // the OS widget ourselves or they show "playing" forever past the last song.
            self.media_set_playing(false);
            let repeat = self.queue.lock().await.repeat;
            if !self.autoplay_enabled() || repeat != RepeatMode::Off {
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
            let mut sort = |event| match event {
                Event::Refit(memory) => refit.push(memory),
                Event::Reorder => reorder = true,
            };
            sort(event);
            while let Ok(more) = events.try_recv() {
                sort(more);
            }
            for memory in refit.into_iter().filter(|m| !m.is_replaced()) {
                self.drop_what_no_longer_fits(&memory).await;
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

/// Shown by the interface in the user's language.
const STYLE_RAN_OUT: &str = "smart_queue_style_ran_out";
const NO_NEW_SONGS: &str = "smart_queue_no_new_songs";

fn left(q: &QueueState) -> usize {
    q.items.len().saturating_sub(q.current + 1)
}

/// What the queue behind a music request has to keep to. After the karaoke of one song, that is no
/// more karaoke: the radio of a backing track is made of them.
fn wanted(aim: Aim) -> Wanted {
    Wanted { style: aim.style, artist: aim.artist, originals_only: aim.closed }
}

/// The queue's own songs: neither added by hand nor by Aura.
fn list_of(q: &QueueState) -> Vec<SongItem> {
    let own = |i: &&SongItem| !i.autoplay && !i.queued && !i.queued_end;
    q.shuffle_orig.as_ref().unwrap_or(&q.items).iter().filter(own).cloned().collect()
}

fn route_of(device: &str) -> Option<Route> {
    const WORN: [&str; 9] = [
        "headphone",
        "headset",
        "earphone",
        "earbud",
        "airpods",
        "buds",
        "auricular",
        "audífono",
        "audifono",
    ];
    const LOUD: [&str; 6] = ["speaker", "altavoz", "altavoces", "parlante", "hdmi", "soundbar"];
    let device = device.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| device.contains(w));
    if has(&WORN) {
        Some(Route::Headphones)
    } else {
        has(&LOUD).then_some(Route::Speaker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_headphones_from_speakers_by_name() {
        assert_eq!(route_of("Auriculares (WH-1000XM5)"), Some(Route::Headphones));
        assert_eq!(route_of("Speakers (Realtek(R) Audio)"), Some(Route::Speaker));
        assert_eq!(route_of("Digital Output"), None);
    }
}
