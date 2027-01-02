//! The mixes as libmpv plays them: each graph over real audio, rendered to memory.
use super::*;
use crate::Player;

/// The decoder's own, so that nothing is resampled.
const RATE: usize = 44_100;
const TAU: f64 = std::f64::consts::TAU;

fn sound(format: &'static str) -> Sound {
    Sound { rate: RATE as u32, channels: 2, format }
}

/// 16-bit stereo, the right side at half the level of the left.
fn wav(path: &std::path::Path, secs: f64, signal: impl Fn(f64) -> f64) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut file = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..(secs * RATE as f64) as usize {
        let x = signal(i as f64 / RATE as f64) * 16_000.0;
        file.write_sample(x as i16).unwrap();
        file.write_sample((x / 2.0) as i16).unwrap();
    }
    file.finalize().unwrap();
}

/// The left side of `input` through `graph`.
fn render(dir: &std::path::Path, input: &std::path::Path, graph: &str) -> Vec<f64> {
    render_chain(dir, input, &format!("@dj:lavfi=graph=%{}%{graph}", graph.len()))
}

/// The same through a whole filter chain, as it is given to mpv.
fn render_chain(dir: &std::path::Path, input: &std::path::Path, filters: &str) -> Vec<f64> {
    let out = dir.join("out.wav");
    let opts = crate::DecodeOptions { filters, float: true, max_secs: None, progress: &mut |_| {} };
    crate::decode_file(input.to_str().unwrap(), &out, &Default::default(), &false.into(), opts)
        .unwrap();
    let mut file = hound::WavReader::open(&out).unwrap();
    assert_eq!((file.spec().channels, file.spec().sample_rate as usize), (2, RATE));
    file.samples::<f32>().step_by(2).map(|s| f64::from(s.unwrap())).collect()
}

/// The level of one tone between two instants, in dB.
fn level(samples: &[f64], hz: f64, from: f64, to: f64) -> f64 {
    let part = &samples[(from * RATE as f64) as usize..(to * RATE as f64) as usize];
    let n = part.len() as f64;
    let (re, im) = part.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, x)| {
        let w = 1.0 - (TAU * i as f64 / n).cos();
        let phase = TAU * hz * i as f64 / RATE as f64;
        (re + x * w * phase.cos(), im + x * w * phase.sin())
    });
    20.0 * (2.0 * (re * re + im * im).sqrt() / n).max(1e-9).log10()
}

fn tones(t: f64) -> f64 {
    [60.0, 1_000.0, 9_000.0].iter().map(|hz| (TAU * hz * t).sin() / 3.5).sum()
}

fn leaving(style: Style) -> Leaving<'static> {
    Leaving {
        style,
        start: 2.0,
        fade: 6.0,
        roll: None,
        shape: None,
        spin: 1.0,
        beat: None,
        beat_at: None,
        gentle: false,
        response: None,
    }
}

#[test]
fn each_sweep_takes_away_what_it_should_and_nothing_before() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 10.0, tones);
    let as_is = render(dir.path(), &input, "anull");
    let change =
        |out: &[f64], hz, from| level(out, hz, from, from + 0.3) - level(&as_is, hz, 1.0, 1.3);

    let low = render(dir.path(), &input, &graph::outgoing(&sound("s16"), leaving(Style::LowPass)));
    for hz in [60.0, 1_000.0, 9_000.0] {
        assert!(change(&low, hz, 1.0).abs() < 0.1, "{hz} before the mix");
    }
    assert!(change(&low, 9_000.0, 4.0) < -50.0);
    // The peak at the cutoff that makes the sweep heard.
    assert!((3.0..9.0).contains(&change(&low, 1_000.0, 4.0)));
    assert!(change(&low, 1_000.0, 6.5) < -40.0);
    assert!(change(&low, 60.0, 4.0).abs() < 0.5, "the bass stays until the middle");
    assert!(change(&low, 60.0, 6.5) < -20.0, "and goes after it");

    let high =
        render(dir.path(), &input, &graph::outgoing(&sound("s16"), leaving(Style::HighPass)));
    assert!(change(&high, 60.0, 1.0).abs() < 0.1);
    assert!(change(&high, 60.0, 6.5) < -50.0 && change(&high, 9_000.0, 6.5).abs() < 0.5);

    let clean = render(dir.path(), &input, &graph::outgoing(&sound("s16"), leaving(Style::Clean)));
    assert!(change(&clean, 1_000.0, 6.5).abs() < 0.5 && change(&clean, 60.0, 6.5) < -20.0);

    let new = render(
        dir.path(),
        &input,
        &graph::incoming(&sound("s16"), 2.0, 6.0, Style::LowPass, None, false),
    );
    assert!(change(&new, 60.0, 2.0) < -40.0 && change(&new, 1_000.0, 2.0).abs() < 0.5);
    assert!(change(&new, 60.0, 9.3).abs() < 0.1, "whole again at the end");
}

/// Two beats that cannot meet are never heard against each other: the new song has no drums until
/// the bass changes hands, and nothing of the filter is left after.
#[test]
fn a_beat_that_cannot_meet_the_other_waits() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 14.0, |t| tones(t) + (TAU * 350.0 * t).sin() * 0.2);
    let as_is = render(dir.path(), &input, "anull");
    for style in [Style::LowPass, Style::Space] {
        let shape = style.shape(10.0, 0.0).map(|s| s.apart(0.68));
        let graph = graph::incoming(&sound("s16"), 2.0, 10.0, style, shape, true);
        let new = render(dir.path(), &input, &graph);
        let change = |hz, from| level(&new, hz, from, from + 0.3) - level(&as_is, hz, 1.0, 1.3);
        for at in [2.5, 5.0, 7.5] {
            assert!(change(9_000.0, at) < -40.0 && change(60.0, at) < -20.0, "{style:?} {at}");
            assert!(change(350.0, at) > -3.0, "{style:?} {at}: the music is there");
        }
        for hz in [60.0, 1_000.0, 9_000.0] {
            assert!(change(hz, 13.2).abs() < 0.1, "{style:?} {hz} whole again");
        }
    }
}

/// "A lot of noise": the voices of both songs used to sound whole against each other for half of the
/// mix. The new one's waits for the old one's to leave; its beat does not, and nothing is left after.
#[test]
fn only_one_voice_is_heard_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 14.0, tones);
    let as_is = render(dir.path(), &input, "anull");
    for style in [Style::LowPass, Style::Space, Style::BrakeEcho] {
        let shape = style.shape(10.0, 0.0).map(|s| s.one_voice(0.68));
        let graph = graph::incoming(&sound("s16"), 2.0, 10.0, style, shape, false);
        let new = render(dir.path(), &input, &graph);
        let change = |hz, from| level(&new, hz, from, from + 0.3) - level(&as_is, hz, 1.0, 1.3);
        for at in [2.5, 5.0, 7.0] {
            assert!(change(1_000.0, at) < -16.0, "{style:?} {at}");
            assert!(change(9_000.0, at) > -3.5, "{style:?} {at}: its beat is there");
        }
        assert!(change(1_000.0, 10.0) > -0.5, "{style:?}: whole before the mix ends");
        assert!(change(1_000.0, 11.6).abs() < 0.5, "{style:?}: at its own level by then");
        for hz in [60.0, 1_000.0, 9_000.0] {
            assert!(change(hz, 13.2).abs() < 0.1, "{style:?} {hz} whole again");
        }
    }
}

/// "Quite a space between one and the other": the mix sank just as the songs changed. The new one is
/// lifted there, and a song at full scale still never goes past it.
#[test]
fn the_new_song_makes_up_for_the_room_it_gives_and_never_goes_past_full_scale() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    let shape = Style::BrakeEcho.shape(10.0, 0.0).map(|s| s.one_voice(0.6));
    let graph = graph::incoming(&sound("s16"), 2.0, 10.0, Style::BrakeEcho, shape, false);
    wav(&input, 14.0, tones);
    let new = render(dir.path(), &input, &graph);
    let as_is = render(dir.path(), &input, "anull");
    let change = |from| level(&new, 9_000.0, from, from + 0.2) - level(&as_is, 9_000.0, 1.0, 1.2);
    assert!((change(9.15) - 3.0).abs() < 0.3, "{}", change(9.15));
    assert!(change(6.0) < 0.1 && change(11.7).abs() < 0.2 && change(13.2).abs() < 0.1);
    wav(&input, 14.0, |t| tones(t) * 1.16);
    let loud = render(dir.path(), &input, &graph);
    assert!(loud.iter().all(|s| s.abs() <= 1.0));
    // Turned down as a whole, not cut flat.
    let flat = loud.windows(3).filter(|w| w.iter().all(|s| s.abs() > 0.9999)).count();
    assert!(flat < 20, "{flat}");
}

/// A graph that drops, repeats or delays a sample would show up as a jump in a pure tone.
#[test]
fn nothing_clicks_as_the_filters_come_and_move() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 9.5, |t| (TAU * 220.0 * t).sin() * 0.7);
    let jump = |samples: &[f64]| {
        // Nothing for a pure tone of any level, and all of what is not one.
        let turn = 2.0 * (TAU * 220.0 / RATE as f64).cos();
        let bends = samples.windows(3).map(|w| (w[2] - turn * w[1] + w[0]).abs());
        bends.skip(RATE / 2).take(83 * RATE / 10).fold(0.0, f64::max)
    };
    let plain = jump(&render(dir.path(), &input, "anull"));
    for style in [Style::LowPass, Style::HighPass, Style::Clean, Style::Radio, Style::Pan] {
        let old =
            jump(&render(dir.path(), &input, &graph::outgoing(&sound("s16"), leaving(style))));
        let new = jump(&render(
            dir.path(),
            &input,
            &graph::incoming(&sound("s16"), 2.0, 6.0, style, None, false),
        ));
        // The other sound comes in 5 ms at a time.
        let most = if style == Style::Radio { 3e-3 } else { 1.5e-3 };
        assert!(old.max(new) < plain + most, "{style:?}: {plain} {old} {new}");
    }
}

