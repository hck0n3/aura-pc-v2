//! YouTube serves the picture and the sound of a video as two fragmented MP4 files. This joins them
//! into one ordinary MP4 with its index at the front. The H.264 and AAC samples are copied byte for
//! byte, so nothing loses quality and it takes seconds.

use std::io::{Read, Seek, SeekFrom, Write};

use anyhow::{bail, ensure, Context, Result};

use crate::id3::Tags;

/// Movie timescale: milliseconds.
const MOVIE_SCALE: u64 = 1000;
/// A `moov` or `moof` larger than this is not one.
const MAX_INDEX: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    offset: u64,
    size: u32,
    duration: u32,
    /// Composition time minus decode time.
    shift: i32,
    sync: bool,
}

struct Track {
    timescale: u32,
    /// Where presentation starts on the track's own clock, from the source's edit list.
    media_start: u64,
    tkhd: Vec<u8>,
    hdlr: Vec<u8>,
    /// `vmhd` or `smhd`, and `dinf`.
    minf_head: Vec<u8>,
    stsd: Vec<u8>,
    samples: Vec<Sample>,
}

impl Track {
    fn duration(&self) -> u64 {
        self.samples.iter().map(|s| s.duration as u64).sum()
    }

    /// How long the track shows for, in the movie's clock. Counted to the end of the last picture
    /// shown, which reordering puts later than the last one decoded.
    fn movie_duration(&self) -> u64 {
        let (mut clock, mut end) = (0i64, 0i64);
        for s in &self.samples {
            end = end.max(clock + s.shift as i64 + s.duration as i64);
            clock += s.duration as i64;
        }
        (end as u64).saturating_sub(self.media_start) * MOVIE_SCALE / self.timescale as u64
    }
}

/// Join `video` and `audio` into `out`. `progress` hears 0.0 to 1.0 and stops by returning false.
pub fn mux<V: Read + Seek, A: Read + Seek, W: Write>(
    video: &mut V,
    audio: &mut A,
    out: &mut W,
    meta: &Tags,
    mut progress: impl FnMut(f64) -> bool,
) -> Result<()> {
    let tracks =
        [read_track(video).context("video stream")?, read_track(audio).context("audio stream")?];
    let chunks = interleave(&tracks);
    let payload: u64 = tracks.iter().flat_map(|t| &t.samples).map(|s| s.size as u64).sum();

    let mut ftyp = Vec::new();
    put(&mut ftyp, b"ftyp", |b| b.extend(b"isom\0\0\x02\0isomiso2avc1mp41"));
    // The offsets in the index depend on its size, and not the other way round: the first pass
    // measures. 64-bit offsets only for a file that needs them, some players can't read them.
    let wide = payload + MAX_INDEX > u32::MAX as u64;
    let measure = moov(&tracks, &chunks, 0, wide, meta)?.len() as u64;
    let mdat_head = if wide { 16 } else { 8 };
    let base = ftyp.len() as u64 + measure + mdat_head;
    let moov = moov(&tracks, &chunks, base, wide, meta)?;
    ensure!(moov.len() as u64 == measure, "MP4 index changed size");

    out.write_all(&ftyp)?;
    out.write_all(&moov)?;
    if wide {
        out.write_all(&1u32.to_be_bytes())?;
        out.write_all(b"mdat")?;
        out.write_all(&(payload + 16).to_be_bytes())?;
    } else {
        out.write_all(&(payload as u32 + 8).to_be_bytes())?;
        out.write_all(b"mdat")?;
    }

    let (mut buf, mut done) = (Vec::new(), 0u64);
    for c in &chunks {
        for s in &tracks[c.track].samples[c.first..c.first + c.count] {
            buf.resize(s.size as usize, 0);
            if c.track == 0 {
                video.seek(SeekFrom::Start(s.offset))?;
                video.read_exact(&mut buf)?;
            } else {
                audio.seek(SeekFrom::Start(s.offset))?;
                audio.read_exact(&mut buf)?;
            }
            out.write_all(&buf)?;
            done += s.size as u64;
        }
        if !progress(done as f64 / payload.max(1) as f64) {
            bail!("cancelled");
        }
    }
    Ok(())
}

