//! The music video's picture: which one goes with which audio file, and in what quality.
//!
//! The picture is a file of its own beside the audio (crates/player/src/video.rs), so another
//! quality only ever changes the picture: the sound plays on, with no seek, reload or crossfade.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{Emitter, Manager};

use super::{native_video, AppState};

/// The quality the user picked for every video, as a height. Absent or "0" is automatic.
pub(crate) const QUALITY_SETTING: &str = "video_quality";

/// As many as the player remembers (`MAX_VIDEOS`).
const KEPT: usize = 4;

#[derive(Default)]
pub(super) struct Pictures {
    /// The audio files the player was given a picture for, or is about to be, newest last.
    given: Mutex<VecDeque<Given>>,
    /// Goes up with every quality picked, so that a picture resolved for the one before is dropped.
    picks: AtomicU64,
}

struct Given {
    video_id: String,
    audio: String,
    /// The format handed over (`itag=`), once there is one.
    itag: Option<String>,
}

impl Pictures {
    fn expect(&self, video_id: &str, audio: &str) {
        let mut given = self.given.lock().unwrap();
        // A pick for a file already given keeps what it shows meanwhile.
        if given.iter().any(|g| g.audio == audio && g.video_id == video_id) {
            return;
        }
        given.retain(|g| g.audio != audio);
        if given.len() >= KEPT {
            given.pop_front();
        }
        given.push_back(Given { video_id: video_id.into(), audio: audio.into(), itag: None });
    }

    /// True when that is the format it already had.
    fn give(&self, audio: &str, itag: Option<String>) -> bool {
        let mut given = self.given.lock().unwrap();
        let Some(g) = given.iter_mut().find(|g| g.audio == audio) else { return false };
        let same = itag.is_some() && g.itag == itag;
        g.itag = itag;
        same
    }

    fn id_of(&self, audio: &str) -> Option<String> {
        let given = self.given.lock().unwrap();
        given.iter().find(|g| g.audio == audio).map(|g| g.video_id.clone())
    }

    fn files_of(&self, ids: &[String]) -> Vec<(String, String)> {
        let given = self.given.lock().unwrap();
        let of = given.iter().filter(|g| ids.contains(&g.video_id));
        of.map(|g| (g.video_id.clone(), g.audio.clone())).collect()
    }
}

/// What the quality menu shows for one video.
#[derive(serde::Serialize)]
pub struct Qualities {
    /// 0 is automatic.
    chosen: i32,
    /// Tallest first.
    heights: Vec<i32>,
    /// It is what it is: a video kept on this computer, or the one a podcast's feed names.
    fixed: bool,
}

impl AppState {
    /// Give the player `video_id`'s music video for the audio file it was handed as `audio_url`,
    /// when this window draws videos itself (nativevideo.rs) and the user has music videos on.
    /// Detached: the resolve is a `/player` round trip, and the audio never waits on a picture.
    pub(super) fn attach_video(self: &Arc<Self>, video_id: &str, is_video: bool, audio_url: &str) {
        if !is_video
            || !native_video()
            || (crate::local::off_youtube(video_id) && !crate::podcast::is_url_id(video_id))
            || !crate::saver::music_videos(&self.db)
        {
            return;
        }
        self.pictures.expect(video_id, audio_url);
        self.bring_picture(video_id, audio_url, false);
    }

