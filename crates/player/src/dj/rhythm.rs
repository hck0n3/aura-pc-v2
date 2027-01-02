//! Which rhythms go together: the figure the drums of a song draw in a bar, and whether it is
//! tropical music. A DJ keeps two songs together for long only when they are danced alike. The same
//! numbers as in `DjRhythm.kt` of Aura for Android.

use std::f64::consts::TAU;
use std::fmt::Write;

use super::facts::{Facts, Grid};
use super::plan;
use super::style::Kind;

/// The sixteenths of a bar, and what is heard in each: the bass, the voice of the drums, the highs.
const STEPS: usize = 16;
const BANDS: usize = 3;
/// How many bars a figure is taken from, and the least it takes.
pub(super) const BARS: usize = 16;
const MIN_BARS: usize = 4;
const HOP_SECS: f64 = 0.01;
/// Under this, two figures are two rhythms.
const ALIKE: f64 = 0.4;
/// So much more alike from another beat, they are not on the same one.
const TURNED: f64 = 0.18;
/// Over the first it is tropical music, and under the second it is not.
const TROPICAL: (f64, f64) = (0.3, 0.1);

/// How strong the strokes of every sixteenth are, 0 to 15, band after band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Figure([u8; STEPS * BANDS]);

impl Figure {
    /// From up to [`BARS`] bars in a row: `at` says where in `samples`, in seconds, each of their
    /// sixteenths falls, in a stretch that ends at `end`.
    pub(super) fn of(samples: &[i16], rate: f64, at: impl Fn(usize) -> f64) -> Option<Self> {
        let hop = ((rate * HOP_SECS) as usize).max(1);
        // The filters settle before the first bar.
        let from = (((at(0) - 0.5).max(0.0) * rate) as usize).min(samples.len());
        let secs = |sixteenth: usize| at(sixteenth) - from as f64 / rate;
        let whole = (samples.len() - from) / hop;
        let index = |sixteenth: usize| (secs(sixteenth).max(0.0) * rate / hop as f64) as usize;
        let bars = (1..=BARS).take_while(|n| index(n * STEPS) <= whole).count();
        if bars < MIN_BARS || at(0) < 0.0 {
            return None;
        }
        let long = (index(bars * STEPS) + 8).min(whole);
        let mut figure = [0; STEPS * BANDS];
        for (band, out) in figure.as_chunks_mut::<STEPS>().0.iter_mut().enumerate() {
            let strokes = strokes(&samples[from..from + long * hop], rate, hop, band);
            let mut sum = [0.0; STEPS];
            for sixteenth in 0..bars * STEPS {
                let i = index(sixteenth);
                let near = &strokes[i.saturating_sub(3).min(long)..(i + 5).min(long)];
                sum[sixteenth % STEPS] += near.iter().copied().fold(0.0, f64::max);
            }
            let most = sum.iter().copied().fold(1e-9, f64::max);
            *out = sum.map(|s| (15.0 * s / most).round() as u8);
        }
        Some(Self(figure))
    }

    /// The same, counted from `beats` later.
    pub(super) fn turned(&self, beats: usize) -> Self {
        let mut figure = self.0;
        for band in figure.as_chunks_mut::<STEPS>().0 {
            band.rotate_left(4 * beats % STEPS);
        }
        Self(figure)
    }

    /// How alike two are, from about 0 to 1, each from the beat of its bar that suits best.
    pub(super) fn alike(&self, other: &Self) -> f64 {
        self.by_beat(other).into_iter().fold(f64::MIN, f64::max)
    }

    /// How many beats later `other` has to come in for the drums of both to draw one figure. Many songs,
    /// a merengue above all, count to two, and nothing but their drums says which of the two halves of a
    /// bar is the first: half a bar apart they stumble over each other with every beat in its place.
    /// `bars`: the first of a bar is known in both, give or take that half. `None`: they do not say.
    pub(super) fn turn(&self, other: &Self, bars: bool) -> Option<usize> {
        if bars {
            return Some(self.turn_by(other, 2));
        }
        let by_beat = self.by_beat(other);
        let best = (0..4).max_by(|a, b| by_beat[*a].total_cmp(&by_beat[*b]))?;
        let odd = by_beat[(best + 1) % 4].max(by_beat[(best + 3) % 4]);
        (by_beat[best] > ALIKE && by_beat[best] > odd + TURNED).then_some(best)
    }

    /// The same where a bar can begin every `step` beats: two of a song counted as it is, one of a fast
    /// merengue, that is counted at half its speed.
    pub(super) fn turn_by(&self, other: &Self, step: usize) -> usize {
        let by_beat = self.by_beat(other);
        let best = (0..4).step_by(step).max_by(|a, b| by_beat[*a].total_cmp(&by_beat[*b]));
        best.filter(|best| by_beat[*best] > by_beat[0] + TURNED).unwrap_or(0)
    }

