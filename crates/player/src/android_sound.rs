//! «Sonido de Android»: Aura for Android's factory sound, as one ffmpeg graph. Off by default, and
//! then nothing of it is in the chain. The curve and the numbers come from aura-hi-res-v2 (GPL-3.0):
//! `AuraUniversalProV2.kt`, `AuraDeEsser.h`, `AuraLoudnessCompensation.h`, `LoudnessCompensation.kt`,
//! `AuraBassYield.h` and the Tidal signature of `SuperpoweredBridge.cpp`, written again as plain
//! biquads. Nothing of the Superpowered SDK is used.
//!
//! Order, as on Android: equalizer, de-esser, bass and treble at low volume, Tidal signature, bass
//! yield, limiter. The bass yield is what keeps the voice still: when the added bass does not fit,
//! only the bass gives way, instead of the limiter lowering the whole song.
//!
//! Everything but the trim of the start is written against the graph's own rate (`s`), so a chain
//! made before the file's rate is known is off by a few milliseconds of silence, once.

/// Label of the filter in mpv's chain, and of the two shelves that follow the volume.
pub const LABEL: &str = "android";
const BASS: &str = "lowshelf@auraBass";
const TREBLE: &str = "highshelf@auraTreble";

/// (Hz, dB, Q) of «Aura Universal Pro v2». The first band is a low shelf and the last a high one.
const EQ: [(f64, f64, f64); 10] = [
    (31.5, 3.0, 1.1),
    (62.5, 2.0, 1.4),
    (125.0, 0.2, 1.4),
    (250.0, -1.0, 1.3),
    (500.0, -0.9, 1.5),
    (1000.0, 0.1, 1.4),
    (2000.0, 0.5, 1.5),
    (4000.0, 1.1, 1.6),
    (8000.0, 0.9, 1.8),
    (16000.0, 2.2, 0.9),
];

/// How far the bass may give way (dB) before what low volume adds: Android's cap for this curve.
const YIELD_DB: f64 = 3.4;
const YIELD_CEILING_DB: f64 = -1.2;
const LOOKAHEAD_MS: f64 = 4.0;
/// The 4th-order Bessel low-pass of the bass that gives way: (Hz, Q) of its two sections.
const LOW: [(f64, f64); 2] = [(160.0 * 1.4302, 0.5219), (160.0 * 1.6034, 0.8055)];

/// Attenuation → (bass, treble) boost, dB: `LoudnessCompensation.gains` every 3 dB, from 0 down.
const LOW_VOLUME: [(f64, f64); 9] = [
    (0.0, 0.0),
    (1.6, 0.45),
    (3.15, 0.9),
    (4.6, 1.3),
    (6.0, 1.7),
    (7.35, 2.05),
    (8.0, 2.4),
    (8.0, 2.7),
    (8.0, 3.0),
];

/// What the ear loses at this volume, in dB of attenuation (0 = full, negative below).
pub fn low_volume_boost(volume_db: f64) -> (f64, f64) {
    let last = LOW_VOLUME.len() - 1;
    let at = (-volume_db / 3.0).clamp(0.0, last as f64);
    let i = (at as usize).min(last - 1);
    let part = at - i as f64;
    let mix = |a: f64, b: f64| ((a + (b - a) * part) * 10.0).round() / 10.0;
    let ((b0, t0), (b1, t1)) = (LOW_VOLUME[i], LOW_VOLUME[i + 1]);
    (mix(b0, b1), mix(t0, t1))
}

