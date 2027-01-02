//! The DJ mix between songs, as on Aura for Android: the crossfade's two decks, with the old song
//! leaving on an effect, the bass handed over in the middle and, when both tempos are known, the two
//! beats together. Off, nothing here touches the sound.
//!
//! mpv hands over no samples, so each deck's part is a filter graph that follows the song's own
//! clock ([`graph`]); the volumes and the speeds are moved from the fade's thread ([`ramp`]).
//!
//! With a music video only the sound is mixed. Picture and sound of a deck run off one clock, so a
//! new song whose picture is seen keeps its own tempo instead of being put on the other's beat. The
//! old one may brake: its picture has made way by then.

mod beats;
mod ear;
mod facts;
mod graph;
mod live;
mod plan;
mod rhythm;
mod sections;
mod style;
mod tape;
mod tropical;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::f64::consts::FRAC_PI_2;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libmpv2::Mpv;

use crate::{apply_filters, start_crossfade, Decks, Error, PlayerEvent, Transition};
use graph::{Leaving, Sound};
use live::{Fx, Live};
use plan::{BeatMatch, Phase, Pulse, Side};
use style::{Ask, Flavor, Pair, Picker, Shape, Style};

pub use facts::{measure, Facts, Grid, Pro};
pub use style::{Genre, Kind};
pub use tape::Tape;

/// What the app knows of a song, for its mixes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Track {
    /// `None` until it is measured.
    pub facts: Option<Facts>,
    /// It is going to be, or is being, measured.
    pub measuring: bool,
    pub genre: Genre,
    pub kind: Kind,
    /// A show or a broadcast: it is always heard whole.
    pub talk: bool,
    /// How long it is, when that is known before it opens.
    pub secs: Option<f64>,
    /// As YouTube gives it, and only when nothing else levels the songs.
    pub loudness_db: Option<f64>,
    /// The gain, in dB, that brings it to one loudness with the others, when something does.
    pub leveled: Option<f64>,
}

/// The playing song, the next one and a few skipped ones.
const TRACKS_KEPT: usize = 8;
/// About how long every mix at the end of a song lasts, in seconds.
const MIX: f64 = 16.0;
/// The least a change by hand lasts, and with DJ Pro: as long as any other mix of it, or the new
/// song would come in almost at once.
const MIN_MANUAL_MIX: f64 = 10.0;
const MIN_MANUAL_PRO: f64 = 24.0;
/// The same between two songs that are together only for a moment.
const MIN_MANUAL_BRIEF: f64 = 13.0;
/// Where in one the songs change hands with DJ Pro, as in its longest mix.
const MANUAL_AT: f64 = 0.5;
/// A song asked for that is shorter than this, in seconds, or a session longer than it, starts at
/// its beginning.
const PRO_SONG: std::ops::RangeInclusive<f64> = 60.0..=1_200.0;
/// A mix is made ready this many seconds before it starts.
const LEAD: f64 = 3.0;
/// DJ Pro starts the new song far from its beginning, which has to be fetched first.
const PRO_LEAD: f64 = 8.0;
/// DJ Pro knows both songs before it mixes them: one still being measured is waited for until this
/// many seconds before the last moment for a whole mix: to get it ready, and to leave on a phrase.
const PRO_WAITS: f64 = 20.0;
/// At most how much a second the new song goes back to its own tempo.
const EASE: f64 = 0.02;
const STEP: Duration = Duration::from_millis(20);
/// The old song goes on for this long at most while the beat they will share is looked for.
const HEAR_MOST: f64 = 2.5;
/// And for this long when somebody waits for the change and the levels have told one already.
const HEAR_SOON: f64 = 1.5;
/// The time a change by hand gives itself to be ready for its beat.
const CUE_LEAD: f64 = 0.4;
/// And for this long while where the rhythm of a song nobody has measured begins is looked for.
const ENTRANCE_MOST: f64 = 4.0;
/// How long it takes to stop reading and say what it found.
const ENTRANCE_ENDS: Duration = Duration::from_millis(600);
/// The file of an effect stays at least this long: longer than any mix takes to be made ready.
const RESPONSE_KEPT: Duration = Duration::from_secs(60);
/// The beats are first compared this long into a mix, with the new song still hardly heard: how soon
/// a deck starts to sound depends on how busy the computer is.
const PHASE_CHECK: f64 = 0.3;
/// And again after this much of steady speed heard, as often as [`PHASE_CHECKS`].
const PHASE_AGAIN: f64 = 0.15;
const PHASE_CHECKS: usize = 4;
/// While the tempo of a mix goes from one song's to the other's.
const RIDE_CHECKS: usize = 8;
/// Where in a mix without DJ Pro the songs change hands, about.
const CHANGE_AT: f64 = 0.6;
/// One reading can be off by a hiccup: the middle one of these counts.
const PHASE_READINGS: usize = 5;
/// With less of the old song left than this share of the new one's fade, the volumes are those of a
/// crossfade: held back for the effect, the new one would leave a gap.
const MIN_OVERLAP: f64 = 0.8;
/// A loop roll and the beat it repeats, in beats.
const ROLL_BEATS: f64 = 3.5;

#[derive(Default, Clone)]
struct Part {
    graph: String,
    /// The graph of the mix that brought this song in, which does nothing any more. It stays on: mpv
    /// throws away what a filter holds when it takes it off, and every song jumped by 12 to 30 ms a
    /// moment after its mix. Off before the song goes back to where the graph acts: see [`strip`].
    done: String,
    /// The speed that puts the song on the other's beat; 0 is none.
    stretch: f64,
    /// Its graph brings the song in, instead of taking it out.
    comes: bool,
    braked: bool,
    /// Changes whenever the part does, so a thread knows its own.
    epoch: u64,
}

pub(crate) struct State {
    on: AtomicBool,
    /// DJ Pro, while it is on.
    pro: AtomicBool,
    /// A thread is getting a mix ready, or waiting for its moment.
    preparing: AtomicBool,
    tracks: Mutex<VecDeque<(String, Track)>>,
    /// What the idle deck was last given to preload.
    next: Mutex<String>,
    picker: Mutex<Picker>,
    /// Where DJ Pro lets in the song of the last change by hand. `None` for one that starts where it
    /// was asked to.
    entered: Mutex<Option<f64>>,
    /// Where the song being heard was let in, as bits of seconds: 0 unless a mix let it in on its way.
    came_in: AtomicU64,
    /// The effect picked for a preload whose mix was put off, by a seek back for one.
    reserved: Mutex<Option<(u64, Style, Flavor, bool)>>,
    parts: Mutex<[Part; 2]>,
    tape: Mutex<Option<Tape>>,
    started: Instant,
}