struct Chunk {
    track: usize,
    first: usize,
    count: usize,
    bytes: u64,
}

/// About a second of one track, then about a second of the other, so a player reading from a slow
/// disk never has to jump between the two.
fn interleave(tracks: &[Track; 2]) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut next = [0usize; 2];
    let mut clock = [0u64; 2];
    loop {
        let secs = |t: usize| clock[t] as f64 / tracks[t].timescale as f64;
        let left = |t: usize| next[t] < tracks[t].samples.len();
        let t = match (left(0), left(1)) {
            (false, false) => return chunks,
            (true, false) => 0,
            (false, true) => 1,
            _ => usize::from(secs(1) < secs(0)),
        };
        let first = next[t];
        let until = clock[t] + tracks[t].timescale as u64;
        let mut bytes = 0;
        while next[t] < tracks[t].samples.len() && clock[t] < until {
            let s = tracks[t].samples[next[t]];
            bytes += s.size as u64;
            clock[t] += s.duration.max(1) as u64;
            next[t] += 1;
        }
        chunks.push(Chunk { track: t, first, count: next[t] - first, bytes });
    }
}

// ---- reading ----

fn be32(b: &[u8], at: usize) -> Result<u32> {
    let s = b.get(at..at + 4).context("truncated MP4 box")?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn be64(b: &[u8], at: usize) -> Result<u64> {
    Ok((be32(b, at)? as u64) << 32 | be32(b, at + 4)? as u64)
}

/// A box's type, its payload, and the whole box with its header.
type Mp4Box<'a> = ([u8; 4], &'a [u8], &'a [u8]);

/// The boxes inside `b`: name, contents, and the whole box with its header.
fn boxes(b: &[u8]) -> Result<Vec<Mp4Box<'_>>> {
    let (mut out, mut at) = (Vec::new(), 0usize);
    while at + 8 <= b.len() {
        let mut size = be32(b, at)? as usize;
        let mut head = 8;
        if size == 1 {
            size = usize::try_from(be64(b, at + 8)?)?;
            head = 16;
        } else if size == 0 {
            size = b.len() - at;
        }
        let end = at.checked_add(size).filter(|e| *e <= b.len() && size >= head);
        let end = end.context("bad MP4 box size")?;
        out.push(([b[at + 4], b[at + 5], b[at + 6], b[at + 7]], &b[at + head..end], &b[at..end]));
        at = end;
    }
    Ok(out)
}

fn child<'a>(b: &'a [u8], name: &[u8; 4]) -> Result<Option<&'a [u8]>> {
    Ok(boxes(b)?.into_iter().find(|x| &x.0 == name).map(|x| x.1))
}

fn need<'a>(b: &'a [u8], name: &[u8; 4]) -> Result<&'a [u8]> {
    child(b, name)?.with_context(|| format!("no {} box", String::from_utf8_lossy(name)))
}

fn whole(b: &[u8], name: &[u8; 4]) -> Result<Option<Vec<u8>>> {
    Ok(boxes(b)?.into_iter().find(|x| &x.0 == name).map(|x| x.2.to_vec()))
}

/// `trex` defaults: duration, size, flags.
type Defaults = (u32, u32, u32);

fn read_track<R: Read + Seek>(src: &mut R) -> Result<Track> {
    let len = src.seek(SeekFrom::End(0))?;
    let mut at = 0u64;
    let mut track: Option<(Track, Defaults)> = None;
    let mut clock = 0u64;
    while at + 8 <= len {
        src.seek(SeekFrom::Start(at))?;
        let mut head = [0u8; 16];
        src.read_exact(&mut head[..8])?;
        let mut size = be32(&head, 0)? as u64;
        let mut head_len = 8;
        if size == 1 {
            src.read_exact(&mut head[8..])?;
            size = be64(&head, 8)?;
            head_len = 16;
        } else if size == 0 {
            size = len - at;
        }
        ensure!(size >= head_len && at + size <= len, "the MP4 is cut short");
        let name = &head[4..8];
        if name == b"moov" || name == b"moof" {
            ensure!(size <= MAX_INDEX, "MP4 index too large");
            let mut body = vec![0u8; (size - head_len) as usize];
            src.read_exact(&mut body)?;
            if name == b"moov" {
                track = Some(read_moov(&body)?);
            } else {
                let (track, defaults) = track.as_mut().context("fragment before the header")?;
                read_moof(&body, at, *defaults, &mut clock, &mut track.samples)?;
            }
        }
        at += size;
    }
    let (track, _) = track.context("not an MP4")?;
    ensure!(!track.samples.is_empty(), "the MP4 has no fragments");
    ensure!(
        track.samples.iter().all(|s| s.offset + s.size as u64 <= len),
        "a sample lies outside the MP4"
    );
    Ok(track)
}

