//! The song playing changes for its other version (the music video, or the song without it) with no
//! gap and nothing heard twice. The other version opens on the idle deck, silent, while this one
//! goes on; there it is brought to the very moment being heard, and the decks change over in a
//! blink. Neither the crossfade nor the DJ mix has a say in it.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libmpv2::Mpv;

use crate::dj::position;
use crate::{Decks, Error, Player};

/// From a moment of the version playing to the same one of the version coming in, in seconds.
pub(crate) type Map = Arc<dyn Fn(f64) -> f64 + Send + Sync>;

/// How long the change takes, and how often its volumes move.
const FADE: f64 = 0.15;
pub(crate) const STEP: Duration = Duration::from_millis(10);
/// The new version waits this far ahead for the old one to get there. Longer each time the network
/// did not make it.
const LEADS: [f64; 3] = [0.4, 1.0, 2.5];
/// Closer than this, two copies of a sound are heard as one.
const TOGETHER: f64 = 0.012;
/// Nobody hears the new version yet, so it can hurry this much to catch up.
const HURRY: f64 = 0.25;
const TRIES: usize = 3;
/// Pausing and seeking start it over, so this is more than [`LEADS`].
const ATTEMPTS: usize = 8;
/// How long to wait for somebody to look at the video, and then for its first frame. The song goes
/// on meanwhile.
const WANTED: Duration = Duration::from_millis(1000);
const FIRST_FRAME: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(crate) struct Slot(Mutex<Seam>);

#[derive(Default)]
struct Seam {
    map: Option<Map>,
    /// The user went somewhere else while it opened, in the new version's time.
    seek: Option<f64>,
    picture: Picture,
}

/// The picture of the version coming in. Bringing one up holds mpv for a moment, on Windows long
/// enough to run its sound dry, so in a native window it comes up while its deck is still silent.
#[derive(Clone, Copy, Default, PartialEq)]
enum Picture {
    #[default]
    None,
    /// There will be one, but its deck has not opened the file yet.
    Due,
    /// The deck can take it.
    Open,
}

impl Slot {
    /// `None` for a change to another song.
    pub fn set(&self, map: Option<Map>, picture: bool) {
        let picture = if picture { Picture::Due } else { Picture::None };
        *self.0.lock().unwrap() = Seam { map, seek: None, picture };
    }

    /// The new version's deck has its file open.
    pub fn open_picture(&self) {
        let mut seam = self.0.lock().unwrap();
        if seam.picture == Picture::Due {
            seam.picture = Picture::Open;
        }
    }

    /// The new version's deck is the one to show a picture.
    pub fn has_picture(&self) -> bool {
        self.0.lock().unwrap().picture != Picture::None
    }

    /// That deck still has no file to put it on.
    pub fn picture_due(&self) -> bool {
        self.0.lock().unwrap().picture == Picture::Due
    }

    pub fn get(&self) -> Option<Map> {
        self.0.lock().unwrap().map.clone()
    }

    /// Where the new version is while the old one is at `pos`. `None` when it is another song.
    pub fn map(&self, pos: f64) -> Option<f64> {
        let seam = self.0.lock().unwrap();
        let map = seam.map.as_ref()?;
        Some(seam.seek.unwrap_or_else(|| map(pos)))
    }

    /// True when a change of version is under way and will start there instead.
    pub fn seek(&self, decks: &Decks, to: f64) -> bool {
        let mut seam = self.0.lock().unwrap();
        let under_way = seam.map.is_some() && decks.manual_fade_ms.load(Ordering::Acquire) > 0;
        if under_way {
            seam.seek = Some(to);
        }
        under_way
    }

    fn sought(&self) -> Option<f64> {
        self.0.lock().unwrap().seek
    }
}

impl Player {
    /// Change to another version of the song playing. `map` takes a moment of what is playing to
    /// the same one of `url`. False, and nothing done, when nothing is being heard: then a plain
    /// [`Player::load`] is just as good. `picture`: that version is a video.
    pub fn swap_version(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        gain_db: Option<f64>,
        picture: bool,
        map: impl Fn(f64) -> f64 + Send + Sync + 'static,
    ) -> Result<bool, Error> {
        self.settle_fade();
        let heard = !self.is_idle() && !self.mpv().get_property::<bool>("pause").unwrap_or(true);
        let Some(pos) = position(self.mpv()).filter(|_| heard && !self.on_air()) else {
            return Ok(false);
        };
        let start = map(pos).max(0.0);
        let picture = picture && self.decks.embedded();
        let seam = Some((Arc::new(map) as Map, picture));
        self.load_overlapping(url, headers, gain_db, Some(start), FADE, seam)?;
        Ok(true)
    }
}

