//! Skips the parts of a video that are not the song: sponsors, self promotion, "like and
//! subscribe" and the spoken or silent stretches of music videos, from the community SponsorBlock
//! database (<https://sponsor.ajay.app>). No key and no account: only the video's id is sent.
//!
//! Only those categories are asked for. Intros, outros and previews are left out because on a music
//! video they overlap the real beginning and end of the song.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::http;

const API: &str = "https://sponsor.ajay.app/api/skipSegments";
const CATEGORIES: [&str; 4] = ["sponsor", "selfpromo", "interaction", "music_offtopic"];
/// A skip lands on the segment's end, give or take a frame. Ignoring its last moment keeps that
/// from asking for the same skip again.
const END_MARGIN: f64 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    start: f64,
    end: f64,
}

/// Exactly the shape of a YouTube id. A local file's path is not one, and is never sent anywhere.
pub fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse(body: &str) -> Vec<Segment> {
    let Ok(serde_json::Value::Array(rows)) = serde_json::from_str(body) else { return Vec::new() };
    let mut out: Vec<Segment> = rows
        .iter()
        .filter_map(|row| {
            let at = |i: usize| row.get("segment")?.get(i)?.as_f64();
            Some(Segment { start: at(0)?, end: at(1)? })
        })
        .filter(|s| s.start >= 0.0 && s.end > s.start)
        .collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

async fn fetch(video_id: &str) -> Vec<Segment> {
    let categories: String = CATEGORIES.iter().map(|c| format!("&category={c}")).collect();
    let res = http::client()
        .get(format!("{API}?videoID={video_id}&actionType=skip{categories}"))
        .header("User-Agent", "Aura")
        .timeout(Duration::from_secs(10))
        .send()
        .await;
    match res {
        // 404 is the ordinary answer: nobody marked anything in this video.
        Ok(r) if r.status().is_success() => parse(&r.text().await.unwrap_or_default()),
        _ => Vec::new(),
    }
}

#[derive(Default)]
struct Inner {
    enabled: bool,
    video_id: String,
    segments: Vec<Segment>,
    /// Where the last skip was sent. mpv reports a few more positions from inside the segment
    /// before the seek lands, and each would send it again.
    skipped_to: Option<f64>,
}

#[derive(Clone, Default)]
pub struct SponsorBlock(Arc<Mutex<Inner>>);

impl SponsorBlock {
    pub fn new(enabled: bool) -> Self {
        Self(Arc::new(Mutex::new(Inner { enabled, ..Inner::default() })))
    }

    /// A play of `video_id` starts. Looks its segments up in the background, unless they are the
    /// ones already held (Repeat One going round).
    pub fn track_started(&self, video_id: &str) {
        {
            let mut inner = self.0.lock().unwrap();
            inner.skipped_to = None;
            if inner.video_id == video_id {
                return;
            }
            inner.video_id = video_id.to_owned();
            inner.segments.clear();
        }
        self.look_up();
    }

    /// The setting was switched. On acts on the video already playing.
    pub fn set_enabled(&self, on: bool) {
        {
            let mut inner = self.0.lock().unwrap();
            inner.enabled = on;
            inner.segments.clear();
            inner.skipped_to = None;
        }
        self.look_up();
    }

    fn look_up(&self) {
        let video_id = {
            let inner = self.0.lock().unwrap();
            if !inner.enabled || !is_video_id(&inner.video_id) {
                return;
            }
            inner.video_id.clone()
        };
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let segments = fetch(&video_id).await;
            me.accept(&video_id, segments);
        });
    }

    /// Dropped when the track moved on, or the setting went off, while it was being fetched.
    fn accept(&self, video_id: &str, segments: Vec<Segment>) {
        let mut inner = self.0.lock().unwrap();
        if inner.enabled && inner.video_id == video_id {
            if !segments.is_empty() {
                tracing::debug!(count = segments.len(), "sponsorblock: segments to skip");
            }
            inner.segments = segments;
        }
    }

    /// Where to jump to from `pos`, when it is inside something to skip.
    pub fn skip_from(&self, pos: f64) -> Option<f64> {
        let mut inner = self.0.lock().unwrap();
        let end = inner
            .segments
            .iter()
            .find(|s| pos >= s.start && pos < s.end - END_MARGIN)
            .map(|s| s.end);
        if inner.skipped_to == end {
            return None;
        }
        // Out of every segment forgets the last skip, so rewinding into one skips it again.
        inner.skipped_to = end;
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "dQw4w9WgXcQ";

    fn with(segments: &[(f64, f64)]) -> SponsorBlock {
        let s = SponsorBlock::new(true);
        s.0.lock().unwrap().video_id = ID.into();
        s.accept(ID, segments.iter().map(|&(start, end)| Segment { start, end }).collect());
        s
    }

    #[test]
    fn only_a_youtube_id_is_looked_up() {
        assert!(is_video_id(ID));
        assert!(!is_video_id("dQw4w9WgXc"));
        assert!(!is_video_id("/music/a.mp"));
        assert!(!is_video_id("C:\\music\\a"));
    }

    #[test]
    fn reads_segments_and_drops_the_broken_ones() {
        let body = r#"[
            {"segment":[30,40.5],"category":"sponsor"},
            {"segment":[0,12.25],"category":"music_offtopic"},
            {"segment":[9,9],"category":"sponsor"},
            {"segment":[-1,3],"category":"sponsor"},
            {"category":"sponsor"}
        ]"#;
        assert_eq!(
            parse(body),
            [Segment { start: 0.0, end: 12.25 }, Segment { start: 30.0, end: 40.5 }]
        );
        assert!(parse("Not Found").is_empty());
    }

    #[test]
    fn skips_once_until_the_playhead_leaves() {
        let s = with(&[(10.0, 20.0)]);
        assert_eq!(s.skip_from(9.9), None);
        assert_eq!(s.skip_from(10.0), Some(20.0));
        assert_eq!(s.skip_from(10.1), None, "the seek has not landed yet");
        assert_eq!(s.skip_from(20.0), None);
        assert_eq!(s.skip_from(12.0), Some(20.0), "rewound into it");
        assert_eq!(s.skip_from(19.7), None, "its last moment plays");
    }

    #[test]
    fn overlapping_segments_are_both_skipped() {
        let s = with(&[(10.0, 20.0), (18.0, 30.0)]);
        assert_eq!(s.skip_from(10.0), Some(20.0));
        assert_eq!(s.skip_from(20.0), Some(30.0));
    }

    #[test]
    fn a_late_answer_is_dropped() {
        let s = with(&[]);
        s.accept("aaaaaaaaaaa", vec![Segment { start: 0.0, end: 5.0 }]);
        assert_eq!(s.skip_from(1.0), None);
        s.0.lock().unwrap().enabled = false;
        s.accept(ID, vec![Segment { start: 0.0, end: 5.0 }]);
        assert_eq!(s.skip_from(1.0), None);
    }
}