impl State {
    pub fn new() -> Self {
        let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let mut seed = clock.map_or(1, |d| d.as_nanos() as u64) | 1;
        Self {
            on: AtomicBool::new(false),
            pro: AtomicBool::new(false),
            preparing: AtomicBool::new(false),
            tracks: Mutex::default(),
            next: Mutex::default(),
            picker: Mutex::new(Picker::new(move || xorshift(&mut seed))),
            entered: Mutex::default(),
            came_in: AtomicU64::new(0),
            reserved: Mutex::default(),
            parts: Mutex::default(),
            tape: Mutex::default(),
            started: Instant::now(),
        }
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn set_next(&self, url: &str) {
        url.clone_into(&mut self.next.lock().unwrap());
    }

    /// The length of a song changed to by hand, if DJ Pro lets it in already under way.
    fn under_way(&self, track: &Track, start: Option<f64>) -> Option<f64> {
        let pro = self.is_on() && self.pro.load(Ordering::Relaxed);
        track.secs.filter(|secs| pro && !track.talk && start.is_none() && PRO_SONG.contains(secs))
    }

    /// How long the change by hand from one song to another lasts, for a crossfade of `fade`.
    pub fn manual_length(&self, from: &str, to: &str, start: Option<f64>, fade: f64) -> f64 {
        let next = self.track(to);
        let pro = self.under_way(&next, start).is_some();
        let brief = || {
            let from = self.track(from);
            let facts = |t: &Track| t.facts.unwrap_or_default();
            rhythm::brief((&facts(&from), from.kind), (&facts(&next), next.kind))
        };
        manual_length(fade, pro.then(brief))
    }

    /// Where a song changed to by hand starts, `fade` long: where it was asked to, or already under
    /// way with DJ Pro.
    pub fn enter(&self, url: &str, start: Option<f64>, fade: f64) -> Option<f64> {
        let track = self.track(url);
        let entered = self.under_way(&track, start).map(|secs| {
            let takeoff = track.facts.and_then(|f| f.pro).map(|p| p.takeoff_ms / 1000.0);
            takeoff
                .and_then(|at| manual_enter(at, secs, fade))
                .unwrap_or_else(|| plan::pro_enter(Some(secs)))
        });
        *self.entered.lock().unwrap() = entered;
        entered.or(start)
    }

    /// A mix lets a song in at `at`. A change by hand that said itself where to start does not count.
    pub fn let_in(&self, at: f64, by_hand: bool) {
        let mixed = self.is_on() && (!by_hand || self.entered.lock().unwrap().is_some());
        self.came_in.store(if mixed { at } else { 0.0 }.to_bits(), Ordering::Relaxed);
    }

    /// The song was sought, or another one starts at its beginning.
    pub fn forget_let_in(&self) {
        self.came_in.store(0, Ordering::Relaxed);
    }

    pub fn came_in(&self) -> f64 {
        f64::from_bits(self.came_in.load(Ordering::Relaxed))
    }

    fn track(&self, url: &str) -> Track {
        let tracks = self.tracks.lock().unwrap();
        tracks.iter().find(|(u, _)| u == url).map(|(_, t)| *t).unwrap_or_default()
    }

    /// The filter of a deck, as `af` takes it. Empty outside a mix.
    pub fn filter(&self, deck: usize) -> String {
        let part = &self.parts.lock().unwrap()[deck];
        // `done` keeps the name it had: by it mpv knows a filter it already runs, and leaves it be.
        let named =
            |name: &str, graph: &str| format!("@{name}:lavfi=graph=%{}%{graph}", graph.len());
        match (part.done.as_str(), part.graph.as_str()) {
            ("", "") => String::new(),
            ("", graph) | (graph, "") => named("dj", graph),
            (done, graph) => format!("{},{}", named("dj", done), named("dj2", graph)),
        }
    }

    /// 1 when the deck plays at its own tempo.
    pub fn stretch(&self, deck: usize) -> f64 {
        match self.parts.lock().unwrap()[deck].stretch {
            s if s > 0.0 => s,
            _ => 1.0,
        }
    }

    /// The user chose a tempo of their own: it wins over a beat match.
    pub fn forget_stretch(&self) {
        self.parts.lock().unwrap().iter_mut().for_each(|p| p.stretch = 0.0);
    }

    fn owns(&self, deck: usize, epoch: u64) -> bool {
        self.parts.lock().unwrap()[deck].epoch == epoch
    }
}

impl crate::Player {
    /// Mix songs as a DJ instead of fading them. It acts on every change that crossfades, so it
    /// needs [`crate::Player::set_crossfade`] on.
    pub fn set_dj(&self, on: bool) {
        if on {
            ear::wake();
        }
        self.decks.dj.on.store(on, Ordering::Relaxed);
    }

    /// With the mix on, the songs change as a live DJ changes them: the old one leaves when a phrase
    /// ends and the new one comes in already under way, around its second 30 when nothing better is
    /// known of it. Only what has no time for that is mixed as without it.
    pub fn set_dj_pro(&self, on: bool) {
        self.decks.dj.pro.store(on, Ordering::Relaxed);
    }

    /// Tell what is known of the song playing from `url`, exactly as it is handed to the player.
    /// Mixes look it up when they are made ready, so it can come late, or again.
    pub fn set_dj_track(&self, url: &str, track: Track) {
        let mut tracks = self.decks.dj.tracks.lock().unwrap();
        tracks.retain(|(u, _)| u != url);
        if tracks.len() >= TRACKS_KEPT {
            tracks.pop_front();
        }
        tracks.push_back((url.to_owned(), track));
    }

    /// The last mix since Aura was opened, to be listened to again.
    pub fn dj_tape(&self) -> Option<Tape> {
        self.decks.dj.tape.lock().unwrap().clone()
    }

    /// Bring back what the last [`PlayerEvent::DjMemory`] said, before the first mix.
    pub fn restore_dj_memory(&self, memory: &str) {
        self.decks.dj.picker.lock().unwrap().restore(memory);
    }
}

/// What a fade does besides the volumes. Times are in listening seconds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mix {
    /// The old song goes in this long, which can be less than the whole fade.
    fade_out: f64,
    trim_db: f64,
    /// How far down the old song goes before the songs change hands.
    drop_db: f64,
    brake: Option<f64>,
    /// `None` for the volumes of a crossfade.
    shape: Option<Shape>,
    /// With DJ Pro the graphs move the volumes, and only the room for both songs is left.
    live: Option<(Live, Style)>,
    beats: Option<BeatMatch>,
    /// Where in the new song its filters are done.
    settled: f64,
    /// The most its tempo moves in a second on the way back to its own.
    ease: f64,
    /// The most each deck can put out.
    peaks: [f64; 2],
    epochs: [u64; 2],
}

/// Called on every position tick of the deck being heard, with the next song loaded on the other.
/// Starts getting the mix ready when it is near.
pub(crate) fn tick(decks: &Arc<Decks>, deck: usize, path: &str, pos: f64, duration: f64) {
    let dj = &decks.dj;
    if dj.preparing.load(Ordering::Acquire) || !(duration.is_finite() && duration > 1.0) {
        return;
    }
    let speed = decks.speed();
    let next_url = dj.next.lock().unwrap().clone();
    let (out, next) = (dj.track(path), dj.track(&next_url));
    let Some(watched) = decks.deck_picture_seen(deck) else { return };
    let (a, b) = (Side { seen: watched, ..side(out) }, side(next));
    // The player's events come through here: busy effects are looked at on the next tick.
    let Ok(af) = decks.af.try_lock().map(|af| *af) else { return };
    let Some(seen) = decks.picture_seen(&next_url) else { return };
    let own_sound = speed == 1.0 && af.semitones == 0 && !af.reverb.enabled;
    let natural = own_sound && !seen && !out.talk && !next.talk;
    let due = |next_secs: Option<f64>| {
        let secs = next_secs.map(|s| s / speed);
        let fade = mix_length(decks.crossfade_secs(), duration / speed, secs, &a, &b) * speed;
        let pro = dj.pro.load(Ordering::Relaxed) && !out.talk && !next.talk;
        let plan = pro.then(|| plan::pro(pos, duration, next_secs, &a, &b, natural)).flatten();
        let unknown = out.measuring || next.measuring;
        let last = |plan: &plan::Plan| duration - plan.fade - PRO_WAITS * speed;
        if plan.as_ref().is_some_and(|plan| unknown && pos < last(plan)) {
            return None;
        }
        let plan = plan.unwrap_or_else(|| plan::natural(pos, duration, fade, &a, &b, natural));
        (pos >= plan.start - lead(&plan, natural) * speed).then_some(plan)
    };
    if due(None).is_none() {
        return;
    }
    // Only now is the next song asked how long it is: a short one is mixed later.
    let next_secs = decks.mpv(1 - deck).and_then(|m| m.get_property::<f64>("duration").ok());
    let Some(plan) = due(next_secs.filter(|d| d.is_finite() && *d > 0.0)) else { return };
    dj.preparing.store(true, Ordering::Release);
    let (worker, gen) = (decks.clone(), decks.preload_gen.load(Ordering::SeqCst));
    let spawned = std::thread::Builder::new().name("mpv-dj".into()).spawn(move || {
        let job =
            Job { gen, deck, plan, duration, speed, out, next, natural, both: natural && !watched };
        job.run(&worker);
        worker.dj.preparing.store(false, Ordering::Release);
    });
    if let Err(e) = spawned {
        // The next tick tries again.
        tracing::warn!(error = %e, "couldn't spawn the mix thread");
        dj.preparing.store(false, Ordering::Release);
    }
}

