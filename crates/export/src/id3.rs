//! An ID3v2.3 tag, the version Windows Explorer, car stereos and every phone read. A field that
//! isn't known is left out: Aura never writes a guess into someone's file.

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<u16>,
    /// Position in the album, and how many it has when that is known.
    pub track: Option<(u32, Option<u32>)>,
    /// The disc it is on, and how many there are.
    pub disc: Option<(u32, Option<u32>)>,
    /// The day it came out, `YYYY-MM-DD`.
    pub released: Option<String>,
    pub genre: Option<String>,
    pub composer: Option<String>,
    pub lyricist: Option<String>,
    /// Everyone else on the record: what they did, and who.
    pub credits: Vec<(String, String)>,
    /// `1988 Someone`, without the ℗.
    pub copyright: Option<String>,
    pub label: Option<String>,
    pub isrc: Option<String>,
    /// The record's barcode.
    pub upc: Option<String>,
    pub duration_ms: Option<u64>,
    pub explicit: bool,
    pub lyrics: Option<String>,
    /// Lyrics with their time in milliseconds.
    pub synced_lyrics: Vec<(u32, String)>,
    /// A JPEG.
    pub cover: Option<Vec<u8>>,
    pub source_url: Option<String>,
    pub source_id: Option<String>,
    /// `YYYY-MM-DD`.
    pub downloaded: Option<String>,
}

impl Tags {
    /// `DDMM`, when the day is of the year the tag says. The first of January is what a store
    /// writes when it only knows the year.
    fn day_and_month(&self) -> Option<String> {
        let mut parts = self.released.as_deref()?.split('-');
        let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
        let real = y.parse().ok() == self.year && m.len() == 2 && d.len() == 2;
        (real && (m, d) != ("01", "01")).then(|| format!("{d}{m}"))
    }
}

/// The whole tag, ready to go in front of the MP3 frames.
pub fn build(t: &Tags) -> Vec<u8> {
    let mut f = Vec::new();
    text(&mut f, b"TIT2", &t.title);
    opt_text(&mut f, b"TPE1", t.artist.as_deref());
    opt_text(&mut f, b"TPE2", t.album_artist.as_deref());
    opt_text(&mut f, b"TALB", t.album.as_deref());
    opt_text(&mut f, b"TYER", t.year.map(|y| format!("{y:04}")).as_deref());
    opt_text(&mut f, b"TDAT", t.day_and_month().as_deref());
    let place = |p: Option<(u32, Option<u32>)>| {
        p.map(|(n, of)| of.map_or(n.to_string(), |of| format!("{n}/{of}")))
    };
    opt_text(&mut f, b"TRCK", place(t.track).as_deref());
    opt_text(&mut f, b"TPOS", place(t.disc).as_deref());
    opt_text(&mut f, b"TCON", t.genre.as_deref());
    opt_text(&mut f, b"TCOM", t.composer.as_deref());
    opt_text(&mut f, b"TEXT", t.lyricist.as_deref());
    opt_text(&mut f, b"TCOP", t.copyright.as_deref());
    opt_text(&mut f, b"TPUB", t.label.as_deref());
    opt_text(&mut f, b"TSRC", t.isrc.as_deref());
    if !t.credits.is_empty() {
        let mut b = vec![1];
        for (role, name) in &t.credits {
            b.extend(utf16z(role));
            b.extend(utf16z(name));
        }
        frame(&mut f, b"IPLS", &b);
    }
    opt_text(&mut f, b"TLEN", t.duration_ms.map(|d| d.to_string()).as_deref());
    text(&mut f, b"TSSE", "Aura (LAME 3.100, CBR 320)");
    if t.explicit {
        user_text(&mut f, "ITUNESADVISORY", "1");
    }
    if let Some(upc) = &t.upc {
        user_text(&mut f, "BARCODE", upc);
    }
    if let Some(id) = &t.source_id {
        user_text(&mut f, "YOUTUBE_ID", id);
    }
    if let Some(date) = &t.downloaded {
        user_text(&mut f, "DOWNLOAD_DATE", date);
    }
    if let Some(url) = t.source_url.as_ref().filter(|u| u.is_ascii()) {
        frame(&mut f, b"WOAS", url.as_bytes());
    }
    if let Some(lyrics) = t.lyrics.as_ref().filter(|l| !l.trim().is_empty()) {
        let mut b = vec![1];
        b.extend(b"und");
        b.extend(utf16z(""));
        b.extend(utf16(lyrics));
        frame(&mut f, b"USLT", &b);
    }
    if !t.synced_lyrics.is_empty() {
        let mut b = vec![1];
        b.extend(b"und");
        // Times in milliseconds, content is lyrics.
        b.extend([2, 1]);
        b.extend(utf16z(""));
        for (ms, line) in &t.synced_lyrics {
            b.extend(utf16z(line));
            b.extend(ms.to_be_bytes());
        }
        frame(&mut f, b"SYLT", &b);
    }
    if let Some(cover) = &t.cover {
        let mut b = vec![0];
        b.extend(b"image/jpeg\0");
        // Front cover.
        b.push(3);
        b.extend(b"Cover (front)\0");
        b.extend(cover);
        frame(&mut f, b"APIC", &b);
    }

    let mut out = Vec::with_capacity(f.len() + 10);
    out.extend(b"ID3\x03\x00\x00");
    let n = f.len() as u32;
    // Four 7-bit bytes. Frame sizes below are plain big-endian: that is v2.3, v2.4 changed it.
    out.extend([
        (n >> 21) as u8 & 0x7F,
        (n >> 14) as u8 & 0x7F,
        (n >> 7) as u8 & 0x7F,
        n as u8 & 0x7F,
    ]);
    out.extend(f);
    out
}