#[test]
fn the_echo_and_the_room_ring_on_after_the_song() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    // A note that stops at 7 s, a second before the mix does.
    wav(&input, 9.5, |t| if t < 7.0 { (TAU * 700.0 * t).sin() * 0.7 } else { 0.0 });
    let player = Player::new(dir.path().to_str().unwrap()).unwrap();
    let option = crate::afir_normalization(&player.decks).unwrap();
    let mut picker = Picker::new(|| 0.5);
    let (_, flavor) = picker.next(Ask::default());
    for style in [Style::Echo, Style::Reverb] {
        let wav = graph::response(RATE as u32, &flavor, style, 0.375);
        let path = keep_response(&player.decks, &wav).unwrap();
        let leaving = Leaving { response: Some((&path, option)), ..leaving(style) };
        let out = render(dir.path(), &input, &graph::outgoing(&sound("s16"), leaving));
        let at = |from: f64| level(&out, 700.0, from, from + 0.1);
        let full = at(1.0);
        assert!((at(1.5) - full).abs() < 0.2, "{style:?}: nothing before the mix");
        assert!((-30.0..-3.0).contains(&(at(7.1) - full)), "{style:?}: {}", at(7.1) - full);
        assert!(at(8.6) < at(7.1) - 10.0, "{style:?}: it dies away");
        if style == Style::Echo {
            // Whole repeats of 375 ms: 7 dB and the darkening between one and the next.
            let step = at(7.1 + 0.375) - at(7.1);
            assert!((-9.0..-6.0).contains(&step), "{step}");
        }
    }
}

/// The longest tape echo is over 30 s, and the song used to stop dead when its mix was made ready.
#[test]
fn the_longest_tape_echo_does_not_stop_the_song() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 9.5, |t| (TAU * 700.0 * t).sin() * 0.7);
    let player = Player::new(dir.path().to_str().unwrap()).unwrap();
    let option = crate::afir_normalization(&player.decks).unwrap();
    let (_, flavor) = Picker::new(|| 0.5).next(Ask::default());
    let wav = graph::response(RATE as u32, &flavor, Style::TapeEcho, 0.75);
    let path = keep_response(&player.decks, &wav).unwrap();
    let leaving = Leaving { response: Some((&path, option)), ..leaving(Style::TapeEcho) };
    let out = render(dir.path(), &input, &graph::outgoing(&sound("s16"), leaving));
    assert!(out.len() >= 9 * RATE, "{}", out.len());
    assert!(level(&out, 700.0, 1.0, 1.3) > -10.0);
}

#[test]
fn a_loop_roll_repeats_its_beat_shorter_and_shorter() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    // Every beat of half a second is another note, and only its first eighth sounds.
    let note = |beat: usize| 400.0 + 200.0 * beat as f64;
    wav(&input, 9.0, |t| {
        let beat = (t * 2.0) as usize;
        if t * 2.0 - beat as f64 > 0.125 {
            0.0
        } else {
            (TAU * note(beat) * t).sin() * 0.7
        }
    });
    let roll = Leaving { roll: Some((5.0, 0.5)), ..leaving(Style::LoopRoll) };
    let out = render(dir.path(), &input, &graph::outgoing(&sound("s16"), roll));
    let hit = |at: f64, beat: usize| level(&out, note(beat), at, at + 0.06);
    let full = hit(1.0, 2);
    assert!((hit(4.5, 9) - full).abs() < 1.0, "the song before it");
    // The beat, two halves, two quarters, eight eighths.
    let starts = [0.0, 0.5, 0.75, 1.0, 1.125, 1.25, 1.3125, 1.375, 1.4375];
    for at in starts {
        assert!((hit(5.0 + at, 10) - full).abs() < 1.5, "{at}: {} {full}", hit(5.0 + at, 10));
    }
    assert!(hit(5.0 + 1.6875, 10) < full - 10.0, "the last ones fade");
    assert!(out[(6.8 * RATE as f64) as usize..].iter().all(|x| x.abs() < 1e-3), "then nothing");
}

/// The effects that change the song itself, each as only it should, and nothing before the mix.
#[test]
fn each_effect_does_its_own_thing() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    let mix = |style: Style| Leaving { shape: style.shape(6.0, 0.0), ..leaving(style) };
    let play = |l: Leaving| render(dir.path(), &input, &graph::outgoing(&sound("s16"), l));

    wav(&input, 9.5, tones);
    let radio = play(mix(Style::Radio));
    let change =
        |out: &[f64], hz, from| level(out, hz, from, from + 0.3) - level(out, hz, 1.0, 1.3);
    assert!(change(&radio, 60.0, 4.0) < -50.0 && change(&radio, 9_000.0, 4.0) < -30.0);
    // Its own gain, and what the old song is made up by.
    assert!((3.0..7.0).contains(&change(&radio, 1_000.0, 4.0)));
    assert_eq!(radio.len(), (9.5 * RATE as f64) as usize);

    // Left and right in turns: 0.8 a second.
    let pan = play(mix(Style::Pan));
    let sides: Vec<f64> =
        (0..5).map(|n| change(&pan, 1_000.0, 4.0 + 0.25 * f64::from(n))).collect();
    let (low, high) = sides.iter().fold((0.0f64, -99.0f64), |(l, h), x| (l.min(*x), h.max(*x)));
    assert!(low < -9.0 && high > -1.0, "{sides:?}");

    // The noise climbs, and the song thins out under it.
    let riser = play(mix(Style::Riser));
    let noise = |from: f64| {
        let part = &riser[(from * RATE as f64) as usize..((from + 0.2) * RATE as f64) as usize];
        // What is left next to the three tones: how much two samples in a row differ.
        part.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f64>() / part.len() as f64
    };
    assert!(noise(5.3) > 1.2 * noise(1.0), "{} {}", noise(5.3), noise(1.0));
    assert!(change(&riser, 60.0, 5.2) < -20.0);

    // Half a second a beat, the first one at 3.7 s.
    let steady = |t: f64| (TAU * 1_000.0 * t).sin() * 0.7;
    wav(&input, 9.5, steady);
    let cuts = Leaving { beat: Some(0.5), beat_at: Some(0.2), ..mix(Style::Gate) };
    let out = play(cuts);
    let loud = |at: f64| level(&out, 1_000.0, at, at + 0.04) > -13.0;
    for (at, heard) in [(1.0, true), (3.72, true), (3.86, false), (3.97, true), (4.11, false)] {
        assert_eq!(loud(at), heard, "{at}");
    }
    assert!(loud(5.21) && !loud(5.275) && loud(5.335), "quarters");

    // Another note every tenth of a second: thrown back, they come again from the last one.
    let note = |t: f64| 500.0 + 250.0 * ((t * 10.0) as usize % 8) as f64;
    wav(&input, 9.5, |t| (TAU * note(t) * t).sin() * 0.7);
    let out = play(mix(Style::Backspin));
    // From 5.6 s, for one second.
    // The song goes on until then, only made up by its lift.
    let up = level(&out, note(5.55), 5.51, 5.59) - level(&out, note(3.05), 3.01, 3.09);
    assert!((2.0..3.1).contains(&up), "{up}");
    let first = &out[(5.6 * RATE as f64) as usize..(5.7 * RATE as f64) as usize];
    let crossings = first.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    assert!(crossings > 200, "faster than any note of the song: {crossings}");
    let silent = (6.65 * RATE as f64) as usize;
    assert!(out[silent..].iter().all(|x| x.abs() < 1e-3), "then nothing");
    assert!(out.len().abs_diff((9.5 * RATE as f64) as usize) < RATE / 100, "{}", out.len());
}

/// How often a tone goes round in a second, between two instants.
fn pitch(samples: &[f64], from: f64, to: f64) -> f64 {
    let part = &samples[(from * RATE as f64) as usize..(to * RATE as f64) as usize];
    part.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64 / (to - from)
}

/// The most a sample differs from what its neighbours announce: a click stands out.
fn roughest(samples: &[f64], from: f64, to: f64) -> f64 {
    let part = &samples[(from * RATE as f64) as usize..(to * RATE as f64) as usize];
    part.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0.0, f64::max)
}

#[test]
fn one_turntable_stops_and_the_other_starts_where_the_song_would_be() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 12.0, |t| (TAU * 440.0 * t).sin() * 0.7);
    let as_is = render(dir.path(), &input, "anull");
    for format in ["s16", "flt"] {
        // From 2 s, for 8: the brake goes from 6.96 to 8.72 s.
        let l = Leaving { fade: 8.0, ..leaving(Style::BrakeEcho) };
        let old = render(dir.path(), &input, &graph::outgoing(&sound(format), l));
        assert!(old.len().abs_diff(as_is.len()) < RATE / 100, "{} {}", old.len(), as_is.len());
        assert!((pitch(&old, 1.0, 2.0) - 440.0).abs() < 2.0);
        assert!((pitch(&old, 7.74, 7.94) - 220.0).abs() < 18.0, "{}", pitch(&old, 7.74, 7.94));
        assert!(old[(8.8 * RATE as f64) as usize..].iter().all(|x| x.abs() < 1e-3));

        // The other starts at 3.6 s and is where it should be from 5.52 s on.
        let new = graph::incoming(&sound(format), 2.0, 8.0, Style::Decks, None, false);
        let new = render(dir.path(), &input, &new);
        assert!(new[..(3.59 * RATE as f64) as usize].iter().all(|x| x.abs() < 1e-3));
        assert!((pitch(&new, 4.46, 4.66) - 220.0).abs() < 25.0, "{}", pitch(&new, 4.46, 4.66));
        let from = (9.0 * RATE as f64) as usize;
        let apart = (from..from + RATE).map(|i| (new[i] - as_is[i]).abs()).fold(0.0, f64::max);
        assert!(apart < 0.01, "{apart}");

        let plain = roughest(&as_is, 1.0, 2.0);
        let (a, b) = (roughest(&old, 2.5, 9.5), roughest(&new, 2.8, 9.0));
        assert!(a.max(b) < 1.3 * plain, "{format}: {plain} {a} {b}");
    }
}