    /// `repick`: the file has its picture, and the user picked another quality for it.
    fn bring_picture(self: &Arc<Self>, video_id: &str, audio_url: &str, repick: bool) {
        let (st, id, audio) = (self.clone(), video_id.to_owned(), audio_url.to_owned());
        let pick = self.pictures.picks.load(Ordering::SeqCst);
        tauri::async_runtime::spawn(async move {
            if let Some(file) = crate::downloads::offline_video(&st.db, &id) {
                st.player.set_video_for(&audio, &file);
                let _ = st.app.emit("video-ready", &id);
                return;
            }
            if crate::offline::is_on(&st.db) {
                return;
            }
            let url = match st.video_url(&id) {
                Some(u) => u,
                // Not one YouTube can be asked about: it has the picture its feed named, or none.
                None if crate::podcast::is_url_id(&id) => return,
                None => {
                    let (height, disabled) = (st.picture_height(), st.disabled_clients());
                    let url = st.orchestrator.resolve_video(&id, height, &disabled).await;
                    // Another quality was picked since, and that pick brings the picture.
                    if st.pictures.picks.load(Ordering::SeqCst) != pick {
                        return;
                    }
                    let Some(u) = url else { return };
                    st.put_video_url(&id, u.clone());
                    u
                }
            };
            if st.pictures.give(&audio, itag(&url)) && repick {
                return;
            }
            // Through the same chunked loopback proxy as the audio, for the same reason: mpv's
            // open-ended range request is throttled to ~2x realtime (audioproxy.rs). Direct when
            // the user has a proxy, as `mpv_stream_url` does.
            let proxied = if crate::http::has_proxy() {
                None
            } else {
                crate::audioproxy::register(&url, &HashMap::new())
            };
            st.player.set_video_for(&audio, proxied.as_deref().unwrap_or(&url));
            let _ = st.app.emit("video-ready", &id);
        });
    }

    /// The quality picked for every video, 0 for automatic.
    pub(crate) fn chosen_picture(&self) -> i32 {
        let chosen = self.db.get_setting(QUALITY_SETTING).and_then(|s| s.parse().ok());
        chosen.filter(|h| innertube::VIDEO_HEIGHTS.contains(h)).unwrap_or(0)
    }

    fn picture_height(&self) -> i32 {
        match self.chosen_picture() {
            0 => automatic(crate::audioproxy::link_bps(), self.screen_height()),
            chosen => chosen,
        }
    }

    /// The short side of the screen the app is on, in real pixels. 0 when nobody can tell.
    fn screen_height(&self) -> u32 {
        let Some(w) = self.app.get_webview_window("main") else { return 0 };
        let screen = w.current_monitor().ok().flatten().or_else(|| w.primary_monitor().ok()?);
        screen.map_or(0, |m| m.size().width.min(m.size().height))
    }

    /// Another quality was picked ([`QUALITY_SETTING`]): the video playing changes to it from where
    /// it is, and the one coming up next is prepared again.
    pub async fn picture_quality_picked(self: &Arc<Self>) {
        self.pictures.picks.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut urls) = self.video_urls.lock() {
            urls.clear();
        }
        let ids: Vec<String> = {
            let q = self.queue.lock().await;
            let rows = [Some(q.current), q.lookahead_loaded];
            rows.into_iter()
                .flatten()
                .filter_map(|i| Some(q.items.get(i)?.video_id.clone()))
                .collect()
        };
        for (id, audio) in self.pictures.files_of(&ids) {
            if !self.fixed_picture(&id) {
                self.bring_picture(&id, &audio, true);
            }
        }
    }

    fn fixed_picture(&self, video_id: &str) -> bool {
        crate::local::off_youtube(video_id)
            || (native_video() && crate::downloads::offline_video(&self.db, video_id).is_some())
    }

    pub fn picture_qualities(&self, video_id: &str) -> Qualities {
        let (chosen, fixed) = (self.chosen_picture(), self.fixed_picture(video_id));
        let heights = if fixed { Vec::new() } else { self.orchestrator.heights_of(video_id) };
        Qualities { chosen, heights, fixed }
    }

    /// mpv has the picture open: tell the page in what quality.
    pub fn on_video_attached(&self, audio: &str, width: i64, height: i64) {
        let Some(id) = self.pictures.id_of(audio) else { return };
        let size = i32::try_from(width).ok().zip(i32::try_from(height).ok());
        let Some(height) = size.and_then(|(w, h)| innertube::video_quality(w, h)) else { return };
        tracing::info!(video_id = %id, height, "video: playing in");
        let _ =
            self.app.emit("video-quality", serde_json::json!({ "videoId": id, "height": height }));
    }

    /// mpv could not open the picture it was handed for `audio` (only the playing deck ever opens
    /// one). Drop that URL and try once more, which now goes to VISIONOS first
    /// (`Orchestrator::mark_video_failed`); a second failure within the TTL leaves the artwork, or
    /// the quality it had.
    ///
    /// Ignored once `audio` is no longer the file playing: the open is a round trip, and a skip or
    /// a crossfade landing during it would otherwise pin the failure on the next track. A crossfade
    /// swaps decks before it sends `TrackEnded`, and events arrive in order, so by the time the
    /// next track's own failure gets here the queue has moved to it too. The old track keeps its
    /// dead URL until it next plays, fails again, and is handled then.
    pub async fn on_video_failed(self: &Arc<Self>, audio: &str) {
        self.pictures.give(audio, None);
        if self.player.current_path().as_deref() != Some(audio) {
            tracing::debug!("video: a failed picture for a track no longer playing, ignored");
            return;
        }
        let Some(item) = self.current_item().await else { return };
        self.forget_video_url(&item.video_id);
        if self.orchestrator.mark_video_failed(&item.video_id) {
            self.attach_current_video().await;
        }
    }

    /// [`Self::attach_video`] for the track already playing, when music videos were just turned on.
    pub async fn attach_current_video(self: &Arc<Self>) {
        if let (Some(item), Some(path)) = (self.current_item().await, self.player.current_path()) {
            self.attach_video(&item.video_id, item.is_video, &path);
        }
    }
}

