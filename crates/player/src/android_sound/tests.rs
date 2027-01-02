//! The sound as libmpv plays it, over real audio rendered to memory.
use std::collections::HashMap;
use std::path::Path;

use super::*;
use crate::Player;

const TAU: f64 = std::f64::consts::TAU;

/// A stereo file, both sides the same.
fn wav(path: &Path, rate: u32, secs: f64, channels: u16, signal: impl Fn(f64) -> f64) {
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut file = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..(secs * f64::from(rate)) as usize {
        for _ in 0..channels {
            file.write_sample(signal(i as f64 / f64::from(rate)) as f32).unwrap();
        }
    }
    file.finalize().unwrap();
}

/// A player that writes what would be heard (the left side is every other sample).
fn player(dir: &Path) -> Player {
    let p = Player::new(dir.to_str().unwrap()).unwrap();
    for (key, value) in [
        ("ao", "pcm"),
        ("ao-pcm-file", dir.join("out.pcm").to_str().unwrap()),
        ("ao-pcm-waveheader", "no"),
        ("audio-format", "float"),
        ("audio-channels", "stereo"),
        ("keep-open", "yes"),
    ] {
        p.mpv().set_property(key, value).unwrap();
    }
    p
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// These files one after the other, without a gap.
fn play(p: &Player, dir: &Path, files: &[&Path]) -> Vec<f64> {
    p.load(files[0].to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    for next in &files[1..] {
        p.enqueue(next.to_str().unwrap()).unwrap();
    }
    p.play().unwrap();
    let last = files.last().unwrap().to_str().unwrap();
    wait("the end of the last file", || {
        p.path().as_deref() == Some(last)
            && p.mpv().get_property::<bool>("eof-reached").unwrap_or(false)
    });
    // As the app does with every song. It is also when the rate of this one is learnt.
    p.set_gain(None).unwrap();
    p.stop().unwrap();
    wait("the output to close", || p.mpv().get_property::<String>("path").is_err());
    let bytes = std::fs::read(dir.join("out.pcm")).unwrap();
    bytes.chunks_exact(8).map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]).into()).collect()
}

/// One signal with the slider at `volume`, brought back to full level.
fn render(rate: u32, secs: f64, signal: impl Fn(f64) -> f64, volume: i64) -> Vec<f64> {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, rate, secs, 2, signal);
    let p = player(dir.path());
    p.set_volume(volume).unwrap();
    p.set_android_sound(true).unwrap();
    // The rate of the song before, which is what the graph is made for.
    play(&p, dir.path(), &[&input]);
    let amp = (crate::perceptual_to_mpv(volume) / 100.0).powi(3);
    play(&p, dir.path(), &[&input]).into_iter().map(|x| x / amp).collect()
}

/// The level of one tone between two instants, in dB.
fn level(samples: &[f64], rate: u32, hz: f64, from: f64, to: f64) -> f64 {
    let rate = f64::from(rate);
    let part = &samples[(from * rate) as usize..(to * rate) as usize];
    let n = part.len() as f64;
    let (re, im) = part.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, x)| {
        let w = 1.0 - (TAU * i as f64 / n).cos();
        let phase = TAU * hz * i as f64 / rate;
        (re + x * w * phase.cos(), im + x * w * phase.sin())
    });
    20.0 * (2.0 * (re * re + im * im).sqrt() / n).max(1e-9).log10()
}

/// What Android's own code (its headers built and run on the same tones) does to a quiet tone: the
/// equalizer and the Tidal signature, at 48 kHz.
const ANDROID: [(f64, f64); 6] =
    [(40.0, 2.40), (60.0, 2.83), (250.0, -1.46), (1000.0, 0.07), (3000.0, 1.36), (12000.0, 1.11)];

#[test]
fn a_quiet_song_gets_androids_curve_at_any_rate() {
    for rate in [44_100, 48_000, 96_000] {
        for (hz, db) in ANDROID {
            let out = render(rate, 1.5, |t| 0.05 * (TAU * hz * t).sin(), 100);
            let got = level(&out, rate, hz, 0.5, 1.4) - 20.0 * 0.05f64.log10();
            assert!((got - db).abs() < 0.2, "{hz} Hz at {rate}: {got} for {db}");
        }
    }
}

