//! Orders a batch of candidates for the smart queue. Port of `orderedByTaste` in
//! `playback/MusicService.kt`, with `playback/SmartQueueFocus.kt` and `playback/QueueReason.kt`.
//!
//! A candidate's place is its place in the batch minus everything that lifts it. The lifts share one
//! budget ([`PULL_CAP`]), spent in a fixed order, so no single signal can run away with the queue.

use std::collections::{HashMap, HashSet};

use rand::Rng;

use crate::affinity_engine::TasteProfile;
use crate::artist_spacing;
use crate::context_pattern;
use crate::context_profile::{self, Profile};
use crate::dislikes::Disliked;
use crate::genre_lane;
use crate::queue_model::{features, Feature, Features, Model};
use crate::queue_outcomes;
use crate::queue_stats::{Lift, AURA_BIT};
use crate::route_taste::{self, Bias};
use crate::session_moment::{self, Lead, Moment, Pace};
use crate::skip_memory::{is_derivative, SessionSkips, VERSION_DEMOTION};
use crate::song_chain::Learned;
use crate::song_map::Here;
use crate::tail_rerank::{self, CO_REL_WEIGHT, PULL_CAP, SOFT_DEMOTION, YT_RANK_WEIGHT};
use crate::types::{key, name_key, Song};

const LIKED_MIN_WEIGHT: f64 = 1.0;
/// Already played on a phone that ran out of anything else: last, and out when others remain.
const SUNK: f64 = 1000.0;

/// What the listener asked the smart queue for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Focus {
    Familiar,
    #[default]
    Balanced,
    Discover,
}

impl Focus {
    pub fn of(name: Option<&str>) -> Self {
        match name {
            Some("FAMILIAR") => Focus::Familiar,
            Some("DISCOVER") => Focus::Discover,
            _ => Focus::Balanced,
        }
    }

    pub fn term(self, known: bool) -> f64 {
        match self {
            Focus::Familiar if !known => SOFT_DEMOTION,
            Focus::Discover if known => SOFT_DEMOTION,
            _ => 0.0,
        }
    }
}

/// Why a song is in the queue, told to the listener.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", content = "artist", rename_all = "snake_case")]
pub enum Reason {
    ChainSong,
    ChainArtist(String),
    HourArtist(String),
    LikedArtist(String),
    Discover,
    Similar,
}

impl Reason {
    /// The name the weekly statistics count it under.
    pub fn key(&self) -> &'static str {
        match self {
            Reason::ChainSong => "CHAIN_SONG",
            Reason::ChainArtist(_) => "CHAIN_ARTIST",
            Reason::HourArtist(_) => "HOUR_ARTIST",
            Reason::LikedArtist(_) => "LIKED_ARTIST",
            Reason::Discover => "DISCOVER",
            Reason::Similar => "SIMILAR",
        }
    }
}

pub fn is_known(names: &[String], profile: &TasteProfile) -> bool {
    names.iter().flat_map(|n| artist_variants(n)).any(|n| profile.is_known_artist(n))
}

/// The name, and the singer's name behind an automatic channel («Ana - Topic», «AnaVEVO»).
fn artist_variants(name: &str) -> impl Iterator<Item = &str> {
    let name = name.trim();
    let cut = |s: &str, end: &str| {
        let at = s.len().checked_sub(end.len())?;
        s.get(at..).filter(|tail| tail.eq_ignore_ascii_case(end)).map(|_| at)
    };
    let no_topic = cut(name, "topic")
        .and_then(|at| name[..at].trim_end().strip_suffix('-'))
        .map_or(name, str::trim);
    let no_vevo = match cut(no_topic, "vevo") {
        Some(at) if no_topic.chars().count() > 5 => no_topic[..at].trim(),
        _ => no_topic,
    };
    [name, no_topic, no_vevo].into_iter().filter(|n| !n.is_empty())
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub song: Song,
    /// Aura found it, not YouTube's radio.
    pub aura: bool,
    /// Heard, served or queued already.
    pub heard: bool,
    /// Served before, only here because nothing else was left.
    pub sunk: bool,
    /// Of the other faith than the seed.
    pub off_faith: bool,
    pub pace: Option<Pace>,
    /// Beats per minute, once it was measured.
    pub tempo: Option<f64>,
}

