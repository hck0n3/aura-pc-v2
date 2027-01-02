use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use libmpv2::events::{Event, EventContext};
use libmpv2::Mpv;

/// How much of a track to decode, and into what.
struct Part<'a> {
    /// Where to begin, as mpv writes it: `-60` is a minute before the end.
    start: Option<String>,
    secs: Option<f64>,
    rate: i64,
    channels: &'static str,
    format: &'static [&'static str],
    header: bool,
    /// mpv's `af`; empty for the sound as it is.
    filters: &'a str,
    /// What there is when it is cancelled is kept.
    partly: bool,
}

/// Decodes any audio file or URL to a WAV file using a separate temporary libmpv instance.
///
/// A separate instance is used because configuring mpv for PCM output (`ao=pcm`) alters
/// global audio parameters and output redirection for that instance. Isolating this in a
/// dedicated `Mpv` object prevents any interference with the player's active playback decks.
pub fn decode_to_wav(
    input: &str,
    out_wav: &Path,
    headers: &std::collections::HashMap<String, String>,
    cancel: &AtomicBool,
    // Stop decoding after this many seconds (mpv's `end`), so a track too long to process never
    // fills the disk with a multi-GB WAV first. `None` decodes everything.
    max_secs: Option<f64>,
) -> anyhow::Result<()> {
    let opts = DecodeOptions { filters: "", float: true, max_secs, progress: &mut |_| {} };
    decode_file(input, out_wav, headers, cancel, opts)
}

/// What [`decode_file`] does besides decoding.
pub struct DecodeOptions<'a> {
    /// mpv's `af`; empty for the sound as it is.
    pub filters: &'a str,
    /// Float samples, or 16-bit ones at half the size.
    pub float: bool,
    pub max_secs: Option<f64>,
    /// Hears how far along it is, 0.0 to 1.0.
    pub progress: &'a mut dyn FnMut(f64),
}

/// [`decode_to_wav`] with a filter chain, a smaller sample format and a progress report. A filter
/// this libmpv doesn't have is an error, never a file without it.
pub fn decode_file(
    input: &str,
    out_wav: &Path,
    headers: &std::collections::HashMap<String, String>,
    cancel: &AtomicBool,
    opts: DecodeOptions,
) -> anyhow::Result<()> {
    let whole = Part {
        start: None,
        secs: opts.max_secs,
        rate: 44_100,
        channels: "stereo",
        format: if opts.float { &["floatp", "float"] } else { &["s16"] },
        header: true,
        filters: opts.filters,
        partly: false,
    };
    decode(input, out_wav, headers, cancel, &whole, opts.progress)
}

/// The samples a second [`decode_edge`] gives.
pub const EDGE_RATE: u32 = 11_025;

/// The first `secs` of a track, or its last ones, small and in mono: enough to study its rhythm.
/// On an instance of its own too, so what is playing is never touched. `scratch` is written and
/// removed again.
pub fn decode_edge(
    input: &str,
    scratch: &Path,
    headers: &std::collections::HashMap<String, String>,
    cancel: &AtomicBool,
    secs: f64,
    from_end: bool,
) -> anyhow::Result<Vec<i16>> {
    let start = from_end.then(|| format!("-{secs:.0}"));
    decode_small(input, scratch, headers, cancel, (start, (!from_end).then_some(secs)), false)
}

/// The first `secs` of a track as [`decode_edge`] gives them, or what there is of them when `enough`
/// is raised: somebody waits for it.
pub(crate) fn decode_start(
    input: &str,
    scratch: &Path,
    headers: &std::collections::HashMap<String, String>,
    enough: &AtomicBool,
    secs: f64,
) -> anyhow::Result<Vec<i16>> {
    decode_small(input, scratch, headers, enough, (None, Some(secs)), true)
}

/// The `secs` of a track from `start` on, as [`decode_edge`] gives them.
pub(crate) fn decode_around(
    input: &str,
    scratch: &Path,
    headers: &std::collections::HashMap<String, String>,
    cancel: &AtomicBool,
    start: f64,
    secs: f64,
) -> anyhow::Result<Vec<i16>> {
    let part = (Some(format!("{start:.3}")), Some(start + secs));
    decode_small(input, scratch, headers, cancel, part, false)
}

/// What is heard of a track between two moments through `filters`, at 44.1 kHz. `scratch` is written
/// and removed again.
pub(crate) fn decode_span(
    input: &str,
    scratch: &Path,
    headers: &std::collections::HashMap<String, String>,
    cancel: &AtomicBool,
    (start, end): (f64, f64),
    filters: &str,
) -> anyhow::Result<Vec<[f32; 2]>> {
    let span = Part {
        start: Some(format!("{start:.3}")),
        secs: Some(end),
        rate: 44_100,
        channels: "stereo",
        format: &["s16"],
        header: false,
        filters,
        partly: false,
    };
    decode(input, scratch, headers, cancel, &span, &mut |_| {})?;
    let bytes = std::fs::read(scratch);
    let _ = std::fs::remove_file(scratch);
    let sample = |b: &[u8]| f32::from(i16::from_ne_bytes([b[0], b[1]])) / 32_768.0;
    Ok(bytes?.chunks_exact(4).map(|b| [sample(b), sample(&b[2..])]).collect())
}