/// Space, tape echo and both brakes: nothing before the mix, heard after the song has gone, and
/// never one step from sound to silence.
#[test]
fn the_new_effects_die_away_and_are_never_cut() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    let player = Player::new(dir.path().to_str().unwrap()).unwrap();
    let option = crate::afir_normalization(&player.decks).unwrap();
    let (_, flavor) = Picker::new(|| 0.5).next(Ask::default());
    // When the song itself is no longer there, in shares of the mix.
    let gone = [
        (Style::Space, 0.85),
        (Style::TapeEcho, 0.77),
        (Style::BrakeEcho, 0.88),
        (Style::Decks, 0.86),
        (Style::Wave, 0.76),
    ];
    for (style, gone) in gone {
        // Space darkens on its way: what is left at the end is low.
        let hz = if style == Style::Space { 250.0 } else { 700.0 };
        wav(&input, 11.0, |t| (TAU * hz * t).sin() * 0.5);
        let bytes = graph::response(RATE as u32, &flavor, style, 0.375);
        let path = keep_response(&player.decks, &bytes).unwrap();
        let shape = style.shape(8.0, 0.0);
        let l = Leaving { fade: 8.0, shape, response: Some((&path, option)), ..leaving(style) };
        let mut out = render(dir.path(), &input, &graph::outgoing(&sound("s16"), l));
        // The volume of the deck goes with it.
        for (i, x) in out.iter_mut().enumerate() {
            let p = (i as f64 / RATE as f64 - 2.0) / 8.0;
            *x *= shape.unwrap().old_gain(p.clamp(0.0, 1.0));
        }
        let loud = |from: f64| {
            let from = (from * RATE as f64) as usize;
            let part = &out[from..from + RATE / 5];
            10.0 * (part.iter().map(|x| x * x).sum::<f64>() / part.len() as f64).max(1e-8).log10()
        };
        let full = loud(1.0);
        assert!((loud(1.7) - full).abs() < 0.2, "{style:?}: nothing before the mix");
        let after = loud(2.0 + 8.0 * gone + 0.1) - full;
        assert!((-38.0..0.0).contains(&after), "{style:?} rings on: {after}");
        assert!(loud(9.75) < full - 40.0, "{style:?}: {}", loud(9.75) - full);
        let levels: Vec<f64> = (0..75).map(|n| loud(2.0 + 0.1 * f64::from(n))).collect();
        // 30 dB under the song nobody hears how fast the rest goes, with the new one on top.
        let heard = levels.windows(4).filter(|w| w[0] > full - 30.0);
        let step = heard.map(|w| w[0] - w[3]).fold(0.0, f64::max);
        assert!(step < 26.0, "{style:?} falls {step} dB at once: {levels:.0?}");
        let plain = roughest(&out, 1.0, 1.9);
        // The volumes move 5 ms at a time, on a song that is up to 3 dB louder.
        let rough = roughest(&out, 2.0, 9.9);
        // The sea is noise all along.
        let smooth = style == Style::Wave || rough < 1.42 * (2.5 * plain + 4e-3);
        assert!(smooth, "{style:?} clicks: {plain} {rough}");
    }
}

/// "Some effects are very abrupt and cut all of a sudden": the curtain was gone from one second to
/// the next and the wave took the song from under it at once.
#[test]
fn the_effects_that_play_fade_little_by_little_to_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    let player = Player::new(dir.path().to_str().unwrap()).unwrap();
    let option = crate::afir_normalization(&player.decks).unwrap();
    let (_, flavor) = Picker::new(|| 0.5).next(Ask::default());
    // Tones all over the middle, where the ear is.
    wav(&input, 11.0, |t| {
        (0..8).map(|n| (TAU * 260.0 * 1.4f64.powi(n) * t).sin()).sum::<f64>() / 9.0
    });
    for style in [Style::Curtain, Style::Wave] {
        let bytes = graph::response(RATE as u32, &flavor, style, 0.375);
        let path = keep_response(&player.decks, &bytes).unwrap();
        let shape = style.shape(8.0, 0.0);
        let l = Leaving { fade: 8.0, shape, response: Some((&path, option)), ..leaving(style) };
        let out = render(dir.path(), &input, &graph::outgoing(&sound("s16"), l));
        // Every twentieth of the mix, with the volume of the deck.
        let loud = |n: usize| {
            let from = 2 * RATE + n * 8 * RATE / 20;
            let part = out[from..from + 8 * RATE / 20].iter().enumerate();
            let sum: f64 = part
                .map(|(i, x)| {
                    x * shape.unwrap().old_gain((n * 8 * RATE / 20 + i) as f64 / (8 * RATE) as f64)
                })
                .map(|x| x * x)
                .sum();
            10.0 * (sum / (8 * RATE / 20) as f64).max(1e-9).log10()
        };
        let levels: Vec<f64> = (0..19).map(|n| loud(n) - loud(0)).collect();
        let steepest =
            levels.windows(2).map(|w| w[0].max(-25.0) - w[1].max(-25.0)).fold(0.0, f64::max);
        assert!(steepest < 9.0, "{style:?} falls {steepest} dB in a twentieth: {levels:.0?}");
        assert!(levels[17] > -20.0 && levels[18] < -18.0, "{style:?}: {levels:.0?}");
    }
}

/// The middle of the old song goes to both sides, turned over in one ear, and leaves its place to the
/// new one; before the mix it is as it was.
#[test]
fn a_curtain_opens_to_both_sides_and_leaves_the_middle() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    let player = Player::new(dir.path().to_str().unwrap()).unwrap();
    let option = crate::afir_normalization(&player.decks).unwrap();
    let (_, flavor) = Picker::new(|| 0.5).next(Ask::default());
    wav(&input, 11.0, tones);
    let bytes = graph::response(RATE as u32, &flavor, Style::Curtain, 0.375);
    let path = keep_response(&player.decks, &bytes).unwrap();
    let shape = Style::Curtain.shape(8.0, 0.0);
    let response = Some((path.as_path(), option));
    let l = Leaving { fade: 8.0, shape, response, ..leaving(Style::Curtain) };
    let graph = graph::outgoing(&sound("s16"), l);
    // What `render` gives is the left ear: here it is made of the middle, and then of the sides.
    let middle = render(dir.path(), &input, &format!("{graph},pan=stereo|c0=0.5*c0+0.5*c1|c1=c1"));
    let sides = render(dir.path(), &input, &format!("{graph},pan=stereo|c0=0.5*c0-0.5*c1|c1=c1"));
    let loud = |out: &[f64], from: f64| {
        let part = &out[(from * RATE as f64) as usize..((from + 0.5) * RATE as f64) as usize];
        10.0 * (part.iter().map(|x| x * x).sum::<f64>() / part.len() as f64).max(1e-9).log10()
    };
    assert!((loud(&middle, 1.0) - loud(&sides, 1.0) - 9.5).abs() < 0.3, "as it was");
    assert!(loud(&sides, 7.0) > loud(&middle, 7.0) + 6.0, "{}", loud(&middle, 7.0));
    assert!(loud(&sides, 7.0) > loud(&middle, 1.0) - 9.0, "it is still heard");
}

/// The wave is as loud as the song it covers, comes and goes little by little, and a silent song has
/// none.
#[test]
fn a_wave_follows_the_level_of_the_song() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    let l = Leaving { fade: 8.0, shape: Style::Wave.shape(8.0, 0.0), ..leaving(Style::Wave) };
    let graph = graph::outgoing(&sound("s16"), l);
    let noise = |gain: f64| {
        wav(&input, 11.0, |t| (TAU * 220.0 * t).sin() * gain);
        let out = render(dir.path(), &input, &graph);
        // What is not the tone.
        [1.0, 5.0, 7.0, 9.5].map(|from| {
            let part = &out[(from * RATE as f64) as usize..((from + 0.3) * RATE as f64) as usize];
            let turn = 2.0 * (TAU * 220.0 / RATE as f64).cos();
            let left = part.windows(3).map(|w| (w[2] - turn * w[1] + w[0]).powi(2)).sum::<f64>();
            10.0 * (left / part.len() as f64).max(1e-12).log10()
        })
    };
    let (loud, quiet, none) = (noise(0.6), noise(0.15), noise(0.0));
    assert!(loud[2] > loud[1] + 6.0 && loud[2] > loud[0] + 20.0 && loud[2] > loud[3] + 15.0);
    assert!((loud[2] - quiet[2] - 12.0).abs() < 2.0, "{loud:?} {quiet:?}");
    assert!(none[2] < quiet[2] - 40.0, "{none:?}");
}

