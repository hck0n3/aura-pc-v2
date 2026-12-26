//! When someone is talking, and when they are done.

/// The silence that ends a dictation. `MUSIC_REQUEST_DICTATION_SETTLE_MS` in Aura for Android, whose
/// owner asked for it to wait until they stop talking and not to cut them at the first pause.
pub const SETTLE: f32 = 1.6;
/// Nobody said anything.
pub const NOBODY: f32 = 8.0;
/// The recognizer takes 30 s at a time.
pub const LONGEST: f32 = 28.0;
/// Kept from before the first word, which starts softer than what gives it away.
const LEAD: f32 = 0.5;
const FRAME: f32 = 0.03;
/// Voiced frames in a row that make it a voice and not a click.
const VOICED: usize = 3;
const QUIETEST: f32 = 0.004;
const ABOVE_ROOM: f32 = 2.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turn {
    /// Nobody has talked yet.
    Waiting,
    Talking,
    /// Quiet for this many seconds.
    Paused(f32),
}

pub struct Ear {
    rate: usize,
    samples: Vec<f32>,
    /// Up to where the loudness was read.
    read: usize,
    room: f32,
    voiced: usize,
    began: Option<usize>,
    last_voice: usize,
}

impl Ear {
    pub fn new(rate: usize) -> Self {
        Self {
            rate,
            samples: Vec::new(),
            read: 0,
            room: QUIETEST,
            voiced: 0,
            began: None,
            last_voice: 0,
        }
    }

    pub fn hear(&mut self, samples: &[f32]) {
        self.samples.extend_from_slice(samples);
        let frame = self.frame();
        while self.read + frame <= self.samples.len() {
            let heard = &self.samples[self.read..self.read + frame];
            let loud = (heard.iter().map(|s| s * s).sum::<f32>() / frame as f32).sqrt();
            self.read += frame;
            let voice = loud > (self.room * ABOVE_ROOM).max(QUIETEST);
            // The room falls to a quieter moment at once and rises to a steady noise in seconds, so
            // a fan that starts does not pass for a voice for long.
            let rise = if voice { 0.004 } else { 0.05 };
            self.room += (loud - self.room) * if loud < self.room { 0.3 } else { rise };
            self.voiced = if voice { self.voiced + 1 } else { 0 };
            if self.voiced >= VOICED {
                self.last_voice = self.read;
                self.began.get_or_insert(self.read - VOICED * frame);
            }
        }
        // Nothing said yet: only the lead is worth keeping.
        let lead = self.seconds(LEAD);
        if self.began.is_none() && self.read > lead * 4 {
            let gone = self.read - lead;
            self.samples.drain(..gone);
            self.read -= gone;
        }
    }

    pub fn turn(&self) -> Turn {
        match self.began {
            None => Turn::Waiting,
            Some(_) => {
                let quiet = (self.read - self.last_voice) as f32 / self.rate as f32;
                if quiet < 0.3 {
                    Turn::Talking
                } else {
                    Turn::Paused(quiet)
                }
            }
        }
    }

    /// Where the last word ended, which tells whether there is something new to recognize.
    pub fn last_voice(&self) -> usize {
        self.last_voice
    }

    /// What was said, from a little before the first word.
    pub fn said(&self) -> &[f32] {
        let Some(began) = self.began else { return &[] };
        &self.samples[began.saturating_sub(self.seconds(LEAD))..]
    }

    pub fn is_full(&self) -> bool {
        self.said().len() >= self.seconds(LONGEST)
    }

    fn frame(&self) -> usize {
        self.seconds(FRAME).max(1)
    }

    fn seconds(&self, s: f32) -> usize {
        (s * self.rate as f32) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = 16_000;

    fn noise(level: f32, seconds: f32) -> Vec<f32> {
        let mut x = 1u32;
        (0..(seconds * RATE as f32) as usize)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * level * 1.73
            })
            .collect()
    }

    fn quiet_for(ear: &Ear) -> f32 {
        match ear.turn() {
            Turn::Paused(s) => s,
            _ => 0.0,
        }
    }

    #[test]
    fn a_quiet_room_is_nobody() {
        for room in [0.0, 0.001, 0.003] {
            let mut ear = Ear::new(RATE);
            ear.hear(&noise(room, 8.0));
            assert_eq!(ear.turn(), Turn::Waiting);
            assert!(ear.said().is_empty());
            assert!(ear.samples.len() < RATE * 3, "only the last moment is kept");
        }
    }

    #[test]
    fn a_pause_between_words_is_not_the_end() {
        let mut ear = Ear::new(RATE);
        ear.hear(&noise(0.002, 1.0));
        ear.hear(&noise(0.1, 1.0));
        assert_eq!(ear.turn(), Turn::Talking);
        ear.hear(&noise(0.002, 1.2));
        assert!(quiet_for(&ear) < SETTLE);
        ear.hear(&noise(0.1, 0.8));
        assert_eq!(ear.turn(), Turn::Talking, "they went on");
        ear.hear(&noise(0.002, 1.7));
        assert!(quiet_for(&ear) >= SETTLE);
        let said = ear.said().len() as f32 / RATE as f32;
        assert!((5.0..5.4).contains(&said), "from the lead to now: {said}");
    }

    #[test]
    fn talking_over_a_noisy_room_ends_too() {
        let mut ear = Ear::new(RATE);
        ear.hear(&noise(0.02, 3.0));
        ear.hear(&noise(0.15, 2.0));
        assert_eq!(ear.turn(), Turn::Talking);
        ear.hear(&noise(0.02, 1.7));
        assert!(quiet_for(&ear) >= SETTLE);
    }

    #[test]
    fn a_click_is_not_a_voice() {
        let mut ear = Ear::new(RATE);
        ear.hear(&noise(0.001, 1.0));
        ear.hear(&noise(0.5, 0.03));
        ear.hear(&noise(0.001, 1.0));
        assert_eq!(ear.turn(), Turn::Waiting);
    }
}