#[test]
fn the_song_keeps_its_length_and_its_place() {
    for rate in [44_100, 48_000, 88_200, 96_000] {
        // One click in the middle, quiet enough for nothing to act on it.
        let at = f64::from(rate).recip() * f64::from(rate / 2);
        let click = |t: f64| if (t - at).abs() < 0.4 / f64::from(rate) { 0.3 } else { 0.0 };
        let out = render(rate, 1.0, click, 100);
        assert_eq!(out.len(), rate as usize, "as many samples out as in");
        let peak = (0..out.len()).max_by(|a, b| out[*a].abs().total_cmp(&out[*b].abs())).unwrap();
        assert!(peak.abs_diff(rate as usize / 2) <= 1, "{peak} at {rate}");
    }
}

/// The reason for the bass yield: on Android the whole song went down with every bass note.
#[test]
fn a_bass_note_that_does_not_fit_leaves_the_voice_alone() {
    let rate = 48_000;
    let song = |t: f64| {
        let voice = 0.2 * (TAU * 1_000.0 * t).sin();
        let bass = if (1.0..2.0).contains(&t) { 0.75 * (TAU * 60.0 * t).sin() } else { 0.0 };
        voice + bass
    };
    let out = render(rate, 3.0, song, 50);
    let voice = |from| level(&out, rate, 1_000.0, from, from + 0.5);
    let moved = voice(1.3) - voice(0.4);
    assert!(moved.abs() < 0.7, "the voice moved {moved} dB");
    let bass = level(&out, rate, 60.0, 1.3, 1.8) - 20.0 * 0.75f64.log10();
    assert!(bass > -1.0, "the song's own bass stays: {bass} dB");
    assert!(out.iter().all(|x| x.abs() < 0.9), "and nothing goes past the ceiling");
}

/// Whatever the file is, it comes out as loud as it does with the sound off.
#[test]
fn every_kind_of_file_plays_at_its_own_level() {
    for (rate, channels) in [(22_050, 1), (32_000, 2), (48_000, 1), (48_000, 6), (192_000, 2)] {
        let dir = tempfile::tempdir().unwrap();
        let (first, input) = (dir.path().join("first.wav"), dir.path().join("in.wav"));
        wav(&first, rate, 0.2, channels, |_| 0.0);
        wav(&input, rate, 1.0, channels, |t| 0.02 * (TAU * 1_000.0 * t).sin());
        let p = player(dir.path());
        // The output takes one rate, so that both can be read alike.
        p.mpv().set_property("audio-samplerate", 48_000i64).unwrap();
        let heard = || {
            play(&p, dir.path(), &[&first]);
            level(&play(&p, dir.path(), &[&input]), 48_000, 1_000.0, 0.3, 0.8)
        };
        let plain = heard();
        p.set_android_sound(true).unwrap();
        let on = heard();
        assert!((on - plain).abs() < 0.3, "{rate} Hz, {channels} channels: {on} for {plain}");
    }
}

#[test]
fn off_is_the_file_itself_and_two_songs_join_without_a_gap() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
    // One tone across both files: a gap at the join would be a hole in it.
    let tone = |t: f64| 0.05 * (TAU * 500.0 * t).sin();
    wav(&a, 48_000, 1.0, 2, tone);
    wav(&b, 48_000, 1.0, 2, tone);
    let p = player(dir.path());
    assert!(!p.android_sound());
    let off = play(&p, dir.path(), &[&a, &b]);
    assert_eq!(off.len(), 96_000);
    assert!(off
        .iter()
        .enumerate()
        .all(|(i, x)| *x == f64::from(tone((i % 48_000) as f64 / 48_000.0) as f32)));

    p.set_android_sound(true).unwrap();
    // The first song of another kind changes its sound just as it starts.
    play(&p, dir.path(), &[&a]);
    let on = play(&p, dir.path(), &[&a, &b]);
    assert_eq!(on.len(), 96_000);
    let around = &on[47_000..49_000];
    let hole =
        around.chunks(48).map(|c| c.iter().fold(0.0f64, |m, x| m.max(x.abs()))).fold(1.0, f64::min);
    assert!(hole > 0.03, "a hole at the join: {hole}");

    p.set_android_sound(false).unwrap();
    assert_eq!(play(&p, dir.path(), &[&a, &b]), off, "and off again it is the file itself");
}