/// The two effects of DJ Pro on the song that ends, in a plain DJ transition: nothing at first, and
/// then little by little.
#[test]
fn an_air_and_a_swirl_come_little_by_little_over_the_old_song() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 11.0, |t| 0.5 * ((TAU * 400.0 * t).sin() + (TAU * 3_000.0 * t).sin()));
    let of = |style: Style, gentle| {
        let l = Leaving { shape: style.shape(6.0, 0.0), gentle, ..leaving(style) };
        render(dir.path(), &input, &graph::outgoing(&sound("s16"), l))
    };
    let at = |song: &[f64], hz, at: f64| level(song, hz, at, at + 0.1);
    for style in [Style::Air, Style::Swirl] {
        let song = of(style, false);
        for hz in [400.0, 3_000.0] {
            assert!((at(&song, hz, 2.0) - at(&song, hz, 1.0)).abs() < 0.3, "{style:?}");
            let way: Vec<f64> = (0..60).map(|i| at(&song, hz, 2.0 + f64::from(i) * 0.1)).collect();
            // The hole of a swirl goes right through a tone.
            let most = if style == Style::Swirl { 12.0 } else { 4.0 };
            assert!(way.windows(2).all(|w| (w[1] - w[0]).abs() < most), "{style:?} {way:.0?}");
        }
    }
    let air = of(Style::Air, false);
    assert!(at(&air, 400.0, 6.0) < at(&air, 3_000.0, 6.0) - 6.0);
    assert!(at(&of(Style::Air, true), 400.0, 6.0) > at(&air, 400.0, 6.0) + 3.0);
    let swirl = of(Style::Swirl, false);
    let round = (0..40).map(|i| at(&swirl, 400.0, 4.0 + f64::from(i) * 0.1));
    let (low, high) = round.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
    assert!(high - low > 8.0, "{low} {high}");
}

#[test]
fn a_mix_lasts_whole_bars_of_the_song_that_comes() {
    let grid = |bpm| Some(Grid { bpm, beat_ms: 500.0, bar: true, bent: false });
    let song = |intro, ending, genre| Side {
        facts: Facts { intro, ending, ..Facts::default() },
        genre,
        kind: Kind::default(),
        seen: false,
    };
    let any = Side::default();
    let near = |fade: f64, duration: f64, out: &Side, next: &Side, secs: f64| {
        let got = mix_length(fade, duration, None, out, next);
        assert!((got - secs).abs() < 0.01, "{got} instead of {secs}");
    };
    near(5.0, 200.0, &any, &any, 16.0);
    let slow = song(grid(95.0), grid(95.0), Genre::Unknown);
    near(5.0, 200.0, &any, &song(grid(120.0), None, Genre::Unknown), 16.0);
    near(5.0, 200.0, &song(None, grid(95.0), Genre::Unknown), &slow, 15.158);
    // Beats that cannot meet.
    near(5.0, 200.0, &song(None, grid(120.0), Genre::Unknown), &slow, 15.158);
    near(5.0, 200.0, &slow, &any, 15.158);
    near(5.0, 200.0, &any, &song(grid(70.0), None, Genre::Soft), 17.143);
    near(18.0, 200.0, &any, &any, 18.0);
    near(5.0, 90.0, &any, &slow, 11.25);
    near(5.0, 40.0, &any, &any, 5.0);
    assert_eq!(mix_length(5.0, 200.0, Some(30.0), &any, &slow), 7.5);
    assert_eq!((manual_length(5.0, None), manual_length(12.0, None)), (10.0, 12.0));
    let pro = |fade, brief| manual_length(fade, Some(brief));
    assert_eq!((pro(5.0, false), pro(25.0, false)), (24.0, 25.0));
    assert_eq!((pro(5.0, true), pro(18.0, true)), (13.0, 18.0));
}

/// Two silent outputs that keep real time, as in the crossfade tests.
fn decks(dir: &std::path::Path) -> Player {
    let p = Player::new(dir.to_str().unwrap()).unwrap();
    p.set_crossfade(Some(3.0));
    p.set_dj(true);
    p.mpv().set_property("ao", "null").unwrap();
    p.idle_mpv().unwrap().set_property("ao", "null").unwrap();
    p
}

fn wait_for(what: &str, secs: f64, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs_f64(secs);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn drum(bpm: f64) -> impl Fn(f64) -> f64 {
    move |t| {
        let since = t % (60.0 / bpm);
        (since * 60.0 * TAU).sin() * (-since * 18.0).exp()
    }
}

#[test]
fn the_end_of_a_song_is_mixed_on_the_beat_and_leaves_no_trace() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    wav(path(0).as_ref(), 14.0, drum(120.0));
    wav(path(1).as_ref(), 20.0, drum(123.0));
    let mut p = decks(dir.path());
    let mut events = p.take_events().unwrap();
    let grid = |bpm, beat_ms| Some(Grid { bpm, beat_ms, bar: false, bent: false });
    let out = Facts { tail_ms: Some(0.0), ending: grid(120.0, 0.0), ..Facts::default() };
    let next = Facts { lead_ms: Some(600.0), intro: grid(123.0, 0.0), ..Facts::default() };
    let track = |facts| Track { facts: Some(facts), genre: Genre::Rock, ..Track::default() };
    p.set_dj_track(&path(0), track(out));
    p.set_dj_track(&path(1), track(next));
    p.load(&path(0), &Default::default(), None, Some(5.0), false).unwrap();
    p.play().unwrap();
    p.enqueue(&path(1)).unwrap();

    wait_for("the mix", 12.0, || p.is_crossfading());
    let incoming = p.mpv().clone();
    let outgoing = p.decks.mpv(p.decks.idle_deck()).unwrap().clone();
    let af = |mpv: &Mpv| mpv.get_property::<String>("af").unwrap();
    assert!(af(&incoming).contains("@dj") && af(&outgoing).contains("@dj"));
    assert!((incoming.get_property::<f64>("speed").unwrap() - 120.0 / 123.0).abs() < 1e-6);
    let beats = plan::natural(5.0, 14.0, 3.0, &side(track(out)), &side(track(next)), true).beats;
    let beats = beats.unwrap();
    // However late a busy computer started the new song.
    std::thread::sleep(Duration::from_millis(500));
    wait_for("the beats together", 2.0, || {
        let (a, b) = (position(&outgoing).unwrap(), position(&incoming).unwrap());
        beats.error(a, b).abs() < 0.015
    });

    wait_for("the end of the mix", 5.0, || !p.is_crossfading());
    // A tempo of its own again. Its filters have nothing left to do, and taking them off would
    // skip a moment of the song.
    let deck = p.decks.active.load(Ordering::SeqCst);
    wait_for("its own sound", 5.0, || !p.decks.dj.parts.lock().unwrap()[deck].done.is_empty());
    assert_eq!(incoming.get_property::<f64>("speed").unwrap(), 1.0);
    assert!(af(&incoming).starts_with("@dj:"));
    assert_eq!(af(&outgoing), "");
    // The next one goes behind them, and a mix that does not come leaves them.
    put(&p.decks, deck, "anull".into(), 1.0, false).unwrap();
    assert!(af(&incoming).contains(",@dj2:"));
    clear(&p.decks, deck, None);
    assert!(af(&incoming).starts_with("@dj:") && !af(&incoming).contains("@dj2"));
    // What takes the song out later is not touched by a jump, and what brought it in is.
    put(&p.decks, deck, "anull".into(), 1.0, false).unwrap();
    forget_entry(&p.decks, deck);
    assert!(af(&incoming).starts_with("@dj:") && af(&incoming).contains("anull"));
    clear(&p.decks, deck, None);
    let epoch = put(&p.decks, deck, "anull".into(), 1.0, true).unwrap();
    keep(&p.decks, deck, epoch);
    assert!(af(&incoming).contains("anull"), "it is left on");
    // Without crossfade the next song starts on this deck: nothing may be left.
    strip(&p.decks, deck);
    p.set_crossfade(None);
    let epoch = put(&p.decks, deck, "anull".into(), 1.0, true).unwrap();
    keep(&p.decks, deck, epoch);
    assert_eq!(af(&incoming), "");
    p.set_crossfade(Some(3.0));
    let epoch = put(&p.decks, deck, "anull".into(), 1.0, true).unwrap();
    keep(&p.decks, deck, epoch);
    // Back at its start they would act again.
    p.seek(0.0).unwrap();
    assert_eq!(af(&incoming), "");
    let seen: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(seen.iter().filter(|e| matches!(e, PlayerEvent::TrackEnded)).count(), 1);
    assert_eq!(seen.iter().filter(|e| matches!(e, PlayerEvent::DjMemory(_))).count(), 1);
}

/// Both songs of a DJ Pro mix of nine bars of two seconds, that starts at 2 s, as they come out.
fn live(
    dir: &std::path::Path,
    input: &std::path::Path,
    (style, fx): (Style, Fx),
    apart: bool,
) -> [Vec<f64>; 2] {
    let live = Live { before: 5.0, after: 4.0, apart, fx, ..Live::default() };
    let hall = dir.join("hall.wav");
    let made = match fx {
        Fx::Classic => {
            graph::response(RATE as u32, &Picker::new(|| 0.5).next(Ask::default()).1, style, 0.375)
        }
        _ => graph::live_hall(RATE as u32),
    };
    std::fs::write(&hall, made).unwrap();
    let rings = if fx == Fx::Classic { style.rings() } else { style == Style::Space };
    let hall = rings.then_some((hall.as_path(), "gtype=none"));
    let echo = dir.join("echo.wav");
    std::fs::write(&echo, graph::live_echo(RATE as u32, 0.375)).unwrap();
    let echo = Some((echo.as_path(), "gtype=none"));
    [true, false].map(|leaves| {
        let graph = graph::live(&sound("s16"), &live, style, leaves, (2.0, 18.0), hall, echo);
        render(dir, input, &graph)
    })
}

const PRO: [(Style, Fx); 13] = [
    (Style::LowPass, Fx::Own),
    (Style::Space, Fx::Own),
    (Style::Curtain, Fx::Own),
    (Style::Wave, Fx::Own),
    (Style::LowPass, Fx::Slow),
    (Style::Space, Fx::Air),
    (Style::Curtain, Fx::Swirl),
    (Style::LowPass, Fx::Echo),
    (Style::Space, Fx::Echo),
    (Style::LowPass, Fx::Classic),
    (Style::Space, Fx::Classic),
    (Style::Curtain, Fx::Classic),
    (Style::Wave, Fx::Classic),
];

