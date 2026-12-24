//! A small logistic model that learns, song after song, which signals really predict that this
//! listener will stay. Port of `reco/QueueModel.kt`.

use crate::types::Prefs;

#[derive(Debug, Clone, Copy)]
pub enum Feature {
    Bias,
    Taste,
    CoRel,
    Votes,
    Chain,
    Route,
    Hour,
    Moment,
    Sound,
    Outcome,
    Soft,
    SkippedArtist,
    Known,
    Aura,
    Version,
    User,
    Sequence,
}

pub const SIZE: usize = Feature::Sequence as usize + 1;
pub type Features = [f64; SIZE];

const LEARNING_RATE: f64 = 0.05;
const L2: f64 = 0.001;
pub const MIN_EXAMPLES: u32 = 40;
const SCALE: f64 = 10.0;
const MAX_RANKS: f64 = 4.0;
const CHECK_WINDOW: usize = 200;
/// A like or a dislike teaches twice as much as a listen.
pub const STRONG_SIGN_WEIGHT: f64 = 2.0;
const STATE: &str = "state";
const CHECK: &str = "check";

pub fn features(values: &[(Feature, f64)]) -> Features {
    let mut x = [0.0; SIZE];
    for (f, v) in values {
        x[*f as usize] = if v.is_nan() { 0.0 } else { v.clamp(-1.0, 1.0) };
    }
    x[Feature::Bias as usize] = 1.0;
    x
}

#[derive(Debug, Clone)]
pub struct Model {
    pub weights: Features,
    pub examples: u32,
    pub heard: u32,
    /// Loss of the model and of the plain average, for the last predictions.
    losses: Vec<(f64, f64)>,
}

impl Default for Model {
    fn default() -> Self {
        Self { weights: [0.0; SIZE], examples: 0, heard: 0, losses: Vec::new() }
    }
}

fn log_loss(p: f64, heard: bool) -> f64 {
    -(if heard { p } else { 1.0 - p }).clamp(1e-6, 1.0).ln()
}

impl Model {
    pub fn read(prefs: &Prefs) -> Self {
        let mut m = prefs.get(STATE).and_then(|v| Self::decode(v)).unwrap_or_default();
        if let Some(check) = prefs.get(CHECK) {
            m.losses = check
                .split(';')
                .filter_map(|pair| {
                    let (a, b) = pair.split_once(':')?;
                    Some((a.parse().ok()?, b.parse().ok()?))
                })
                .collect();
            m.trim_losses();
        }
        m
    }

    fn decode(value: &str) -> Option<Self> {
        let mut parts = value.split(',');
        let mut m = Self {
            examples: parts.next()?.parse().ok()?,
            heard: parts.next()?.parse().ok()?,
            ..Self::default()
        };
        for (i, w) in parts.enumerate() {
            let w = w.parse().ok()?;
            if let Some(slot) = m.weights.get_mut(i) {
                *slot = w;
            }
        }
        Some(m)
    }

    pub fn write(&self, prefs: &mut Prefs) {
        let mut parts = vec![self.examples.to_string(), self.heard.to_string()];
        parts.extend(self.weights.iter().map(|w| format!("{w:?}")));
        prefs.insert(STATE.into(), parts.join(","));
        let losses: Vec<String> =
            self.losses.iter().map(|(a, b)| format!("{a:.4}:{b:.4}")).collect();
        prefs.insert(CHECK.into(), losses.join(";"));
    }

    fn trim_losses(&mut self) {
        self.losses.drain(..self.losses.len().saturating_sub(CHECK_WINDOW));
    }

    /// Whether it predicts better than the plain average.
    pub fn trusted(&self) -> bool {
        let (model, base) = self.losses.iter().fold((0.0, 0.0), |s, l| (s.0 + l.0, s.1 + l.1));
        self.losses.len() < MIN_EXAMPLES as usize || model <= base
    }

    fn base_rate(&self) -> f64 {
        if self.examples == 0 {
            0.5
        } else {
            f64::from(self.heard) / f64::from(self.examples)
        }
    }

    pub fn predict(&self, x: &Features) -> f64 {
        let z: f64 = self.weights.iter().zip(x).map(|(w, x)| w * x).sum();
        1.0 / (1.0 + (-z.clamp(-30.0, 30.0)).exp())
    }

    /// What the model and the plain average say about a song, to judge them once it ends.
    pub fn prediction(&self, x: &Features) -> (f64, f64) {
        (self.predict(x), self.base_rate())
    }

    /// `predicted` is the [`prediction`](Self::prediction) made before this song taught anything.
    /// `None` for a like or a dislike, which come before the song has ended and are not judged.
    pub fn learn(&mut self, x: &Features, heard: bool, weight: f64, predicted: Option<(f64, f64)>) {
        if let Some((model, base)) = predicted {
            self.losses.push((log_loss(model, heard), log_loss(base, heard)));
            self.trim_losses();
        }
        let p = self.predict(x);
        let err = f64::from(u8::from(heard)) - p;
        for (i, w) in self.weights.iter_mut().enumerate() {
            let reg = if i == Feature::Bias as usize { 0.0 } else { L2 * *w };
            *w += weight * LEARNING_RATE * (err * x[i] - reg);
        }
        self.examples += 1;
        self.heard += u32::from(heard);
    }

    /// How many places the model moves a song up, once it has seen enough and predicts well.
    pub fn ranks(&self, x: &Features) -> f64 {
        if self.examples < MIN_EXAMPLES || !self.trusted() {
            return 0.0;
        }
        ((self.predict(x) - self.predict(&features(&[]))) * SCALE).clamp(-MAX_RANKS, MAX_RANKS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_what_is_heard_and_survives_storage() {
        let mut m = Model::default();
        let liked = features(&[(Feature::Taste, 1.0)]);
        let not = features(&[(Feature::SkippedArtist, 1.0)]);
        assert_eq!(m.ranks(&liked), 0.0);
        for _ in 0..60 {
            let p = m.prediction(&liked);
            m.learn(&liked, true, 1.0, Some(p));
            let p = m.prediction(&not);
            m.learn(&not, false, 1.0, Some(p));
        }
        assert!(m.trusted() && m.ranks(&liked) > 1.0 && m.ranks(&not) < -1.0);
        let mut p = Prefs::new();
        m.write(&mut p);
        let back = Model::read(&p);
        assert_eq!((back.weights, back.examples, back.heard), (m.weights, m.examples, m.heard));
        assert_eq!(back.losses.len(), 120);
    }
}
