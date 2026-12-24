//! What each song that ends teaches: which singers are skipped, which songs follow each other well,
//! what suits the headphones, and what the model should think of songs like it. Port of
//! `ListenLearning.kt` and `exactStyleOnTransition`.

use std::collections::HashSet;
use std::sync::Arc;

use aura_reco::browse_burst::{self, Kind};
use aura_reco::exact_style::End;
use aura_reco::queue_model::{Features, Model, STRONG_SIGN_WEIGHT};
use aura_reco::quick_skip_log::{is_music_request_context, is_user_quick_skip, Entry, SeekFacts};
use aura_reco::route_taste::{self, Route};
use aura_reco::skip_memory::record_continuation_skip;
use aura_reco::types::{name_key, Song};
use aura_reco::{music_style, queue_stats, session_moment, song_chain};
use innertube::models::metadata::SongItem;

use super::{lock, Event, Lift, QueueMemory, SmartQueue};
use crate::music_facts::now_ms;
use crate::taste::{self, song_of};

const MODEL: &str = "queue_model";
/// Listened to for less than this, a song counts as skipped and not as played.
const PLAYED_MS: i64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// It reached its end.
    Natural,
    /// The listener asked for the next one, or chose another from the queue.
    Skip,
    /// Anything else, such as another queue replacing this one.
    Other,
}

/// How the song that was playing ended.
#[derive(Debug, Clone, Copy)]
pub struct Ended {
    pub heard_ms: i64,
    pub duration_ms: i64,
    pub how: How,
    /// The app moved on by itself: an error, or a song that was just disliked.
    pub app_moved_on: bool,
    /// The song that follows is the one that was next in the queue.
    pub in_order: bool,
}

/// The song that is playing, and what this run of the app has learnt.
#[derive(Default)]
pub(super) struct Listening {
    current: Option<Current>,
    pub(super) last_heard: Option<Song>,
    pub(super) moment: session_moment::Tracker,
    burst: browse_burst::Tracker,
    /// Where the sound comes out now. `None`: it cannot be told.
    pub(super) route: Option<Route>,
}

struct Current {
    song: Song,
    memory: Option<Arc<QueueMemory>>,
    smart: bool,
    request: bool,
    shuffled: bool,
    route: Option<Route>,
    lift: Option<Lift>,
    /// For a song the listener chose, worked out while it plays.
    features: Option<Features>,
    /// A like and a dislike teach once each.
    taught: HashSet<bool>,
}

impl SmartQueue {
    pub fn set_route(&self, route: Option<Route>) {
        lock(&self.listening).route = route;
    }

    /// One song gives way to another, or to silence.
    pub fn song_changed(
        self: &Arc<Self>,
        ended: Option<Ended>,
        started: Option<&SongItem>,
        shuffled: bool,
    ) {
        let started = started.map(song_of);
        let (before, burst, after) = {
            let mut s = lock(&self.listening);
            let same = |c: &Current| started.as_ref().is_some_and(|n| n.id == c.song.id);
            if s.current.as_ref().is_some_and(same) {
                return;
            }
            let burst = ended.filter(|_| s.current.is_some()).map(|e| {
                s.burst.on_ended(browse_burst::End {
                    user_skip: e.how == How::Skip && !e.app_moved_on,
                    natural: e.how == How::Natural,
                    heard_ms: e.heard_ms,
                    neutral: e.app_moved_on || e.how == How::Other,
                })
            });
            s.moment.touch(now_ms());
            let current = started.clone().map(|song| {
                let memory = self.memory();
                let smart = memory.as_ref().is_some_and(|m| m.is_smart(&song.id));
                let lift = memory.as_ref().filter(|_| smart);
                Current {
                    lift: lift.and_then(|m| m.state().lifts.get(&song.id).cloned()),
                    request: is_music_request_context(
                        memory.as_ref().and_then(|m| m.context_id.as_deref()),
                    ),
                    song,
                    memory,
                    smart,
                    shuffled,
                    route: s.route,
                    features: None,
                    taught: HashSet::new(),
                }
            });
            (std::mem::replace(&mut s.current, current), burst, s.last_heard.clone())
        };
        if let (Some(before), Some(ended), Some((kind, streak))) = (before, ended, burst) {
            self.queue_learns(&before, ended, kind);
            self.listener_learns(before, ended, kind, streak);
        }
        self.study_choice(after);
    }