/// How long before a mix it is made ready, in seconds.
/// `natural`: its beats may be matched, and are looked for first when they are not known.
fn lead(plan: &plan::Plan, natural: bool) -> f64 {
    let hear = if natural && plan.beats.is_none() { HEAR_MOST } else { 0.0 };
    hear + if plan.pro.is_some() { PRO_LEAD } else { LEAD }
}

/// How long the mix out of a song of `duration` lasts, all in listening seconds: whole bars of the
/// song that comes (or of the leaving one, when that is not known), and the same for any two songs;
/// never much of a short song, nor of the next one (`next_secs`, when it is known), nor less than
/// the crossfade's `fade`.
fn mix_length(fade: f64, duration: f64, next_secs: Option<f64>, out: &Side, next: &Side) -> f64 {
    let most = (duration / 8.0).min(next_secs.map_or(MIX, |secs| secs / 4.0));
    if most < MIX {
        return fade.max(most);
    }
    let bpm = next.facts.intro.or(out.facts.ending).map(|g| g.bpm);
    let Some(bpm) = bpm.filter(|b| (60.0..=200.0).contains(b)) else { return fade.max(MIX) };
    let bar = 240.0 / bpm;
    fade.max((MIX / bar).round() * bar)
}

/// Where a song of `secs` that takes off at `takeoff` starts in a change by hand, or `None` when too
/// little of it would be left.
fn manual_enter(takeoff: f64, secs: f64, fade: f64) -> Option<f64> {
    let before = MANUAL_AT * fade;
    let takeoff = plan::later(takeoff, before, plan::LATER);
    (secs - takeoff >= plan::PRO_PLAY).then_some(takeoff - before)
}

/// The length of a change by hand, for a crossfade of `fade`: whoever asks waits for the new song.
/// `brief`: with DJ Pro, whether both songs are together only for a moment.
fn manual_length(fade: f64, brief: Option<bool>) -> f64 {
    fade.max(match brief {
        None => MIN_MANUAL_MIX,
        Some(false) => MIN_MANUAL_PRO,
        Some(true) => MIN_MANUAL_BRIEF,
    })
}

fn side(track: Track) -> Side {
    let facts = track.facts.unwrap_or_default();
    let bpm = |g: Option<Grid>| g.map(|g| g.bpm);
    let genre = track.genre.or_tempo(bpm(facts.ending), bpm(facts.intro));
    Side { genre, kind: track.kind, facts, seen: false }
}

/// One mix at the end of a song, from [`tick`] to its first moment.
struct Job {
    gen: u64,
    deck: usize,
    plan: plan::Plan,
    duration: f64,
    speed: f64,
    out: Track,
    next: Track,
    /// The speed of the new song may be moved, and that of both.
    natural: bool,
    both: bool,
}

impl Job {
    fn run(mut self, decks: &Arc<Decks>) {
        let Some(out) = decks.mpv(self.deck).cloned() else { return };
        let position = || position(&out);
        if self.natural && self.plan.beats.is_none() && !self.match_beats(decks) {
            return;
        }
        let start = self.plan.start.max(position().unwrap_or(0.0) + decks.buffered() * self.speed);
        let mix = self.prepare(decks, start);
        let lead = lead(&self.plan, self.natural) + HEAR_MOST;
        // A seek back puts the mix off, and anything that changes what comes next calls it off.
        let stands = || {
            decks.preload_gen.load(Ordering::SeqCst) == self.gen
                && decks.preloaded.load(Ordering::Acquire)
                && decks.active.load(Ordering::SeqCst) == self.deck
                && !decks.fading.load(Ordering::Acquire)
                && !decks.loop_file.load(Ordering::Relaxed)
        };
        let put_off =
            || stands() && position().is_some_and(|pos| (start - pos) / self.speed > lead + 1.0);
        let mut wait = None;
        while stands() {
            let Some(pos) = position() else { break };
            let left = (start - pos) / self.speed;
            if left > lead + 1.0 {
                break;
            }
            if left <= 0.0 {
                let left = (self.duration - pos).max(0.0) / self.speed;
                // Without its mix the next song keeps its soft start.
                let whole = || plan::lead_skip(&self.next.facts.unwrap_or_default());
                let transition = Transition {
                    fade: (self.plan.fade / self.speed).min(left),
                    advance: true,
                    rewind: if mix.is_some() { self.plan.incoming_start } else { whole() },
                    dj: mix,
                    seam: false,
                };
                start_crossfade(decks, self.deck, transition);
                return;
            }
            // Paused, the position stands still.
            let paused = wait == Some(pos.to_bits());
            wait = Some(pos.to_bits());
            let nap = if paused { 0.02 } else { left.min(0.05) };
            std::thread::sleep(Duration::from_secs_f64(nap.max(0.001)));
        }
        if let Some(mix) = mix {
            call_off(decks, &mix);
            // Whatever comes instead starts it at its beginning.
            if let Some(next) = decks.mpv(1 - self.deck).filter(|_| put_off()) {
                let _ = next.command("seek", &["0", "absolute+exact"]);
            }
        }
    }

    /// What was known did not tell how the beats meet: they are heard where the mix is, when there is
    /// time for it. False when the mix was called off meanwhile.
    fn match_beats(&mut self, decks: &Arc<Decks>) -> bool {
        let stands = || decks.preload_gen.load(Ordering::SeqCst) == self.gen;
        let enters = self.plan.incoming_start;
        let found = decks.mpv(self.deck).zip(decks.mpv(1 - self.deck)).and_then(|(out, next)| {
            let secs = next.get_property::<f64>("duration").ok()?;
            let facts = [self.out, self.next].map(|track| track.facts.unwrap_or_default());
            let start = self.plan.start;
            let known = [
                plan::pulse(&facts[0], self.duration, start),
                plan::pulse(&facts[1], secs, enters),
            ];
            let soon = || position(out).map(|pos| pos + decks.buffered());
            let [a, b] = if start - soon()? >= HEAR_MOST {
                hear(decks, self.deck, known, (start, enters), HEAR_MOST, stands)?
            } else {
                [known[0]?, known[1]?]
            };
            plan::meet(&self.plan, a, b, soon()?, self.both, halves(self.out, self.next))
        });
        if let Some(plan) = found {
            self.plan = plan;
        }
        stands()
    }

    fn prepare(&self, decks: &Arc<Decks>, start: f64) -> Option<Mix> {
        // One that starts late is no longer than what is left: both songs change hands together.
        let left = (self.duration - start).max(0.0);
        let fade = self.plan.fade.min(left);
        let setup = Setup {
            from: self.deck,
            start,
            incoming_start: self.plan.incoming_start,
            fade,
            fade_out: plan::outgoing_fade(fade, left),
            duration: self.duration,
            speed: self.speed,
            beats: self.plan.beats,
            pro: self.plan.pro,
            manual: false,
            gen: self.gen,
            came_db: None,
        };
        prepare(decks, self.out, self.next, setup)
    }
}