/// Automatic, as in Aura for Android on Wi-Fi: 1080p when the connection was seen to carry it, and
/// 720p otherwise, never more than the screen shows.
fn automatic(link_bps: u64, screen: u32) -> i32 {
    let height = if link_bps >= 8_000_000 { 1080 } else { 720 };
    let shown = i32::try_from(screen).ok().filter(|s| *s > 0).unwrap_or(height);
    let fits = innertube::VIDEO_HEIGHTS.into_iter().find(|h| *h <= shown);
    height.min(fits.unwrap_or(144))
}

fn itag(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    url.query_pairs().find(|(k, _)| k == "itag").map(|(_, v)| v.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_follows_the_connection_and_the_screen() {
        assert_eq!(automatic(0, 1080), 720, "nothing measured yet");
        assert_eq!(automatic(2_000_000, 1080), 720);
        assert_eq!(automatic(20_000_000, 1080), 1080);
        assert_eq!(automatic(20_000_000, 2160), 1080);
        assert_eq!(automatic(20_000_000, 768), 720, "a small laptop screen");
        assert_eq!(automatic(20_000_000, 0), 1080, "no screen to ask");
    }

    #[test]
    fn a_pick_that_changes_nothing_is_told_apart() {
        let p = Pictures::default();
        p.expect("v", "a1");
        assert!(!p.give("a1", Some("247".into())), "its first picture");
        p.expect("v", "a1");
        assert!(p.give("a1", Some("247".into())));
        assert!(!p.give("a1", Some("248".into())));
        // It failed to open: picking it again has to try.
        assert!(!p.give("a1", None));
        assert!(!p.give("a1", Some("248".into())));
        assert_eq!(p.id_of("a1").as_deref(), Some("v"));
        for i in 0..KEPT {
            p.expect("w", &format!("b{i}"));
        }
        assert_eq!(p.id_of("a1"), None);
        assert_eq!(p.files_of(&["w".into()]).len(), KEPT);
    }

    #[test]
    fn the_format_is_read_off_the_address() {
        let url = "https://r1.googlevideo.com/videoplayback?expire=1&itag=248&n=x";
        assert_eq!(itag(url).as_deref(), Some("248"));
        assert_eq!(itag("https://feed.example/episode.mp4"), None);
    }
}