    /// The listener chose this song: what the model would have said of it.
    fn study_choice(self: &Arc<Self>, after: Option<Song>) {
        let chosen = {
            let s = lock(&self.listening);
            let Some(c) = &s.current else { return };
            if c.smart || c.shuffled || c.request || crate::local::is_local_song(&c.song.id) {
                return;
            }
            let names = c.song.artist_names();
            let skipped = c.memory.as_ref().is_some_and(|m| m.state().skips.penalty(&names) > 0.0);
            (c.song.clone(), skipped)
        };
        let me = self.clone();
        tokio::spawn(async move {
            let (song, skipped) = chosen;
            let x = me.features_of_choice(&song, after.as_ref(), skipped).await;
            if let Some(c) = &mut lock(&me.listening).current {
                if c.song.id == song.id {
                    c.features = Some(x);
                }
            }
        });
    }

    /// What it means for the rest of this queue.
    fn queue_learns(self: &Arc<Self>, before: &Current, ended: Ended, kind: Kind) {
        let Some(mem) = before.memory.clone().filter(|_| ended.how != How::Other) else { return };
        let song = &before.song;
        let early =
            ended.how == How::Skip && (0..song_chain::MIN_HEARD_MS).contains(&ended.heard_ms);
        let end = match ended.how {
            How::Natural => End::Natural,
            _ if early => End::EarlySkip,
            _ => End::LateSkip,
        };
        let seed_artist = mem.is_seed_artist(song);
        let cx = mem.context();
        let in_seed = cx.pool.iter().any(|s| s.id == song.id);
        let (result, demoted) = {
            let mut st = mem.state();
            let mut demoted = false;
            if early && !seed_artist {
                demoted = st.skips.record(song.primary());
            } else if end == End::Natural {
                st.skips.forgive(song.primary());
            }
            (st.session.song_ended(song, end, !before.smart, in_seed, seed_artist), demoted)
        };
        if demoted {
            let _ = self.events.send(Event::Reorder);
        }
        if let (Some(skipped), Some(artist)) = (result.remember, name_key(song.primary())) {
            if !skipped {
                self.db.reco_edit("continuation_skip_memory", |p| p.remove(&artist));
            } else if kind != Kind::BurstSkip {
                self.db.reco_edit("continuation_skip_memory", |p| {
                    record_continuation_skip(p, &artist, now_ms());
                });
            }
        }
        if !result.skip_run.is_empty() {
            let seeds: Vec<Song> = cx.anchor.iter().chain(&cx.pool).cloned().collect();
            let asked = cx.requested.map(|t| t.styles).unwrap_or_default();
            let facts = self.facts();
            let out =
                mem.state().session.exclude_skip_run(&facts, &result.skip_run, &seeds, &asked);
            if out.is_some() {
                let _ = self.events.send(Event::Refit(mem));
            }
        }
    }