/// "They have to be mixed little by little, then one of them is lost and the new one is left."
#[test]
fn dj_pro_mixes_both_songs_little_by_little_and_changes_the_bass_on_the_beat() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 24.0, tones);
    let as_is = render(dir.path(), &input, "anull");
    for style in PRO {
        let [old, new] = live(dir.path(), &input, style, false);
        let of =
            |song: &[f64], hz, at: f64| level(song, hz, at, at + 0.4) - level(&as_is, hz, 1.0, 1.4);
        // The new one is heard more and more, and is there well before the change, at 12 s.
        let way = [2.5, 4.5, 7.0, 11.0].map(|at| of(&new, 1_000.0, at));
        // A wave comes and goes on its way.
        let sway = match style {
            (_, Fx::Swirl) => 15.0,
            // The new one is heard as it is, and gets to its level at once.
            (_, Fx::Classic | Fx::Air | Fx::Echo) => 0.1,
            (Style::Wave, _) => 4.0,
            _ => 0.0,
        };
        assert!(way.windows(2).all(|w| w[1] > w[0] - sway), "{style:?} {way:?}");
        assert!(way[0] < -12.0 && way[3] > -7.0, "{style:?} {way:?}");
        // One bass at a time. A single tone comes out of a hall up to 3 dB off.
        let bass =
            [of(&new, 60.0, 11.3), of(&new, 60.0, 12.3), of(&old, 60.0, 8.0), of(&old, 60.0, 12.3)];
        assert!(bass[0] < -16.5 && bass[3] < -15.0, "{style:?} {bass:?}");
        if style.1 == Fx::Air {
            // The body of the old one is going by then, and the new one has all of its own.
            assert!(bass[1] > -3.0 && bass[1] < 4.5, "{style:?} {bass:?}");
        } else {
            // What goes far away has less of its own bass: more so since the effects are noticed.
            let (new, old) = if style.0 == Style::Space { (-7.0, -5.0) } else { (-3.0, -3.0) };
            assert!(bass[1] > new && bass[1] < 4.5 && bass[2] > old, "{style:?} {bass:?}");
        }
        // The old one is lost little by little, and gone at the end.
        if style.1 == Fx::Echo {
            // A tone that never stops piles up in an echo as no music does.
            continue;
        }
        let lost = [11.0, 13.5, 15.0, 16.0].map(|at| of(&old, 1_000.0, at));
        assert!(lost.windows(2).all(|w| w[1] < w[0] + sway), "{style:?} {lost:?}");
        assert!(lost[1] > -14.0 - sway && of(&old, 1_000.0, 17.9) < -30.0, "{style:?} {lost:?}");
        // And nothing is left on the new one.
        assert!(of(&new, 1_000.0, 21.0).abs() < 0.3 && of(&new, 60.0, 21.0).abs() < 0.3);
    }
}

/// "I like both, do not take them away": the effects come one after the other.
#[test]
fn dj_pro_goes_through_all_of_its_effects() {
    let turns: Vec<_> = (0..Fx::TURNS).map(Fx::of_turn).collect();
    for fx in [Fx::Own, Fx::Air, Fx::Slow, Fx::Swirl, Fx::Echo] {
        assert_eq!(turns.iter().filter(|t| t.0 == fx).count(), 2, "{fx:?}");
    }
    // "All the same effects that the normal DJ has, plus the ones we already have."
    for style in [Style::LowPass, Style::Space, Style::Curtain, Style::Wave] {
        assert_eq!(turns.iter().filter(|t| **t == (Fx::Classic, style)).count(), 2, "{style:?}");
    }
    // "So that it does not feel repetitive": nor are two short mixes in a row, nor the last and the
    // first. What is not by the style is heard without it.
    let heard = |(fx, style): (Fx, Style)| (fx.by_style() || fx == Fx::Classic).then_some(style);
    for n in 0..turns.len() {
        let (a, b) = (turns[n], turns[(n + 1) % turns.len()]);
        assert!(a.0 != b.0 && (heard(a).is_none() || heard(a) != heard(b)), "{a:?} {b:?}");
        let (a, b) = ((a.0.in_brief(), a.1), (b.0.in_brief(), b.1));
        assert!(heard(a).is_none() || heard(a) != heard(b), "{a:?} {b:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 24.0, |t| {
        [400.0, 3_000.0, 7_000.0].iter().map(|hz| (TAU * hz * t).sin() / 3.0).sum()
    });
    let of = |song: &[f64], hz, at: f64| level(song, hz, at, at + 0.2);
    // Without its body, just before the change at 12 s.
    let [old, new] = live(dir.path(), &input, (Style::LowPass, Fx::Air), false);
    let thin = |song: &[f64], at| of(song, 3_000.0, at) - of(song, 400.0, at);
    assert!(thin(&old, 11.6) > 3.0 && thin(&new, 11.6).abs() < 3.0 && thin(&old, 15.5) > 6.0);
    // The hole goes by 400 Hz a quarter of a turn away from where it opens.
    let [old, _] = live(dir.path(), &input, (Style::LowPass, Fx::Swirl), false);
    let round = (0..20).map(|i| of(&old, 400.0, 8.0 + f64::from(i) * 0.2) - of(&old, 3_000.0, 1.0));
    let (low, high) = round.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
    assert!(high - low > 8.0, "{low} {high}");
    // "I would like to notice them more": where nothing of its sides is heard, as on a phone, too.
    for style in [Style::LowPass, Style::Curtain, Style::Wave] {
        let [old, new] = live(dir.path(), &input, (style, Fx::Own), false);
        for song in [&old, &new] {
            let darker = of(song, 400.0, 11.6) - of(song, 7_000.0, 11.6);
            assert!(darker > 1.5, "{style:?} {darker}");
        }
        // And the old one goes further in as it is lost.
        let darker = of(&old, 400.0, 15.5) - of(&old, 7_000.0, 15.5);
        assert!(darker > 3.5, "{style:?} {darker}");
    }
    // Nobody who jumps near the end of a song hears a whole effect go by in two seconds.
    let classic = |before, after| Live { before, after, fx: Fx::Classic, ..Live::default() };
    assert_eq!(classic(6.0, 6.0).with_room(24.0).fx, Fx::Classic);
    assert_eq!(classic(2.0, 1.0).with_room(6.0).fx, Fx::Own);
    // The new song lets go of it little by little.
    let (own, slow) = (Live::of(2.0), Live { fx: Fx::Slow, ..Live::of(2.0) });
    assert!(slow.effect(4.2, false) > own.effect(4.2, false) + 0.2);
    for after in [0.3, 0.6, 0.75, 1.0, 1.5, 3.5] {
        let short = Live { after, ..slow };
        assert!(short.effect(after, false) < 0.01 && short.effect(after + 0.5, false) < 0.01);
    }
}

/// "Nothing may come in all of a sudden."
#[test]
fn dj_pro_never_jumps() {
    for (style, live) in PRO
        .into_iter()
        .flat_map(|(style, fx)| [2.0, 2.6, 3.2].map(|bar| (style, Live { fx, ..Live::of(bar) })))
    {
        for leaves in [true, false] {
            let at = |n: u32| f64::from(n) / 50.0 - live.before;
            let end = (live.bars() * 50.0) as u32;
            // The edges fade from and to nothing by themselves.
            for n in 20..end {
                let step =
                    live.level_db(style, at(n + 1), leaves) - live.level_db(style, at(n), leaves);
                assert!(step.abs() < 1.2, "{style:?} {live:?} {leaves} {}: {step}", at(n));
                let effect = live.effect(at(n + 1), leaves) - live.effect(at(n), leaves);
                assert!(effect.abs() < 0.08, "{live:?} {leaves} {}: {effect}", at(n));
            }
        }
        if live.fx == Fx::Classic {
            continue;
        }
        // "Where do DJs put it?": on the song that goes, over its last phrase. Both are in it together
        // only in the two whose endings had to stay.
        let both = matches!(live.fx, Fx::Own | Fx::Slow);
        let new = if both { live.effect(-1.0, true) } else { 0.0 };
        assert_eq!(live.effect(-1.0, false), new);
        assert!(live.effect(-4.3, true) < 0.01);
        assert!(live.effect(live.after, true) > 0.99 && live.effect(live.after, false) < 0.01);
        assert!((0.9..1.3).contains(&live.sum(style, 0.6, (1.0, 1.0))));
    }
}

/// "They are both too low": they are together at the same level for most of the mix, then the old one
/// goes, and the effect is let go of last.
#[test]
fn dj_pro_keeps_both_songs_equally_loud_before_one_goes() {
    for fx in [Fx::Own, Fx::Slow, Fx::Echo] {
        let live = Live { fx, ..Live::of(2.0) };
        let at = |v, leaves| live.level_db(Style::LowPass, v, leaves);
        let even = (0..240).filter(|n| {
            let v = f64::from(*n) / 20.0 - live.before;
            let (old, new) = (at(v, true), at(v, false));
            (old - new).abs() < 3.0 && old.min(new) > -1.0
        });
        let secs = even.count() as f64 * 2.0 / 20.0;
        assert!(secs >= 8.0, "{fx:?} {secs}");
        // Lost by then, with the new one still inside the effect.
        assert!(live.edge(0.62 * live.after, true) == 0.0);
        assert!(fx == Fx::Echo || live.effect(0.62 * live.after, false) > 0.3, "{fx:?}");
    }
}

