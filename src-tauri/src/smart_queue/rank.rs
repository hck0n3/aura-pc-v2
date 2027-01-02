//! The last word on a batch: what the listener never wants goes out, and the rest is put in the
//! order of their taste. Port of `orderedByTaste` and `reactToTasteChange`.

use std::collections::{HashMap, HashSet};

use aura_reco::affinity_engine::TasteProfile;
use aura_reco::dislikes::Disliked;
use aura_reco::match_order::{self, Ends};
use aura_reco::queue_model::{features, Feature, Features, Model, MIN_EXAMPLES};
use aura_reco::ranking::{self, is_known, Candidate, Context, Focus, Signals};
use aura_reco::route_taste::{Bias, Route};
use aura_reco::session_moment::{is_night, pace_of, Moment, Pace};
use aura_reco::skip_memory::{is_derivative, DEMOTION};
use aura_reco::tail_rerank::{self, pull_delta, Plan, Slot, SOFT_DEMOTION};
use aura_reco::types::{name_key, Song};
use aura_reco::{exact_style, live_version, music_style, song_chain};
use innertube::models::metadata::SongItem;
use rand::Rng;
use std::sync::Arc;

use super::gate::Rows;
use super::{lock, Heard, Lift, Past, QueueMemory, SmartQueue, View};
use crate::music_facts::{self, now_ms};
use crate::{ai_music, taste};

/// Longer than this is a mix, not a song.
const MAX_SONG_SECS: i64 = 20 * 60;

/// How a batch came to be.
#[derive(Default)]
pub(super) struct Shape {
    /// Only here because nothing better was left.
    pub sunk: HashSet<String>,
    /// Lay it out in the list's own proportions.
    pub follow_pattern: bool,
    /// The lane of the seed that brought each song.
    pub inherited: HashMap<String, String>,
}

/// The taste as it was when the queue was last put in order.
pub(super) struct Baseline {
    taste: Arc<TasteProfile>,
    past: Arc<Past>,
    disliked: Disliked,
    focus: Focus,
}

impl SmartQueue {
    /// Which of these songs may be offered at all.
    pub(super) async fn allowed(
        &self,
        mem: &QueueMemory,
        playing: &Song,
        mut songs: Vec<Song>,
        past: &Past,
        wait: std::time::Duration,
    ) -> Vec<Song> {
        let disliked = taste::dislikes(&self.db);
        let hidden = self.hidden_artist_names();
        let only = mem.wanted.artist.as_ref().filter(|_| !self.steered(mem));
        songs.retain(|s| {
            let key = taste::same_song(&s.title, s.primary());
            let admitted = only.is_none_or(|artist| {
                let credits: Vec<_> = s
                    .artists
                    .iter()
                    .map(|a| aura_reco::request::song::Artist {
                        name: a.name.clone(),
                        id: a.id.clone(),
                    })
                    .collect();
                aura_reco::request::artist::admits(Some(artist), &credits)
            });
            admitted
                && s.duration_secs <= MAX_SONG_SECS
                && !(mem.wanted.originals_only
                    && is_derivative(&[Some(&s.title), s.album_title.as_deref()]))
                && !disliked.hides(s, key.as_deref())
                && !s
                    .artists
                    .iter()
                    .any(|a| disliked.hides_artist(&hidden, a.id.as_deref(), Some(a.name.as_str())))
                && !self.is_unavailable(&s.id)
        });
        let live = |s: &Song| live_version::is_live(&s.title, s.album_title.as_deref());
        let mut recent: Vec<bool> =
            past.plays.iter().take(live_version::RECENT).map(|p| live(&p.song)).collect();
        recent.reverse();
        songs = live_version::keep(live_version::mode_of(&recent), songs, live);
        if only.is_some() {
            return songs;
        }
        let mut chosen: Vec<Song> = mem.context().anchor.into_iter().collect();
        chosen.push(playing.clone());
        let ai = ai_music::made_with_ai(&self.db, &self.it, &self.clients, &chosen, &songs, wait);
        let ai = ai.await;
        if ai.len() < songs.len() {
            songs.retain(|s| !ai.contains(&s.id));
        }
        songs
    }

