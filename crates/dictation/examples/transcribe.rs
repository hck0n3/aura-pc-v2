//! What the recognizer hears in WAV files:
//! `ORT_DYLIB_PATH=… cargo run -p dictation --example transcribe -- <model dir> es "<hint>" a.wav…`

use std::path::Path;
use std::time::Instant;

use dictation::{sound, whisper};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, language, hint, files @ ..] = args.as_slice() else {
        anyhow::bail!("usage: transcribe <model dir> <language> <hint> <wav>…");
    };
    let started = Instant::now();
    let runtime = karaoke::runtime::from_env()?;
    let mut ear = whisper::Whisper::load(runtime, Path::new(dir), 4)?;
    println!("loaded in {:.2} s", started.elapsed().as_secs_f32());
    for file in files {
        let mut wav = hound::WavReader::open(file)?;
        let spec = wav.spec();
        let samples: Vec<f32> = wav
            .samples::<i16>()
            .step_by(spec.channels.into())
            .map(|s| Ok(f32::from(s?) / 32768.0))
            .collect::<anyhow::Result<_>>()?;
        let started = Instant::now();
        let text =
            ear.hear(&sound::resample(&samples, spec.sample_rate as usize), language, hint)?;
        println!("{file}\t{:.2} s\t{}", started.elapsed().as_secs_f32(), whisper::plain(&text));
    }
    Ok(())
}