fn read_moov(moov: &[u8]) -> Result<(Track, Defaults)> {
    let trak = need(moov, b"trak")?;
    let mdia = need(trak, b"mdia")?;
    let mdhd = need(mdia, b"mdhd")?;
    let timescale = be32(mdhd, if mdhd.first() == Some(&1) { 20 } else { 12 })?;
    ensure!(timescale > 0, "MP4 track without a clock");
    let minf = need(mdia, b"minf")?;
    let mut minf_head = Vec::new();
    for (name, _, all) in boxes(minf)? {
        if &name != b"stbl" {
            minf_head.extend(all);
        }
    }
    let defaults = match child(moov, b"mvex")? {
        Some(mvex) => match child(mvex, b"trex")? {
            Some(t) => (be32(t, 12)?, be32(t, 16)?, be32(t, 20)?),
            None => (0, 0, 0),
        },
        None => (0, 0, 0),
    };
    let elst = match child(trak, b"edts")? {
        Some(edts) => child(edts, b"elst")?,
        None => None,
    };
    let track = Track {
        timescale,
        media_start: elst.map(media_start).transpose()?.unwrap_or(0),
        tkhd: need(trak, b"tkhd")?.to_vec(),
        hdlr: whole(mdia, b"hdlr")?.context("no hdlr box")?,
        minf_head,
        stsd: whole(need(minf, b"stbl")?, b"stsd")?.context("no stsd box")?,
        samples: Vec::new(),
    };
    Ok((track, defaults))
}

/// The first edit that shows something; an empty edit has a media time of -1.
fn media_start(elst: &[u8]) -> Result<u64> {
    let v1 = elst.first() == Some(&1);
    let entry = if v1 { 20 } else { 12 };
    for i in 0..be32(elst, 4)? as usize {
        let at = 8 + i * entry;
        let time = if v1 { be64(elst, at + 8)? as i64 } else { be32(elst, at + 4)? as i32 as i64 };
        if time >= 0 {
            return Ok(time as u64);
        }
    }
    Ok(0)
}