fn decode_small(
    input: &str,
    scratch: &Path,
    headers: &std::collections::HashMap<String, String>,
    cancel: &AtomicBool,
    (start, end): (Option<String>, Option<f64>),
    partly: bool,
) -> anyhow::Result<Vec<i16>> {
    let edge = Part {
        start,
        secs: end,
        rate: i64::from(EDGE_RATE),
        channels: "mono",
        format: &["s16"],
        header: false,
        filters: "",
        partly,
    };
    decode(input, scratch, headers, cancel, &edge, &mut |_| {})?;
    let bytes = std::fs::read(scratch);
    let _ = std::fs::remove_file(scratch);
    Ok(bytes?.chunks_exact(2).map(|b| i16::from_ne_bytes([b[0], b[1]])).collect())
}

fn decode(
    input: &str,
    out_wav: &Path,
    headers: &std::collections::HashMap<String, String>,
    cancel: &AtomicBool,
    part: &Part,
    progress: &mut dyn FnMut(f64),
) -> anyhow::Result<()> {
    let mpv = Mpv::new().map_err(|e| anyhow::anyhow!("{}", e))?;

    if let Some(ua) = headers.get("User-Agent").or_else(|| headers.get("user-agent")) {
        mpv.set_property("user-agent", ua.as_str()).map_err(|e| anyhow::anyhow!("{}", e))?;
    }
    let fields: String = headers
        .iter()
        .filter(|(k, _)| {
            !k.eq_ignore_ascii_case("user-agent") && !k.eq_ignore_ascii_case("http-proxy")
        })
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join(",");
    if !fields.is_empty() {
        mpv.set_property("http-header-fields", fields.as_str())
            .map_err(|e| anyhow::anyhow!("{}", e))?;
    }
    if let Some(proxy) = headers.get("http-proxy").or_else(|| headers.get("HTTP-PROXY")) {
        mpv.set_property("http-proxy", proxy.as_str()).map_err(|e| anyhow::anyhow!("{}", e))?;
    }

    mpv.set_property("vid", "no").map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("ao", "pcm").map_err(|e| anyhow::anyhow!("{}", e))?;
    let path_str = out_wav.to_str().ok_or_else(|| anyhow::anyhow!("invalid output path"))?;
    mpv.set_property("ao-pcm-file", path_str).map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("ao-pcm-waveheader", part.header).map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("audio-samplerate", part.rate).map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("audio-channels", part.channels).map_err(|e| anyhow::anyhow!("{}", e))?;
    let mut formats = part.format.iter().map(|f| mpv.set_property("audio-format", *f));
    if !formats.any(|set| set.is_ok()) {
        return Err(anyhow::anyhow!("no format to decode to"));
    }
    mpv.set_property("untimed", "yes").map_err(|e| anyhow::anyhow!("{}", e))?;
    if let Some(start) = &part.start {
        mpv.set_property("start", start.as_str()).map_err(|e| anyhow::anyhow!("{}", e))?;
    }
    if let Some(secs) = part.secs {
        mpv.set_property("end", format!("{secs:.3}").as_str())
            .map_err(|e| anyhow::anyhow!("{}", e))?;
    }
    // `idle` stays on, as libmpv has it: an instance told not to idle quits when it notices it has
    // nothing to play, and on a busy machine that came before the `loadfile` below.
    mpv.set_property("cache", "no").map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("audio-display", "no").map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("terminal", "no").map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("config", "no").map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("load-scripts", "no").map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("ytdl", "no").map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("volume", 100.0).map_err(|e| anyhow::anyhow!("{}", e))?;
    mpv.set_property("af", part.filters).map_err(|e| anyhow::anyhow!("{}", e))?;

    mpv.command("loadfile", &[&super::quoted(input), "replace"])
        .map_err(|e| anyhow::anyhow!("{}", super::friendly_error(&e)))?;

    let mut ev = EventContext::new(mpv.ctx);
    ev.disable_deprecated_events().ok();

    let mut result = Ok(());
    loop {
        if cancel.load(Ordering::Relaxed) {
            if !part.partly {
                result = Err(anyhow::anyhow!("cancelled"));
            }
            break;
        }
        if let Ok(percent) = mpv.get_property::<f64>("percent-pos") {
            progress(percent / 100.0);
        }
        match ev.wait_event(0.1) {
            Some(Ok(Event::EndFile(reason))) => {
                match reason as i32 {
                    0 => break, // EOF
                    other if other == 4 => {
                        result =
                            Err(anyhow::anyhow!("mpv decoding failed with error reason {other}"));
                        break;
                    }
                    other => {
                        if other != 0 {
                            result = Err(anyhow::anyhow!("mpv decoding ended with reason {other}"));
                        }
                        break;
                    }
                }
            }
            // Nothing more will come.
            Some(Ok(Event::Shutdown)) => {
                result = Err(anyhow::anyhow!("mpv quit while decoding"));
                break;
            }
            Some(Err(e)) => {
                result = Err(anyhow::anyhow!("{}", super::friendly_error(&e)));
                break;
            }
            _ => {}
        }
    }

    drop(mpv); // finalize WAV file header before returning

    let cancelled = !part.partly && cancel.load(Ordering::Relaxed);
    if cancelled || result.is_err() {
        let _ = std::fs::remove_file(out_wav);
        if cancelled && result.is_ok() {
            return Err(anyhow::anyhow!("cancelled"));
        }
    }

    result
}