/// The beats of the old song and of the new one where they meet, the ones of `known` that are missing
/// heard there: near `at` in the old one, and from `enters` on in the new one. Blocks for a moment,
/// with what plays untouched, and for `better` seconds at most once the levels of both have told one.
/// `None` when one of them has none.
fn hear(
    decks: &Decks,
    from: usize,
    known: [Option<Pulse>; 2],
    (at, enters): (f64, f64),
    better: f64,
    stands: impl Fn() -> bool,
) -> Option<[Pulse; 2]> {
    let begins = [(at - facts::AROUND / 2.0).max(0.0), enters];
    let (tx, rx) = std::sync::mpsc::channel();
    let enough = Arc::new(AtomicBool::new(false));
    let mut found = known;
    let mut waiting = 0;
    for which in [0, 1].into_iter().filter(|which| known[*which].is_none()) {
        let deck = if which == 0 { from } else { 1 - from };
        let (path, headers) = source(decks.mpv(deck)?)?;
        static HEARD: AtomicU64 = AtomicU64::new(0);
        let n = HEARD.fetch_add(1, Ordering::Relaxed);
        let scratch =
            std::env::temp_dir().join(format!("aura-hear-{}-{n}.pcm", std::process::id()));
        let (tx, enough, start) = (tx.clone(), enough.clone(), begins[which]);
        let near = if which == 0 { at } else { enters + facts::AROUND / 4.0 };
        let heard = move || {
            let rough = |pulse| {
                let _ = tx.send((which, Some(pulse), false));
            };
            let pulse = facts::around(&path, &headers, &scratch, &enough, (start, near), rough);
            let _ = tx.send((which, pulse, true));
        };
        std::thread::Builder::new().name("mpv-dj-hear".into()).spawn(heard).ok()?;
        waiting += 1;
    }
    let began = Instant::now();
    let in_time = |found: &[Option<Pulse>; 2]| {
        let most = if found.iter().all(Option::is_some) { better } else { HEAR_MOST };
        began.elapsed().as_secs_f64() < most
    };
    while waiting > 0 && stands() && in_time(&found) {
        let Ok((which, pulse, sure)) = rx.recv_timeout(Duration::from_millis(50)) else { continue };
        let bpm = pulse.map(|p| 60.0 / p.beat);
        tracing::info!(
            which,
            ?bpm,
            one = pulse.is_some_and(|p| p.bar),
            sure,
            "listened for the beat"
        );
        found[which] = pulse;
        waiting -= usize::from(sure);
        if pulse.is_none() {
            break;
        }
    }
    enough.store(true, Ordering::Relaxed);
    Some([found[0]?, found[1]?])
}

/// Where a song asked for that nobody has measured is let in, from what its first minute and a half
/// says, the mix `fade` long, and how loud it is there. Its deck is moved there. Blocks for a moment, with what plays untouched.
fn entrance(decks: &Decks, from: usize, fade: f64, gen: u64) -> Option<(f64, Option<f64>)> {
    let (out, next) = (decks.mpv(from)?, decks.mpv(1 - from)?);
    let (path, headers) = source(next)?;
    if decks.dj.track(&path).facts.and_then(|f| f.pro).is_some() {
        return None;
    }
    let speed = decks.speed();
    let secs = next.get_property::<f64>("duration").ok()?;
    let duration = out.get_property::<f64>("duration").unwrap_or(f64::MAX);
    let left = || duration - position(out).unwrap_or(duration);
    let paused = || out.get_property::<bool>("pause").unwrap_or(false);
    if paused()
        || secs < facts::ENTRANCE_LEAST
        || left() < (fade + ENTRANCE_MOST + HEAR_MOST) * speed
    {
        return None;
    }
    let stands = || decks.preload_gen.load(Ordering::SeqCst) == gen;
    static LOOKED: AtomicU64 = AtomicU64::new(0);
    let n = LOOKED.fetch_add(1, Ordering::Relaxed);
    let scratch = std::env::temp_dir().join(format!("aura-enter-{}-{n}.pcm", std::process::id()));
    let (tx, rx) = std::sync::mpsc::channel();
    let enough = Arc::new(AtomicBool::new(false));
    let stop = enough.clone();
    let look = move || {
        let _ = tx.send(facts::entrance(&path, &headers, &scratch, &stop));
    };
    std::thread::Builder::new().name("mpv-dj-enter".into()).spawn(look).ok()?;
    let began = Instant::now();
    // The user may move along the old song meanwhile.
    let goes_on = || {
        stands()
            && !paused()
            && left() > (fade + HEAR_MOST) * speed
            && began.elapsed().as_secs_f64() < ENTRANCE_MOST
    };
    let mut found = Err(std::sync::mpsc::RecvTimeoutError::Timeout);
    while found == Err(std::sync::mpsc::RecvTimeoutError::Timeout) && goes_on() {
        found = rx.recv_timeout(Duration::from_millis(50));
    }
    enough.store(true, Ordering::Relaxed);
    if found.is_err() && stands() && !paused() {
        // A slow connection: what was read by now often says it as well.
        found = rx.recv_timeout(ENTRANCE_ENDS);
    }
    let found = found.ok().flatten();
    let at = found.and_then(|f| manual_enter(f.0, secs, fade)).filter(|_| stands());
    let waited = began.elapsed().as_secs_f64();
    tracing::info!(takeoff = ?found, ?at, waited, "looked for where the song begins");
    next.command("seek", &[&at?.to_string(), "absolute+exact"]).ok()?;
    // It is there before it is heard.
    let moving = || next.get_property::<bool>("seeking").unwrap_or(false);
    while moving() && goes_on() {
        std::thread::sleep(Duration::from_millis(20));
    }
    at.zip(found.map(|f| f.1))
}

/// The file a deck has open and how it is asked for.
fn source(mpv: &Mpv) -> Option<(String, HashMap<String, String>)> {
    let get = |name: &str| mpv.get_property::<String>(name).ok().filter(|v| !v.is_empty());
    let mut headers = HashMap::new();
    let mut last = None;
    for part in get("http-header-fields").unwrap_or_default().split(',') {
        // A comma can be part of a value.
        if let Some((name, value)) = part.split_once(": ") {
            headers.insert(name.to_owned(), value.to_owned());
            last = Some(name.to_owned());
        } else if let Some(value) = last.as_ref().and_then(|name| headers.get_mut(name)) {
            *value += &format!(",{part}");
        }
    }
    for (name, property) in [("User-Agent", "user-agent"), ("http-proxy", "http-proxy")] {
        headers.extend(get(property).map(|value| (name.to_owned(), value)));
    }
    Some((get("path")?, headers))
}

/// A change by hand, ready to mix.
pub(crate) struct Manual {
    pub mix: Option<Mix>,
    /// Where the new song starts.
    pub incoming_start: f64,
    /// On the beat of the old song: where in it, and every how long there is another chance.
    on: Option<(f64, f64)>,
    from: usize,
}

impl Manual {
    /// Stay until the beat, which is a moment away. `stands` says whether the change still does.
    pub fn wait(&self, decks: &Decks, stands: impl Fn() -> bool) {
        let Some(((at, every), out)) = self.on.zip(decks.mpv(self.from)) else { return };
        let Some(now) = position(out) else { return };
        let target = at + ((now - at) / every).ceil().max(0.0) * every;
        // Paused, the position stands still, and the change is made at once.
        let limit = Instant::now() + Duration::from_secs_f64((target - now + 0.2).clamp(0.0, 4.0));
        while stands() && Instant::now() < limit {
            let Some(left) = position(out).map(|pos| target - pos).filter(|l| *l > 0.0) else {
                return;
            };
            std::thread::sleep(Duration::from_secs_f64(left.clamp(0.001, 0.02)));
        }
    }
}

/// A mix that was made ready and does not come: nothing of it stays on the decks.
pub(crate) fn call_off(decks: &Decks, mix: &Mix) {
    (0..2).for_each(|deck| clear(decks, deck, Some(mix.epochs[deck])));
}

/// Both songs of a change by hand, ready to mix: the new one is open on the idle deck.
/// `gen`: that of the change, which another one raises.
pub(crate) fn manual(
    decks: &Arc<Decks>,
    from: usize,
    fade: f64,
    incoming_start: f64,
    gen: u64,
) -> Manual {
    let entered = *decks.dj.entered.lock().unwrap() == Some(incoming_start);
    let found = if entered { entrance(decks, from, fade, gen) } else { None };
    let (incoming_start, came_db) = found.unwrap_or((incoming_start, None));
    let plain = Manual { mix: None, incoming_start, on: None, from };
    manual_mix(decks, from, fade, incoming_start, entered, came_db, gen).unwrap_or(plain)
}