#[test]
fn the_slider_moves_the_bass_of_the_song_that_is_playing() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 48_000, 30.0, 2, |t| 0.05 * (TAU * 60.0 * t).sin());
    let p = player(dir.path());
    p.mpv().set_property("ao", "null").unwrap();
    p.set_android_sound(true).unwrap();
    p.load(input.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait("the song", || p.mpv().get_property::<i64>("audio-params/samplerate").is_ok());
    // A WAV is not what the sound was first made for.
    let af = || p.mpv().get_property::<String>("af").unwrap();
    wait("its sound", || !af().contains("highshelf=f=170"));
    let chain = af();
    for (option, value, target) in retune((8.0, 3.0)) {
        // Refused only until the new graph has its first sound.
        wait(option, || p.mpv().command("af-command", &[LABEL, option, &value, target]).is_ok());
    }
    p.set_volume(40).unwrap();
    assert_eq!(p.mpv().get_property::<String>("af").unwrap(), chain, "nothing is rebuilt");
}

#[test]
fn low_volume_adds_bass_like_android() {
    assert_eq!(low_volume_boost(0.0), (0.0, 0.0));
    assert_eq!(low_volume_boost(-3.0), (1.6, 0.5));
    assert_eq!(low_volume_boost(-60.0), (8.0, 3.0));
    let half = low_volume_boost(-21.2);
    assert!(half.0 == 8.0 && (2.6..2.9).contains(&half.1));
}

/// The phone has one volume. Here Aura's slider can be at the top with the computer turned down.
#[test]
fn the_computers_volume_adds_bass_like_the_slider() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 48_000, 1.5, 2, |t| {
        0.05 * (TAU * 60.0 * t).sin() + 0.05 * (TAU * 1_000.0 * t).sin()
    });
    let p = player(dir.path());
    p.set_android_sound(true).unwrap();
    play(&p, dir.path(), &[&input]);
    let heard = |system| {
        p.set_system_volume(system);
        let out = play(&p, dir.path(), &[&input]);
        [60.0, 1_000.0].map(|hz| level(&out, 48_000, hz, 0.5, 1.4))
    };
    let (full, half) = (heard(0.0), heard(-10.5));
    // Android's shelf of 5.3 dB, at 60 Hz.
    assert!((half[0] - full[0] - 4.3).abs() < 0.3, "{full:?} {half:?}");
    assert!((half[1] - full[1]).abs() < 0.2, "the voice as loud as it was: {full:?} {half:?}");
}

/// What a filter rings on with after a song's last note never quite ends: it shrinks into numbers a
/// processor takes ages with, and a silence cost four times what the music did.
#[test]
fn silence_after_music_is_not_left_to_dwindle() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 48_000, 12.0, 2, |t| if t < 1.0 { 0.5 * (TAU * 60.0 * t).sin() } else { 0.0 });
    let p = player(dir.path());
    p.mpv().set_property("audio-format", "double").unwrap();
    p.set_android_sound(true).unwrap();
    // The first song of another kind changes its sound just as it starts.
    play(&p, dir.path(), &[&input]);
    play(&p, dir.path(), &[&input]);
    let bytes = std::fs::read(dir.path().join("out.pcm")).unwrap();
    let out: Vec<f64> =
        bytes.chunks_exact(8).map(|b| f64::from_ne_bytes(b.try_into().unwrap())).collect();
    assert_eq!(out.len(), 2 * 12 * 48_000);
    let end = &out[2 * 11 * 48_000..];
    assert_eq!(end.iter().filter(|x| x.is_subnormal()).count(), 0, "too small to work with");
    assert!(end.iter().all(|x| x.abs() < 1e-15), "and it is silence");
}