    /// The batch in its final order. What is left out is not worth playing next.
    pub(super) async fn in_order(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        view: &View,
        items: Vec<SongItem>,
        heard: &Heard,
        shape: &Shape,
    ) -> Vec<SongItem> {
        let mut rows = Rows::default();
        let songs: Vec<Song> = items.iter().map(|i| rows.add(i)).collect();
        let playing = taste::song_of(view.current());
        let past = heard.past.clone();
        let baseline = self.baseline().await;
        lock(&self.ordered_with).get_or_insert(baseline);
        let songs = self.allowed(mem, &playing, songs, &past, ai_music::WAIT).await;
        let profile = self.taste().await;
        let facts = self.facts();
        let focus = self.focus();
        let clock = taste::clock(&self.db);
        let disliked = taste::dislikes(&self.db);
        let chain = song_chain::learned_after(
            &self.db.reco("song_chain_memory"),
            Some(&playing.id),
            playing.primary(),
            clock.now_ms,
        );
        let route = Bias::now(&self.db.reco("route_taste"), self.route(), &facts.genres);
        let (moment, last_heard) = {
            let listening = lock(&self.listening);
            (listening.moment.moment(), listening.last_heard.clone())
        };
        let point = |s: &Song| (s.id.clone(), s.primary().map(str::to_owned));
        let last: Vec<_> =
            [Some(point(&playing)), last_heard.as_ref().map(point)].into_iter().flatten().collect();
        let map = past.map.as_ref().and_then(|m| m.here(&last));
        let model = Model::read(&self.db.reco("queue_model"));
        let drawn = !view.shuffled && model.trusted() && model.examples >= MIN_EXAMPLES;
        let model_on = !drawn || rand::thread_rng().gen();
        let cx = mem.context();
        let seed = cx.anchor.as_ref().unwrap_or(&playing).primary().map(str::to_owned);
        let seed: Vec<String> = seed.into_iter().collect();
        let related = music_facts::related_by_source(&self.db, &seed);
        {
            let (db, seed) = (self.db.clone(), seed);
            tokio::spawn(async move { music_facts::enrich_related(&db, &seed).await });
        }
        let steer = mem.profile();
        let steered_to = mem.chip_artist();
        let tempos = self.tempos();
        let tail: Vec<String> = view
            .items
            .iter()
            .rev()
            .filter_map(|i| name_key(taste::song_of(i).primary()))
            .take(aura_reco::artist_spacing::WINDOW)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let batch = clock.now_ms;
        let mut st = mem.state();
        let off_faith = exact_style::off_faith(&facts, &songs, st.session.seed_faith);
        let candidates: Vec<Candidate> = {
            let own = lock(&self.own);
            songs
                .into_iter()
                .map(|song| {
                    let style = facts.style_or_learned(&song);
                    let family = style.as_deref().and_then(music_style::family_of);
                    Candidate {
                        aura: own.proposed(&song.id),
                        heard: heard.has(&song),
                        sunk: shape.sunk.contains(&song.id),
                        off_faith: off_faith.contains(&song.id),
                        pace: pace_of(style.as_deref(), family),
                        tempo: tempos.of(&song.id),
                        song,
                    }
                })
                .collect()
        };
        let signals = Signals {
            profile: Some(&profile),
            disliked: &disliked,
            co_related: &past.co_related,
            outcomes: &past.outcomes,
            chain: &chain,
            route: route.as_ref(),
            hour_artists: &past.hour_artists,
            moment,
            related: [&related[0], &related[1]],
            map: map.as_ref(),
            model: &model,
            model_on,
            skips: &st.skips,
            context: steer.as_deref().map(|profile| Context {
                profile,
                genres: &facts.genres,
                follow_pattern: shape.follow_pattern,
                inherited: &shape.inherited,
            }),
            focus,
            derivative_mood: !mem.wanted.originals_only
                && is_derivative(&[Some(&playing.title), playing.album_title.as_deref()]),
            night: is_night(clock.hour()),
            tail_artists: &tail,
            tail_tempo: view.items.last().and_then(|i| tempos.of(&i.video_id)),
            artist_tempos: &tempos.by_artist,
            steered_to: steered_to.as_deref(),
        };
        let ranked =
            ranking::order(candidates, &signals, |s| heard.key(s), &mut rand::thread_rng());
        let mut out = Vec::with_capacity(ranked.len());
        for (position, r) in ranked.into_iter().enumerate() {
            st.lifts.insert(
                r.song.id.clone(),
                Lift {
                    reason: r.reason,
                    flags: r.flags,
                    features: r.features,
                    batch,
                    position,
                    model_drawn: drawn,
                    model_on,
                },
            );
            out.push(r.song);
        }
        drop(st);
        rows.items(out)
    }