/// Steering towards the playlist or album that has just ended.
pub struct Context<'a> {
    pub profile: &'a Profile,
    pub genres: &'a HashMap<String, String>,
    /// Lay the batch out in the collection's own proportions.
    pub follow_pattern: bool,
    /// The lane of the seed that brought each song, for songs of unknown genre.
    pub inherited: &'a HashMap<String, String>,
}

/// Everything learned about the listener. What is missing simply does not move anything.
pub struct Signals<'a> {
    pub profile: Option<&'a TasteProfile>,
    pub disliked: &'a Disliked,
    /// How many of the listener's favourite songs each song is related to.
    pub co_related: &'a HashMap<String, i32>,
    pub outcomes: &'a HashMap<String, f64>,
    pub chain: &'a Learned,
    pub route: Option<&'a Bias<'a>>,
    pub hour_artists: &'a HashSet<String>,
    pub moment: Option<Moment>,
    /// Singers similar to the seed's, one set per source.
    pub related: [&'a HashSet<String>; 2],
    pub map: Option<&'a Here<'a>>,
    pub model: &'a Model,
    /// The model takes part in this batch (a coin decides, to measure it).
    pub model_on: bool,
    pub skips: &'a SessionSkips,
    pub context: Option<Context<'a>>,
    pub focus: Focus,
    /// Karaoke or sped-up songs are wanted: one is playing.
    pub derivative_mood: bool,
    pub night: bool,
    /// Singers of the last two songs before the batch.
    pub tail_artists: &'a [String],
    /// The tempo of the song before the batch.
    pub tail_tempo: Option<f64>,
    /// The usual tempo of each singer, by key.
    pub artist_tempos: &'a HashMap<String, f64>,
    /// The singer whose radio the listener chose: as many of their songs as there are.
    pub steered_to: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct Ranked {
    pub song: Song,
    pub reason: Reason,
    /// Which lifts helped, for the weekly statistics.
    pub flags: u32,
    pub features: Features,
}

/// Places a song may still climb.
struct Room(f64);

impl Room {
    fn take(&mut self, lift: f64) -> f64 {
        let got = lift.min(self.0);
        self.0 -= got;
        got
    }
}

struct Scored {
    ranked: Ranked,
    at: f64,
    lane: Option<String>,
    context_artist: bool,
    sunk: bool,
    pace: Option<Pace>,
    tempo: Option<f64>,
}

/// `same_song` gives the key two versions of one song share.
pub fn order(
    candidates: Vec<Candidate>,
    signals: &Signals,
    same_song: impl Fn(&Song) -> String,
    rng: &mut impl Rng,
) -> Vec<Ranked> {
    let pattern = signals
        .context
        .as_ref()
        .is_some_and(|c| c.follow_pattern && !c.profile.genre_share.is_empty());
    let mut scored: Vec<Scored> = candidates
        .into_iter()
        .enumerate()
        .filter(|(_, c)| !c.heard)
        .map(|(i, c)| score(i, c, signals, pattern, rng))
        .collect();
    scored.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    scored
        .retain(|s| ids.insert(s.ranked.song.id.clone()) && keys.insert(same_song(&s.ranked.song)));
    let mut exempt =
        signals.context.as_ref().map(|c| c.profile.artist_set.clone()).unwrap_or_default();
    exempt.extend(name_key(signals.steered_to));
    let artist = |s: &Scored| name_key(s.ranked.song.primary());
    let mut scored = artist_spacing::cap_per_artist(scored, artist, &exempt);
    if !pattern && scored.iter().filter(|s| !s.sunk).count() >= 2 {
        scored.retain(|s| !s.sunk);
    }
    let shaped = match &signals.context {
        Some(c) if pattern => {
            let lane =
                |s: &Scored| s.lane.clone().or_else(|| c.inherited.get(&s.ranked.song.id).cloned());
            context_pattern::arrange(
                scored,
                &c.profile.genre_share,
                lane,
                |s| s.context_artist,
                artist,
            )
        }
        _ => {
            let spaced = artist_spacing::space(scored, artist, signals.tail_artists);
            let night = match signals.moment.map(Moment::pace) {
                Some(Pace::Fast) => false,
                Some(Pace::Calm) => true,
                None => signals.night,
            };
            let lead = Lead { artists: signals.tail_artists, tempo: signals.tail_tempo, night };
            let tempo =
                |s: &Scored| s.tempo.or_else(|| signals.artist_tempos.get(&artist(s)?).copied());
            if spaced.iter().filter(|s| tempo(s).is_some()).count() >= 2 {
                session_moment::arrange(spaced, tempo, artist, |s| s.sunk, lead)
            } else {
                let step = |s: &Scored| session_moment::pace_step(s.pace);
                let lead = Lead { tempo: None, ..lead };
                session_moment::arrange(spaced, step, artist, |s| s.sunk, lead)
            }
        }
    };
    shaped.into_iter().map(|s| s.ranked).collect()
}

fn score(index: usize, c: Candidate, s: &Signals, pattern: bool, rng: &mut impl Rng) -> Scored {
    let song = c.song;
    let names = song.artist_names();
    let primary = song.primary();
    let primary_key = name_key(primary);
    let album = song.album_title.as_deref();

    let mut lane = None;
    let mut context_artist = false;
    let mut steer = 0.0;
    if let Some(ctx) = &s.context {
        lane = genre_lane::lane_of_track(ctx.genres, primary, Some(&song.title), album)
            .map(|l| l.to_string());
        context_artist = song.by_any_of(&ctx.profile.artist_set);
        steer = context_profile::steer_term(ctx.profile, &names, lane.as_deref());
    }
    let off_genre = context_profile::blocks_exploration(steer, lane.as_deref());
    let soft = s.disliked.softened(Some(&song.id), &song.artists);
    let off = off_genre || c.off_faith;

    let taste = s.profile.map_or(0.0, |p| p.score_names(&names, Some(&song.title)));
    let co_rel = s.co_related.get(&song.id).copied().unwrap_or(0).min(3);
    let mut pull = tail_rerank::pull(taste, co_rel);
    if c.off_faith {
        pull = pull.min(0.0);
    }
    let known = s.profile.is_some_and(|p| is_known(&names, p));
    let learned = primary_key.as_ref().and_then(|k| s.outcomes.get(k)).copied().unwrap_or(0.0);
    let learned = if s.focus == Focus::Discover || off { learned.min(0.0) } else { learned };
    let votes = if off {
        0
    } else {
        s.related.iter().filter(|r| names.iter().any(|n| r.contains(&key(n)))).count()
    };
    let chain = if off { 0.0 } else { s.chain.ranks(&song.id, &names) };
    let lean = s.route.map_or(0.0, |r| r.lean(primary, Some(&song.title), album));
    let route = if off { 0.0 } else { lean.max(0.0) * route_taste::QUEUE_RANKS };

    // The lifts, in the order they spend the room that taste has left.
    let mut room = Room((PULL_CAP - pull).max(0.0));
    let lift = room.take(
        learned.max(0.0) * queue_outcomes::RANKS
            + votes.min(1) as f64 * CO_REL_WEIGHT
            + chain
            + route,
    );
    let at_this_hour = primary_key.as_ref().is_some_and(|k| s.hour_artists.contains(k));
    let blocked = off || soft;
    let mut extra = |wanted: f64| if blocked { 0.0 } else { room.take(wanted) };
    let hour = extra(if at_this_hour { crate::hour_taste::QUEUE_RANKS } else { 0.0 });
    let moment_fit = s.moment.map_or(0.0, |m| m.fit(c.pace, c.tempo));
    let moment = extra(moment_fit * session_moment::QUEUE_RANKS);
    let near = extra(s.map.map_or(0.0, |m| m.ranks(&song.id, primary)));

    let skipped = s.skips.penalty(&names);
    let derivative = !s.derivative_mood && is_derivative(&[Some(&song.title), album]);
    let x = features(&[
        (Feature::Taste, taste / 2.0),
        (Feature::CoRel, f64::from(co_rel) / 3.0),
        (Feature::Votes, votes as f64 / 2.0),
        (Feature::Chain, f64::from(u8::from(chain > 0.0))),
        (Feature::Route, lean / 2.0),
        (Feature::Hour, f64::from(u8::from(at_this_hour))),
        (Feature::Moment, moment_fit),
        (Feature::Outcome, learned),
        (Feature::Soft, f64::from(u8::from(soft))),
        (Feature::SkippedArtist, f64::from(u8::from(!pattern && skipped > 0.0))),
        (Feature::Known, f64::from(u8::from(known))),
        (Feature::Aura, f64::from(u8::from(c.aura))),
        (Feature::Version, f64::from(u8::from(derivative))),
        (Feature::Sequence, s.map.and_then(|m| m.similarity(&song.id, primary)).unwrap_or(0.0)),
    ]);
    // The model and Aura's own find are each measured against the room left by the lifts above.
    let guess = if s.model_on { s.model.ranks(&x) } else { 0.0 };
    let model = if blocked { guess.min(0.0) } else { guess.min(room.0) };
    let aura = if c.aura && !blocked && votes == 0 { CO_REL_WEIGHT.min(room.0) } else { 0.0 };

    // Out of a collection's pattern, YouTube's own order only weighs a quarter.
    let place = index as f64 * if pattern { 1.0 } else { YT_RANK_WEIGHT };
    let jitter = if s.profile.is_some() { rng.gen_range(0.0..1.0) } else { 0.0 };
    let demotions = if soft { SOFT_DEMOTION } else { 0.0 }
        + if c.sunk { SUNK } else { 0.0 }
        + if pattern { 0.0 } else { skipped }
        + if derivative { VERSION_DEMOTION } else { 0.0 }
        + if s.profile.is_some() { s.focus.term(known) } else { 0.0 }
        + (-lean).max(0.0) * route_taste::QUEUE_RANKS
        - learned.min(0.0) * queue_outcomes::RANKS;
    let at = place + jitter + steer + demotions
        - pull
        - lift
        - hour
        - moment
        - near
        - model
        - if pattern { 0.0 } else { aura };

    let reason = if chain > 0.0 && s.chain.songs.contains(&song.id) {
        Reason::ChainSong
    } else if let Some(a) = names.iter().find(|a| chain > 0.0 && s.chain.artists.contains(&key(a)))
    {
        Reason::ChainArtist(a.clone())
    } else if let (true, Some(a)) = (hour > 0.0, primary) {
        Reason::HourArtist(a.into())
    } else if let Some(a) = primary.filter(|a| !off && taste > 0.0 && is_liked(a, s.profile)) {
        Reason::LikedArtist(a.into())
    } else if s.focus == Focus::Discover && s.profile.is_some() && !known {
        Reason::Discover
    } else {
        Reason::Similar
    };
    let flags = [
        (Lift::Hour, hour > 0.0),
        (Lift::Chain, chain > 0.0 && lift > 0.0),
        (Lift::Route, route > 0.0 && lift > 0.0),
        (Lift::Outcome, learned > 0.0 && lift > 0.0),
        (Lift::Taste, pull > 0.0),
        (Lift::Genre, steer < 0.0),
    ]
    .iter()
    .filter(|(_, on)| *on)
    .fold(if c.aura { AURA_BIT } else { 0 }, |f, (l, _)| f | l.bit());

    Scored {
        ranked: Ranked { song, reason, flags, features: x },
        at,
        lane,
        context_artist,
        sunk: c.sunk,
        pace: c.pace,
        tempo: c.tempo,
    }
}

fn is_liked(artist: &str, profile: Option<&TasteProfile>) -> bool {
    let Some(p) = profile else { return false };
    artist_variants(artist).any(|a| p.artist_weight(a) >= LIKED_MIN_WEIGHT)
}

#[cfg(test)]
mod tests {
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    use super::*;
    use crate::affinity_engine::{build_profile, Inputs};
    use crate::types::{Artist, Clock, Play, DAY_MS};

    fn song(id: &str, singer: &str) -> Song {
        let artists = vec![Artist { id: Some(format!("UC{singer}")), name: singer.into() }];
        Song { id: id.into(), title: format!("Title {id}"), artists, ..Song::default() }
    }

    fn candidate(song: Song) -> Candidate {
        Candidate {
            song,
            aura: false,
            heard: false,
            sunk: false,
            off_faith: false,
            pace: None,
            tempo: None,
        }
    }

    /// A batch of ten singers, and the order `change` gives it.
    fn ids(change: impl FnOnce(&mut Vec<Candidate>, &mut Signals)) -> Vec<String> {
        let mut batch: Vec<_> =
            (0..10).map(|i| candidate(song(&i.to_string(), &format!("S{i}")))).collect();
        let (nobody, disliked, none) = (HashSet::new(), Disliked::default(), HashMap::new());
        let (outcomes, chain, model, skips) =
            (HashMap::new(), Learned::default(), Model::default(), SessionSkips::default());
        let mut signals = Signals {
            profile: None,
            disliked: &disliked,
            co_related: &none,
            outcomes: &outcomes,
            chain: &chain,
            route: None,
            hour_artists: &nobody,
            moment: None,
            related: [&nobody, &nobody],
            map: None,
            model: &model,
            model_on: false,
            skips: &skips,
            context: None,
            focus: Focus::Balanced,
            derivative_mood: false,
            night: false,
            tail_artists: &[],
            tail_tempo: None,
            artist_tempos: &HashMap::new(),
            steered_to: None,
        };
        change(&mut batch, &mut signals);
        let mut rng = StdRng::seed_from_u64(1);
        let ranked = order(batch, &signals, |s| s.title.clone(), &mut rng);
        ranked.into_iter().map(|r| r.song.id).collect()
    }

    #[test]
    fn keeps_the_given_order_when_nothing_is_known() {
        assert_eq!(ids(|_, _| {}), (0..10).map(|i| i.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn the_radio_of_a_singer_keeps_all_their_songs() {
        let of_one = |batch: &mut Vec<Candidate>| {
            batch.iter_mut().enumerate().for_each(|(i, c)| c.song = song(&i.to_string(), "Same"));
        };
        assert_eq!(ids(|batch, _| of_one(batch)).len(), 2);
        let all = ids(|batch, signals| {
            of_one(batch);
            signals.steered_to = Some("Same");
        });
        assert_eq!(all.len(), 10);
    }

    #[test]
    fn leaves_out_what_was_heard_and_a_third_song_of_one_singer() {
        let left = ids(|batch, _| {
            batch[0].heard = true;
            for i in [4, 5, 6] {
                batch[i].song = song(&i.to_string(), "Same");
            }
        });
        assert!(!left.contains(&"0".into()) && !left.contains(&"6".into()), "{left:?}");
        assert_eq!(left.len(), 8);
    }

    #[test]
    fn a_skipped_singer_karaoke_and_less_of_this_go_down() {
        let mut skips = SessionSkips::default();
        skips.record(Some("S0"));
        skips.record(Some("S0"));
        let disliked = Disliked { soft_songs: ["2".to_owned()].into(), ..Disliked::default() };
        // Leaked so they outlive the batch: this is a test.
        let (skips, disliked) = (Box::leak(Box::new(skips)), Box::leak(Box::new(disliked)));
        let left = ids(|batch, s| {
            batch[1].song.title = "Title (Karaoke)".into();
            s.skips = skips;
            s.disliked = disliked;
        });
        assert_eq!(left[7..], ["2", "0", "1"], "{left:?}");
    }

    #[test]
    fn a_favourite_singer_goes_first_and_discover_sends_them_back() {
        let clock = Clock { now_ms: 400 * DAY_MS, offset_ms: 0 };
        let liked = Song { liked: true, ..song("old", "S9") };
        let events: Vec<Play> = (1..20)
            .map(|d| Play { song: liked.clone(), at_ms: clock.now_ms - d * DAY_MS, play_ms: 1 })
            .collect();
        let profile = build_profile(Inputs { events: &events, ..Inputs::default() }, clock);
        let profile: &TasteProfile = Box::leak(Box::new(profile));
        assert_eq!(ids(|_, s| s.profile = Some(profile))[0], "9");
        let found = ids(|_, s| {
            s.profile = Some(profile);
            s.focus = Focus::Discover;
        });
        let familiar = ids(|_, s| {
            s.profile = Some(profile);
            s.focus = Focus::Familiar;
        });
        let place = |ids: &[String]| ids.iter().position(|i| i == "9");
        assert!(place(&found) > place(&familiar), "{found:?} {familiar:?}");
    }
}