fn read_moof(
    moof: &[u8],
    moof_at: u64,
    defaults: Defaults,
    clock: &mut u64,
    samples: &mut Vec<Sample>,
) -> Result<()> {
    for (name, traf, _) in boxes(moof)? {
        if &name != b"traf" {
            continue;
        }
        let tfhd = need(traf, b"tfhd")?;
        let flags = be32(tfhd, 0)? & 0xFF_FFFF;
        let mut at = 8;
        let mut base = moof_at;
        if flags & 0x1 != 0 {
            base = be64(tfhd, at)?;
            at += 8;
        }
        if flags & 0x2 != 0 {
            at += 4;
        }
        let mut field = |bit: u32, or: u32| -> Result<u32> {
            if flags & bit == 0 {
                return Ok(or);
            }
            at += 4;
            be32(tfhd, at - 4)
        };
        let duration = field(0x8, defaults.0)?;
        let size = field(0x10, defaults.1)?;
        let sample_flags = field(0x20, defaults.2)?;

        if let Some(tfdt) = child(traf, b"tfdt")? {
            let time =
                if tfdt.first() == Some(&1) { be64(tfdt, 4)? } else { be32(tfdt, 4)? as u64 };
            // A gap between fragments: hold the last sample over it, or everything after slides.
            if let Some(last) = samples.last_mut().filter(|_| time > *clock) {
                last.duration = last.duration.saturating_add(u32::try_from(time - *clock)?);
                *clock = time;
            }
        }

        let mut offset = base;
        for (name, trun, _) in boxes(traf)? {
            if &name != b"trun" {
                continue;
            }
            let signed = trun.first() == Some(&1);
            let flags = be32(trun, 0)? & 0xFF_FFFF;
            let count = be32(trun, 4)?;
            let mut at = 8;
            if flags & 0x1 != 0 {
                offset = base
                    .checked_add_signed(be32(trun, at)? as i32 as i64)
                    .context("bad data offset")?;
                at += 4;
            }
            let mut first_flags = None;
            if flags & 0x4 != 0 {
                first_flags = Some(be32(trun, at)?);
                at += 4;
            }
            for i in 0..count {
                let mut field = |bit: u32, or: u32| -> Result<u32> {
                    if flags & bit == 0 {
                        return Ok(or);
                    }
                    at += 4;
                    be32(trun, at - 4)
                };
                let duration = field(0x100, duration)?;
                let size = field(0x200, size)?;
                let of_run = first_flags.filter(|_| i == 0).unwrap_or(sample_flags);
                let sample_flags = field(0x400, of_run)?;
                let shift = field(0x800, 0)?;
                ensure!(signed || shift <= i32::MAX as u32, "bad composition offset");
                samples.push(Sample {
                    offset,
                    size,
                    duration,
                    shift: shift as i32,
                    sync: sample_flags & 0x1_0000 == 0,
                });
                offset += size as u64;
                *clock += duration as u64;
            }
        }
    }
    Ok(())
}

// ---- writing ----

fn put(out: &mut Vec<u8>, name: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
    let at = out.len();
    out.extend([0; 4]);
    out.extend(name);
    body(out);
    let size = (out.len() - at) as u32;
    out[at..at + 4].copy_from_slice(&size.to_be_bytes());
}

fn w32(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_be_bytes());
}

fn moov(
    tracks: &[Track; 2],
    chunks: &[Chunk],
    base: u64,
    wide: bool,
    meta: &Tags,
) -> Result<Vec<u8>> {
    let longest = tracks.iter().map(Track::movie_duration).max().unwrap_or(0);
    let longest = u32::try_from(longest).context("too long for an MP4")?;
    for t in tracks {
        ensure!(t.duration() <= u32::MAX as u64, "too long for an MP4");
    }
    let mut out = Vec::new();
    put(&mut out, b"moov", |b| {
        put(b, b"mvhd", |b| {
            for v in [0, 0, 0, MOVIE_SCALE as u32, longest, 0x0001_0000, 0x0100_0000, 0, 0] {
                w32(b, v);
            }
            for v in [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
                w32(b, v);
            }
            b.extend([0; 24]);
            w32(b, 3);
        });
        for (i, t) in tracks.iter().enumerate() {
            put(b, b"trak", |b| trak(b, i, t, chunks, base, wide));
        }
        put(b, b"udta", |b| udta(b, meta));
    });
    Ok(out)
}

fn trak(out: &mut Vec<u8>, index: usize, t: &Track, chunks: &[Chunk], base: u64, wide: bool) {
    let shown = t.movie_duration() as u32;
    put(out, b"tkhd", |b| {
        // Enabled and in the movie. Layer, volume, matrix and picture size come from the source.
        for v in [7, 0, 0, index as u32 + 1, 0, shown] {
            w32(b, v);
        }
        let from = if t.tkhd.first() == Some(&1) { 36 } else { 24 };
        let mut rest = t.tkhd.get(from..).unwrap_or_default().to_vec();
        rest.resize(60, 0);
        b.extend(rest);
    });
    put(out, b"edts", |b| {
        put(b, b"elst", |b| {
            for v in [0, 1, shown, t.media_start as u32, 0x0001_0000] {
                w32(b, v);
            }
        });
    });
    put(out, b"mdia", |b| {
        put(b, b"mdhd", |b| {
            // Language "und".
            for v in [0, 0, 0, t.timescale, t.duration() as u32, 0x55C4_0000] {
                w32(b, v);
            }
        });
        b.extend(&t.hdlr);
        put(b, b"minf", |b| {
            b.extend(&t.minf_head);
            put(b, b"stbl", |b| stbl(b, index, t, chunks, base, wide));
        });
    });
}