    /// What the model is told about a song the listener chose themselves.
    pub(super) async fn features_of_choice(
        self: &Arc<Self>,
        song: &Song,
        after: Option<&Song>,
        skipped_artist: bool,
    ) -> Features {
        let (past, profile) = (self.past().await, self.taste().await);
        let names = song.artist_names();
        let artist = name_key(song.primary());
        let chain = song_chain::learned_after(
            &self.db.reco("song_chain_memory"),
            after.map(|a| a.id.as_str()),
            after.and_then(Song::primary),
            now_ms(),
        );
        let genres = music_facts::genres(&self.db);
        let route = Bias::now(&self.db.reco("route_taste"), self.route(), &genres);
        let lean = route.map_or(0.0, |r| {
            r.lean(song.primary(), Some(&song.title), song.album_title.as_deref())
        });
        let before: Vec<_> =
            after.iter().map(|a| (a.id.clone(), a.primary().map(str::to_owned))).collect();
        let here = past.map.as_ref().and_then(|m| m.here(&before));
        let sequence = here.and_then(|h| h.similarity(&song.id, song.primary())).unwrap_or(0.0);
        let yes = |on: bool| f64::from(u8::from(on));
        let of = |known: Option<f64>| known.unwrap_or(0.0);
        let co_related = past.co_related.get(&song.id).copied().unwrap_or(0).min(3);
        let versions = [Some(song.title.as_str()), song.album_title.as_deref()];
        features(&[
            (Feature::Taste, profile.score(song) / 2.0),
            (Feature::CoRel, f64::from(co_related) / 3.0),
            (Feature::Chain, yes(chain.ranks(&song.id, &names) > 0.0)),
            (Feature::Route, lean / 2.0),
            (Feature::Hour, yes(artist.as_ref().is_some_and(|a| past.hour_artists.contains(a)))),
            (Feature::Outcome, of(artist.and_then(|a| past.outcomes.get(&a).copied()))),
            (Feature::SkippedArtist, yes(skipped_artist)),
            (Feature::Known, yes(is_known(&names, &profile))),
            (Feature::Version, yes(is_derivative(&versions))),
            (Feature::User, 1.0),
            (Feature::Sequence, sequence),
        ])
    }

    pub(super) fn route(&self) -> Route {
        lock(&self.listening).route.unwrap_or(Route::Speaker)
    }

    /// What the listener likes right now, to compare with once they change it.
    pub(super) async fn baseline(self: &Arc<Self>) -> Arc<Baseline> {
        Arc::new(Baseline {
            taste: self.taste().await,
            past: self.past().await,
            disliked: taste::dislikes(&self.db),
            focus: self.focus(),
        })
    }

    /// The order in which `count` songs go best, behind the `before` first ones of `around`, as
    /// their old places.
    pub fn match_order(&self, around: &[SongItem], before: usize, count: usize) -> Vec<usize> {
        let singer = |i: &SongItem| name_key(taste::song_of(i).primary());
        let songs: Vec<Ends> = around
            .iter()
            .take(before + count)
            .map(|i| self.ends_of(&i.video_id, singer(i)))
            .collect();
        let after: Vec<Option<String>> = around.iter().skip(before + count).map(singer).collect();
        let slower_first = match lock(&self.listening).moment.moment().map(Moment::pace) {
            Some(pace) => pace == Pace::Calm,
            None => is_night(taste::clock(&self.db).hour()),
        };
        match_order::arrange(&songs[before..], &songs[..before], &after, slower_first)
    }

    /// The new order of the queue after a change of taste or some skips, as old indices. The next
    /// song stays, unless it is one the listener no longer wants.
    pub async fn reorder(self: &Arc<Self>, mem: &QueueMemory, view: &View) -> Option<Plan> {
        let now = self.baseline().await;
        let before = lock(&self.ordered_with).replace(now.clone()).unwrap_or_else(|| now.clone());
        let hidden = self.hidden_artist_names();
        let mut st = mem.state();
        let next = view.at + 1;
        let slots: Vec<Slot> = (next..view.items.len())
            .map(|index| {
                let item = &view.items[index];
                let id = &item.video_id;
                let smart = !item.queued
                    && !item.queued_end
                    && (st.added.contains(id) || st.session.gated.contains(id));
                if !smart {
                    return Slot { index, smart, fixed: true, drop: false, shift: 0.0 };
                }
                let song = taste::song_of(item);
                let same = taste::same_song(&song.title, song.primary());
                let names = song.artist_names();
                let drop = now.disliked.hides(&song, same.as_deref())
                    || song.artists.iter().any(|a| {
                        now.disliked.hides_artist(&hidden, a.id.as_deref(), Some(a.name.as_str()))
                    });
                let soft = |d: &Disliked| {
                    if d.softened(Some(id), &song.artists) {
                        SOFT_DEMOTION
                    } else {
                        0.0
                    }
                };
                // The singer's own songs stay as they came, whatever the taste says.
                let in_place = st.in_place.contains(id);
                let near = |p: &Past| p.co_related.get(id).copied().unwrap_or(0);
                let mut shift = soft(&now.disliked) - soft(&before.disliked);
                if !in_place {
                    shift += now.focus.term(is_known(&names, &now.taste))
                        - before.focus.term(is_known(&names, &before.taste))
                        - pull_delta(
                            Some(before.taste.score(&song)),
                            Some(now.taste.score(&song)),
                            near(&before.past),
                            near(&now.past),
                        );
                }
                if st.skips.penalty(&names) > 0.0
                    && index != next
                    && !view.shuffled
                    && st.demoted.insert(id.clone())
                {
                    shift += DEMOTION;
                }
                Slot { index, smart, fixed: index == next, drop, shift }
            })
            .collect();
        tail_rerank::plan(view.items.len(), &slots, !view.shuffled)
    }
}