fn amp(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Android's shelves turn at 100 Hz and 10 kHz whatever their gain; ffmpeg's one-pole shelf is
/// named by its middle, which moves with it.
fn bass_hz(db: f64) -> f64 {
    100.0 * amp(db).sqrt()
}

fn treble_hz(db: f64) -> f64 {
    10_000.0 / amp(db).sqrt()
}

/// The `af-command` arguments that move the two shelves of a playing graph to a new volume.
pub fn retune((bass, treble): (f64, f64)) -> [(&'static str, String, &'static str); 4] {
    let hz = |v: f64| format!("{v:.3}");
    [
        ("frequency", hz(bass_hz(bass)), BASS),
        ("gain", bass.to_string(), BASS),
        ("frequency", hz(treble_hz(treble)), TREBLE),
        ("gain", treble.to_string(), TREBLE),
    ]
}

/// The filter, as `af` takes it.
pub fn filter(rate: u32, boost: (f64, f64)) -> String {
    let graph = graph(rate, boost);
    // Length quoting protects mpv's parser from the delimiters inside the graph.
    format!("@{LABEL}:lavfi=graph=%{}%{graph}", graph.len())
}

fn graph(rate: u32, (bass, treble): (f64, f64)) -> String {
    let mut g: Vec<String> = Vec::new();
    // The curve reaches 16 kHz, which a file at a lower rate has no room for, and over 96 kHz the
    // work is for nothing anybody hears. ffmpeg cannot be told "the nearest of these", so this goes
    // by the rate of the song before when the new one is not open yet. A low one that gets past is
    // refused by ffmpeg, and mpv then plays it without the filter.
    // Two channels: a file with more is mixed down, as the output does with a stereo device.
    let (resample, rate) = match rate {
        0..44_100 => ("aresample=48000,", 48_000),
        44_100..=96_000 => ("", rate),
        _ => ("aresample=96000,", 96_000),
    };
    g.push(format!("{resample}aformat=channel_layouts=stereo:sample_fmts=dblp"));
    // A hiss at -400 dB. Without it the filters never finish ringing after the last note: they go on
    // with numbers so small that the processor takes four times as long, and more than the song
    // lasts at 192 kHz.
    let hiss = |x: u8| format!("val({x})+0.00000000000000000001*(random({x})-0.5)");
    g.push(format!("aeval=exprs='{}|{}':c=same", hiss(0), hiss(1)));

    let last = EQ.len() - 1;
    for (i, (hz, db, q)) in EQ.into_iter().enumerate() {
        g.push(match i {
            0 => format!("lowshelf=f={hz}:g={db}:t=s:w={:.6}:r=f64", (q / 1.414).min(1.0)),
            i if i == last => {
                format!("highshelf=f={hz}:g={db}:t=s:w={:.6}:r=f64", (q / 1.414).min(1.0))
            }
            _ => format!("equalizer=f={hz}:g={db}:t=q:w={q}:r=f64"),
        });
    }

    // De-esser: 5-9 kHz against everything over 200 Hz. Channels 2-3 hear the first, 4-5 the
    // second and 6-7 carry the band that is lowered, by up to 6 dB, only while it stands out.
    // Followers: 1-exp(-c/s) is c/(s+c/2). aeval keeps the 8 channels: `c=stereo` loses the layout
    // in ffmpeg 6, and the filters after it then come out wrong.
    let fs = f64::from(rate);
    let warp = |hz: f64| (std::f64::consts::PI * hz / fs).tan();
    let (lo, hi) = (warp(5000.0), warp(9000.0));
    let mid = (lo * hi).sqrt();
    g.push("pan=7.1|FL=FL|FR=FR|FC=FL|LFE=FR|BL=FL|BR=FR|SL=FL|SR=FR".into());
    g.push("highpass=f=5000:t=q:w=0.541196:c=FC+LFE".into());
    g.push("highpass=f=5000:t=q:w=1.306563:c=FC+LFE".into());
    g.push("lowpass=f=9000:t=q:w=0.707107:c=FC+LFE".into());
    g.push("highpass=f=200:t=q:w=0.707107:c=BL+BR".into());
    g.push(format!(
        "bandpass=f={:.3}:t=q:w={:.6}:c=SL+SR",
        mid.atan() * fs / std::f64::consts::PI,
        mid / (hi - lo)
    ));
    let follow = |n: u8, m: u8| {
        format!(
            "st({n},ld({n})+(ld({m})-ld({n}))*if(gt(ld({m}),ld({n})),1000/(s+500),25/(s+12.5)));"
        )
    };
    g.push(format!(
        "aeval=exprs='val(0)|val(1)|\
         st(2,(val(2)*val(2)+val(3)*val(3))/2);st(3,(val(4)*val(4)+val(5)*val(5))/2);{}{}\
         if(gt(ld(0),0.000001)*gt(ld(0),0.0630957*ld(1)),\
         1-max(0.501187,(ld(0)/(0.0630957*ld(1)))^(-0.375)),0)\
         |0|0|0|val(6)|val(7)':c=same",
        follow(0, 2),
        follow(1, 3)
    ));
    // The third channel is a constant 1 from here on: the bass shelf turns it into its own gain,
    // which is how the bass yield knows, with no command of its own, how much bass was added.
    g.push(
        "aeval=exprs='val(0)-val(2)*val(6)|val(1)-val(2)*val(7)|1|0|0|0|0|0':c=same,\
         pan=3.0|FL=FL|FR=FR|FC=FC"
            .into(),
    );

    // Bass and treble at low volume. In the graph at 0 dB too, so the slider can move them.
    g.push(format!("{BASS}=f={:.3}:g={bass}:p=1:t=q:w=0.707:r=f64", bass_hz(bass)));
    g.push(format!("{TREBLE}=f={:.3}:g={treble}:p=1:t=q:w=0.707:r=f64", treble_hz(treble)));

    for band in [
        "lowshelf=f=60:g=1:t=s:w=0.5",
        "equalizer=f=250:g=-0.5:t=q:w=1.414",
        "equalizer=f=3000:g=0.5:t=q:w=1.17",
        "highshelf=f=12000:g=1.5:t=s:w=0.5",
    ] {
        g.push(format!("{band}:r=f64:c=FL+FR"));
    }

    // Bass yield: out = in - k x low. k is what a peak over the ceiling needs from the bass, held
    // for the lookahead, released in 80 ms and averaged over the lookahead (a running sum of what
    // came in minus the same, delayed). `align` is the delay of the low-pass.
    let align = LOW.iter().map(|(hz, q)| 1e3 / (q * std::f64::consts::TAU * hz)).sum::<f64>();
    let align = (align * 1e4).round() / 1e4;
    let look = LOOKAHEAD_MS;
    let ceiling = amp(YIELD_CEILING_DB);
    g.push("pan=5.1|FL=FL|FR=FR|FC=FC|BL=FL|BR=FR".into());
    for (hz, q) in LOW {
        g.push(format!("lowpass=f={hz:.4}:t=q:w={q}:c=BL+BR:r=f64"));
    }
    g.push(format!("adelay=delays={align}|{align}|0|0|0|0"));
    let need = |x: u8, low: u8| {
        format!(
            "if(gt(abs(val({x})),{ceiling:.6})*gt(val({low})*val({x}),0),\
             min(max(0,1-{:.6}/max(val(2),1)),\
             (abs(val({x}))-{ceiling:.6})/max(abs(val({low})),0.000001)),0)",
            amp(-YIELD_DB)
        )
    };
    g.push(format!(
        "aeval=exprs='val(0)|val(1)|st(3,max({},{}));\
         if(gte(ld(3),ld(1)),st(1,ld(3));st(2,0),\
         if(lt(ld(2),s*{}),st(2,ld(2)+1),st(1,ld(3));st(2,0)));\
         st(0,if(gt(ld(1),ld(0)),ld(1),ld(0)+(ld(1)-ld(0))*12.5/(s+6.25)))\
         |0|val(4)|val(5)':c=same",
        need(0, 4),
        need(1, 5),
        look / 1e3
    ));
    g.push("pan=5.1|FL=FL|FR=FR|FC=FC|LFE=FC|BL=BL|BR=BR".into());
    g.push(format!("adelay=delays={look}|{look}|0|{look}|{look}|{look}"));
    let out = |x: u8, low: u8| {
        format!(
            "st(0,ld(0)+val(2)-val(3));val({x})-ld(0)/floor(s*{}+0.0001)*val({low})",
            look / 1e3
        )
    };
    g.push(format!("aeval=exprs='{}|{}|0|0|0|0':c=same", out(0, 4), out(1, 5)));
    g.push("pan=stereo|FL=FL|FR=FR".into());
    // Both delays are taken off the start and off the clock, and their tail comes out at the end:
    // as many samples out as in, or every gapless change would carry 6 ms of silence.
    let delay = |ms: f64| (ms * fs / 1e3) as u64;
    let delay = delay(align) + delay(look);
    g.push(format!("atrim=start_sample={delay},asetpts=PTS-{delay}/SR/TB"));

    g.push(format!(
        "alimiter=limit={:.6}:attack=1.5:release=100:level=disabled:latency=1",
        amp(-1.0)
    ));
    g.join(",")
}

#[cfg(test)]
mod tests;
