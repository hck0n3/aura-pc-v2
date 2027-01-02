//! The WAV mpv's `ao=pcm` writes: 16-bit or float, plain or `WAVE_FORMAT_EXTENSIBLE`.

use std::io::{ErrorKind, Read, Seek, SeekFrom};

use anyhow::{bail, ensure, Context, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sample {
    I16,
    F32,
}

pub struct WavReader<R> {
    src: R,
    sample: Sample,
    pub channels: u16,
    pub sample_rate: u32,
    /// Bytes of PCM not read yet, at most.
    left: u64,
    /// 0 for one still being written.
    pub total_frames: u64,
}

impl<R: Read + Seek> WavReader<R> {
    pub fn new(src: R) -> Result<Self> {
        Self::open(src, false)
    }

    /// A WAV still being written: its length isn't known, and it ends where `src` does.
    pub fn growing(src: R) -> Result<Self> {
        Self::open(src, true)
    }

    fn open(mut src: R, growing: bool) -> Result<Self> {
        let mut riff = [0u8; 12];
        src.read_exact(&mut riff).context("not a WAV file")?;
        ensure!(&riff[..4] == b"RIFF" && &riff[8..] == b"WAVE", "not a WAV file");
        let mut fmt: Option<(Sample, u16, u32)> = None;
        loop {
            let mut head = [0u8; 8];
            src.read_exact(&mut head).context("WAV without a data chunk")?;
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
            match &head[..4] {
                b"fmt " => {
                    ensure!((16..=1024).contains(&len), "bad WAV fmt chunk");
                    let mut b = vec![0u8; (len + len % 2) as usize];
                    src.read_exact(&mut b)?;
                    let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
                    let mut tag = u16_at(0);
                    if tag == 0xFFFE {
                        ensure!(len >= 26, "bad WAV fmt chunk");
                        // The sub-format GUID starts with the plain format tag.
                        tag = u16_at(24);
                    }
                    let sample = match (tag, u16_at(14)) {
                        (1, 16) => Sample::I16,
                        (3, 32) => Sample::F32,
                        (tag, bits) => bail!("unsupported WAV format {tag} at {bits} bits"),
                    };
                    fmt = Some((sample, u16_at(2), u32::from_le_bytes([b[4], b[5], b[6], b[7]])));
                }
                b"data" => {
                    let (sample, channels, sample_rate) = fmt.context("WAV data before fmt")?;
                    ensure!((1..=2).contains(&channels), "unsupported channel count {channels}");
                    // The writer fixes the length up at the end. What is really in the file wins
                    // over a header that was never patched.
                    let frame = channels as u64 * if sample == Sample::I16 { 2 } else { 4 };
                    let left = if growing {
                        u64::MAX
                    } else {
                        let at = src.stream_position()?;
                        let end = src.seek(SeekFrom::End(0))?;
                        src.seek(SeekFrom::Start(at))?;
                        let present = end - at;
                        if len == 0 || len > present {
                            present
                        } else {
                            len
                        }
                    };
                    return Ok(Self {
                        src,
                        sample,
                        channels,
                        sample_rate,
                        left: left - left % frame,
                        total_frames: if growing { 0 } else { left / frame },
                    });
                }
                _ => {
                    src.seek(SeekFrom::Current((len + len % 2) as i64))?;
                }
            }
        }
    }

    /// Fill `out` with up to `frames` interleaved frames as f32 in -1..1. False at the end.
    pub fn read(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<bool> {
        out.clear();
        let width = if self.sample == Sample::I16 { 2 } else { 4 };
        let want = ((frames * self.channels as usize * width) as u64).min(self.left) as usize;
        if want == 0 {
            return Ok(false);
        }
        let mut buf = vec![0u8; want];
        let mut got = 0;
        while got < want {
            match self.src.read(&mut buf[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
        buf.truncate(got - got % (width * self.channels as usize));
        if buf.is_empty() {
            return Ok(false);
        }
        self.left -= buf.len() as u64;
        match self.sample {
            Sample::I16 => out.extend(
                buf.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0),
            ),
            Sample::F32 => {
                out.extend(
                    buf.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                );
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
pub(crate) fn sine(secs: f64) -> Vec<u8> {
    let rate = 44_100u32;
    let frames = (secs * rate as f64) as u32;
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + frames * 8).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(3u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(rate.to_le_bytes());
    b.extend((rate * 8).to_le_bytes());
    b.extend(8u16.to_le_bytes());
    b.extend(32u16.to_le_bytes());
    b.extend(b"data");
    b.extend((frames * 8).to_le_bytes());
    for i in 0..frames {
        let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
        b.extend(v.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_float_frames_and_stops_at_the_end() {
        let mut r = WavReader::new(Cursor::new(sine(0.1))).unwrap();
        assert_eq!((r.channels, r.sample_rate, r.total_frames), (2, 44_100, 4410));
        let (mut out, mut total) = (Vec::new(), 0);
        while r.read(1000, &mut out).unwrap() {
            total += out.len() / 2;
        }
        assert_eq!(total, 4410);
    }

    /// mpv killed half way, or a WAV over 4 GB: the length in the header is not the file's.
    #[test]
    fn a_header_length_that_was_never_patched_is_ignored() {
        let mut wav = sine(0.1);
        wav[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(WavReader::new(Cursor::new(wav)).unwrap().total_frames, 4410);
    }

    #[test]
    fn something_else_is_an_error_not_noise() {
        assert!(WavReader::new(Cursor::new(b"<html>nope</html>".to_vec())).is_err());
    }
}