/// `entered`: DJ Pro lets the new song in where its rhythm already plays.
fn manual_mix(
    decks: &Arc<Decks>,
    from: usize,
    fade: f64,
    incoming_start: f64,
    entered: bool,
    came_db: Option<f64>,
    gen: u64,
) -> Option<Manual> {
    if decks.preload_gen.load(Ordering::SeqCst) != gen {
        return None;
    }
    let out = decks.mpv(from)?;
    let speed = decks.speed();
    let soon = || Some(position(out)? + decks.buffered() * speed);
    // Unknown on a radio station: it has no end to reach.
    let length = |deck: usize| {
        let secs = decks.mpv(deck)?.get_property::<f64>("duration").ok();
        secs.filter(|d| d.is_finite() && *d > 0.0)
    };
    let path = |deck: usize| decks.mpv(deck)?.get_property::<String>("path").ok();
    let duration = length(from).unwrap_or(f64::MAX);
    let fade = fade * speed;
    let next_path = path(1 - from)?;
    let (out, next) = (decks.dj.track(&path(from)?), decks.dj.track(&next_path));
    let own_sound = {
        let af = decks.af.lock().unwrap();
        speed == 1.0 && af.semitones == 0 && !af.reverb.enabled
    };
    // The picture of the new song keeps its own speed, as at the end of a song.
    let matched = own_sound && decks.picture_seen(&next_path) == Some(false);
    let songs = length(from).zip(length(1 - from)).filter(|_| matched && !out.talk && !next.talk);
    let beats = songs.and_then(|(secs, next_secs)| {
        let at = soon()? + CUE_LEAD;
        let (a, b) = (out.facts.unwrap_or_default(), next.facts.unwrap_or_default());
        let known = [plan::pulse(&a, secs, at), plan::pulse(&b, next_secs, incoming_start)];
        let still = decks.mpv(from)?.get_property::<bool>("pause").unwrap_or(false);
        // The old song goes on for a moment while they are looked for.
        if still || secs - at < fade + HEAR_MOST {
            return Some([known[0]?, known[1]?]);
        }
        let stands = || decks.preload_gen.load(Ordering::SeqCst) == gen;
        hear(decks, from, known, (at, incoming_start), HEAR_SOON, stands)
    });
    // The user is on to another song, which these decks are for now.
    if decks.preload_gen.load(Ordering::SeqCst) != gen {
        return None;
    }
    let both = decks.deck_picture_seen(from) == Some(false);
    let start = soon()?;
    let halves = halves(out, next);
    let cue = beats.and_then(|[a, b]| {
        plan::cue((a, start + CUE_LEAD), (b, incoming_start), both, entered.then_some(halves))
    });
    let start = start + cue.map_or(0.0, |_| CUE_LEAD);
    let incoming_start = cue.map_or(incoming_start, |c| c.incoming_start);
    let setup = Setup {
        from,
        start,
        incoming_start,
        fade,
        fade_out: plan::outgoing_fade(fade, duration - start),
        duration,
        speed,
        beats: cue.map(|c| c.beats),
        pro: entered.then(|| {
            let bars = fade / speed / plan::PRO_APART_BAR;
            Live { before: MANUAL_AT * bars, after: (1.0 - MANUAL_AT) * bars, ..Live::default() }
        }),
        manual: true,
        gen,
        came_db,
    };
    let mix = prepare(decks, out, next, setup)?;
    let on = cue.map(|c| (start, c.every));
    Some(Manual { mix: Some(mix), incoming_start, on, from })
}

/// What the player hears of a deck right now, in seconds of its song.
pub(crate) fn position(mpv: &Mpv) -> Option<f64> {
    let pos = mpv.get_property::<f64>("audio-pts").or_else(|_| mpv.get_property("time-pos"));
    pos.ok().filter(|p| p.is_finite())
}

/// One mix, in seconds of the songs.
struct Setup {
    from: usize,
    start: f64,
    incoming_start: f64,
    /// As the player hears it; `fade_out` as the old song, whose tempo DJ Pro may change.
    fade: f64,
    fade_out: f64,
    duration: f64,
    speed: f64,
    beats: Option<BeatMatch>,
    pro: Option<Live>,
    manual: bool,
    gen: u64,
    /// How loud the new song is where it comes in, when it was listened to just now.
    came_db: Option<f64>,
}

/// For the log the user shares: the beats of a mix, and how they meet or why they do not.
fn log_beats(
    s: &Setup,
    facts: [&Facts; 2],
    incoming: &Mpv,
    own_sound: bool,
    picture: Option<bool>,
) {
    let secs = incoming.get_property::<f64>("duration").unwrap_or(f64::MAX);
    let known =
        [plan::pulse(facts[0], s.duration, s.start), plan::pulse(facts[1], secs, s.incoming_start)];
    let bpm = |which: usize| known[which].map(|p| 60.0 / p.beat);
    let why = match (s.beats, known) {
        (Some(_), _) => "matched",
        _ if !own_sound => "own speed, pitch or reverb",
        _ if picture != Some(false) => "its picture is seen",
        (_, [None, _]) => "no beat in the old song",
        (_, [_, None]) => "no beat in the new song",
        _ => "too far apart, or no time",
    };
    let met = s.beats.map(|b| (60.0 / b.out_beat, 60.0 / b.in_beat, b.ratio, b.ride));
    let one = known.map(|p| p.is_some_and(|p| p.bar));
    tracing::info!(old = ?bpm(0), new = ?bpm(1), ?one, ?met, at = s.start, why, "dj beats meet");
}

fn halves(out: Track, next: Track) -> bool {
    let (a, b) = (side(out), side(next));
    rhythm::by_halves((&a.facts, a.kind), (&b.facts, b.kind))
}