/// The echo is thrown on the last two beats before the new song takes the lead, and not sooner.
#[test]
fn the_echo_of_dj_pro_is_thrown_on_the_last_two_beats() {
    let live = Live { fx: Fx::Echo, ..Live::of(2.0) };
    assert_eq!(live.echo(-0.5), (0.0, 1.0));
    assert_eq!(live.echo(0.0), (0.6, 1.0));
    assert_eq!(live.echo(live.after).1, 0.0);
}

/// It is heard as the old song fades away, always well under what that was, and it is gone almost
/// with it: left by itself it was too much (the person, 2027-01-01).
#[test]
fn the_echo_of_dj_pro_is_soft_and_goes_with_the_old_song() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 24.0, tones);
    let [echo, without] = [Fx::Echo, Fx::Own].map(|fx| {
        let [old, _] = live(dir.path(), &input, (Style::LowPass, fx), false);
        move |at: f64| level(&old, 1_000.0, at, at + 0.4)
    });
    // The change is at 12 s, and the old song is gone at 17. A tone piles up in an echo as no music
    // does, and even so there is not much left of it by then.
    let song = without(8.0);
    assert!(echo(16.0) > without(16.0) + 3.0, "{} {}", echo(16.0), without(16.0));
    assert!(echo(17.0) < song - 15.0, "{} {song}", echo(17.0));
    assert!(echo(18.6) < song - 60.0, "{} {song}", echo(18.6));
}

/// Salsa, merengue and a change of genre: shorter, and always with the echo.
#[test]
fn dj_pro_keeps_two_rhythms_together_only_for_a_moment() {
    let kind = |style, family| Kind { style: Some(style), family: Some(family) };
    let (salsa, bachata) = (kind("salsa", "tropical"), kind("bachata", "tropical"));
    let (reggaeton, trap) = (kind("reggaeton", "urbano"), kind("trap", "urbano"));
    let any = Kind::default();
    for (a, b) in [(salsa, salsa), (any, salsa), (bachata, salsa), (bachata, reggaeton)] {
        assert!(a.brief(b) && b.brief(a), "{a:?} {b:?}");
    }
    for (a, b) in [(bachata, bachata), (reggaeton, trap), (any, trap), (any, any)] {
        assert!(!a.brief(b) && !b.brief(a), "{a:?} {b:?}");
    }
    let side = |kind| Side { kind, ..Side::default() };
    let lasts = |a, b| {
        let plan = plan::pro(0.0, 200.0, Some(200.0), &side(a), &side(b), true).unwrap();
        (plan.fade, plan.start + plan.fade)
    };
    assert_eq!((lasts(any, any), lasts(salsa, any)), ((24.0, 180.0), (13.0, 180.0)));
}

#[test]
fn every_dj_pro_mix_lasts_about_the_same() {
    for bpm in 70..=140 {
        let bar = 240.0 / f64::from(bpm);
        let secs = Live::of(bar).bars() * bar;
        assert!((23.0..25.0).contains(&secs), "{bpm}: {secs}");
        let secs = Live::brief(bar).bars() * bar;
        assert!((12.0..14.1).contains(&secs), "{bpm}: {secs}");
    }
}

/// With hardly anything left of the old song.
#[test]
fn a_very_short_dj_pro_mix_is_still_one() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 6.0, tones);
    let live = Live { before: 0.3, after: 0.45, apart: true, ..Live::default() };
    for leaves in [true, false] {
        let graph =
            graph::live(&sound("s16"), &live, Style::LowPass, leaves, (2.0, 1.5), None, None);
        assert!(!render(dir.path(), &input, &graph).is_empty());
    }
}

/// One whose beat cannot meet the other's waits without its drums, but is heard.
#[test]
fn dj_pro_leaves_no_hole_between_two_beats_that_cannot_meet() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 24.0, tones);
    let as_is = render(dir.path(), &input, "anull");
    for style in PRO {
        let [_, new] = live(dir.path(), &input, style, true);
        let held = level(&new, 1_000.0, 9.0, 9.4) - level(&as_is, 1_000.0, 1.0, 1.4);
        assert!((-9.0..4.5).contains(&held), "{style:?} {held}");
    }
    // The bass of the old song stays until the new one brings its own: the change is at 12 s.
    let [old, new] = live(dir.path(), &input, PRO[0], true);
    for n in -6..6 {
        let at = 12.0 + f64::from(n) / 2.0;
        let bass = |song| 10f64.powf(level(song, 60.0, at, at + 0.2) / 10.0);
        let held = 10.0 * (bass(&old) + bass(&new)).log10() - level(&as_is, 60.0, 1.0, 1.2);
        assert!(held > -6.0, "{at}: {held}");
    }
}

#[test]
fn dj_pro_lets_the_next_song_in_already_under_way() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    wav(path(0).as_ref(), 60.0, drum(120.0));
    wav(path(1).as_ref(), 125.0, drum(123.0));
    let p = decks(dir.path());
    p.set_dj_pro(true);
    let beat = |bpm, beat_ms| Some(Grid { bpm, beat_ms, bar: true, bent: false });
    let takeoff_ms = 80.0 * 60_000.0 / 123.0;
    let pro = Pro {
        exit: beat(120.0, 10_000.0),
        solid_ms: 0.0,
        enter: beat(123.0, takeoff_ms),
        takeoff_ms,
        ..Pro::default()
    };
    let track = |tail_ms| Track {
        facts: Some(Facts { tail_ms, pro: Some(pro), ..Facts::default() }),
        ..Track::default()
    };
    p.set_dj_track(&path(0), track(Some(0.0)));
    p.set_dj_track(&path(1), track(None));
    // The phrase ends at 50 s, and the mix starts five bars before.
    p.load(&path(0), &Default::default(), None, Some(31.0), false).unwrap();
    p.play().unwrap();
    p.enqueue(&path(1)).unwrap();
    wait_for("the mix", 14.0, || p.is_crossfading());
    let incoming = p.mpv().clone();
    let outgoing = p.decks.mpv(p.decks.idle_deck()).unwrap().clone();
    let ratio = 120.0 / 123.0;
    std::thread::sleep(Duration::from_millis(500));
    wait_for("the beats together", 3.0, || {
        let (a, b) = (position(&outgoing).unwrap(), position(&incoming).unwrap());
        let ahead = (takeoff_ms / 1000.0 - b) / ratio - (50.0 - a);
        (39.9..44.0).contains(&a) && ahead.abs() < 0.015
    });
}

#[test]
fn dj_pro_lets_in_under_way_a_song_picked_by_hand() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    // Nobody has measured the second one, whose drums start at its second 40.
    let beat = drum(120.0);
    let late = |t: f64| if t < 40.0 { beat(t) * 0.02 } else { beat(t) };
    wav(path(0).as_ref(), 125.0, drum(120.0));
    wav(path(1).as_ref(), 125.0, late);
    wav(path(2).as_ref(), 125.0, drum(120.0));
    let p = decks(dir.path());
    p.set_dj_pro(true);
    (0..3).for_each(|n| p.set_dj_track(&path(n), Track { secs: Some(125.0), ..Track::default() }));
    p.load(&path(0), &Default::default(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("the first song", 3.0, || p.clock().is_some_and(|t| t > 0.5));
    assert!(p.load_fading(&path(1), &Default::default(), None, None, false).unwrap());
    wait_for("the mix", 8.0, || p.is_crossfading());
    // Its drums play by the time it takes over.
    wait_for("the new song", 1.0, || p.clock().is_some_and(|t| (42.0..62.0).contains(&t)));
    // Going back asks for the beginning, and is not waited for as long.
    let lasts = |start| p.decks.dj.manual_length(&path(1), &path(2), start, 3.0);
    assert_eq!((lasts(None), lasts(Some(0.0))), (24.0, 10.0));
    std::thread::sleep(Duration::from_millis(300));
    assert!(p.load_fading(&path(2), &Default::default(), None, Some(0.0), false).unwrap());
    wait_for("the song from its start", 4.0, || {
        p.is_crossfading() && p.clock().is_some_and(|t| t < 2.0)
    });
}

/// "Aura does not detect how fast the songs go": one is changed in the middle, where nobody had
/// measured it, for one nobody had heard, far from its tempo.
#[test]
fn a_change_by_hand_hears_both_beats_and_moves_both_songs() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    wav(path(0).as_ref(), 125.0, drum(120.0));
    wav(path(1).as_ref(), 125.0, drum(100.0));
    let p = decks(dir.path());
    p.set_dj_pro(true);
    (0..2).for_each(|n| p.set_dj_track(&path(n), Track { secs: Some(125.0), ..Track::default() }));
    p.load(&path(0), &Default::default(), None, Some(55.0), false).unwrap();
    p.play().unwrap();
    wait_for("the first song", 3.0, || p.clock().is_some_and(|t| t > 55.5));
    assert!(p.load_fading(&path(1), &Default::default(), None, None, false).unwrap());
    wait_for("the mix", 6.0, || p.is_crossfading());
    let incoming = p.mpv().clone();
    let outgoing = p.decks.mpv(p.decks.idle_deck()).unwrap().clone();
    let speed = |m: &Mpv| m.get_property::<f64>("speed").unwrap();
    // How many seconds apart two beats are heard, each song at its own.
    let apart = || {
        let (a, b) = (position(&outgoing).unwrap(), position(&incoming).unwrap());
        let (a, b) = (a * 2.0, b * 100.0 / 60.0);
        ((b - a) - (b - a).round()) * 0.5
    };
    std::thread::sleep(Duration::from_millis(500));
    wait_for("the beats together", 4.0, || apart().abs() < 0.015);
    // Half way each has gone its part, and they are still together.
    wait_for("both on the move", 8.0, || (0.89..0.94).contains(&speed(&outgoing)));
    let ratio = speed(&incoming) / speed(&outgoing);
    assert!((1.1..1.3).contains(&ratio), "{ratio}");
    wait_for("the beats still together", 2.0, || apart().abs() < 0.02);
    wait_for("the end of the mix", 20.0, || !p.is_crossfading());
    assert_eq!(speed(&incoming), 1.0);
}