/// Tones (Hz, level) for `secs`, through the graph of a song in that format.
fn as_codec(codec: &str, secs: f64, tones: &[(f64, f64)]) -> Vec<f64> {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    wav(&input, 48_000, secs, 2, |t| tones.iter().map(|(hz, a)| a * (TAU * hz * t).sin()).sum());
    let p = player(dir.path());
    p.load(input.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    let chain = filter(Source::new(48_000, codec), (0.0, 0.0));
    crate::set_filter_chain(p.mpv(), &chain).unwrap();
    p.play().unwrap();
    wait("the end", || p.mpv().get_property::<bool>("eof-reached").unwrap_or(false));
    p.stop().unwrap();
    wait("the output to close", || p.mpv().get_property::<String>("path").is_err());
    let bytes = std::fs::read(dir.path().join("out.pcm")).unwrap();
    bytes.chunks_exact(8).map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]).into()).collect()
}

/// What «Recuperar agudos» does to each tone: a compressed song against one that is not.
fn recovered(secs: f64, tones: &[(f64, f64)]) -> Vec<f64> {
    let (with, without) = (as_codec("opus", secs, tones), as_codec("flac", secs, tones));
    let heard = |out: &[f64], hz| level(out, 48_000, hz, secs - 2.0, secs - 0.5);
    tones.iter().map(|(hz, _)| heard(&with, *hz) - heard(&without, *hz)).collect()
}

/// `BassBalance.kt`: a song recorded with little bass turns down what is over it, and only that one.
#[test]
fn a_compressed_song_with_little_bass_is_balanced() {
    // The bass 12 dB over the voice, and as loud as it.
    let full = recovered(22.0, &[(60.0, 0.2), (1000.0, 0.05)]);
    assert!(full[0].abs() < 0.2 && full[1].abs() < 0.2, "{full:?}");
    let thin = recovered(22.0, &[(60.0, 0.05), (1000.0, 0.05)]);
    assert!(thin[0].abs() < 0.2, "the bass is never raised: {thin:?}");
    assert!((-1.3..-0.6).contains(&thin[1]), "{thin:?}");
    let voice = recovered(22.0, &[(1000.0, 0.05)]);
    assert!(voice[0].abs() < 0.2, "nor one with no bass at all: {voice:?}");
}

/// `TrebleAir.kt`: from 1 to 1.75 dB, the duller the song the more.
#[test]
fn a_compressed_song_gets_its_treble_lifted() {
    let bright = recovered(12.0, &[(60.0, 0.2), (1000.0, 0.05), (12000.0, 0.03)]);
    assert!((0.7..1.0).contains(&bright[2]) && bright[1].abs() < 0.2, "{bright:?}");
    let dull = recovered(12.0, &[(60.0, 0.2), (1000.0, 0.05), (12000.0, 0.002)]);
    assert!((1.3..1.75).contains(&dull[2]) && dull[1].abs() < 0.2, "{dull:?}");
}

#[test]
fn each_song_gets_the_sound_made_for_what_it_is() {
    for (codec, lossy) in
        [("opus", true), ("aac", true), ("mp3float", true), ("flac", false), ("pcm_s16le", false)]
    {
        assert_eq!(Source::new(48_000, codec).lossy, lossy, "{codec}");
    }
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<_> = [48_000, 96_000, 192_000]
        .map(|rate| {
            let path = dir.path().join(format!("{rate}.wav"));
            wav(&path, rate, 2.0, 2, |t| 0.05 * (TAU * 500.0 * t).sin());
            (path, rate)
        })
        .into();
    let p = player(dir.path());
    p.mpv().set_property("ao", "null").unwrap();
    p.set_android_sound(true).unwrap();
    // With no song yet, for the likeliest one.
    let chain = || p.mpv().get_property::<String>("af").unwrap();
    assert!(chain().contains("highshelf=f=170"));
    // Then for the very first song that opens, and not from the one after it.
    for (path, rate) in &files {
        p.load(path.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
        wait("the sound for this song", || {
            p.decks.sources.lock().unwrap()[0] == Some(Source { rate: *rate, lossy: false })
        });
        // Noted down a moment before the chain is set.
        wait("its chain", || {
            let chain = chain();
            chain.contains("aresample=96000") == (*rate == 192_000)
                && !chain.contains("highshelf=f=170")
        });
    }
}
