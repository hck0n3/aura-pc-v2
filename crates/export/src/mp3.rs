//! CBR 320 kbps with LAME's best (and slowest) search, what the spec asks of an exported song.

use std::io::{Read, Seek, SeekFrom, Write};

use anyhow::{bail, ensure, Result};
use mp3lame_sys as lame;

use crate::wav::WavReader;

const FRAMES: usize = 1152 * 32;

struct Encoder(*mut lame::lame_global_flags);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: a live handle from `lame_init`, closed exactly once.
        unsafe { lame::lame_close(self.0) };
    }
}

/// Encode `wav` at the current position of `out`. `progress` hears 0.0 to 1.0 and stops the encode
/// by returning false.
pub fn encode<R: Read + Seek, W: Write + Seek>(
    wav: R,
    out: &mut W,
    mut progress: impl FnMut(f64) -> bool,
) -> Result<()> {
    let wav = WavReader::new(wav)?;
    let total = wav.total_frames.max(1) as f64;
    encode_from(wav, out, |frames| progress(frames as f64 / total))
}

/// [`encode`] for any reader, one still being written included. `progress` hears the frames done.
pub fn encode_from<R: Read + Seek, W: Write + Seek>(
    mut wav: WavReader<R>,
    out: &mut W,
    mut progress: impl FnMut(u64) -> bool,
) -> Result<()> {
    ensure!(wav.channels == 2, "expected stereo PCM");
    let start = out.stream_position()?;

    // SAFETY: plain C calls on a handle this function owns; `Encoder` closes it on every path.
    let enc = unsafe {
        let h = lame::lame_init();
        ensure!(!h.is_null(), "LAME did not start");
        let enc = Encoder(h);
        lame::lame_set_num_channels(h, 2);
        lame::lame_set_in_samplerate(h, wav.sample_rate as _);
        lame::lame_set_out_samplerate(h, 44_100);
        lame::lame_set_VBR(h, lame::vbr_mode::vbr_off);
        lame::lame_set_brate(h, 320);
        lame::lame_set_quality(h, 0);
        lame::lame_set_mode(h, lame::MPEG_mode::JOINT_STEREO);
        // The Info frame: exact length and gapless padding for players that read it.
        lame::lame_set_bWriteVbrTag(h, 1);
        lame::lame_set_write_id3tag_automatic(h, 0);
        ensure!(lame::lame_init_params(h) >= 0, "LAME refused the parameters");
        enc
    };

    // LAME's own worst case: 1.25 x samples + 7200.
    let mut mp3 = vec![0u8; FRAMES * 5 / 4 + 7200];
    let mut pcm = Vec::new();
    let mut done = 0u64;
    while wav.read(FRAMES, &mut pcm)? {
        let frames = pcm.len() / 2;
        // SAFETY: `pcm` holds `frames` interleaved stereo pairs, `mp3` is the size passed.
        let n = unsafe {
            lame::lame_encode_buffer_interleaved_ieee_float(
                enc.0,
                pcm.as_ptr(),
                frames as _,
                mp3.as_mut_ptr(),
                mp3.len() as _,
            )
        };
        if n < 0 {
            bail!("LAME failed with {n}");
        }
        out.write_all(&mp3[..n as usize])?;
        done += frames as u64;
        if !progress(done) {
            bail!("cancelled");
        }
    }
    ensure!(done > 0, "no audio was decoded");
    // SAFETY: as above.
    let n = unsafe { lame::lame_encode_flush(enc.0, mp3.as_mut_ptr(), mp3.len() as _) };
    ensure!(n >= 0, "LAME failed with {n}");
    out.write_all(&mp3[..n as usize])?;

    // LAME wrote an empty Info frame first and only now knows what belongs in it.
    // SAFETY: as above; the return value is the bytes used, or the size needed when too small.
    let n = unsafe { lame::lame_get_lametag_frame(enc.0, mp3.as_mut_ptr(), mp3.len()) };
    if n > 0 && n <= mp3.len() {
        let end = out.stream_position()?;
        out.seek(SeekFrom::Start(start))?;
        out.write_all(&mp3[..n])?;
        out.seek(SeekFrom::Start(end))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn a_second_of_sound_is_a_second_of_320() {
        let mut out = Cursor::new(b"TAG!".to_vec());
        out.set_position(4);
        encode(Cursor::new(crate::wav::sine(1.0)), &mut out, |_| true).unwrap();
        let b = out.into_inner();
        assert_eq!(&b[..4], b"TAG!");
        // MPEG-1 layer III, no CRC, 320 kbps at 44.1 kHz.
        assert_eq!((b[4], b[5] & 0xFE, b[6] & 0xFC), (0xFF, 0xFA, 0xE0));
        assert!(b[4..204].windows(4).any(|w| w == b"Info"), "no Info frame");
        assert!((38_000..46_000).contains(&b.len()), "{} bytes", b.len());
    }

    /// Hands the file out in odd pieces, as one still being written does.
    struct Slow(Cursor<Vec<u8>>);
    impl Read for Slow {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = b.len().min(1021);
            self.0.read(&mut b[..n])
        }
    }
    impl Seek for Slow {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(to)
        }
    }

    #[test]
    fn a_wav_still_being_written_gives_the_same_mp3() {
        let mut wav = crate::wav::sine(2.0);
        let (mut whole, mut live) = (Cursor::new(Vec::new()), Cursor::new(Vec::new()));
        encode(Cursor::new(wav.clone()), &mut whole, |_| true).unwrap();
        // mpv's header says a made-up length until the end.
        wav[40..44].copy_from_slice(&0x7FFF_F000u32.to_le_bytes());
        let growing = WavReader::growing(Slow(Cursor::new(wav.clone()))).unwrap();
        encode_from(growing, &mut live, |_| true).unwrap();
        assert!(whole.into_inner() == live.into_inner());

        wav.truncate(44);
        let empty = WavReader::growing(Cursor::new(wav)).unwrap();
        assert!(encode_from(empty, &mut Cursor::new(Vec::new()), |_| true).is_err());
    }

    #[test]
    fn cancelling_stops_the_encode() {
        let mut out = Cursor::new(Vec::new());
        assert!(encode(Cursor::new(crate::wav::sine(3.0)), &mut out, |_| false).is_err());
    }
}