/// A skip can come while the end of the song is being made ready: neither takes the other's file.
#[test]
fn an_effect_keeps_its_file_until_it_is_long_past() {
    let dir = tempfile::tempdir().unwrap();
    let p = decks(dir.path());
    let first = keep_response(&p.decks, b"one").unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let second = keep_response(&p.decks, b"two").unwrap();
    assert_ne!(first, second);
    assert_eq!(std::fs::read(&first).unwrap(), b"one");
    let long_ago = std::time::SystemTime::now() - 2 * RESPONSE_KEPT;
    let file = std::fs::File::options().write(true).open(&first).unwrap();
    file.set_modified(long_ago).unwrap();
    drop(file);
    std::thread::sleep(Duration::from_millis(5));
    keep_response(&p.decks, b"three").unwrap();
    assert!(!first.exists() && second.exists());
}

/// With a music video only the sound is mixed: its picture is never slowed down nor sped up to meet
/// a beat, not even when it comes into view half way.
#[test]
fn a_video_is_mixed_without_touching_its_picture() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    wav(path(0).as_ref(), 14.0, drum(120.0));
    wav(path(1).as_ref(), 20.0, drum(127.0));
    let grid = |bpm| Some(Grid { bpm, beat_ms: 0.0, bar: false, bent: false });
    let track = |facts| Track { facts: Some(facts), genre: Genre::Rock, ..Track::default() };
    let ending = Facts { tail_ms: Some(0.0), ending: grid(120.0), ..Facts::default() };
    let intro = Facts { intro: grid(127.0), ..Facts::default() };
    let mix = |seen_before: bool| {
        // Its own cache, as every running app has.
        let cache = tempfile::tempdir().unwrap();
        let p = decks(cache.path());
        let both = [0, 1].map(|n| p.decks.mpv(n).unwrap().clone());
        for m in &both {
            m.set_property("vo", "null").unwrap();
        }
        p.set_dj_track(&path(0), track(ending));
        p.set_dj_track(&path(1), track(intro));
        for n in 0..2 {
            p.set_video_for(&path(n), "av://lavfi:testsrc2=size=320x180:rate=25:duration=30");
        }
        p.set_video_visible(seen_before);
        p.load(&path(0), &Default::default(), None, Some(7.0), false).unwrap();
        p.play().unwrap();
        p.enqueue(&path(1)).unwrap();
        wait_for("the mix", 9.0, || p.is_crossfading());
        let incoming = p.mpv().clone();
        let speed = || incoming.get_property::<f64>("speed").unwrap();
        assert!(incoming.get_property::<String>("af").unwrap().contains("@dj"), "it is mixed");
        if !seen_before {
            assert_ne!(speed(), 1.0, "unseen, it goes on the beat");
            p.set_video_visible(true);
            wait_for("its own speed", 1.0, || speed() == 1.0);
        }
        let shown = || incoming.get_property::<i64>("video-out-params/w").is_ok();
        wait_for("the new picture", 2.0, shown);
        wait_for("the end of the mix", 6.0, || {
            assert_eq!(speed(), 1.0);
            !p.is_crossfading()
        });
        wait_for("its own sound", 5.0, || {
            assert_eq!(speed(), 1.0);
            let parts = p.decks.dj.parts.lock().unwrap();
            parts.iter().any(|part| !part.done.is_empty())
        });
        assert!(shown());
        p.stop().unwrap();
    };
    std::thread::scope(|s| {
        s.spawn(|| mix(true));
        s.spawn(|| mix(false));
    });
}

/// The switch is in the player bar, so it is pressed with a song on: only the next change hears it.
#[test]
fn the_switch_leaves_the_song_playing_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    (0..2).for_each(|n| wav(path(n).as_ref(), 20.0, tones));
    let p = decks(dir.path());
    p.set_dj(false);
    p.set_crossfade(None);
    p.load(&path(0), &Default::default(), None, None, false).unwrap();
    p.play().unwrap();
    let mpv = p.mpv().clone();
    wait_for("the song", 3.0, || position(&mpv).is_some_and(|t| t > 0.3));
    let sound = || {
        ["af", "volume", "speed", "path", "pause"]
            .map(|name| mpv.get_property::<String>(name).unwrap_or_default())
    };
    let before = sound();
    for on in [true, false, true] {
        let at = position(&mpv).unwrap();
        p.set_dj(on);
        p.set_crossfade(on.then_some(3.0));
        if on {
            p.enqueue(&path(1)).unwrap();
        }
        wait_for("the song going on", 2.0, || position(&mpv).is_some_and(|t| t > at + 0.3));
        assert!(position(&mpv).unwrap() < at + 1.5, "no jump");
        assert_eq!(sound(), before);
        assert!(!p.is_crossfading());
    }
}

/// The effects that need a room, a clock or the speed, one song after another on the same decks,
/// with the sound of Android off and on.
#[test]
fn every_effect_leaves_the_decks_as_it_found_them() {
    std::thread::scope(|s| {
        s.spawn(|| every_effect(false));
        s.spawn(|| every_effect(true));
    });
}

/// The mix comes after the sound of Android and does to it what it does to the plain song.
#[test]
fn a_mix_does_the_same_to_the_sound_of_android() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    // Quiet enough for its limiter to stay out of it.
    wav(&input, 14.0, |t| tones(t) * 0.2);
    let android = crate::android_sound::filter(
        crate::android_sound::Source::new(RATE as u32, "flac"),
        (0.0, 0.0),
    );
    let (plain, heard) =
        (render(dir.path(), &input, "anull"), render_chain(dir.path(), &input, &android));
    assert_eq!(plain.len(), heard.len());
    for style in [Style::LowPass, Style::Space, Style::Decks] {
        let shape = style.shape(10.0, 0.0).map(|s| s.one_voice(0.68));
        for graph in [
            graph::incoming(&sound("s16"), 2.0, 10.0, style, shape, false),
            graph::outgoing(&sound("s16"), leaving(Style::LowPass)),
        ] {
            let alone = render(dir.path(), &input, &graph);
            let chain = format!("{android},@dj:lavfi=graph=%{}%{graph}", graph.len());
            let both = render_chain(dir.path(), &input, &chain);
            assert_eq!(both.len(), alone.len(), "{style:?}");
            for hz in [60.0, 1_000.0, 9_000.0] {
                for at in [1.0, 3.0, 5.0, 7.0, 10.0, 13.0] {
                    let change = |out: &[f64], of: &[f64]| {
                        level(out, hz, at, at + 0.3) - level(of, hz, at, at + 0.3)
                    };
                    let (with, without) = (change(&both, &heard), change(&alone, &plain));
                    // Under that there is nothing left to hear.
                    if with.max(without) > -40.0 {
                        assert!(
                            (with - without).abs() < 0.5,
                            "{style:?} {hz} Hz at {at}: {with} for {without}"
                        );
                    }
                }
            }
        }
    }
}

fn every_effect(android: bool) {
    let dir = tempfile::tempdir().unwrap();
    let styles = [
        Style::Echo,
        Style::TapeStop,
        Style::LoopRoll,
        Style::Reverb,
        Style::LowPassEcho,
        Style::Radio,
        Style::Jet,
        Style::Pan,
        Style::Gate,
        Style::Riser,
        Style::Backspin,
        Style::Space,
        Style::TapeEcho,
        Style::BrakeEcho,
        Style::Decks,
        Style::Air,
        Style::Swirl,
    ];
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    let p = decks(dir.path());
    p.set_crossfade(Some(3.0));
    p.set_android_sound(android).unwrap();
    for n in 0..=styles.len() {
        wav(path(n).as_ref(), 8.0, drum(180.0));
    }
    p.load(&path(0), &Default::default(), None, None, false).unwrap();
    p.play().unwrap();
    for (n, style) in styles.into_iter().enumerate() {
        let from = p.decks.active.load(Ordering::SeqCst);
        let get = |name: &str| p.decks.mpv(from).unwrap().get_property::<String>(name).unwrap();
        assert_eq!(get("af").contains("@android"), android);
        let ending = Some(Grid { bpm: 180.0, beat_ms: 0.0, bar: false, bent: false });
        let facts = Facts { ending, tail_ms: Some(0.0), ..Facts::default() };
        p.set_dj_track(&path(n), Track { facts: Some(facts), ..Track::default() });
        let (_, flavor) = Picker::new(|| 0.5).next(Ask::default());
        {
            // The mix can be made ready as soon as there is a next song: not before this is told.
            let mut reserved = p.decks.dj.reserved.lock().unwrap();
            p.enqueue(&path(n + 1)).unwrap();
            let gen = p.decks.preload_gen.load(Ordering::SeqCst);
            *reserved = Some((gen, style, flavor, false));
        }
        wait_for(style.name(), 9.0, || p.is_crossfading());
        let af = get("af");
        let sign = match style {
            Style::Echo | Style::LowPassEcho | Style::Reverb => "afir",
            Style::LoopRoll => "adelay",
            Style::Radio => "volume@made",
            Style::Jet => "flanger",
            Style::Pan | Style::Gate => "aeval",
            Style::Riser => "anoisesrc",
            Style::Backspin => "areverse",
            Style::Space | Style::TapeEcho => "afir",
            Style::BrakeEcho | Style::Decks => "asetrate",
            Style::Air => "lowshelf@a1",
            Style::Swirl => "equalizer@w1",
            _ => "lowshelf",
        };
        assert!(af.contains(sign), "{style:?}: {af}");
        let mut slowest = 1.0f64;
        wait_for("its end", 6.0, || {
            slowest = slowest.min(get("speed").parse().unwrap());
            !p.is_crossfading()
        });
        assert_eq!(slowest < 0.3, style == Style::TapeStop, "{style:?}: {slowest}");
        assert_eq!(af.contains("@android"), android, "{style:?}: {af}");
        // Its chain is the one a player with no mixes would have.
        let clean = if android {
            let source = *p.decks.source.lock().unwrap();
            crate::android_sound::filter(source, crate::android_boost(&p.decks))
        } else {
            String::new()
        };
        let left = (get("af"), get("speed").parse::<f64>().unwrap(), get("audio-pitch-correction"));
        assert_eq!(left, (clean, 1.0, "yes".into()), "{style:?}");
    }
}