    /// What it says about the listener, for this queue and the next ones.
    fn listener_learns(&self, before: Current, ended: Ended, kind: Kind, streak: u32) {
        let song = &before.song;
        let clock = taste::clock(&self.db);
        let natural = ended.how == How::Natural;
        let artist = song.artists.first();
        let skip = SeekFacts {
            to_another_song: ended.how == How::Skip,
            to_next_in_order: ended.in_order,
            listened_ms: ended.heard_ms,
            duration_ms: ended.duration_ms,
            history_threshold_ms: PLAYED_MS,
            app_moved_on: ended.app_moved_on,
            history_paused: false,
            music_request_queue: before.request,
        };
        if is_user_quick_skip(&skip) {
            taste::record_quick_skip(
                &self.db,
                Entry {
                    song_id: song.id.clone(),
                    artist_id: artist.and_then(|a| a.id.clone()),
                    artist_name: artist.map(|a| a.name.clone()),
                    at_ms: clock.now_ms,
                    listened_ms: ended.heard_ms,
                    duration_ms: ended.duration_ms,
                },
            );
        }
        if ended.how == How::Other || ended.app_moved_on || before.request {
            return;
        }
        let early =
            ended.how == How::Skip && (0..song_chain::MIN_HEARD_MS).contains(&ended.heard_ms);
        let heard = song_chain::heard(ended.heard_ms, natural);
        if natural || early {
            if let Some(route) = before.route {
                self.db.reco_edit("route_taste", |p| {
                    for _ in 0..kind.times(streak) {
                        route_taste::record(p, route, song.primary(), natural, clock.now_ms);
                    }
                });
            }
            let style = self.facts().style_or_learned(song);
            let family = style.as_deref().and_then(music_style::family_of);
            let pace = session_moment::voted_pace(
                session_moment::pace_of(style.as_deref(), family),
                self.tempo_of(&song.id),
            );
            let speaker = before.route == Some(Route::Speaker);
            let changed = {
                let moment = &mut lock(&self.listening).moment;
                let before = moment.moment();
                moment.on_song(pace, natural, clock.hour(), speaker, clock.now_ms);
                moment.moment() != before
            };
            if changed {
                let _ = self.events.send(Event::Steering);
            }
        }
        if heard || early {
            self.judge(&before, heard, kind);
        }
        if !heard {
            return;
        }
        let last = lock(&self.listening).last_heard.replace(song.clone());
        let chosen = !before.smart && !before.shuffled;
        if let Some(last) = last.filter(|_| chosen) {
            let point = |s: &Song, f: &mut dyn FnMut(song_chain::Heard)| {
                let artist = s.artists.first();
                f(song_chain::Heard {
                    id: &s.id,
                    artist: artist.map(|a| a.name.as_str()),
                    artist_id: artist.and_then(|a| a.id.as_deref()),
                });
            };
            self.db.reco_edit("song_chain_memory", |p| {
                point(&last, &mut |x| {
                    point(song, &mut |y| song_chain::record(p, &x, &y, clock.now_ms));
                });
            });
        }
    }

    /// Whether the queue was right about this song.
    fn judge(&self, before: &Current, heard: bool, kind: Kind) {
        let clock = taste::clock(&self.db);
        let lift = before.lift.as_ref();
        if before.smart {
            let reason = lift.map(|l| l.reason.key());
            let flags = lift.map_or(0, |l| l.flags);
            self.db.reco_edit("queue_hit_stats", |p| {
                queue_stats::record(p, heard, flags, reason, clock);
            });
        }
        if before.shuffled {
            return;
        }
        let x = if before.smart { lift.map(|l| &l.features) } else { before.features.as_ref() };
        if let Some(x) = x {
            self.teach(x, heard, kind.weight(), true);
        }
        if let Some(l) = lift.filter(|l| l.model_drawn && l.position < queue_stats::FIRST_K) {
            self.db.reco_edit("queue_tuning", |p| {
                queue_stats::record_first_play(p, l.batch, l.model_on, heard, clock.now_ms);
            });
        }
    }

    fn teach(&self, x: &Features, heard: bool, weight: f64, measured: bool) {
        self.db.reco_edit(MODEL, |p| {
            let mut model = Model::read(p);
            let predicted = measured.then(|| model.prediction(x));
            model.learn(x, heard, weight, predicted);
            model.write(p);
        });
    }

    /// The song that is playing was liked, or disliked.
    pub fn strong_sign(&self, id: &str, liked: bool) {
        let x = {
            let mut s = lock(&self.listening);
            let Some(c) = &mut s.current else { return };
            if c.song.id != id || c.shuffled || c.request {
                return;
            }
            let lifted = c.lift.as_ref().map(|l| l.features);
            let Some(x) = lifted.or(c.features) else { return };
            if !c.taught.insert(liked) {
                return;
            }
            x
        };
        self.teach(&x, liked, STRONG_SIGN_WEIGHT, false);
    }
}