    /// How alike they are with `other` from each of its beats on.
    fn by_beat(&self, other: &Self) -> [f64; 4] {
        let even = |band: &[u8; STEPS]| {
            let band = band.map(f64::from);
            let mean = band.iter().sum::<f64>() / STEPS as f64;
            let spread = band.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / STEPS as f64;
            band.map(|x| (x - mean) / (spread.sqrt() + 1e-9))
        };
        let bands = self.0.as_chunks().0.iter().zip(other.0.as_chunks().0);
        let bands: Vec<_> = bands.map(|(a, b)| (even(a), even(b))).collect();
        let from = |beat: usize| {
            let turned = |b: &[f64; STEPS], i: usize| b[(i + 4 * beat) % STEPS];
            let all = bands.iter().flat_map(|(a, b)| (0..STEPS).map(move |i| a[i] * turned(b, i)));
            all.sum::<f64>() / (STEPS * BANDS) as f64
        };
        [0, 1, 2, 3].map(from)
    }

    /// For the app to keep.
    pub(super) fn encode(&self) -> String {
        self.0.iter().fold(String::new(), |mut text, x| {
            let _ = write!(text, "{x:x}");
            text
        })
    }

    pub(super) fn decode(text: &str) -> Option<Self> {
        let all: Option<Vec<u8>> = text.chars().map(|c| Some(c.to_digit(16)? as u8)).collect();
        Some(Self(all?.try_into().ok()?))
    }
}

/// How much louder a band gets at every hop.
fn strokes(samples: &[i16], rate: f64, hop: usize, band: usize) -> Vec<f64> {
    let low = |hz: f64| {
        let k = 1.0 - (-TAU * hz / rate).exp();
        let (mut a, mut b) = (0.0, 0.0);
        move |x: f64| {
            a += k * (x - a);
            b += k * (a - b);
            b
        }
    };
    let (mut first, mut second) = match band {
        0 => (low(150.0), low(150.0)),
        1 => (low(1_500.0), low(200.0)),
        _ => (low(2_500.0), low(2_500.0)),
    };
    let mut of = |x: f64| match band {
        0 => first(x),
        1 => first(x) - second(x),
        _ => x - first(x),
    };
    let level = |hop: &[i16]| {
        let power: f64 = hop.iter().map(|s| of(f64::from(*s) / 32_768.0).powi(2)).sum();
        10.0 * (power / hop.len() as f64 + 1e-7).log10()
    };
    let levels: Vec<f64> = samples.chunks_exact(hop).map(level).collect();
    let last = levels.len().saturating_sub(1);
    let smooth: Vec<f64> = (0..levels.len())
        .map(|i| (levels[i.saturating_sub(1)] + levels[i] + levels[(i + 1).min(last)]) / 3.0)
        .collect();
    let rise = |i: usize| (smooth[(i + 1).min(last)] - smooth[i.saturating_sub(1)]).max(0.0);
    (0..levels.len()).map(rise).collect()
}

/// Whether both are merengue, as far as anyone knows: their genre says so, or nothing but that they are
/// heard as tropical music, which does not tell one from another. Their drums never stop, and two sets
/// of them are too much however well they meet: those of the new song wait until it takes over. The
/// person who asked for DJ Pro chose it so by ear.
pub(super) fn one_drum(out: (&Facts, Kind), next: (&Facts, Kind)) -> bool {
    [out, next].into_iter().all(|(facts, kind)| {
        let heard = facts.pro.and_then(|p| p.tropical).is_some_and(|t| t >= TROPICAL.0);
        match kind.style {
            Some(style) => style == "merengue",
            None => heard && kind.family.is_none_or(|family| family == "tropical"),
        }
    })
}

/// Whether the first of a bar that was heard in these two can be half a bar away: nothing says that one
/// of them is other music than tropical. Everywhere else it is heard right, and two songs whose drums
/// are more alike half a bar later would have their phrases torn apart.
pub(super) fn by_halves(out: (&Facts, Kind), next: (&Facts, Kind)) -> bool {
    [out, next].into_iter().all(|(facts, kind)| match kind.family {
        Some(family) => family == "tropical",
        None => facts.pro.and_then(|p| p.tropical).is_none_or(|t| t >= TROPICAL.1),
    })
}