/// Pick the effect and put it on both decks. `None` leaves a plain crossfade.
fn prepare(decks: &Arc<Decks>, out: Track, next: Track, s: Setup) -> Option<Mix> {
    let (from, to) = (s.from, 1 - s.from);
    let (out_sound, in_sound) = (sound(decks, from)?, sound(decks, to)?);
    let incoming = decks.mpv(to)?;
    // The fade is shortened for a short song when it starts: the filters have to know now.
    let half = incoming.get_property::<f64>("duration").ok().filter(|d| *d > 0.0).map(|d| d / 2.0);
    let fade = half.map_or(s.fade, |half| s.fade.min(half));
    let fade_out = s.fade_out.min(fade);

    let (a, b) = (side(out), side(next));
    let af = *decks.af.lock().unwrap();
    let own_sound = s.speed == 1.0 && af.semitones == 0 && !af.reverb.enabled;
    let roll = plan::roll(s.start, fade_out, s.duration, a.facts.ending.filter(|_| own_sound));
    // Only a song that was measured is known to have no beat.
    let has_beat = |track: Track, grid: Option<Grid>| track.facts.is_none() || grid.is_some();
    let ask = Ask {
        pair: match s.beats {
            Some(_) => Pair::Matched,
            None if has_beat(out, a.facts.ending) && has_beat(next, b.facts.intro) => Pair::Clash,
            None => Pair::Unknown,
        },
        pro: decks.dj.pro.load(Ordering::Relaxed),
        hard_ending: a.facts.hard_ending && s.duration - s.start <= fade + 1.0,
        manual: s.manual,
        now_ms: decks.dj.started.elapsed().as_millis() as u64,
        roll_fits: roll.is_some() && !s.manual,
        // Its speed has to be moved before what is heard.
        brake_fits: own_sound && style::BRAKE_AT * fade_out >= decks.buffered(),
        stereo: out_sound.channels == 2,
        bpm: a.facts.ending.or(a.facts.intro).map(|g| g.bpm),
        fade: fade_out / s.speed,
        whole: fade_out >= MIN_OVERLAP * fade,
    };
    let (style, flavor, turn) = pick(decks, s.gen, ask);
    let gentle = [a.genre, b.genre].iter().any(|g| matches!(g, Genre::Soft | Genre::Unknown));
    // Two rhythms that do not go together are joined by an echo.
    let brief = rhythm::brief((&a.facts, a.kind), (&b.facts, b.kind));
    let one_drum = !brief && rhythm::one_drum((&a.facts, a.kind), (&b.facts, b.kind));
    // By hand, as it was decided when the mix was given its length, whatever was learnt since.
    let brief = match s.pro {
        Some(_) if s.manual => s.fade < MIN_MANUAL_PRO && !one_drum,
        _ => brief,
    };
    let (fx, _) = Fx::of_turn(turn);
    let fx = if brief { fx.in_brief() } else { fx };
    let pro = s.pro.map(|live| Live { fx, gentle, echoes: brief, ..live }.with_room(fade));
    let echo_secs = flavor.echo_secs(ask.bpm);
    let rings = match pro {
        Some(p) if p.fx.by_style() => style == Style::Space,
        Some(p) => p.fx == Fx::Classic && style.rings(),
        None => style.rings(),
    };
    let response = rings.then(|| {
        let wav = match pro {
            Some(p) if p.fx.by_style() => graph::live_hall(out_sound.rate),
            _ => graph::response(out_sound.rate, &flavor, style, echo_secs),
        };
        let path = keep_response(decks, &wav)?;
        Ok::<_, Error>((path, crate::afir_normalization(decks)?))
    });
    let response = match response.transpose() {
        Ok(response) => response,
        Err(e) => {
            tracing::warn!(error = %e, "the mix goes without its effect");
            None
        }
    };
    let repeats = pro.filter(Live::rings).map(|p| {
        // Three quarters of a beat of the old song; its bars are made up when nothing else is known.
        let beat = s.beats.map(|b| b.out_beat).or(ask.bpm.map(|bpm| 60.0 / bpm));
        let beat = beat.map_or(fade_out / p.bars() / 4.0, |beat| {
            if 60.0 / beat > sections::FASTEST {
                2.0 * beat
            } else {
                beat
            }
        });
        let path = keep_response(decks, &graph::live_echo(out_sound.rate, 0.75 * beat))?;
        Ok::<_, Error>((path, crate::afir_normalization(decks)?))
    });
    let repeats = repeats.and_then(|made| {
        made.inspect_err(|e| tracing::warn!(error = %e, "the mix goes without its echo")).ok()
    });
    let brake = (style == Style::TapeStop).then(|| flavor.brake_secs(ask.fade));
    let fx_end = match (brake, roll) {
        (Some(secs), _) => style::BRAKE_AT * ask.fade + secs,
        (None, Some((at, beat))) => at - s.start + ROLL_BEATS * beat,
        _ => 0.0,
    };
    let shape = (fade_out >= MIN_OVERLAP * fade).then(|| style.shape(ask.fade, fx_end)).flatten();
    // Not found is not the same as not there: two drum kits are never heard over each other.
    let apart = ask.pair != Pair::Matched;
    let brake_end = fx_end / ask.fade;
    // One that is fading away by itself as the mix starts leaves room for the new one sooner.
    let left = s.duration - s.start - 0.1 * fade_out;
    let fades = !s.manual && a.facts.fade_out_ms.is_some_and(|ms| ms / 1000.0 >= left);
    let latest = if fades { style::FADED } else { 1.0 };
    let gone = style::drums_gone(style, brake_end).min(latest);
    let voice = style::voice_gone(style, brake_end).min(latest);
    let shape = shape.map(|shape| if apart { shape.apart(gone) } else { shape }.one_voice(voice));
    let leaving = Leaving {
        style,
        start: s.start,
        fade: fade_out,
        roll,
        shape,
        spin: style::backspin_secs(ask.fade) * s.speed,
        beat: ask.bpm.map(|bpm| 60.0 / bpm),
        gentle,
        beat_at: a.facts.ending.map(|g| s.duration - g.beat_ms / 1000.0),
        response: response.as_ref().map(|(path, option)| (path.as_path(), *option)),
    };
    let ratio = s.beats.map_or(1.0, |b| b.ratio);
    // Its clock runs at the stretched speed too.
    let in_fade = fade * ratio;
    // Never the drums of both, even on one beat: whoever asked for DJ Pro chose it so by ear. Nor
    // those of none.
    let live = pro.map(|live| Live { apart: !live.bare, ..live });
    let (out_graph, in_graph) = match live {
        Some(live) => {
            let hall = leaving.response;
            let echo = repeats.as_ref().map(|(path, option)| (path.as_path(), *option));
            let (out, new) = ((s.start, fade_out), (s.incoming_start, in_fade));
            (
                graph::live(&out_sound, &live, style, true, out, hall, echo),
                graph::live(&in_sound, &live, style, false, new, hall, None),
            )
        }
        None => (
            graph::outgoing(&out_sound, leaving),
            graph::incoming(&in_sound, s.incoming_start, in_fade, style, shape, apart),
        ),
    };
    if decks.preload_gen.load(Ordering::SeqCst) != s.gen {
        return None;
    }
    let set = put(decks, from, out_graph, 1.0, false).and_then(|out_epoch| {
        let epoch =
            put(decks, to, in_graph, ratio, true).inspect_err(|_| clear(decks, from, None))?;
        Ok(if from == 0 { [out_epoch, epoch] } else { [epoch, out_epoch] })
    });
    let epochs = match set {
        Ok(epochs) => epochs,
        Err(e) => {
            tracing::warn!(error = %e, style = style.name(), "mpv refused the mix, fading instead");
            return None;
        }
    };
    // Drops what the deck had already decoded without the filters. `start_crossfade` does it again
    // on Linux, where the deck changes output.
    if let Err(e) = incoming.command("seek", &[&s.incoming_start.to_string(), "absolute+exact"]) {
        tracing::warn!(error = %e, "the next song would not go to its start");
    }
    // As they are where they meet, when that was measured, and not all of each song long.
    let (a_db, b_db) = (
        out.facts.and_then(|f| f.pro?.left_db),
        next.facts.and_then(|f| f.pro?.came_db).or(s.came_db),
    );
    let (a_db, b_db) = match live.filter(|_| out.leveled.is_none() && next.leveled.is_none()) {
        Some(_) if a_db.is_some() && b_db.is_some() => (a_db, b_db),
        _ => (out.loudness_db, next.loudness_db),
    };
    let trim_db = plan::trim_db(a_db, b_db);
    let drop_db = live.map_or(0.0, |_| plan::drop_db(a_db, b_db));
    log_beats(&s, [&a.facts, &b.facts], incoming, own_sound, decks.deck_picture_seen(to));
    tracing::info!(
        style = style.name(),
        fx = ?live.map(|live| live.fx),
        from = ?a.genre,
        to = ?b.genre,
        pair = ?ask.pair,
        manual = s.manual,
        fade,
        trim_db,
        drop_db,
        stretch = ratio,
        skipped = s.incoming_start,
        "dj mix"
    );
    // A deck that was only made ready has still the gain of the song before.
    let gain = |deck: usize| next.leveled.filter(|_| deck == to).or(af.gain[deck]);
    let peak = |deck: usize| 10f64.powf(gain(deck).unwrap_or(0.0).min(0.0) / 20.0);
    Some(Mix {
        fade_out: fade_out / s.speed,
        trim_db,
        drop_db,
        brake,
        shape,
        live: live.map(|live| (live, style)),
        beats: s.beats,
        settled: s.incoming_start + in_fade + graph::BLEND_HIGH + 0.2,
        ease: s.pro.map_or(EASE, |live| {
            let secs = plan::PRO_EASE * fade / live.bars();
            ((ratio - 1.0).abs() / secs).clamp(0.001, EASE)
        }),
        peaks: [peak(0), peak(1)],
        epochs,
    })
}

/// The effect for a mix; the same one when that mix was already made ready once. With whose turn it
/// is among those of DJ Pro. What was chosen for one DJ is not for the other.
fn pick(decks: &Decks, gen: u64, ask: Ask) -> (Style, Flavor, i64) {
    let mut reserved = decks.dj.reserved.lock().unwrap();
    if let Some((_, style, flavor, _)) =
        reserved.filter(|r| r.0 == gen && r.3 == ask.pro && !ask.manual)
    {
        let fits = match style {
            Style::LoopRoll => ask.roll_fits,
            _ => true,
        };
        if fits {
            return (style, flavor, decks.dj.picker.lock().unwrap().turn());
        }
    }
    let mut picker = decks.dj.picker.lock().unwrap();
    let (style, flavor) = picker.next(ask);
    *reserved = Some((gen, style, flavor, ask.pro));
    let _ = decks.tx.send(PlayerEvent::DjMemory(picker.encode()));
    (style, flavor, picker.turn())
}