fn stbl(out: &mut Vec<u8>, index: usize, t: &Track, chunks: &[Chunk], base: u64, wide: bool) {
    out.extend(&t.stsd);
    runs(out, b"stts", 0, t.samples.iter().map(|s| s.duration));
    if t.samples.iter().any(|s| s.shift != 0) {
        let version = u32::from(t.samples.iter().any(|s| s.shift < 0));
        runs(out, b"ctts", version, t.samples.iter().map(|s| s.shift as u32));
    }
    if t.samples.iter().any(|s| !s.sync) {
        put(out, b"stss", |b| {
            w32(b, 0);
            w32(b, t.samples.iter().filter(|s| s.sync).count() as u32);
            for (i, _) in t.samples.iter().enumerate().filter(|(_, s)| s.sync) {
                w32(b, i as u32 + 1);
            }
        });
    }
    put(out, b"stsc", |b| {
        let mut entries: Vec<(u32, u32)> = Vec::new();
        for (i, c) in chunks.iter().filter(|c| c.track == index).enumerate() {
            if entries.last().map(|e| e.1) != Some(c.count as u32) {
                entries.push((i as u32 + 1, c.count as u32));
            }
        }
        w32(b, 0);
        w32(b, entries.len() as u32);
        for (first, count) in entries {
            for v in [first, count, 1] {
                w32(b, v);
            }
        }
    });
    put(out, b"stsz", |b| {
        for v in [0, 0, t.samples.len() as u32] {
            w32(b, v);
        }
        for s in &t.samples {
            w32(b, s.size);
        }
    });
    put(out, if wide { b"co64" } else { b"stco" }, |b| {
        w32(b, 0);
        w32(b, chunks.iter().filter(|c| c.track == index).count() as u32);
        let mut at = base;
        for c in chunks {
            if c.track == index && wide {
                b.extend(at.to_be_bytes());
            } else if c.track == index {
                w32(b, at as u32);
            }
            at += c.bytes;
        }
    });
}

/// A run-length table: how many samples in a row share a value.
fn runs(out: &mut Vec<u8>, name: &[u8; 4], version: u32, values: impl Iterator<Item = u32>) {
    let mut entries: Vec<(u32, u32)> = Vec::new();
    for v in values {
        match entries.last_mut() {
            Some(e) if e.1 == v => e.0 += 1,
            _ => entries.push((1, v)),
        }
    }
    put(out, name, |b| {
        w32(b, version << 24);
        w32(b, entries.len() as u32);
        for (count, v) in entries {
            w32(b, count);
            w32(b, v);
        }
    });
}