fn frame(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
    out.extend(id);
    out.extend((body.len() as u32).to_be_bytes());
    out.extend([0, 0]);
    out.extend(body);
}

fn utf16(s: &str) -> Vec<u8> {
    let mut b = vec![0xFF, 0xFE];
    b.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    b
}

fn utf16z(s: &str) -> Vec<u8> {
    let mut b = utf16(&s.replace('\0', " "));
    b.extend([0, 0]);
    b
}

fn text(out: &mut Vec<u8>, id: &[u8; 4], s: &str) {
    let mut b = vec![1];
    b.extend(utf16(s));
    frame(out, id, &b);
}

fn opt_text(out: &mut Vec<u8>, id: &[u8; 4], s: Option<&str>) {
    if let Some(s) = s.map(str::trim).filter(|s| !s.is_empty()) {
        text(out, id, s);
    }
}

fn user_text(out: &mut Vec<u8>, name: &str, value: &str) {
    let mut b = vec![1];
    b.extend(utf16z(name));
    b.extend(utf16(value));
    frame(out, b"TXXX", &b);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_fields_are_left_out() {
        let tag = build(&Tags { title: "Ñandú".into(), ..Default::default() });
        for id in [b"TPE1", b"TALB", b"TYER", b"TRCK", b"TCON", b"APIC", b"USLT"] {
            assert!(!tag.windows(4).any(|w| w == id), "{}", String::from_utf8_lossy(id));
        }
        assert!(tag.windows(4).any(|w| w == b"TIT2"));
    }

    #[test]
    fn what_is_known_of_the_record_is_all_there() {
        let day = |released: &str| {
            let t =
                Tags { year: Some(1988), released: Some(released.into()), ..Default::default() };
            t.day_and_month()
        };
        assert_eq!(day("1988-11-26").as_deref(), Some("2611"));
        assert_eq!(day("1988-01-01"), None);
        assert_eq!(day("2023-11-26"), None, "a reissue's day under the first one's year");
        let tag = build(&Tags {
            composer: Some("C".into()),
            isrc: Some("GB5KW2204759".into()),
            disc: Some((1, Some(2))),
            credits: vec![("Producer".into(), "Pete Waterman".into())],
            ..Default::default()
        });
        let has = |s: &[u8]| tag.windows(s.len()).any(|w| w == s);
        for id in [b"TCOM", b"TSRC", b"TPOS", b"IPLS"] {
            assert!(has(id), "{}", String::from_utf8_lossy(id));
        }
        assert!(has(&[utf16z("Producer"), utf16z("Pete Waterman")].concat()));
    }

    #[test]
    fn the_size_is_syncsafe_and_covers_the_tag() {
        let tag =
            build(&Tags { title: "x".into(), cover: Some(vec![7; 300_000]), ..Default::default() });
        assert!(tag[6..10].iter().all(|b| b & 0x80 == 0));
        let n = tag[6..10].iter().fold(0usize, |n, b| (n << 7) | *b as usize);
        assert_eq!(n + 10, tag.len());
    }
}