/// Whether DJ Pro keeps two songs together only for a moment, and not for long: what is known of
/// their genre says so ([`Kind::brief`]), no speed suits both, or they are heard to be danced apart.
/// Two of [`one_drum`] are together for long all the same; known to be merengue, whatever is heard.
/// Where there is no beat to compare, nothing clashes.
pub(crate) fn brief(out: (&Facts, Kind), next: (&Facts, Kind)) -> bool {
    let tempo = |pro: Option<Grid>, end: Option<Grid>| pro.or(end).map(|g| g.bpm);
    let left = tempo(out.0.pro.and_then(|p| p.exit), out.0.ending);
    let came = tempo(next.0.pro.and_then(|p| p.enter), next.0.intro);
    let far = left.zip(came).is_some_and(|(a, b)| plan::stretch_ratio(a, b, true).is_none());
    if (out.1.brief(next.1) && !one_drum(out, next)) || far {
        return true;
    }
    if [out.1, next.1].iter().all(|kind| kind.style == Some("merengue")) {
        return false;
    }
    let Some((a, b)) = out.0.pro.zip(next.0.pro) else { return false };
    let one_is = |(a, b): (f64, f64)| a.max(b) >= TROPICAL.0 && a.min(b) < TROPICAL.1;
    let figures = a.leaves.zip(b.takes);
    a.tropical.zip(b.tropical).is_some_and(one_is)
        || figures.is_some_and(|(a, b)| a.alike(&b) < ALIKE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dj::facts::Pro;

    const RATE: f64 = 11_025.0;
    /// At 120 beats a minute.
    const SIXTEENTH: f64 = 0.125;

    /// A kick, a snare and a hat on the sixteenths of every bar given for each.
    fn drums(kick: &[usize], snare: &[usize], hat: &[usize]) -> Vec<i16> {
        let mut seed = 7;
        (0..(40.0 * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let (at, since) = ((t / SIXTEENTH) as usize % STEPS, t % SIXTEENTH);
                let hit = |on: &[usize], fall: f64| {
                    if on.contains(&at) {
                        (-since * fall).exp()
                    } else {
                        0.0
                    }
                };
                let noise = crate::dj::xorshift(&mut seed) - 0.5;
                let x = 0.6 * hit(kick, 25.0) * (TAU * 60.0 * t).sin()
                    + 0.4 * hit(snare, 40.0) * (TAU * 500.0 * t).sin()
                    + 0.3 * hit(hat, 60.0) * noise;
                (x * 20_000.0) as i16
            })
            .collect()
    }

    fn figure(samples: &[i16], from: f64) -> Option<Figure> {
        Figure::of(samples, RATE, |n| from + n as f64 * SIXTEENTH)
    }

    fn house() -> Vec<i16> {
        drums(&[0, 4, 8, 12], &[4, 12], &[2, 6, 10, 14])
    }

    fn by_hand() -> Vec<i16> {
        drums(&[3, 6, 11, 14], &[0, 3, 6, 10, 12], &[0, 3, 4, 7, 8, 11, 12, 15])
    }

    #[test]
    fn the_drums_of_a_song_are_told_from_those_of_another() {
        let (house, by_hand) = (house(), by_hand());
        let one = figure(&house, 2.0).unwrap();
        assert!(one.alike(&figure(&house, 4.0).unwrap()) > 0.9);
        // The first of a bar was taken for the third beat of it.
        assert!(one.alike(&figure(&house, 5.0).unwrap()) > 0.9);
        let other = figure(&by_hand, 2.0).unwrap();
        assert!(one.alike(&other) < ALIKE, "{}", one.alike(&other));
        assert_eq!(Figure::decode(&one.encode()), Some(one));
        assert_eq!(Figure::decode("12"), None);
        // With less than four bars left nobody knows.
        assert!(figure(&house, 33.5).is_none() && figure(&house, 31.5).is_some());
        assert!(figure(&house, -1.0).is_none());
    }

    /// Aura for Android draws the same one: `DjRhythmTest.kt` has this very text.
    #[test]
    fn a_figure_is_the_same_in_both_apps() {
        let sound: Vec<i16> = (0..(40.0 * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let (at, since) = ((t / SIXTEENTH) as usize % STEPS, t % SIXTEENTH);
                let hit = |every: usize, hz: f64, loud: f64| {
                    let on = if at % every == 0 { loud } else { 0.1 * loud };
                    on * (-since * 30.0).exp() * (TAU * hz * t).sin()
                };
                ((hit(4, 60.0, 0.5) + hit(3, 600.0, 0.3) + hit(2, 4_000.0, 0.2)) * 20_000.0) as i16
            })
            .collect();
        assert_eq!(
            figure(&sound, 1.9).unwrap().encode(),
            "8f288f298f288f28d929d83e3e947f297c2f7b2f2f7b2f2f"
        );
    }

    /// "In the merengue ones I heard a mess": every beat was in its place, and one tambora two beats off the
    /// other. Its roll at the end of a bar says where it begins.
    #[test]
    fn the_drums_of_two_songs_are_put_one_on_the_other() {
        let tambora = drums(&[0, 4, 8, 12], &[6, 13, 14, 15], &[0, 2, 4, 6, 8, 10, 12, 14]);
        let at = |from: f64| figure(&tambora, from).unwrap();
        let (one, late) = (at(2.0), at(3.0));
        assert_eq!(one.turn(&at(4.0), true), Some(0));
        assert_eq!(one.turn(&late, true), Some(2));
        assert_eq!(late.turn(&one, true), Some(2));
        // A beat off is not half a bar: there the bars are believed, unless nobody knows them.
        assert_eq!(one.turn(&at(2.5), true), Some(0));
        assert_eq!(one.turn(&at(2.5), false), Some(3));
        assert_eq!(one.turned(3), one.turned(7));
        assert!(one.turned(2).alike(&one) > 0.99);
        // Drums that are the same from any beat say nothing.
        let even = figure(&drums(&[0, 4, 8, 12], &[0, 4, 8, 12], &[2, 6, 10, 14]), 2.0).unwrap();
        assert_eq!((even.turn(&even, true), even.turn(&even, false)), (Some(0), None));
    }

    #[test]
    fn two_songs_danced_apart_are_together_only_for_a_moment() {
        let grid = |bpm| Some(Grid { bpm, beat_ms: 0.0, bar: true, bent: false });
        let song = |bpm, drums: Option<Vec<i16>>, tropical| {
            let figure = drums.and_then(|d| figure(&d, 2.0));
            let (enter, exit) = (grid(bpm), grid(bpm));
            let pro = Pro { enter, exit, takes: figure, leaves: figure, ..Pro::default() };
            Facts { pro: Some(Pro { tropical, ..pro }), ..Facts::default() }
        };
        let brief = |a: Facts, b: Facts| {
            let nobody = Kind::default();
            assert_eq!(
                super::brief((&a, nobody), (&b, nobody)),
                super::brief((&b, nobody), (&a, nobody))
            );
            super::brief((&a, nobody), (&b, nobody))
        };
        let club = song(124.0, Some(house()), Some(0.0));
        assert!(!brief(club, song(128.0, Some(house()), Some(0.05))));
        assert!(brief(club, song(128.0, Some(by_hand()), Some(0.0))), "another figure");
        assert!(brief(club, song(90.0, Some(house()), Some(0.0))), "no speed suits both");
        assert!(brief(club, song(124.0, Some(house()), Some(0.6))), "one is tropical");
        let bachata = song(126.0, Some(house()), Some(0.7));
        assert!(!brief(bachata, song(130.0, Some(house()), Some(0.5))), "both are");
        assert!(!brief(club, song(124.0, Some(house()), Some(0.2))), "nobody is sure");
        // Nothing clashes with a song without drums, nor with one that nobody heard.
        assert!(!brief(club, song(124.0, None, None)) && !brief(club, Facts::default()));
        // What is known of their genre still counts.
        let salsa = Kind { style: Some("salsa"), family: Some("tropical") };
        assert!(super::brief((&club, salsa), (&club, Kind::default())));
        // Two merengues are together for long, with the drums of one at a time.
        let merengue = Kind { style: Some("merengue"), ..salsa };
        let nobody = Kind::default();
        for (a, b) in [(merengue, merengue), (merengue, nobody), (nobody, nobody)] {
            assert!(
                one_drum((&bachata, a), (&bachata, b))
                    && !super::brief((&bachata, a), (&bachata, b))
            );
        }
        let danced = Kind { style: Some("bachata"), ..salsa };
        let urban = Kind { style: None, family: Some("urbano") };
        for other in [salsa, danced, urban] {
            assert!(!one_drum((&bachata, merengue), (&bachata, other)));
            assert!(super::brief((&bachata, merengue), (&bachata, other)));
        }
        assert!(!one_drum((&bachata, danced), (&bachata, danced)), "chosen with both");
        assert!(!one_drum((&club, nobody), (&club, nobody)));
        for (song, kind, halves) in [
            (&bachata, nobody, true),
            (&Facts::default(), nobody, true),
            (&club, merengue, true),
            (&club, nobody, false),
            (&bachata, urban, false),
        ] {
            assert_eq!(by_halves((&bachata, merengue), (song, kind)), halves);
        }
        assert!(super::brief((&club, merengue), (&club, nobody)), "nobody hears a merengue");
        let other = song(126.0, Some(by_hand()), Some(0.0));
        assert!(!super::brief((&bachata, merengue), (&other, merengue)), "known to be");
        let slow = song(90.0, Some(house()), Some(0.7));
        assert!(super::brief((&bachata, merengue), (&slow, merengue)), "no speed suits both");
    }
}