#[test]
fn a_skip_is_mixed_and_a_pause_cuts_it_clean() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    (0..3).for_each(|n| wav(path(n).as_ref(), 20.0, tones));
    let p = decks(dir.path());
    let af = |deck: usize| p.decks.mpv(deck).unwrap().get_property::<String>("af").unwrap();
    p.load_fading(&path(0), &Default::default(), Some(-4.0), None, false).unwrap();
    p.play().unwrap();
    wait_for("the first song", 3.0, || p.clock().is_some_and(|t| t > 0.5));
    assert!(!af(0).contains("@dj"));

    assert!(p.load_fading(&path(1), &Default::default(), Some(-6.0), Some(3.0), false).unwrap());
    wait_for("the mix", 3.0, || p.is_crossfading());
    assert!(af(0).contains("@dj") && af(1).contains("@dj") && af(1).contains("-6dB"));
    wait_for("the new song", 1.0, || p.clock().is_some_and(|t| t > 3.2));
    p.pause().unwrap();
    wait_for("the cut", 1.0, || !p.is_crossfading());
    assert_eq!((af(0).contains("@dj"), af(1).contains("@dj")), (false, false));

    // Off again, a change fades as it always did.
    p.play().unwrap();
    p.set_dj(false);
    std::thread::sleep(Duration::from_millis(300));
    assert!(p.load_fading(&path(2), &Default::default(), None, None, false).unwrap());
    wait_for("the fade", 3.0, || p.is_crossfading());
    assert_eq!((af(0).contains("@dj"), af(1).contains("@dj")), (false, false));
}

/// "A recording that Aura can share": the last mix put together again has both songs where they were
/// heard, and the beats as far apart as they were.
#[test]
fn the_last_mix_can_be_listened_to_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    // A short high note on each beat, one for each song, over its drum.
    let song = |bpm: f64, hz: f64| {
        let drum = drum(bpm);
        move |t: f64| {
            let since = t % (60.0 / bpm);
            0.5 * drum(t) + 0.4 * (TAU * hz * t).sin() * f64::from(u8::from(since < 0.02))
        }
    };
    wav(path(0).as_ref(), 60.0, song(120.0, 3_000.0));
    wav(path(1).as_ref(), 60.0, song(126.0, 5_000.0));
    let p = decks(dir.path());
    assert!(p.dj_tape().is_none());
    // Any effect but Wave, the last one played: it opens the treble of the new song little by little, and
    // the notes looked for here are in it.
    p.restore_dj_memory("wave;wave:1;1;;");
    let grid = |bpm| Some(Grid { bpm, beat_ms: 0.0, bar: false, bent: false });
    let ending = Facts { tail_ms: Some(0.0), ending: grid(120.0), ..Facts::default() };
    let intro = Facts { intro: grid(126.0), ..Facts::default() };
    let track = |facts| Track { facts: Some(facts), genre: Genre::Rock, ..Track::default() };
    p.set_dj_track(&path(0), track(ending));
    p.set_dj_track(&path(1), track(intro));
    p.load(&path(0), &Default::default(), None, Some(40.0), false).unwrap();
    p.play().unwrap();
    p.enqueue(&path(1)).unwrap();
    wait_for("the mix", 22.0, || p.is_crossfading());
    wait_for("the end of the mix", 22.0, || !p.is_crossfading());
    std::thread::sleep(Duration::from_secs(1));
    let out = dir.path().join("mix.wav");
    let secs = p.dj_tape().unwrap().save(&out, &dir.path().join("s"), &false.into()).unwrap();
    let mut file = hound::WavReader::open(&out).unwrap();
    assert_eq!(
        f64::from(file.duration()) / RATE as f64,
        (secs * RATE as f64).floor() / RATE as f64
    );
    let sound: Vec<f64> =
        file.samples::<i16>().step_by(2).map(|s| f64::from(s.unwrap()) / 32_768.0).collect();
    // Where each song's notes are.
    let notes = |hz: f64| {
        let n = RATE / 200;
        let at = |i: usize| (i * n) as f64 / RATE as f64;
        let loud = |i: usize| level(&sound, hz, at(i), at(i + 1));
        let all: Vec<f64> = (0..sound.len() / n - 1).map(loud).collect();
        let top = all.iter().fold(-99.0_f64, |a, b| a.max(*b));
        let on = |i: &usize| all[*i] > top - 14.0 && all[*i - 1] <= top - 14.0;
        (1..all.len()).filter(on).map(at).collect::<Vec<_>>()
    };
    let (old, new) = (notes(3_000.0), notes(5_000.0));
    assert!(old.len() > 20 && new.len() > 10, "{} {}", old.len(), new.len());
    assert!(old[0] < 0.6 && new[0] > 7.0, "{} {}", old[0], new[0]);
    let met: Vec<f64> = new
        .iter()
        .filter(|t| **t < old[old.len() - 1] + 0.1)
        .map(|t| old.iter().map(|o| (o - t).abs()).fold(9.0, f64::min))
        .collect();
    assert!(met.len() >= 4 && met.iter().all(|d| *d < 0.03), "{met:?}");
    // Nothing is left of it on the disk but what was asked for.
    assert!(!dir.path().join("s").exists());
}

/// "So that the drop is not noticed": it is over before the songs change hands, a little at a time.
#[test]
fn the_old_song_meets_a_softer_one_little_by_little() {
    for (before, after) in [(6.0, 6.0), (3.25, 3.25), (2.0, 1.0)] {
        let live = Live { before, after, ..Live::default() };
        let at = |n: u32| live.dropped(f64::from(n) / 1000.0);
        let change = (1000.0 * before / live.bars()) as u32;
        assert!(at(0) == 0.0 && at(change * 4 / 5) == 1.0);
        assert!((1..=1000).all(|n| (0.0..0.01).contains(&(at(n) - at(n - 1)))));
    }
}

/// "It always falls on the 30 seconds": on a slow connection what came of a song in time is heard.
#[test]
fn a_song_that_loads_slowly_is_read_as_far_as_it_came() {
    use std::io::{Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let whole = dir.path().join("a.wav");
    wav(&whole, 90.0, |t| if t.rem_euclid(0.5) < 0.1 { (TAU * 90.0 * t).sin() } else { 0.0 });
    let bytes = std::fs::read(&whole).unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.wav", server.local_addr().unwrap());
    let enough = Arc::new(AtomicBool::new(false));
    let over = enough.clone();
    std::thread::spawn(move || {
        let (mut client, _) = server.accept().unwrap();
        let _ = client.read(&mut [0; 4096]);
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", bytes.len());
        let _ = client.write_all(head.as_bytes());
        // The last quarter does not come in time.
        let _ = client.write_all(&bytes[..bytes.len() * 3 / 4]);
        std::thread::sleep(Duration::from_secs(2));
        over.store(true, Ordering::Relaxed);
        std::thread::sleep(Duration::from_secs(2));
    });
    let scratch = dir.path().join("s");
    let found = facts::entrance(&url, &Default::default(), &scratch, &enough);
    assert!(enough.load(Ordering::Relaxed), "it was cut short");
    assert!(found.is_some_and(|(at, _)| (14.0..40.0).contains(&at)), "{found:?}");
    assert!(!scratch.exists());
}

/// A jump near the end of a song that is still being measured: DJ Pro first gets to know both, and
/// then leaves it where it should.
#[test]
fn dj_pro_waits_for_what_is_being_measured() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: usize| dir.path().join(format!("{n}.wav")).to_str().unwrap().to_owned();
    (0..2).for_each(|n| wav(path(n).as_ref(), 125.0, drum(120.0)));
    let p = decks(dir.path());
    p.set_dj_pro(true);
    let unknown = Track { measuring: true, ..Track::default() };
    (0..2).for_each(|n| p.set_dj_track(&path(n), unknown));
    // Without knowing anything, its mix would be made ready at once.
    p.load(&path(0), &Default::default(), None, Some(72.5), false).unwrap();
    p.play().unwrap();
    p.enqueue(&path(1)).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert!(!p.decks.dj.preparing.load(Ordering::Relaxed) && !p.is_crossfading());
    let beat = |beat_ms| Some(Grid { bpm: 120.0, beat_ms, bar: true, bent: false });
    let pro =
        Pro { exit: beat(24_000.0), enter: beat(40_000.0), takeoff_ms: 40_000.0, ..Pro::default() };
    let facts = Some(Facts { tail_ms: Some(0.0), pro: Some(pro), ..Facts::default() });
    (0..2).for_each(|n| p.set_dj_track(&path(n), Track { facts, ..Track::default() }));
    wait_for("the mix", 16.0, || p.is_crossfading());
    // One of its phrases ends at 93 s, and the mix starts six bars before.
    let outgoing = p.decks.mpv(p.decks.idle_deck()).unwrap().clone();
    let at = position(&outgoing).unwrap();
    assert!((80.9..83.0).contains(&at), "{at}");
}
