//! Real libmpv regressions: fixtures end in signal, not the silence used by the tail tests.
use super::*;
use std::{collections::HashMap, path::Path, time::Instant};

const RATE: usize = 48_000;

fn wait_for(label: &str, timeout: f64, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs_f64(timeout);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out: {label}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wav(path: &Path, seconds: f64, signal: impl Fn(f64) -> f64) {
    let frames = (seconds * RATE as f64).round() as u32;
    let bytes = frames * 4;
    let mut data = Vec::with_capacity(bytes as usize + 44);
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(bytes + 36).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    data.extend_from_slice(&(RATE as u32).to_le_bytes());
    data.extend_from_slice(&(RATE as u32 * 4).to_le_bytes());
    data.extend_from_slice(b"\x04\0\x10\0data");
    data.extend_from_slice(&bytes.to_le_bytes());
    for frame in 0..frames {
        let value = (signal(frame as f64 / RATE as f64) * 8000.0) as i16;
        data.extend_from_slice(&value.to_le_bytes());
        data.extend_from_slice(&value.to_le_bytes());
    }
    std::fs::write(path, data).unwrap();
}

fn tone(hz: f64, t: f64) -> f64 {
    (std::f64::consts::TAU * hz * t).sin()
}

fn effects() -> Reverb {
    Reverb { enabled: true, preset: 3, decay: REVERB_DECAYS[2], wet: 25, ..Reverb::default() }
}

fn pcm(mpv: &Mpv, output: &Path) {
    mpv.set_property("ao", "pcm").unwrap();
    mpv.set_property("ao-pcm-file", output.to_str().unwrap()).unwrap();
    mpv.set_property("ao-pcm-waveheader", false).unwrap();
    mpv.set_property("audio-format", "s16").unwrap();
    mpv.set_property("audio-samplerate", RATE as i64).unwrap();
    mpv.set_property("audio-channels", "stereo").unwrap();
    mpv.set_property("pause", true).unwrap();
}

fn samples(path: &Path) -> Vec<f64> {
    std::fs::read(path)
        .unwrap()
        .chunks_exact(4)
        .map(|s| i16::from_le_bytes([s[0], s[1]]) as f64 / 32768.0)
        .collect()
}

fn render(dir: &Path, input: &Path, speed: f64, pitch: i32, room: Reverb) -> Vec<f64> {
    let p = Player::new(dir.to_str().unwrap()).unwrap();
    let output = dir.join("render.pcm");
    pcm(p.mpv(), &output);
    p.mpv().set_property("keep-open", true).unwrap();
    p.set_playback_params(speed, pitch, room).unwrap();
    p.load(input.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("render EOF", 10.0, || p.mpv().get_property::<bool>("eof-reached").unwrap_or(false));
    p.stop().unwrap();
    wait_for("render unload", 2.0, || p.mpv().get_property::<String>("path").is_err());
    samples(&output)
}

// Energy in a narrow band. Hann windows reject the other tracks' tones; 75% overlap keeps a
// short note's energy independent of its alignment with the analysis windows.
fn band_energy(samples: &[f64], hz: f64) -> f64 {
    let kernel: Vec<_> = (0..480)
        .map(|i| {
            let weight = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / 480.0).cos();
            let phase = std::f64::consts::TAU * hz * i as f64 / RATE as f64;
            (weight * phase.cos(), weight * phase.sin())
        })
        .collect();
    samples
        .windows(480)
        .step_by(120)
        .map(|window| {
            let (mut re, mut im) = (0.0, 0.0);
            for (value, (cos, sin)) in window.iter().zip(&kernel) {
                re += value * cos;
                im += value * sin;
            }
            (re * re + im * im) / 480.0
        })
        .sum()
}

#[test]
fn reverb_and_speed_adapter_preserve_rubberband_sample_count() {
    let dir = tempfile::tempdir().unwrap();
    let source = "av://lavfi:anoisesrc=color=pink:amplitude=0.05:seed=42:d=0.4,apad=pad_dur=4";
    for speed in [0.5, 0.8, 1.2, 2.0] {
        let mut lengths = [0; 2];
        for (index, room) in [false, true].into_iter().enumerate() {
            let p = Player::new(dir.path().to_str().unwrap()).unwrap();
            let output = dir.path().join(format!("duration-{speed}-{room}.pcm"));
            pcm(p.mpv(), &output);
            p.mpv().set_property("gapless-audio", "no").unwrap();
            p.mpv().set_property("keep-open", true).unwrap();
            if room {
                p.set_playback_params(speed, 0, effects()).unwrap();
            } else {
                // Run exactly the same FFmpeg stretcher alone, at mpv speed 1 so its
                // automatic pitch correction cannot stretch the reference a second time.
                let chain = format!("lavfi=[{}anull]", lavfi_stretch(speed, 0));
                set_filter_chain(p.mpv(), &chain).unwrap();
            }
            // Player::load reapplies the session filters; load the reference directly.
            p.mpv().command("loadfile", &[&quoted(source), "replace"]).unwrap();
            p.play().unwrap();
            wait_for("duration render EOF", 5.0, || {
                p.mpv().get_property::<bool>("eof-reached").unwrap_or(false)
            });
            p.stop().unwrap();
            wait_for("duration render unload", 2.0, || {
                p.mpv().get_property::<String>("path").is_err()
            });
            lengths[index] = samples(&output).len();
        }
        let [bare, room] = lengths;
        eprintln!("tempo {speed}: Rubber Band={bare} frames, reverb/adapter={room} frames");
        assert!(
            bare.abs_diff(room) <= 1,
            "reverb or the speed adapter added/lost samples at {speed}x: {bare} -> {room}"
        );
    }
}

#[test]
fn final_note_survives_unpadded_eof() {
    let dir = tempfile::tempdir().unwrap();
    let short = dir.path().join("eof.wav");
    let padded = dir.path().join("reference.wav");
    for note_length in [0.02, 0.08] {
        let signal = |t: f64| {
            if t < 0.1 {
                tone(440.0, t)
            } else if ((2.0 - note_length)..2.0).contains(&t) {
                tone(1760.0, t)
            } else {
                0.0
            }
        };
        wav(&short, 2.0, signal);
        wav(&padded, 3.0, signal);
        for speed in [0.5, 0.8, 1.0, 1.2, 2.0] {
            for room in [Reverb::default(), effects()] {
                let pitch = 3;
                let actual = render(dir.path(), &short, speed, pitch, room);
                let reference = render(dir.path(), &padded, speed, pitch, room);
                let frequency = 1760.0 * 2f64.powf(pitch as f64 / 12.0);
                let energy = band_energy(&actual, frequency);
                // Compare only the common output interval: a padded file can emit a longer reverb
                // tail, which is a different question from losing the note before EOF.
                let expected =
                    band_energy(&reference[..actual.len().min(reference.len())], frequency);
                let ratio = energy / expected;
                let seconds = actual.len() as f64 / RATE as f64;
                eprintln!("EOF note={note_length}s, speed={speed}, reverb={}: duration={seconds:.4}, final note={ratio:.3}", room.enabled);
                assert!(expected > 0.01, "reference marker is inaudible");
                assert!(
                    (0.9..1.1).contains(&ratio),
                    "lost/distorted EOF marker at {speed}x: {ratio}"
                );
                assert!(
                    (seconds * speed - 2.0).abs() < 0.12,
                    "truncated or duplicated audio: {seconds}s at {speed}x"
                );
            }
        }
    }
}

#[test]
fn consecutive_gapless_tracks_keep_their_boundary_notes() {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..3).map(|i| dir.path().join(format!("track-{i}.wav"))).collect();
    let frequencies = [400.0, 800.0, 1200.0];
    let signal = |i: usize, t: f64| {
        let hz = if t < 0.04 {
            600.0 + 400.0 * i as f64
        } else if t >= 0.96 {
            1800.0 + 800.0 * i as f64
        } else {
            frequencies[i]
        };
        tone(hz, t)
    };
    for (i, path) in paths.iter().enumerate() {
        wav(path, 1.0, |t| signal(i, t));
    }
    for speed in [0.8, 1.0, 1.2] {
        let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
        let mut events = p.take_events().unwrap();
        let output = dir.path().join("gapless.pcm");
        pcm(p.mpv(), &output);
        p.set_playback_params(speed, 3, effects()).unwrap();
        p.load(paths[0].to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
        for path in &paths[1..] {
            p.enqueue(path.to_str().unwrap()).unwrap();
        }
        let mut ended = 0;
        p.play().unwrap();
        wait_for("three gapless EOF events", 10.0, || {
            while let Ok(event) = events.try_recv() {
                match event {
                    PlayerEvent::TrackEnded => ended += 1,
                    PlayerEvent::Error(error)
                    | PlayerEvent::TrackFailed(error)
                    | PlayerEvent::LookaheadFailed(error) => panic!("gapless playback: {error}"),
                    PlayerEvent::LookaheadDropped | PlayerEvent::AudioDeviceLost { .. } => {
                        panic!("gapless audio output lost")
                    }
                    _ => {}
                }
            }
            ended >= 3
        });
        assert_eq!(ended, 3, "one queue advance per track");
        p.stop().unwrap();
        wait_for("gapless unload", 2.0, || p.mpv().get_property::<String>("path").is_err());
        let audio = samples(&output);
        let duration = audio.len() as f64 / RATE as f64;
        eprintln!("gapless {speed}x: {duration:.4}s");
        assert!((duration * speed - 3.0).abs() < 0.15, "gapless duration: {duration}");
        for (i, hz) in frequencies.iter().enumerate() {
            let start = ((i as f64 + 0.15) / speed * RATE as f64) as usize;
            let end = ((i as f64 + 0.85) / speed * RATE as f64) as usize;
            assert!(
                band_energy(&audio[start..end], hz * 2f64.powf(3.0 / 12.0)) > 0.1,
                "missing track {i}"
            );
        }
        // Compare against separately rendered tracks. A continuous source has different Rubber
        // Band history at each join; it cannot be a sample/energy reference for decoder startup.
        for (i, path) in paths.iter().enumerate() {
            let reference = render(dir.path(), path, speed, 3, effects());
            for marker in [600.0 + 400.0 * i as f64, 1800.0 + 800.0 * i as f64] {
                let hz = marker * 2f64.powf(3.0 / 12.0);
                let expected = band_energy(&reference, hz);
                let ratio = band_energy(&audio, hz) / expected;
                eprintln!("gapless {speed}x, marker {marker}: energy ratio={ratio:.3}");
                assert!(
                    expected > 0.01 && (0.9..1.1).contains(&ratio),
                    "missing/distorted boundary marker {marker} on track {i}: {ratio}"
                );
            }
        }
        // No artificial silence at either join. Use short RMS windows rather than individual
        // samples (sine zero crossings are expected); tolerate at most 30 ms of filter startup.
        for boundary in [1.0, 2.0] {
            let center = (boundary / speed * RATE as f64) as usize;
            let mut silent = 0;
            for chunk in audio[center - 9600..(center + 9600).min(audio.len())].chunks(240) {
                let rms = (chunk.iter().map(|v| v * v).sum::<f64>() / chunk.len() as f64).sqrt();
                silent = if rms < 0.002 { silent + 1 } else { 0 };
                assert!(silent <= 6, "gap at boundary {boundary}, speed {speed}");
            }
        }
    }
}

#[test]
fn automatic_crossfade_runs_both_effected_decks_in_real_time() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("outgoing.wav");
    let second = dir.path().join("incoming.wav");
    wav(&first, 5.0, |t| tone(440.0, t));
    wav(&second, 5.0, |t| tone(880.0, t));
    for speed in [0.8, 1.0, 1.2] {
        let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
        let mut events = p.take_events().unwrap();
        let incoming = p.idle_mpv().unwrap();
        for m in [p.mpv(), incoming.as_ref()] {
            m.set_property("ao", "null").unwrap();
            m.set_property("ao-null-untimed", false).unwrap();
            m.set_property("pause", true).unwrap();
        }
        p.set_volume(100).unwrap();
        p.set_playback_params(speed, 3, effects()).unwrap();
        p.set_crossfade(Some(1.5));
        p.load(first.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
        p.enqueue(second.to_str().unwrap()).unwrap();
        wait_for("incoming preload", 5.0, || p.decks.preloaded.load(Ordering::Acquire));
        p.play().unwrap();
        wait_for("natural crossfade start", 9.0, || p.decks.fading.load(Ordering::Acquire));
        let started = Instant::now();
        let out = p.decks.mpv(0).unwrap();
        let remaining = (5.0 - out.get_property::<f64>("time-pos").unwrap()) / speed;
        eprintln!("crossfade {speed}x: remaining listening seconds {remaining:.3}");
        assert!((1.1..1.7).contains(&remaining), "fade scheduled in source time: {remaining}");
        assert_eq!(p.decks.active.load(Ordering::Acquire), 1);
        let mut overlap_samples = 0;
        let mut first_positions = None;
        let mut last_positions = None;
        while p.decks.fading.load(Ordering::Acquire) {
            assert!(started.elapsed().as_secs_f64() < 2.0, "fade did not finish");
            let a = out.get_property::<f64>("volume").unwrap();
            let b = incoming.get_property::<f64>("volume").unwrap();
            let outputs_ready = [out.as_ref(), incoming.as_ref()]
                .iter()
                .all(|m| m.get_property::<MpvNode>("audio-out-params").is_ok());
            let positions = out
                .get_property::<f64>("time-pos")
                .ok()
                .zip(incoming.get_property::<f64>("time-pos").ok());
            // At the final ramp step the outgoing deck is asynchronously unloaded. Only count
            // samples where both decoders still report an output and a position.
            if let Some(positions) = positions.filter(|_| a > 10.0 && b > 10.0 && outputs_ready) {
                let power = (a / 100.0).powi(6) + (b / 100.0).powi(6);
                assert!((power - 1.0).abs() < 0.12, "unequal fade power: {power}");
                first_positions.get_or_insert(positions);
                last_positions = Some(positions);
                overlap_samples += 1;
                for m in [out.as_ref(), incoming.as_ref()] {
                    assert!(!m.get_property::<bool>("pause").unwrap());
                    assert!(
                        !m.get_property::<bool>("eof-reached").unwrap_or(false),
                        "deck ended during overlap"
                    );
                    let chain = m.get_property::<String>("af").unwrap();
                    assert!(
                        chain.contains("afir") && chain.contains("rubberband"),
                        "effects dropped during fade: {chain}"
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(overlap_samples >= 20, "no sustained actual overlap");
        let (first_a, first_b) = first_positions.unwrap();
        let (last_a, last_b) = last_positions.unwrap();
        assert!(
            last_a - first_a > 0.3 * speed && last_b - first_b > 0.3 * speed,
            "both decoders must advance while their outputs overlap"
        );
        assert!(started.elapsed().as_secs_f64() > 1.0, "fade ended too early");
        wait_for("outgoing deck unloaded", 2.0, || out.get_property::<String>("path").is_err());
        assert!((incoming.get_property::<f64>("volume").unwrap() - 100.0).abs() < 0.01);
        let mut advances = 0;
        while let Ok(event) = events.try_recv() {
            match event {
                PlayerEvent::TrackEnded => advances += 1,
                PlayerEvent::Error(error)
                | PlayerEvent::TrackFailed(error)
                | PlayerEvent::LookaheadFailed(error) => panic!("crossfade playback: {error}"),
                PlayerEvent::LookaheadDropped | PlayerEvent::AudioDeviceLost { .. } => {
                    panic!("crossfade audio output lost")
                }
                _ => {}
            }
        }
        assert_eq!(advances, 1, "queue must advance once at fade start");
        p.stop().unwrap();
    }
}

/// A skip with crossfade on plays both tracks at once for the fade length, and the app's queue
/// is left alone: a manual change has already moved it.
#[test]
fn manual_crossfade_overlaps_the_track_the_user_skipped_to() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("outgoing.wav");
    let second = dir.path().join("incoming.wav");
    wav(&first, 30.0, |t| tone(440.0, t));
    wav(&second, 30.0, |t| tone(880.0, t));
    let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let mut events = p.take_events().unwrap();
    let incoming = p.idle_mpv().unwrap();
    for m in [p.mpv(), incoming.as_ref()] {
        m.set_property("ao", "null").unwrap();
        m.set_property("ao-null-untimed", false).unwrap();
        m.set_property("pause", true).unwrap();
    }
    p.set_volume(100).unwrap();
    p.set_crossfade(Some(1.5));
    p.load_fading(first.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("first track playing", 5.0, || {
        p.mpv().get_property::<f64>("time-pos").unwrap_or(0.0) > 0.2
    });

    // The skip itself. Nothing changes hands until mpv has the new file open, so the outgoing
    // track keeps playing through the resolve.
    p.load_fading(second.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    wait_for("manual crossfade start", 5.0, || p.decks.fading.load(Ordering::Acquire));
    assert_eq!(p.decks.active.load(Ordering::Acquire), 1, "the new deck takes over");
    let (out, in_use) = (p.decks.mpv(0).unwrap(), p.decks.mpv(1).unwrap());
    let started = Instant::now();
    let mut overlap = 0;
    while p.decks.fading.load(Ordering::Acquire) {
        assert!(started.elapsed().as_secs_f64() < 2.0, "fade did not finish");
        let a = out.get_property::<f64>("volume").unwrap();
        let b = in_use.get_property::<f64>("volume").unwrap();
        if a > 10.0 && b > 10.0 {
            assert!(!out.get_property::<bool>("pause").unwrap(), "outgoing track stopped");
            assert!(!in_use.get_property::<bool>("pause").unwrap(), "incoming track paused");
            overlap += 1;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(overlap >= 5, "the two tracks never actually overlapped");
    assert!(started.elapsed().as_secs_f64() > 1.0, "fade ended too early");
    wait_for("outgoing deck unloaded", 2.0, || out.get_property::<String>("path").is_err());
    assert!((in_use.get_property::<f64>("volume").unwrap() - 100.0).abs() < 0.01);
    assert!(
        in_use.get_property::<f64>("time-pos").unwrap() > 0.5,
        "the track the user picked never played"
    );
    let mut advances = 0;
    while let Ok(event) = events.try_recv() {
        if matches!(event, PlayerEvent::TrackEnded) {
            advances += 1;
        }
    }
    assert_eq!(advances, 0, "a manual change must not advance the app's queue");
    p.stop().unwrap();
}

/// A plain load cuts straight over with crossfade on: a reload of the same song (karaoke, the
/// song/video switch) must not overlap the song with itself.
#[test]
fn a_plain_load_still_cuts_straight_over() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("outgoing.wav");
    let second = dir.path().join("incoming.wav");
    wav(&first, 30.0, |t| tone(440.0, t));
    wav(&second, 30.0, |t| tone(880.0, t));
    let p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let other = p.idle_mpv().unwrap();
    for m in [p.mpv(), other.as_ref()] {
        m.set_property("ao", "null").unwrap();
        m.set_property("pause", true).unwrap();
    }
    p.set_crossfade(Some(1.5));
    p.load(first.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("first track playing", 5.0, || {
        p.mpv().get_property::<f64>("time-pos").unwrap_or(0.0) > 0.2
    });
    p.load(second.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    // The new track is on the deck that is playing, and no second deck joined in.
    wait_for("second track loaded", 5.0, || {
        p.mpv().get_property::<String>("path").unwrap_or_default().ends_with("incoming.wav")
    });
    assert_eq!(p.decks.active.load(Ordering::Acquire), 0);
    assert!(!p.decks.fading.load(Ordering::Acquire), "a plain load never overlaps");
    assert!(!p.decks.preloaded.load(Ordering::Acquire), "nothing was primed either");
    p.stop().unwrap();
}

/// A second skip landing mid-fade ends that fade and starts another from the track being heard,
/// instead of cutting.
#[test]
fn manual_crossfade_survives_a_second_skip() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    let c = dir.path().join("c.wav");
    for (path, hz) in [(&a, 220.0), (&b, 440.0), (&c, 880.0)] {
        wav(path, 30.0, |t| tone(hz, t));
    }
    let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let mut events = p.take_events().unwrap();
    let other = p.idle_mpv().unwrap();
    for m in [p.mpv(), other.as_ref()] {
        m.set_property("ao", "null").unwrap();
        m.set_property("ao-null-untimed", false).unwrap();
        m.set_property("pause", true).unwrap();
    }
    p.set_volume(100).unwrap();
    p.set_crossfade(Some(3.0));
    p.load_fading(a.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("a playing", 5.0, || p.mpv().get_property::<f64>("time-pos").unwrap_or(0.0) > 0.2);

    p.load_fading(b.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    wait_for("first fade", 5.0, || p.is_crossfading());
    // Skip again while the first fade is still running. That fade must end, and a *new* one must
    // start from whatever is being heard by then.
    p.load_fading(c.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    // Told by the track on a deck, not by a moment without a fade: between the two it is so short
    // that a busy machine never sees it.
    let on_a_deck = |name: &str| {
        (0..2).any(|deck| {
            let path = p.decks.mpv(deck).and_then(|m| m.get_property::<String>("path").ok());
            path.is_some_and(|path| path.ends_with(name))
        })
    };
    wait_for("second fade", 9.0, || on_a_deck("c.wav") && p.is_crossfading());
    let mut samples = 0;
    while p.is_crossfading() {
        let out = p.decks.mpv(0).unwrap();
        let inc = p.decks.mpv(1).unwrap();
        let (a, b) = (
            out.get_property::<f64>("volume").unwrap_or(0.0),
            inc.get_property::<f64>("volume").unwrap_or(0.0),
        );
        if a > 10.0 && b > 10.0 {
            assert!(!out.get_property::<bool>("pause").unwrap(), "outgoing deck paused");
            assert!(!inc.get_property::<bool>("pause").unwrap(), "incoming deck paused");
            samples += 1;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(samples >= 5, "the second skip cut instead of fading: {samples} overlap samples");
    let playing = p.mpv().get_property::<String>("path").unwrap_or_default();
    assert!(playing.ends_with("c.wav"), "expected the third track, got {playing}");
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, PlayerEvent::TrackEnded), "a manual skip advanced the queue");
    }
    p.stop().unwrap();
}

/// Two skips before the first one's file is open fade in the *last* track picked: the abandoned
/// load's `FileLoaded` must not start the overlap.
#[test]
fn manual_crossfade_survives_a_double_skip_before_the_fade_starts() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    let c = dir.path().join("c.wav");
    for (path, hz) in [(&a, 220.0), (&b, 440.0), (&c, 880.0)] {
        wav(path, 30.0, |t| tone(hz, t));
    }
    let p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let other = p.idle_mpv().unwrap();
    for m in [p.mpv(), other.as_ref()] {
        m.set_property("ao", "null").unwrap();
        m.set_property("pause", true).unwrap();
    }
    p.set_volume(100).unwrap();
    p.set_crossfade(Some(3.0));
    p.load_fading(a.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("a playing", 5.0, || p.mpv().get_property::<f64>("time-pos").unwrap_or(0.0) > 0.2);

    // Two skips back to back, before the first one's file is open. The overlap that follows has
    // to be the one for the *last* skip: a `FileLoaded` from the abandoned load must not start it.
    p.load_fading(b.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.load_fading(c.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    wait_for("fade starts", 6.0, || p.is_crossfading());
    let incoming = p.decks.mpv(1).unwrap().get_property::<String>("path").unwrap_or_default();
    assert!(incoming.ends_with("c.wav"), "faded in the wrong track: {incoming}");
    wait_for("fade done", 8.0, || !p.is_crossfading());
    let playing = p.mpv().get_property::<String>("path").unwrap_or_default();
    assert!(playing.ends_with("c.wav"), "expected the last track, got {playing}");
    p.stop().unwrap();
}

/// `loop-file` is per mpv instance, so repeat-one has to reach the deck the fade moves to, in both
/// directions.
#[test]
fn manual_crossfade_carries_repeat_one_over_to_the_new_deck() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    let c = dir.path().join("c.wav");
    for (path, hz) in [(&a, 220.0), (&b, 440.0), (&c, 880.0)] {
        wav(path, 30.0, |t| tone(hz, t));
    }
    let p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let other = p.idle_mpv().unwrap();
    for m in [p.mpv(), other.as_ref()] {
        m.set_property("ao", "null").unwrap();
        m.set_property("ao-null-untimed", false).unwrap();
        m.set_property("pause", true).unwrap();
    }
    p.set_volume(100).unwrap();
    p.set_crossfade(Some(1.0));
    p.set_loop_file(true).unwrap();
    p.load_fading(a.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("a playing", 5.0, || p.mpv().get_property::<f64>("time-pos").unwrap_or(0.0) > 0.2);

    // `loop-file` lives on the deck, so the track the user skipped to has to be told about
    // repeat-one as well: otherwise it plays straight through a mode the app still reports as on.
    p.load_fading(b.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    wait_for("first fade", 5.0, || p.is_crossfading());
    wait_for("first fade done", 6.0, || !p.is_crossfading());
    let second = p.mpv().get_property::<String>("loop-file").unwrap_or_default();
    assert_eq!(second, "inf", "repeat-one was lost on the deck that took over");

    // And off again: the deck holding an old `inf` from the track it faded out must not keep it.
    p.set_loop_file(false).unwrap();
    p.load_fading(c.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    wait_for("second fade", 5.0, || p.is_crossfading());
    wait_for("second fade done", 6.0, || !p.is_crossfading());
    let third = p.mpv().get_property::<String>("loop-file").unwrap_or_default();
    assert_eq!(third, "no", "the new deck kept looping with repeat-one off");
    p.stop().unwrap();
}

/// A repeat change made while the picked track is still opening is honoured by the swap, not lost
/// on the deck that fades out.
#[test]
fn manual_crossfade_honours_a_repeat_change_made_while_the_track_opens() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    for (path, hz) in [(&a, 220.0), (&b, 880.0)] {
        wav(path, 30.0, |t| tone(hz, t));
    }
    let p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let other = p.idle_mpv().unwrap();
    for m in [p.mpv(), other.as_ref()] {
        m.set_property("ao", "null").unwrap();
        m.set_property("ao-null-untimed", false).unwrap();
        m.set_property("pause", true).unwrap();
    }
    p.set_volume(100).unwrap();
    p.set_crossfade(Some(1.0));
    p.set_loop_file(true).unwrap();
    p.load_fading(a.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("a playing", 5.0, || p.mpv().get_property::<f64>("time-pos").unwrap_or(0.0) > 0.2);

    // Repeat-one goes off while the picked track is still opening: the deck it lands on was set up
    // under the old value, so the swap has to write it again before that deck is heard.
    p.load_fading(b.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.set_loop_file(false).unwrap();
    wait_for("fade starts", 6.0, || p.is_crossfading());
    wait_for("fade done", 6.0, || !p.is_crossfading());
    let playing = p.mpv().get_property::<String>("path").unwrap_or_default();
    assert!(playing.ends_with("b.wav"), "expected the picked track, got {playing}");
    let looped = p.mpv().get_property::<String>("loop-file").unwrap_or_default();
    assert_eq!(looped, "no", "the deck kept the repeat-one it was loaded with");
    p.stop().unwrap();
}

/// A queue edit drops the primed lookahead; it must not drop a change the user already made while
/// that change is still opening.
#[test]
fn manual_crossfade_survives_a_queue_edit_while_the_track_is_opening() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    for (path, hz) in [(&a, 220.0), (&b, 880.0)] {
        wav(path, 30.0, |t| tone(hz, t));
    }
    let p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let other = p.idle_mpv().unwrap();
    for m in [p.mpv(), other.as_ref()] {
        m.set_property("ao", "null").unwrap();
        m.set_property("ao-null-untimed", false).unwrap();
        m.set_property("pause", true).unwrap();
    }
    p.set_volume(100).unwrap();
    p.set_crossfade(Some(1.0));
    p.load_fading(a.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("a playing", 5.0, || p.mpv().get_property::<f64>("time-pos").unwrap_or(0.0) > 0.2);

    // A queue edit drops the primed lookahead while the change the user already made is still
    // opening. That one is not a lookahead: dropping it would leave the app playing a track the
    // user never picked.
    p.load_fading(b.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.clear_playlist().unwrap();
    wait_for("fade starts", 6.0, || p.is_crossfading());
    wait_for("fade done", 6.0, || !p.is_crossfading());
    let playing = p.mpv().get_property::<String>("path").unwrap_or_default();
    assert!(playing.ends_with("b.wav"), "the queue edit dropped the picked track: {playing}");
    p.stop().unwrap();
}

/// Null output in real time, paused, on both decks (the idle one is built here).
fn two_null_decks(p: &Player) {
    let idle = p.idle_mpv().unwrap();
    for m in [p.mpv(), idle.as_ref()] {
        m.set_property("ao", "null").unwrap();
        m.set_property("ao-null-untimed", false).unwrap();
        m.set_property("pause", true).unwrap();
    }
    p.set_volume(100).unwrap();
}

fn ended(events: &mut UnboundedReceiver<PlayerEvent>, count: &mut usize) {
    while let Ok(event) = events.try_recv() {
        match event {
            PlayerEvent::TrackEnded => *count += 1,
            PlayerEvent::Error(error)
            | PlayerEvent::TrackFailed(error)
            | PlayerEvent::LookaheadFailed(error) => panic!("playback: {error}"),
            PlayerEvent::LookaheadDropped | PlayerEvent::AudioDeviceLost { .. } => {
                panic!("audio output lost")
            }
            _ => {}
        }
    }
}

/// Crossfade turned off mid-song with the next track already preloaded on the other deck (the
/// lyric editor opening, #694). `set_crossfade(None)` drops that preload, and the app re-primes:
/// `clear_playlist` then `enqueue`, which must now append to the deck playing. The song then ends
/// with no fade and mpv goes straight into the next one on the same deck, never idle.
#[test]
fn crossfade_turned_off_mid_song_reprimes_as_a_gapless_append() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.wav");
    let second = dir.path().join("second.wav");
    wav(&first, 2.5, |t| tone(440.0, t));
    wav(&second, 2.5, |t| tone(880.0, t));
    let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let mut events = p.take_events().unwrap();
    two_null_decks(&p);
    p.set_crossfade(Some(1.5));
    p.load(first.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.enqueue(second.to_str().unwrap()).unwrap();
    wait_for("incoming preload", 5.0, || p.decks.preloaded.load(Ordering::Acquire));

    assert!(p.set_crossfade(None), "turning crossfade off is a flip");
    assert!(!p.decks.preloaded.load(Ordering::Acquire), "the preload is dropped");
    p.clear_playlist().unwrap();
    p.enqueue(second.to_str().unwrap()).unwrap();
    assert_eq!(p.mpv().get_property::<i64>("playlist-count").unwrap(), 2, "appended");

    p.play().unwrap();
    let (mut count, mut started) = (0, false);
    wait_for("gapless advance into the second track", 6.0, || {
        assert!(!p.decks.fading.load(Ordering::Acquire), "faded with crossfade off");
        assert_eq!(p.decks.active.load(Ordering::Acquire), 0, "switched decks");
        started |= p.mpv().get_property::<f64>("time-pos").is_ok();
        assert!(!started || !p.is_idle(), "went idle instead of playing the appended track");
        ended(&mut events, &mut count);
        let on_second =
            p.mpv().get_property::<String>("path").is_ok_and(|path| path.ends_with("second.wav"));
        if count == 0 || !on_second {
            return false;
        }
        p.mpv().get_property::<f64>("time-pos").is_ok_and(|t| t > 0.1)
    });
    assert_eq!(count, 1, "one queue advance");
    assert!(!p.is_idle(), "went idle instead of playing the appended track");
    assert!(!p.decks.preloaded.load(Ordering::Acquire));
    p.stop().unwrap();
}

/// The reverse (leaving the editor mid-song): the next track was appended to mpv's playlist, and
/// after the flip the re-prime puts it on the other deck, so the song fades into it.
#[test]
fn crossfade_turned_on_mid_song_reprimes_as_a_preload() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.wav");
    let second = dir.path().join("second.wav");
    wav(&first, 4.0, |t| tone(440.0, t));
    wav(&second, 4.0, |t| tone(880.0, t));
    let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let mut events = p.take_events().unwrap();
    two_null_decks(&p);
    p.load(first.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.enqueue(second.to_str().unwrap()).unwrap();
    assert_eq!(p.mpv().get_property::<i64>("playlist-count").unwrap(), 2, "appended");

    assert!(p.set_crossfade(Some(1.5)), "turning crossfade on is a flip");
    p.clear_playlist().unwrap();
    assert_eq!(p.mpv().get_property::<i64>("playlist-count").unwrap(), 1, "append dropped");
    p.enqueue(second.to_str().unwrap()).unwrap();
    wait_for("incoming preload", 5.0, || p.decks.preloaded.load(Ordering::Acquire));
    assert_eq!(p.mpv().get_property::<i64>("playlist-count").unwrap(), 1, "not appended");

    p.play().unwrap();
    wait_for("crossfade start", 6.0, || p.decks.fading.load(Ordering::Acquire));
    assert_eq!(p.decks.active.load(Ordering::Acquire), 1, "the preloaded deck took over");
    let mut count = 0;
    wait_for("fade start advance", 2.0, || {
        ended(&mut events, &mut count);
        count > 0
    });
    assert_eq!(count, 1, "one queue advance");
    p.stop().unwrap();
}

/// The lyric editor stamps a tap with `clock()`, so a read has to be the position at that instant
/// at any tempo: read at uneven intervals, it must stay on one straight line against the wall
/// clock. 20 ms is the editor's whole budget; a fresh read strays well under one.
#[test]
fn clock_reads_follow_the_wall_clock_at_any_tempo() {
    let dir = std::env::temp_dir().join("aura-clock-test");
    std::fs::create_dir_all(&dir).unwrap();
    let track = dir.join("tone.wav");
    wav(&track, 30.0, |t| tone(440.0, t));
    let p = Player::new(dir.to_str().unwrap()).unwrap();
    p.mpv().set_property("ao", "null").unwrap();
    p.mpv().set_property("ao-null-untimed", false).unwrap();
    assert_eq!(p.clock(), None, "nothing loaded has no position");
    p.load(track.to_str().unwrap(), &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    wait_for("playback", 5.0, || p.clock().is_some_and(|c| c > 0.1));
    let t0 = Instant::now();
    for speed in [1.0, 0.75] {
        p.set_speed(speed).unwrap();
        p.seek(5.0).unwrap();
        std::thread::sleep(Duration::from_millis(1000)); // the output buffer settles after a seek
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for i in 0..60 {
            std::thread::sleep(Duration::from_millis(13 + (i * 7 % 11)));
            let before = Instant::now();
            let pos = p.clock().unwrap();
            let at = (before.duration_since(t0) + before.elapsed() / 2).as_secs_f64();
            let off = pos - speed * at;
            (lo, hi) = (lo.min(off), hi.max(off));
        }
        let spread = (hi - lo) * 1000.0;
        assert!(spread < 20.0, "clock reads at {speed}x spread over {spread:.1} ms");
    }
    p.stop().unwrap();
}

/// Serves `body` over loopback HTTP, `rate` bytes a second (`None` for as fast as it goes), the way
/// a googlevideo link that only just keeps up does (#956). The first MiB goes at full speed, as the
/// first piece did in that log; trickled, ffmpeg's probe alone takes seconds. Honours
/// `Range: bytes=X-`, which is how mpv seeks, and stops writing when mpv hangs up.
fn trickle_server(body: Vec<u8>, rate: Option<usize>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/song.wav", listener.local_addr().unwrap());
    let body = Arc::new(body);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let (Ok(mut conn), body) = (conn, body.clone()) else { return };
            std::thread::spawn(move || {
                let mut reader = BufReader::new(conn.try_clone().unwrap());
                let mut from = None;
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 && line.trim() != "" {
                    let lower = line.trim().to_ascii_lowercase();
                    if let Some(r) = lower.strip_prefix("range: bytes=") {
                        from = r.split('-').next().and_then(|n| n.parse::<usize>().ok());
                    }
                    line.clear();
                }
                let start = from.unwrap_or(0).min(body.len());
                let (total, last) = (body.len(), body.len() - 1);
                let head = match from {
                    Some(_) => format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{last}/{total}\r\n"
                    ),
                    None => "HTTP/1.1 200 OK\r\n".to_owned(),
                };
                let head = format!(
                    "{head}Content-Type: audio/wav\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    total - start
                );
                if conn.write_all(head.as_bytes()).is_err() {
                    return;
                }
                let piece = rate.map_or(total, |r| r / 20);
                let mut at = start;
                for chunk in body[start..].chunks(piece) {
                    if conn.write_all(chunk).is_err() {
                        return; // mpv hung up: a seek, or another file
                    }
                    at += chunk.len();
                    if rate.is_some() && at > 1 << 20 {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            });
        }
    });
    url
}

fn tone_wav(name: &str, seconds: f64) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    wav(&path, seconds, |t| tone(440.0, t));
    std::fs::read(path).unwrap()
}

/// Every event until `deadline`, without blocking the caller past it.
fn drain(rx: &mut UnboundedReceiver<PlayerEvent>, until: Instant) -> Vec<PlayerEvent> {
    let mut seen = Vec::new();
    while Instant::now() < until {
        match rx.try_recv() {
            Ok(e) => seen.push(e),
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    seen
}

fn starving(seen: &[PlayerEvent]) -> usize {
    seen.iter().filter(|e| matches!(e, PlayerEvent::Starving(_))).count()
}

/// #956 against the real player: a link trickling below the bitrate keeps mpv running dry. It is
/// reported once, naming the file, and the app's recovery (the same track from a fresh link, at
/// the position it had reached) carries on from there without another report.
#[test]
fn a_stream_slower_than_playback_is_reported_once() {
    // 48 kHz stereo s16 is 192 KB/s, so 110 KB/s runs dry every second or so.
    let song = tone_wav("slow.wav", 60.0);
    let slow = trickle_server(song.clone(), Some(110_000));
    let fresh = trickle_server(song, None);
    let dir = tempfile::tempdir().unwrap();
    let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
    p.mpv().set_property("ao", "null").unwrap();
    let mut rx = p.take_events().unwrap();
    p.load(&slow, &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();

    let t0 = Instant::now();
    let mut seen = Vec::new();
    let path = loop {
        assert!(t0.elapsed() < Duration::from_secs(25), "never reported, saw {seen:?}");
        if let Ok(e) = rx.try_recv() {
            if let PlayerEvent::Starving(path) = &e {
                break path.clone();
            }
            seen.push(e);
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    assert_eq!(path, slow, "the report names the file mpv was given");
    // Not before the grace after the load, where buffering is the connection filling.
    assert!(t0.elapsed() >= super::starve::GRACE, "reported after {:?}", t0.elapsed());
    // Still the same starving stream, but it has been said once already.
    assert_eq!(starving(&drain(&mut rx, Instant::now() + Duration::from_secs(3))), 0);

    let pos = p.clock().expect("a position to resume at");
    p.load(&fresh, &HashMap::new(), None, Some(pos), false).unwrap();
    p.play().unwrap();
    wait_for("the fresh link plays", 5.0, || p.clock().is_some_and(|c| c > pos + 0.5));
    let resumed = p.mpv().get_property::<f64>("time-pos").unwrap();
    assert!((pos..pos + 3.0).contains(&resumed), "resumed at {resumed}, left at {pos}");
    // Past the grace on a link that keeps up: nothing more to report.
    let after = drain(&mut rx, Instant::now() + super::starve::GRACE + Duration::from_secs(3));
    assert_eq!(starving(&after), 0, "{after:?}");
    assert!(p.clock().is_some_and(|c| c > pos + 5.0), "fresh link stalled");
}

/// The buffering a seek causes is expected, even on a slow link: a listener scrubbing through a
/// song must not have it reloaded under them.
#[test]
fn buffering_after_seeks_is_not_starving() {
    let slow = trickle_server(tone_wav("seek.wav", 60.0), Some(110_000));
    let dir = tempfile::tempdir().unwrap();
    let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
    p.mpv().set_property("ao", "null").unwrap();
    let mut rx = p.take_events().unwrap();
    p.load(&slow, &HashMap::new(), None, None, false).unwrap();
    p.play().unwrap();
    // A seek before the file is open is refused.
    wait_for("playback", 10.0, || p.clock().is_some_and(|c| c > 0.1));
    let (mut seen, mut dry_outs, mut dry) = (Vec::new(), 0, false);
    // Longer than the slow link above takes to be reported, one seek inside every grace.
    for target in [10.0, 20.0, 30.0, 15.0, 25.0, 35.0, 5.0] {
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            seen.extend(drain(&mut rx, Instant::now() + Duration::from_millis(20)));
            let now = p.mpv().get_property::<bool>("paused-for-cache").unwrap_or(false);
            dry_outs += usize::from(now && !dry);
            dry = now;
        }
        p.seek(target).unwrap();
    }
    // Otherwise this passes on a link that never ran dry at all.
    assert!(dry_outs >= 2 * super::starve::COUNT, "only {dry_outs} dry-outs");
    assert_eq!(starving(&seen), 0, "{seen:?}");
}

/// An output that is there and will not open, as a Bluetooth speaker is for its first seconds.
fn break_output(m: &Mpv) {
    m.set_property("ao", "alsa").unwrap();
    m.set_property("audio-device", "alsa/hw:99").unwrap();
}

fn mend_output(m: &Mpv) {
    m.set_property("audio-device", "auto").unwrap();
    m.set_property("ao", "null").unwrap();
}

/// The event `wanted` picks out, or a panic after five seconds.
fn wait_event(
    events: &mut UnboundedReceiver<PlayerEvent>,
    what: &str,
    wanted: fn(&PlayerEvent) -> bool,
) {
    wait_for(what, 5.0, || std::iter::from_fn(|| events.try_recv().ok()).any(|e| wanted(&e)));
}

/// What the app builds its retry on: a device that will not open leaves mpv idle and *not* paused
/// (which is how it tells music that was sounding from music that was not), and the same file
/// loaded again once the device works plays from where it was.
#[cfg(target_os = "linux")]
#[test]
fn a_track_comes_back_once_its_audio_device_opens() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    wav(&a, 30.0, |t| tone(220.0, t));
    let mut p = Player::new(dir.path().to_str().unwrap()).unwrap();
    let mut events = p.take_events().unwrap();
    let load = |p: &Player| {
        p.load(a.to_str().unwrap(), &HashMap::new(), None, Some(12.0), false).unwrap();
        p.play().unwrap();
    };
    break_output(p.mpv());
    load(&p);
    wait_event(&mut events, "device lost", |e| matches!(e, PlayerEvent::AudioDeviceLost { .. }));
    p.stop().unwrap();
    wait_for("idle", 5.0, || p.is_idle());
    assert!(!p.is_paused());

    mend_output(p.mpv());
    load(&p);
    wait_for("playing again", 5.0, || {
        p.mpv().get_property::<f64>("time-pos").unwrap_or(0.0) > 12.2
    });
    p.stop().unwrap();
}

/// A song and its video, which is the same with two seconds of something else ahead.
const INTRO: f64 = 2.0;

fn versions(dir: &Path) -> (Player, [String; 2]) {
    let paths = ["song.wav", "video.wav"].map(|n| dir.join(n));
    let sound = |t: f64| 0.5 * tone(300.0 + 20.0 * t.floor(), t);
    wav(&paths[0], 40.0, sound);
    wav(&paths[1], 42.0, |t| if t < INTRO { 0.0 } else { sound(t - INTRO) });
    let p = Player::new(dir.to_str().unwrap()).unwrap();
    two_null_decks(&p);
    (p, paths.map(|p| p.to_str().unwrap().to_owned()))
}

fn at(m: &Mpv) -> f64 {
    m.get_property("audio-pts").unwrap()
}

/// The song goes on as its video and back: always heard, never twice, and never mixed as if it
/// were another one, whatever the crossfade says.
#[test]
fn a_song_changes_to_its_video_and_back_without_a_gap() {
    for crossfade in [None, Some(5.0)] {
        let dir = tempfile::tempdir().unwrap();
        let (mut p, [song, video]) = versions(dir.path());
        let mut events = p.take_events().unwrap();
        p.set_crossfade(crossfade);
        p.set_dj(crossfade.is_some());
        p.load(&song, &HashMap::new(), None, Some(5.0), false).unwrap();
        p.play().unwrap();
        wait_for("the song", 5.0, || p.clock().is_some_and(|t| t > 5.3));
        for (n, (to, offset)) in [(&video, INTRO), (&song, -INTRO)].into_iter().enumerate() {
            while events.try_recv().is_ok() {}
            let from = p.decks.active.load(Ordering::SeqCst);
            let (old, new) =
                (p.decks.mpv(from).unwrap().clone(), p.decks.mpv(1 - from).unwrap().clone());
            let before = at(&old);
            let started = Instant::now();
            assert!(p.swap_version(to, &HashMap::new(), None, false, move |t| t + offset).unwrap());
            // Ticks sent just before it are in the old version's time.
            while events.try_recv().is_ok() {}
            p.play().unwrap();
            // The app primes the next song right away.
            p.enqueue(&song).unwrap();
            wait_for("the change", 6.0, || {
                let changing = p.is_crossfading();
                assert!(changing || old.get_property::<f64>("volume").unwrap() == 100.0);
                changing
            });
            assert!((at(&new) - at(&old) - offset).abs() < 0.03, "{} {}", at(&new), at(&old));
            let fading = Instant::now();
            while p.is_crossfading() {
                let heard = [&old, &new].map(|m| m.get_property::<f64>("volume").unwrap());
                assert!(heard[0].max(heard[1]) > 70.0, "a hole: {heard:?}");
                std::thread::sleep(Duration::from_millis(3));
            }
            assert!(fading.elapsed().as_secs_f64() < 0.6, "it was mixed");
            let gone = at(&new) - offset - before;
            assert!((gone - started.elapsed().as_secs_f64()).abs() < 0.06, "{n}: {gone}");
            assert_eq!(new.get_property::<f64>("speed").unwrap(), 1.0);
            assert!(!new.get_property::<String>("af").unwrap().contains("@dj"));
            // The bar goes on in the new version's time.
            while let Ok(e) = events.try_recv() {
                assert!(!matches!(e, PlayerEvent::TrackEnded));
                if let PlayerEvent::Position(t) = e {
                    assert!(t > before + offset - 0.1, "{t} after {before}");
                }
            }
            // Behind the new version, on the deck or in its playlist.
            wait_for("the next song", 3.0, || match crossfade {
                None => new.get_property::<i64>("playlist-count").unwrap() == 2,
                Some(_) => p.decks.preloaded.load(Ordering::Acquire),
            });
            p.clear_playlist().unwrap();
        }
    }
}

#[test]
fn pausing_or_seeking_while_the_other_version_opens_is_obeyed() {
    let dir = tempfile::tempdir().unwrap();
    let (p, [song, video]) = versions(dir.path());
    p.load(&song, &HashMap::new(), None, Some(5.0), false).unwrap();
    assert!(
        !p.swap_version(&video, &HashMap::new(), None, false, |t| t).unwrap(),
        "nothing is heard"
    );
    p.play().unwrap();
    wait_for("the song", 5.0, || p.clock().is_some_and(|t| t > 5.3));
    assert!(p.swap_version(&video, &HashMap::new(), None, false, |t| t + INTRO).unwrap());
    std::thread::sleep(Duration::from_millis(250));
    p.pause().unwrap();
    let on = |path: &str| p.current_path().as_deref() == Some(path) && !p.is_crossfading();
    wait_for("the video, paused", 6.0, || on(&video));
    std::thread::sleep(Duration::from_millis(200));
    assert!(p.is_paused());
    assert!((7.3..8.0).contains(&p.clock().unwrap()), "{:?}", p.clock());

    p.play().unwrap();
    wait_for("the video", 3.0, || p.clock().is_some_and(|t| t > 8.0));
    assert!(p.swap_version(&song, &HashMap::new(), None, false, |t| t - INTRO).unwrap());
    p.seek(20.0).unwrap();
    wait_for("the song where asked", 6.0, || on(&song));
    assert!((19.9..21.5).contains(&p.clock().unwrap()), "{:?}", p.clock());
    assert!(!p.is_paused());
}

/// In a native window the video's picture comes up on its own deck while that one is still silent,
/// and the picture leaving waits until its deck is: either holds mpv, and the sound with it.
#[test]
fn the_picture_changes_decks_only_in_silence() {
    let dir = tempfile::tempdir().unwrap();
    let (p, [song, video]) = versions(dir.path());
    let decks = [0, 1].map(|n| p.decks.mpv(n).unwrap().clone());
    for m in &decks {
        m.set_property("vo", "null").unwrap();
    }
    p.decks.wid.store(1, Ordering::SeqCst);
    let shows = |n: usize| decks[n].get_property::<i64>("video-out-params/w").is_ok();
    let vo = |n: usize| decks[n].get_property::<bool>("vo-configured").unwrap_or(false);
    p.load(&song, &HashMap::new(), None, Some(5.0), false).unwrap();
    p.play().unwrap();
    wait_for("the song", 5.0, || p.clock().is_some_and(|t| t > 5.3));
    let from = p.decks.active.load(Ordering::SeqCst);

    assert!(p.swap_version(&video, &HashMap::new(), None, true, |t| t + INTRO).unwrap());
    p.set_video_for(&video, "av://lavfi:testsrc2=size=320x180:rate=25");
    p.set_video_visible(true);
    let mut early = false;
    wait_for("the video", 8.0, || {
        let changing = p.is_crossfading();
        assert!(changing || !vo(from), "the song's own deck was held");
        early |= !changing && shows(1 - from);
        changing
    });
    assert!(early, "the picture came up while the video was heard");
    wait_for("the end of the change", 3.0, || !p.is_crossfading());
    assert!((at(&decks[1 - from]) - INTRO) > 5.3 && shows(1 - from));

    assert!(p.swap_version(&song, &HashMap::new(), None, false, |t| t - INTRO).unwrap());
    p.set_video_visible(false);
    wait_for("the song again", 6.0, || {
        let changing = p.is_crossfading();
        assert!(changing || shows(1 - from), "the picture left while its deck was heard");
        changing
    });
    wait_for("the picture to leave", 3.0, || !vo(1 - from));

    // Called off half way, the deck still playing gets the picture's place back.
    assert!(p.swap_version(&video, &HashMap::new(), None, true, |t| t + INTRO).unwrap());
    p.set_video_visible(true);
    wait_for("the other deck's turn", 3.0, || vo(1 - from));
    p.clear_playlist().unwrap();
    p.stop().unwrap();
}

/// Another quality of the video is another picture for the same sound: the picture changes, and the
/// sound goes on as if nothing had. The last one picked stays, whichever opens first.
#[test]
fn another_quality_changes_only_the_picture() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, [song, _]) = versions(dir.path());
    let mut events = p.take_events().unwrap();
    // The DJ mix and the crossfade have no say in it.
    p.set_crossfade(Some(5.0));
    p.set_dj(true);
    let m = p.mpv().clone();
    m.set_property("vo", "null").unwrap();
    let picture = |size: &str| format!("av://lavfi:testsrc2=size={size}:rate=25");
    let wide = || m.get_property::<i64>("video-out-params/w").ok();
    p.set_video_visible(true);
    p.load(&song, &HashMap::new(), None, Some(5.0), false).unwrap();
    p.set_video_for(&song, &picture("320x180"));
    p.play().unwrap();
    wait_for("the first picture", 5.0, || wide() == Some(320));
    wait_for("the song", 5.0, || p.clock().is_some_and(|t| t > 5.5));

    let (started, from) = (Instant::now(), at(&m));
    let off = || at(&m) - from - started.elapsed().as_secs_f64();
    let hears_it_all = |what: &str, done: &dyn Fn() -> bool| {
        let until = Instant::now() + Duration::from_secs(5);
        let mut settled = None;
        while settled.is_none_or(|s: Instant| s.elapsed() < Duration::from_millis(500)) {
            assert!(off().abs() < 0.06, "{what}: the sound is off by {}", off());
            assert!(!p.is_crossfading());
            assert!(Instant::now() < until, "timed out: {what}");
            if settled.is_none() && done() {
                settled = Some(Instant::now());
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    };
    p.set_video_for(&song, &picture("640x360"));
    hears_it_all("another quality", &|| wide() == Some(640));
    p.set_video_for(&song, &picture("1280x720"));
    p.set_video_for(&song, &picture("320x180"));
    hears_it_all("a change of mind", &|| wide() == Some(320));
    wait_for("the others to go", 3.0, || crate::video::video_count(&m) == 1);
    assert_eq!(wide(), Some(320));

    // One that does not open leaves the picture that is up.
    p.set_video_for(&song, "/nowhere/to/be/found.webm");
    let mut sizes = Vec::new();
    let mut failed = false;
    wait_for("the failure", 5.0, || {
        while let Ok(e) = events.try_recv() {
            match e {
                PlayerEvent::VideoAttached { audio, width, .. } => {
                    assert_eq!(audio, song);
                    sizes.push(width);
                }
                PlayerEvent::VideoFailed(_) => failed = true,
                PlayerEvent::TrackEnded | PlayerEvent::TrackFailed(_) => panic!("{e:?}"),
                _ => {}
            }
        }
        failed
    });
    assert_eq!(wide(), Some(320));
    assert_eq!((sizes.first(), sizes.last()), (Some(&320), Some(&320)));
    assert!(sizes.contains(&640));
    p.stop().unwrap();
}

/// Karaoke on and off: the same song from another file, with no gap, no jump and nothing mixed as
/// if it were another song, whatever the crossfade says. As a file and as a WAV being written.
#[test]
fn karaoke_comes_and_goes_without_a_gap() {
    for (crossfade, growing) in [(None, true), (Some(5.0), false)] {
        let dir = tempfile::tempdir().unwrap();
        let (mut p, [song, _]) = versions(dir.path());
        let voiceless = dir.path().join("voiceless.wav").to_str().unwrap().to_owned();
        std::fs::copy(&song, &voiceless).unwrap();
        let mut events = p.take_events().unwrap();
        p.set_crossfade(crossfade);
        p.load(&song, &HashMap::new(), None, Some(5.0), false).unwrap();
        assert!(!p.swap_source(&voiceless, &HashMap::new(), None, false, growing).unwrap());
        p.play().unwrap();
        wait_for("the song", 5.0, || p.clock().is_some_and(|t| t > 5.3));
        for to in [&voiceless, &song] {
            let from = p.decks.active.load(Ordering::SeqCst);
            let decks = [from, 1 - from].map(|n| p.decks.mpv(n).unwrap().clone());
            let (before, started) = (at(&decks[0]), Instant::now());
            assert!(p.swap_source(to, &HashMap::new(), None, false, growing).unwrap());
            assert_eq!(p.heading_to().as_ref(), Some(to));
            wait_for("the change", 6.0, || {
                let changing = p.is_crossfading();
                assert!(changing || decks[0].get_property::<f64>("volume").unwrap() == 100.0);
                changing
            });
            assert!((at(&decks[1]) - at(&decks[0])).abs() < 0.03);
            while p.is_crossfading() {
                let heard = decks.each_ref().map(|m| m.get_property::<f64>("volume").unwrap());
                assert!(heard[0].max(heard[1]) > 70.0, "a hole: {heard:?}");
                std::thread::sleep(Duration::from_millis(3));
            }
            let gone = at(&decks[1]) - before;
            assert!((gone - started.elapsed().as_secs_f64()).abs() < 0.06, "a jump: {gone}");
            assert_eq!(p.path().as_ref(), Some(to));
        }
        while let Ok(e) = events.try_recv() {
            assert!(!matches!(e, PlayerEvent::TrackEnded | PlayerEvent::SwapFailed(_)), "{e:?}");
        }
    }
}

/// Changed one's mind, or the instrumental does not open: the song goes on, on its own deck.
#[test]
fn karaoke_called_off_or_broken_leaves_the_song_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, [song, other]) = versions(dir.path());
    let mut events = p.take_events().unwrap();
    p.load(&song, &HashMap::new(), None, Some(5.0), false).unwrap();
    p.play().unwrap();
    wait_for("the song", 5.0, || p.clock().is_some_and(|t| t > 5.3));
    let m = p.mpv().clone();
    let (before, started) = (at(&m), Instant::now());
    let undisturbed = || {
        assert_eq!(p.path().as_ref(), Some(&song));
        assert_eq!(m.get_property::<f64>("volume").unwrap(), 100.0);
        assert!((at(&m) - before - started.elapsed().as_secs_f64()).abs() < 0.06);
    };
    assert!(!p.stay(), "nothing to call off");
    assert!(p.swap_source(&other, &HashMap::new(), None, false, false).unwrap());
    assert!(p.stay());
    assert_eq!(p.heading_to().as_ref(), Some(&song));
    let until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < until {
        undisturbed();
        std::thread::sleep(Duration::from_millis(20));
    }

    while events.try_recv().is_ok() {}
    assert!(p.swap_source("/nowhere/voiceless.flac", &HashMap::new(), None, false, false).unwrap());
    let mut failed = false;
    wait_for("the failure", 5.0, || {
        while let Ok(e) = events.try_recv() {
            assert!(!matches!(e, PlayerEvent::TrackFailed(_) | PlayerEvent::TrackEnded), "{e:?}");
            failed |= matches!(e, PlayerEvent::SwapFailed(_));
        }
        failed
    });
    undisturbed();
    assert!(!p.is_changing());
}

/// A video whose sound becomes karaoke keeps its picture up: the old one until the new deck has the
/// same one ready. Meanwhile the glow asks for no copies, which would hold the deck being heard.
#[test]
fn a_video_keeps_its_picture_through_karaoke() {
    let dir = tempfile::tempdir().unwrap();
    let (p, [song, _]) = versions(dir.path());
    let voiceless = dir.path().join("voiceless.wav").to_str().unwrap().to_owned();
    std::fs::copy(&song, &voiceless).unwrap();
    let decks = [0, 1].map(|n| p.decks.mpv(n).unwrap().clone());
    for m in &decks {
        m.set_property("vo", "null").unwrap();
    }
    let picture = "av://lavfi:testsrc2=size=320x180:rate=25:duration=30";
    let shows = |n: usize| {
        decks[n].get_property::<bool>("vo-configured").unwrap_or(false)
            && decks[n].get_property::<i64>("video-out-params/w").is_ok()
    };
    for embedded in [true, false] {
        p.decks.wid.store(embedded as i64, Ordering::SeqCst);
        decks.iter().for_each(|m| m.set_property("force-window", "no").unwrap());
        p.set_video_visible(true);
        p.load(&song, &HashMap::new(), None, Some(5.0), false).unwrap();
        p.set_video_for(&song, picture);
        p.play().unwrap();
        for to in [&voiceless, &song] {
            let from = p.decks.active.load(Ordering::SeqCst);
            wait_for("the video", 8.0, || shows(from) && p.clock().is_some_and(|t| t > 5.3));
            let (before, started) = (at(&decks[from]), Instant::now());
            assert!(p.swap_source(to, &HashMap::new(), None, true, false).unwrap());
            p.set_video_for(to, picture);
            wait_for("the change", 8.0, || {
                let changing = p.is_crossfading();
                assert!(changing || shows(from), "the picture went black");
                assert!(changing || p.video_thumbnail(128, None).is_none());
                changing
            });
            assert!(shows(1 - from), "no picture to change to");
            wait_for("the end of the change", 3.0, || !p.is_crossfading());
            let gone = at(&decks[1 - from]) - before;
            assert!((gone - started.elapsed().as_secs_f64()).abs() < 0.08, "a jump: {gone}");
            wait_for("the old picture to go", 3.0, || !shows(from));
            std::thread::sleep(Duration::from_millis(300));
            assert!(shows(1 - from));
            assert_eq!(crate::video::video_count(&decks[1 - from]), 1);
        }
        p.stop().unwrap();
        // mpv stops when it gets to it. Until then the next round would take this round's picture
        // and clock for its own, and change a song that has barely opened.
        decks.iter().for_each(|m| m.set_property("force-window", "no").unwrap());
        wait_for("the stop", 5.0, || p.clock().is_none() && !shows(0) && !shows(1));
    }
}