/// iTunes-style tags, which Windows, phones and every player read.
fn udta(out: &mut Vec<u8>, meta: &Tags) {
    let item = |out: &mut Vec<u8>, name: &[u8; 4], kind: u32, value: &[u8]| {
        put(out, name, |b| {
            put(b, b"data", |b| {
                w32(b, kind);
                w32(b, 0);
                b.extend(value);
            });
        });
    };
    put(out, b"meta", |b| {
        w32(b, 0);
        put(b, b"hdlr", |b| {
            b.extend([0; 8]);
            b.extend(b"mdirappl");
            b.extend([0; 9]);
        });
        put(b, b"ilst", |b| {
            item(b, b"\xA9nam", 1, meta.title.as_bytes());
            let year = meta.year.map(|y| y.to_string());
            let day =
                meta.released.as_ref().filter(|d| year.as_ref().is_none_or(|y| d.starts_with(y)));
            for (name, value) in [
                (b"\xA9ART", &meta.artist),
                (b"aART", &meta.album_artist),
                (b"\xA9alb", &meta.album),
                (b"\xA9day", &day.cloned().or(year)),
                (b"\xA9gen", &meta.genre),
                (b"\xA9wrt", &meta.composer),
                (b"\xA9lyr", &meta.lyrics),
                (b"cprt", &meta.copyright),
            ] {
                if let Some(v) = value {
                    item(b, name, 1, v.as_bytes());
                }
            }
            for (name, place) in [(b"trkn", meta.track), (b"disk", meta.disc)] {
                if let Some((n, of)) = place {
                    let (n, of) = (n as u16, of.unwrap_or(0) as u16);
                    let mut v = vec![0, 0];
                    v.extend(n.to_be_bytes());
                    v.extend(of.to_be_bytes());
                    if name == b"trkn" {
                        v.extend([0, 0]);
                    }
                    item(b, name, 0, &v);
                }
            }
            if meta.explicit {
                item(b, b"rtng", 21, &[1]);
            }
            for (name, value) in [("ISRC", &meta.isrc), ("LABEL", &meta.label)] {
                let Some(v) = value else { continue };
                put(b, b"----", |b| {
                    put(b, b"mean", |b| b.extend(b"\0\0\0\0com.apple.iTunes"));
                    put(b, b"name", |b| {
                        w32(b, 0);
                        b.extend(name.as_bytes());
                    });
                    put(b, b"data", |b| {
                        w32(b, 1);
                        w32(b, 0);
                        b.extend(v.as_bytes());
                    });
                });
            }
            item(b, b"\xA9too", 1, b"Aura");
            if let Some(cover) = &meta.cover {
                item(b, b"covr", 13, cover);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A one-track fragmented file the way YouTube lays it out: `sizes` samples of 100 ticks at a
    /// clock of 1000, split over two fragments.
    fn fragmented(tag: u8, samples: usize, shift: Option<i32>) -> Vec<u8> {
        let mut f = Vec::new();
        put(&mut f, b"ftyp", |b| b.extend(b"dash\0\0\0\0"));
        put(&mut f, b"moov", |b| {
            put(b, b"mvhd", |b| b.extend([0; 100]));
            put(b, b"trak", |b| {
                put(b, b"tkhd", |b| b.extend([0; 84]));
                put(b, b"edts", |b| {
                    put(b, b"elst", |b| {
                        for v in [0, 1, 0, 50, 0x1_0000] {
                            w32(b, v);
                        }
                    });
                });
                put(b, b"mdia", |b| {
                    put(b, b"mdhd", |b| {
                        for v in [0, 0, 0, 1000, 0, 0] {
                            w32(b, v);
                        }
                    });
                    put(b, b"hdlr", |b| b.extend([0; 25]));
                    put(b, b"minf", |b| {
                        put(b, b"vmhd", |b| b.extend([0; 12]));
                        put(b, b"stbl", |b| put(b, b"stsd", |b| b.extend([tag; 8])));
                    });
                });
            });
            put(b, b"mvex", |b| {
                put(b, b"trex", |b| {
                    for v in [0, 1, 1, 100, 0, 0x1_0000] {
                        w32(b, v);
                    }
                });
            });
        });
        for part in [0..samples / 2, samples / 2..samples] {
            let n = part.len();
            let build = |data_at: u32| {
                let mut m = Vec::new();
                put(&mut m, b"moof", |b| {
                    put(b, b"traf", |b| {
                        put(b, b"tfhd", |b| {
                            w32(b, 0x2_0000);
                            w32(b, 1);
                        });
                        put(b, b"tfdt", |b| {
                            w32(b, 0);
                            w32(b, part.start as u32 * 100);
                        });
                        put(b, b"trun", |b| {
                            let extra = if shift.is_some() { 0x800 } else { 0 };
                            w32(b, 0x0100_0000 | 0x1 | 0x4 | 0x200 | extra);
                            w32(b, n as u32);
                            w32(b, data_at);
                            w32(b, 0);
                            for i in part.clone() {
                                w32(b, i as u32 % 7 + 1);
                                if let Some(s) = shift {
                                    w32(b, s as u32);
                                }
                            }
                        });
                    });
                });
                m
            };
            let len = build(0).len() as u32;
            f.extend(build(len + 8));
            put(&mut f, b"mdat", |b| {
                for i in part.clone() {
                    b.extend(std::iter::repeat_n(tag ^ i as u8, i % 7 + 1));
                }
            });
        }
        f
    }

    fn joined() -> Vec<u8> {
        let mut out = Vec::new();
        mux(
            &mut Cursor::new(fragmented(0x10, 60, Some(-3))),
            &mut Cursor::new(fragmented(0x80, 45, None)),
            &mut out,
            &Tags { title: "t".into(), ..Default::default() },
            |_| true,
        )
        .unwrap();
        out
    }

    /// Follow the written index back to the bytes, as a player does.
    #[test]
    fn every_sample_is_where_the_index_says() {
        let out = joined();
        let moov = need(&out, b"moov").unwrap();
        let traks: Vec<_> =
            boxes(moov).unwrap().into_iter().filter(|b| &b.0 == b"trak").map(|b| b.1).collect();
        assert_eq!(traks.len(), 2);
        for (trak, tag, count) in [(traks[0], 0x10u8, 60usize), (traks[1], 0x80, 45)] {
            let minf = need(need(trak, b"mdia").unwrap(), b"minf").unwrap();
            let stbl = need(minf, b"stbl").unwrap();
            let (stsz, stco, stsc) = (
                need(stbl, b"stsz").unwrap(),
                need(stbl, b"stco").unwrap(),
                need(stbl, b"stsc").unwrap(),
            );
            assert_eq!(be32(stsz, 8).unwrap() as usize, count);
            let (chunks, runs) = (be32(stco, 4).unwrap(), be32(stsc, 4).unwrap());
            let mut i = 0usize;
            for c in 1..=chunks {
                let run = (0..runs)
                    .rev()
                    .find(|r| be32(stsc, 8 + *r as usize * 12).unwrap() <= c)
                    .unwrap();
                let mut at = be32(stco, 4 + c as usize * 4).unwrap() as usize;
                for _ in 0..be32(stsc, 12 + run as usize * 12).unwrap() {
                    let size = be32(stsz, 12 + i * 4).unwrap() as usize;
                    assert_eq!(size, i % 7 + 1);
                    assert!(out[at..at + size].iter().all(|b| *b == tag ^ i as u8), "sample {i}");
                    at += size;
                    i += 1;
                }
            }
            assert_eq!(i, count);
        }
    }

    #[test]
    fn keyframes_timing_and_the_index_position_survive() {
        let out = joined();
        let names: Vec<_> = boxes(&out).unwrap().iter().map(|b| b.0).collect();
        assert_eq!(names, [*b"ftyp", *b"moov", *b"mdat"]);
        let trak = need(need(&out, b"moov").unwrap(), b"trak").unwrap();
        assert_eq!(media_start(need(need(trak, b"edts").unwrap(), b"elst").unwrap()).unwrap(), 50);
        let mdia = need(trak, b"mdia").unwrap();
        let stbl = need(need(mdia, b"minf").unwrap(), b"stbl").unwrap();
        // The first sample of each fragment is the only keyframe.
        let stss = need(stbl, b"stss").unwrap();
        assert_eq!((be32(stss, 4).unwrap(), be32(stss, 8).unwrap()), (2, 1));
        assert_eq!(be32(stss, 12).unwrap(), 31);
        let ctts = need(stbl, b"ctts").unwrap();
        assert_eq!((ctts[0], be32(ctts, 12).unwrap() as i32), (1, -3));
    }

    /// A download that stopped half way must fail here, not become a broken file.
    #[test]
    fn a_truncated_stream_is_refused() {
        let mut video = fragmented(0x10, 60, None);
        video.truncate(video.len() - 5);
        let mut audio = Cursor::new(fragmented(0x80, 45, None));
        let meta = Tags::default();
        assert!(mux(&mut Cursor::new(video), &mut audio, &mut Vec::new(), &meta, |_| true).is_err());
        assert!(
            mux(&mut Cursor::new(vec![]), &mut audio, &mut Vec::new(), &meta, |_| true).is_err()
        );
    }
}