/// Bring the new version, open and paused, to where the old one is, and let it run there in
/// silence. False when the change was called off, and the deck is no longer this one's to touch.
pub(crate) fn align(decks: &Arc<Decks>, from: usize, map: &Map, armed: u64, gen: u64) -> bool {
    let (Some(out), Some(incoming)) = (decks.mpv(from), decks.mpv(1 - from)) else { return false };
    let stands = || {
        decks.manual_fade_ms.load(Ordering::Acquire) == armed
            && decks.preload_gen.load(Ordering::SeqCst) == gen
    };
    let paused = || out.get_property::<bool>("pause").unwrap_or(true);
    // Neither paused nor sent elsewhere since.
    let steady = || stands() && !paused() && decks.seam.sought().is_none();
    if cfg!(target_os = "linux") {
        // The preload keeps it off the device; here it has to run before the change.
        let ao = out.get_property::<String>("ao").unwrap_or_default();
        let _ = incoming.set_property("ao", ao.as_str());
    }
    if crate::video::seam_opened(decks, 1 - from) {
        await_picture(decks, incoming, &steady);
    }
    for n in 0..ATTEMPTS {
        let lead = LEADS[n.min(LEADS.len() - 1)];
        if !stands() {
            return false;
        }
        let _ = incoming.set_property("pause", true);
        let speed = decks.speed();
        // Paused, at its end or sent elsewhere: there is nothing to keep in step with.
        let still = match (decks.seam.sought(), position(out)) {
            (Some(to), _) => Some(to),
            (None, Some(pos)) if paused() => Some(map(pos)),
            (None, Some(_)) => None,
            (None, None) => return stands(),
        };
        if let Some(to) = still {
            go_to(decks, incoming, to, Duration::from_secs(5), &stands);
            return stands();
        }
        let Some(pos) = position(out) else { return stands() };
        let meet = pos + lead * speed;
        let to = map(meet);
        // In time, or this lead was too short.
        if !go_to(decks, incoming, to, Duration::from_secs_f64(lead), &steady) {
            continue;
        }
        let deadline = Instant::now() + Duration::from_secs_f64(lead + 0.5);
        while steady() && Instant::now() < deadline {
            match position(out) {
                Some(p) if p < meet => std::thread::sleep(Duration::from_secs_f64(
                    ((meet - p) / speed).clamp(0.001, 0.01),
                )),
                _ => break,
            }
        }
        if !steady() {
            continue;
        }
        let _ = incoming.set_property("pause", false);
        // An intro of the video has no moment in the song: it starts where the song picks up.
        if (map(meet + 0.5) - to - 0.5).abs() > 0.01 {
            return stands();
        }
        if together(decks, out, incoming, map, &steady) {
            return stands();
        }
    }
    tracing::info!("the two versions could not be brought together");
    let _ = incoming.set_property("pause", false);
    stands()
}

/// Give the new version's picture the time to come up, if anyone is looking.
fn await_picture(decks: &Decks, incoming: &Mpv, steady: &dyn Fn() -> bool) {
    let started = Instant::now();
    let mut seen = None;
    while steady() {
        if seen.is_none() && decks.video_visible.load(Ordering::SeqCst) {
            seen = Some(Instant::now());
        }
        let up = incoming.get_property::<i64>("video-out-params/w").is_ok();
        let late = match seen {
            Some(at) => at.elapsed() > FIRST_FRAME,
            None => started.elapsed() > WANTED,
        };
        if up || late {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Seek a paused deck and wait until it can go on from there. False when it takes over `limit`.
fn go_to(decks: &Decks, mpv: &Mpv, to: f64, limit: Duration, stands: &dyn Fn() -> bool) -> bool {
    let to = to.max(0.0);
    if mpv.command("seek", &[&to.to_string(), "absolute+exact"]).is_err() {
        return false;
    }
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline && stands() {
        // Not to the frame: what waits in the output counts as not played yet.
        let there = mpv
            .get_property::<f64>("time-pos")
            .is_ok_and(|p| (p - to).abs() < decks.buffered() + 0.1);
        if there && !mpv.get_property::<bool>("seeking").unwrap_or(true) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// Both run by now. How soon a deck starts depends on the computer and its output, so what is left
/// between them is measured and made up for, unheard.
fn together(
    decks: &Decks,
    out: &Mpv,
    incoming: &Mpv,
    map: &Map,
    stands: &dyn Fn() -> bool,
) -> bool {
    for _ in 0..TRIES {
        let Some(behind) = measure(out, incoming, map, stands) else { return false };
        tracing::info!(behind_ms = behind * 1000.0, "changing version");
        if behind.abs() < TOGETHER {
            return true;
        }
        let af = decks.af.lock().unwrap();
        // With the pitch moved the speed is not the deck's alone, and this close will have to do.
        if af.semitones != 0 {
            return behind.abs() < 0.1;
        }
        let secs = behind.abs() / (HURRY * af.speed);
        if secs > 2.5 {
            return false;
        }
        let _ = incoming.set_property("speed", af.speed * (1.0 + HURRY.copysign(behind)));
        drop(af);
        let deadline = Instant::now() + Duration::from_secs_f64(secs);
        while stands() && Instant::now() < deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
        // Paused or not, but not if the deck has gone to another song by now.
        let af = decks.af.lock().unwrap();
        let _ = incoming.set_property("speed", af.speed);
        drop(af);
        // Until the hurried part has gone by.
        let deadline = Instant::now() + Duration::from_secs_f64(decks.buffered());
        while stands() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if !stands() {
            return false;
        }
    }
    true
}

/// How far the new version is behind the old one. The middle of a few readings, because any one
/// can be off by a hiccup.
fn measure(out: &Mpv, incoming: &Mpv, map: &Map, stands: &dyn Fn() -> bool) -> Option<f64> {
    let mut readings = Vec::new();
    std::thread::sleep(Duration::from_millis(150));
    for _ in 0..50 {
        if !stands() {
            return None;
        }
        let (a, b, c) = (position(out)?, position(incoming)?, position(out)?);
        if (c - a).abs() < 0.004 {
            readings.push(map((a + c) / 2.0) - b);
        }
        if readings.len() == 5 {
            readings.sort_by(f64::total_cmp);
            return Some(readings[2]);
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    None
}