/// The echo or the room of this mix, in a file: ffmpeg takes it from nowhere else.
fn keep_response(decks: &Decks, wav: &[u8]) -> Result<PathBuf, Error> {
    let error = |e: std::io::Error| Error::Reverb(e.to_string());
    let dir = std::path::Path::new(&decks.cache_dir).join("effects");
    std::fs::create_dir_all(&dir).map_err(error)?;
    // Those of past mixes. A recent one can be about to be opened by a mix made ready at the same
    // time, which mpv would refuse without it: it goes the next time.
    for old in std::fs::read_dir(&dir).map_err(error)?.flatten() {
        let written = old.metadata().and_then(|m| m.modified()).ok();
        let past = written.and_then(|t| t.elapsed().ok()).is_some_and(|age| age > RESPONSE_KEPT);
        let name = old.file_name().to_string_lossy().into_owned();
        // The last mix can still be asked for.
        let kept = || decks.dj.tape.lock().unwrap().as_ref().is_some_and(|t| t.uses(&name));
        if past && name.starts_with("dj-") && !kept() {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let name = format!("dj-{}.wav", decks.dj.started.elapsed().as_nanos());
    let path = dir.join(name);
    std::fs::write(&path, wav).map_err(error)?;
    Ok(path)
}

/// What a deck is decoding. A file just opened takes a moment to say.
fn sound(decks: &Decks, deck: usize) -> Option<Sound> {
    let mpv = decks.mpv(deck)?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        let rate = mpv.get_property::<i64>("audio-params/samplerate");
        let channels = mpv.get_property::<i64>("audio-params/channel-count");
        let format = mpv.get_property::<String>("audio-params/format");
        if let (Ok(rate), Ok(channels), Ok(format)) = (rate, channels, format) {
            let sound = Sound::new(rate, channels, &format);
            if sound.is_none() {
                tracing::info!(rate, channels, format, "no mix for this format");
            }
            return sound;
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Give a deck its part of a mix. Answers the epoch that [`clear`] and the fade know it by.
fn put(decks: &Decks, deck: usize, graph: String, stretch: f64, comes: bool) -> Result<u64, Error> {
    let af = decks.af.lock().unwrap();
    let epoch = {
        let part = &mut decks.dj.parts.lock().unwrap()[deck];
        let epoch = part.epoch + 1;
        *part = Part {
            graph,
            stretch,
            comes,
            braked: false,
            epoch,
            done: std::mem::take(&mut part.done),
        };
        epoch
    };
    let applied = apply_filters(decks, deck, &af);
    if applied.is_err() {
        let part = &mut decks.dj.parts.lock().unwrap()[deck];
        *part = Part { epoch: epoch + 1, done: std::mem::take(&mut part.done), ..Part::default() };
        let _ = apply_filters(decks, deck, &af);
    }
    applied.map(|()| epoch)
}

/// Take a mix off a deck: its sound and its speed are the song's own again. With `epoch`, only the
/// one it names. Nothing to do on a deck without one.
pub(crate) fn clear(decks: &Decks, deck: usize, epoch: Option<u64>) {
    let af = decks.af.lock().unwrap();
    let braked = {
        let part = &mut decks.dj.parts.lock().unwrap()[deck];
        if part.graph.is_empty() || epoch.is_some_and(|e| e != part.epoch) {
            return;
        }
        let braked = part.braked;
        let done = std::mem::take(&mut part.done);
        *part = Part { epoch: part.epoch + 1, done, ..Part::default() };
        braked
    };
    if let Some(mpv) = decks.mpv(deck).filter(|_| braked) {
        let _ = mpv.set_property("audio-pitch-correction", true);
    }
    if let Err(e) = apply_filters(decks, deck, &af) {
        tracing::warn!(deck, error = %e, "the filters of a mix would not come off");
    }
}

/// The mix `epoch` is over on this deck, and nothing in its graph moves again: it is left on. Not
/// with repeat-one, which brings the song back to where it does, nor without crossfade, when the
/// next song starts on this same deck.
fn keep(decks: &Decks, deck: usize, epoch: u64) {
    let af = decks.af.lock().unwrap();
    let again =
        decks.loop_file.load(Ordering::Relaxed) || decks.crossfade_ms.load(Ordering::Relaxed) == 0;
    if again {
        drop(af);
        return clear(decks, deck, Some(epoch));
    }
    let part = &mut decks.dj.parts.lock().unwrap()[deck];
    if part.epoch == epoch && part.done.is_empty() {
        let done = std::mem::take(&mut part.graph);
        *part = Part { epoch: epoch + 1, done, ..Part::default() };
    }
}

/// Take off the graph [`keep`] left on a deck, before its song starts over, jumps or gives way to
/// another: it would act again on their first seconds.
pub(crate) fn strip(decks: &Decks, deck: usize) {
    let af = decks.af.lock().unwrap();
    if std::mem::take(&mut decks.dj.parts.lock().unwrap()[deck].done).is_empty() {
        return;
    }
    if let Err(e) = apply_filters(decks, deck, &af) {
        tracing::warn!(deck, error = %e, "the filters of a past mix would not come off");
    }
}

/// The song of this deck jumps, or goes away: nothing of the mix that brought it in may act again.
/// What is ready to take it out stays.
pub(crate) fn forget_entry(decks: &Decks, deck: usize) {
    let comes = decks.dj.parts.lock().unwrap()[deck].comes;
    if comes {
        clear(decks, deck, None);
    }
    strip(decks, deck);
}

/// Play the new song at `stretch` times its tempo, unless the user has set one since.
fn set_stretch(decks: &Decks, deck: usize, epoch: u64, stretch: f64) -> bool {
    let af = decks.af.lock().unwrap();
    {
        let part = &mut decks.dj.parts.lock().unwrap()[deck];
        if part.epoch != epoch || part.stretch == 0.0 {
            return false;
        }
        part.stretch = stretch;
    }
    let mpv = decks.mpv(deck);
    mpv.is_some_and(|m| m.set_property("speed", af.speed * stretch).is_ok())
}

/// The beat match of a running mix: checked a few times, then undone when the old song is gone.
struct Tempo {
    deck: usize,
    epoch: u64,
    /// Of the old song, and how fast it goes.
    out_epoch: u64,
    speed: f64,
    /// Where in the mix the songs change hands.
    change: f64,
    /// How much a correction adds to the speed of the new song.
    ratio: f64,
    beats: Option<BeatMatch>,
    checks: usize,
    /// When the next comparison starts, in seconds of the mix.
    next: f64,
    readings: Vec<f64>,
    /// The end of a correction.
    nudged: Option<f64>,
    eased: Option<Instant>,
    ease: f64,
}

impl Tempo {
    fn new(deck: usize, mix: &Mix) -> Self {
        Self {
            deck,
            epoch: mix.epochs[deck],
            out_epoch: mix.epochs[1 - deck],
            speed: 1.0,
            change: mix.live.map_or(CHANGE_AT, |(live, _)| live.before / live.bars()),
            ratio: mix.beats.map_or(1.0, |b| b.ratio),
            beats: mix.beats,
            checks: 0,
            next: PHASE_CHECK,
            readings: Vec::new(),
            nudged: None,
            eased: None,
            ease: mix.ease,
        }
    }

    /// The new song at `ratio` times the speed of the old one.
    fn set(&mut self, decks: &Decks, ratio: f64) {
        self.ratio = ratio;
        let speed = ratio * self.speed;
        let speed = if (speed - 1.0).abs() < 1e-6 { 1.0 } else { speed };
        if !set_stretch(decks, self.deck, self.epoch, speed) {
            self.beats = None;
        }
    }

    /// Each at its own speed from now on.
    fn let_go(&mut self, decks: &Decks) {
        if self.speed != 1.0 {
            self.speed = 1.0;
            set_stretch(decks, 1 - self.deck, self.out_epoch, 1.0);
        }
        self.set(decks, 1.0);
        self.beats = None;
    }

    /// A picture came into view after all: it goes at its own speed.
    fn spare_picture(&mut self, decks: &Decks) {
        let Some(beats) = self.beats else { return };
        let seen = |deck| decks.deck_picture_seen(deck) == Some(true);
        if seen(self.deck) || beats.ride && seen(1 - self.deck) {
            self.let_go(decks);
        }
    }

    /// As a DJ does: the tempo of the mix goes from that of the old song to that of the new one.
    fn ride(&mut self, decks: &Decks, share: f64) {
        let Some(beats) = self.beats else { return };
        let speed = beats.speed(share, self.change);
        if speed == self.speed {
            return;
        }
        if set_stretch(decks, 1 - self.deck, self.out_epoch, speed) {
            self.speed = speed;
            self.set(decks, self.ratio);
        } else {
            // The user has just set a tempo.
            (self.speed, self.beats) = (1.0, None);
        }
    }

    fn step(&mut self, decks: &Decks, elapsed: f64, out: &Mpv, incoming: &Mpv) {
        self.spare_picture(decks);
        let Some(beats) = self.beats else { return };
        let checks = if beats.ride { RIDE_CHECKS } else { PHASE_CHECKS };
        if self.nudged.is_some_and(|end| elapsed >= end) {
            self.nudged = None;
            self.next = elapsed + decks.buffered() + PHASE_AGAIN;
            self.set(decks, beats.ratio);
        }
        if self.nudged.is_some() || self.checks >= checks || elapsed < self.next {
            return;
        }
        // The old song read on both sides of the new one: apart, something came in between.
        let (Some(a), Some(b), Some(c)) = (position(out), position(incoming), position(out)) else {
            return;
        };
        if (c - a).abs() > 0.004 {
            return;
        }
        self.readings.push(beats.error((a + c) / 2.0, b));
        if self.readings.len() < PHASE_READINGS {
            return;
        }
        self.readings.sort_by(f64::total_cmp);
        let error = self.readings[PHASE_READINGS / 2];
        self.readings.clear();
        let quiet = self.checks == 0;
        self.checks += 1;
        self.next = elapsed + decks.buffered() + PHASE_AGAIN;
        let phase = beats.correct(error, quiet);
        tracing::info!(error_ms = error * 1000.0, ?phase, "dj beats");
        match phase {
            Phase::Together => {}
            Phase::Nudge(speed, secs) => {
                self.set(decks, speed);
                self.nudged = Some(elapsed + secs);
            }
            Phase::Apart => self.let_go(decks),
        }
    }

    /// One step a second back to the song's own tempo. True once there.
    fn ease(&mut self, decks: &Decks) -> bool {
        self.spare_picture(decks);
        if self.beats.is_none() {
            return true;
        }
        if self.eased.is_some_and(|last| last.elapsed() < Duration::from_secs(1)) {
            return false;
        }
        self.nudged = None;
        self.eased = Some(Instant::now());
        let speed = plan::ease(decks.dj.stretch(self.deck), self.ease);
        // The old song is not heard any more.
        self.speed = 1.0;
        self.set(decks, speed);
        if speed == 1.0 {
            self.beats = None;
        }
        self.beats.is_none()
    }
}

/// Move both volumes, and the speeds, until the mix is over. True when it was cut short.
pub(crate) fn ramp(decks: &Decks, from: usize, fade: f64, mix: &Mix, gen: u64) -> bool {
    let (Some(out), Some(incoming)) = (decks.mpv(from), decks.mpv(1 - from)) else { return true };
    let started = Instant::now();
    let speed = decks.speed();
    let mut tempo = Tempo::new(1 - from, mix);
    *decks.dj.tape.lock().unwrap() = Tape::new(out, incoming);
    // Told by the old song, whose bars the mix follows, however fast it goes.
    let (mut elapsed, mut last) = (0.0, 0.0);
    loop {
        std::thread::sleep(STEP);
        if decks.fade_gen.load(Ordering::SeqCst) != gen {
            return true;
        }
        let now = started.elapsed().as_secs_f64();
        elapsed += (now - last) * tempo.speed;
        last = now;
        let gone = (elapsed / mix.fade_out.min(fade).max(0.001)).min(1.0);
        let come = (elapsed / fade.max(0.001)).min(1.0);
        let (mut old, new) = match (mix.live, mix.shape) {
            (Some(_), _) => (f64::from(u8::from(gone < 1.0)), 1.0),
            (_, Some(shape)) => (shape.old_gain(gone), shape.new_gain(come)),
            _ => (landing((gone * FRAC_PI_2).cos().max(0.0), gone), (come * FRAC_PI_2).sin()),
        };
        let new = new * trim(mix.trim_db, come);
        if let Some((live, _)) = mix.live {
            old *= 10f64.powf(mix.drop_db * live.dropped(gone) / 20.0);
        }
        if let Some(secs) = mix.brake {
            old *= brake(decks, from, out, speed, elapsed - style::BRAKE_AT * mix.fade_out, secs);
        }
        // The system adds both decks up: together they never go past full scale.
        let (most_old, most_new) = (old * mix.peaks[from], new * mix.peaks[1 - from]);
        let sum = match (mix.live, mix.shape) {
            (Some((live, style)), _) => live.sum(style, come, (most_old, most_new)),
            (_, Some(shape)) => shape.sum(most_old, gone, most_new, come),
            _ => most_old + most_new,
        };
        let room = if sum > 1.0 { 1.0 / sum } else { 1.0 };
        let level = mix.shape.filter(|_| mix.live.is_none()).map_or(1.0, |s| s.level(gone));
        let _ = out.set_property("volume", decks.level(old * room * level));
        let _ = incoming.set_property("volume", decks.level(new * room));
        // A song that is being braked has no beat to follow.
        let braking = mix.brake.is_some() && elapsed >= style::BRAKE_AT * mix.fade_out;
        if let Some(tape) = decks.dj.tape.lock().unwrap().as_mut() {
            tape.heard((out, incoming), (old * room * level, new * room), braking);
        }
        if old < 0.1 || braking {
            tempo.ease(decks);
        } else {
            if mix.brake.is_none() {
                tempo.ride(decks, come);
            }
            tempo.step(decks, now, out, incoming);
        }
        if come >= 1.0 && gone >= 1.0 {
            return false;
        }
    }
}

/// After a mix that ran whole: the new song goes back to its own tempo, and its filters are left
/// alone once it is past where they do anything.
pub(crate) fn settle(decks: &Decks, from: usize, mix: &Mix) {
    let deck = 1 - from;
    let epoch = mix.epochs[deck];
    let Some(mpv) = decks.mpv(deck) else { return };
    let mut tempo = Tempo::new(deck, mix);
    tempo.beats = tempo.beats.filter(|_| decks.dj.stretch(deck) != 1.0);
    while decks.dj.owns(deck, epoch) {
        let eased = tempo.ease(decks);
        if eased {
            match position(mpv) {
                Some(pos) if pos > mix.settled => return keep(decks, deck, epoch),
                Some(_) => {}
                None => return clear(decks, deck, Some(epoch)),
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The old song slowed to a stop, `at` seconds into the brake. Answers its level: the last moments
/// of a stopping record go quiet.
fn brake(decks: &Decks, deck: usize, out: &Mpv, speed: f64, at: f64, secs: f64) -> f64 {
    // The speed is of what is decoded, heard a moment later.
    let ahead = (at + decks.buffered()) / secs;
    if ahead > 0.0 {
        let braked = {
            let part = &mut decks.dj.parts.lock().unwrap()[deck];
            std::mem::replace(&mut part.braked, true)
        };
        if !braked {
            let _ = out.set_property("audio-pitch-correction", false);
        }
        let _ = out.set_property("speed", (speed * (1.0 - ahead)).max(0.02));
    }
    ((1.0 - at / secs) / 0.15).clamp(0.0, 1.0)
}

/// The end of a fade-out, eased so it reaches silence instead of stopping at it.
fn landing(gain: f64, progress: f64) -> f64 {
    let ease = smooth((progress - 0.6) / 0.4);
    gain * (1.0 - ease + ease * gain)
}

/// A louder song comes in turned down and is let go to its own level.
fn trim(db: f64, progress: f64) -> f64 {
    10f64.powf(db * (1.0 - smooth((progress - 0.5) / 0.5)) / 20.0)
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// From 0 to 1, without the 1. `seed` is never 0.
fn xorshift(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}
