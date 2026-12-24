//! The shuffle that doesn't repeat: what was already heard of a list stays out of its shuffle until
//! the whole list has been heard and shuffle is turned on again, or the user starts it over. The
//! memory is kept per list (`Db::shuffle_lap`) and shared with the user's other devices.

use std::collections::{HashMap, HashSet};

use innertube::SongItem;
use rand::seq::SliceRandom;
use tauri::Emitter;

use super::{is_local_playlist, AppState, QueueState, ON_REPEAT_ID};
use crate::db::ShuffleLap;

/// The widest gap aimed for between two songs by one artist: past some 17 minutes nobody notices.
const MAX_ARTIST_WINDOW: usize = 5;
/// How far ahead a song by another artist is looked for.
const ARTIST_LOOKAHEAD: usize = 60;
/// Pages read before starting a list whose loaded part was all heard, looking for one that wasn't.
const MAX_PAGES_AHEAD: usize = 50;

/// The memory a list's plays go into, named as on Android so the devices agree. `None` for what has
/// no fixed list behind it: a mix, a radio, On Repeat.
pub fn shuffle_context(source_id: &str, items: &[SongItem]) -> Option<String> {
    let id = source_id.strip_prefix("VL").unwrap_or(source_id);
    if id.is_empty() || id == ON_REPEAT_ID || id.starts_with("RD") {
        return None;
    }
    if id == "LM" {
        return Some("AP:liked".to_owned());
    }
    if is_local_playlist(id) {
        return Some(format!("PL:{id}"));
    }
    if id.starts_with("OLAK5uy_") {
        // An album plays under its audio playlist; its rows carry the id everyone else knows it by.
        let album = items.iter().find_map(|i| i.album_id.as_deref()).unwrap_or(id);
        return Some(format!("AL:{album}"));
    }
    let album = id.starts_with("MPRE") || id.starts_with(crate::local::ALBUM_PREFIX);
    Some(format!("{}:{id}", if album { "AL" } else { "OL" }))
}

/// A row of the list itself, not something added to the queue around it.
fn of_the_list(item: &SongItem) -> bool {
    !item.queued && !item.queued_end && !item.autoplay && item.suggested.is_none()
}

fn artist_key(item: &SongItem) -> Option<String> {
    item.artist_id
        .clone()
        .or_else(|| Some(item.artists.split(['&', ',']).next()?.trim().to_lowercase()))
        .filter(|a| !a.is_empty())
}

/// The gap worth asking for: never more than the variety there is, nor than the most repeated
/// artist can get. Asking for more spends the rare artists early and leaves the rest in a block.
fn artist_window(distinct: usize, total: usize, densest: usize) -> usize {
    if distinct <= 1 || total < 3 || densest == 0 {
        return 0;
    }
    let gap = if densest == 1 { MAX_ARTIST_WINDOW + 1 } else { (total - 1) / (densest - 1) };
    (distinct - 1).min(gap.saturating_sub(1)).min(MAX_ARTIST_WINDOW)
}

/// Shuffle `items`, keeping an artist's songs apart where there is variety for it. `before` is what
/// plays ahead of them.
pub(super) fn shuffle_spaced(items: &mut [SongItem], before: &[SongItem]) {
    items.shuffle(&mut rand::thread_rng());
    space_artists(items, before);
}

fn space_artists(items: &mut [SongItem], before: &[SongItem]) {
    let mut keys: Vec<Option<String>> = items.iter().map(artist_key).collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for key in keys.iter().flatten() {
        *counts.entry(key).or_default() += 1;
    }
    let window =
        artist_window(counts.len(), items.len(), counts.values().copied().max().unwrap_or(0));
    if window == 0 {
        return;
    }
    // Oldest first; two in a row by one artist count once.
    let mut recent: Vec<String> = Vec::with_capacity(window + 1);
    let push = |recent: &mut Vec<String>, key: Option<String>| {
        if let Some(key) = key.filter(|k| recent.last() != Some(k)) {
            recent.push(key);
            if recent.len() > window {
                recent.remove(0);
            }
        }
    };
    for item in &before[before.len().saturating_sub(window)..] {
        push(&mut recent, artist_key(item));
    }
    // 1 = the song before, `window + 1` = not among the recent ones.
    let distance = |recent: &[String], key: &Option<String>| {
        key.as_ref()
            .and_then(|k| recent.iter().rposition(|r| r == k))
            .map_or(window + 1, |p| recent.len() - p)
    };
    for i in 0..items.len() {
        let mut best = distance(&recent, &keys[i]);
        if best <= window {
            let mut at = None;
            for (j, key) in keys.iter().enumerate().skip(i + 1).take(ARTIST_LOOKAHEAD) {
                let d = distance(&recent, key);
                if d > best {
                    (best, at) = (d, Some(j));
                    if d > window {
                        break;
                    }
                }
            }
            if let Some(j) = at {
                items.swap(i, j);
                keys.swap(i, j);
            }
        }
        push(&mut recent, keys[i].clone());
    }
}

/// Put the upcoming songs of the list already heard in this lap at the front of the queue, behind
/// everything played, where they don't play again but Previous still reaches them. The primed
/// gapless song stays where it is.
fn tuck_heard(q: &mut QueueState, heard: &[String]) {
    let from = q.lookahead_loaded.filter(|&i| i > q.current).unwrap_or(q.current) + 1;
    if heard.is_empty() || from >= q.items.len() {
        return;
    }
    let rank: HashMap<&str, usize> =
        heard.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
    let (mut tucked, rest): (Vec<_>, Vec<_>) = q
        .items
        .split_off(from)
        .into_iter()
        .partition(|i| of_the_list(i) && rank.contains_key(i.video_id.as_str()));
    q.items.extend(rest);
    if tucked.is_empty() {
        return;
    }
    tucked.sort_by_key(|i| rank[i.video_id.as_str()]);
    if q.tucked.0 != q.epoch {
        q.tucked = (q.epoch, HashSet::new());
    }
    q.tucked.1.extend(tucked.iter().map(|i| i.video_id.clone()));
    q.current += tucked.len();
    q.lookahead_loaded = q.lookahead_loaded.map(|i| i + tucked.len());
    q.items.splice(0..0, tucked);
}

impl QueueState {
    fn shuffle_context(&self) -> Option<String> {
        shuffle_context(self.source_id.as_deref()?, &self.items)
    }

    /// What turning shuffle off must not offer again: everything up to the playing song, minus what
    /// only sits there because an earlier listen of this lap put it there.
    pub(super) fn played_here(&self) -> HashSet<String> {
        let tucked = (self.tucked.0 == self.epoch).then_some(&self.tucked.1);
        self.items[..=self.current]
            .iter()
            .enumerate()
            .filter(|(i, s)| *i == self.current || !tucked.is_some_and(|t| t.contains(&s.video_id)))
            .map(|(_, s)| s.video_id.clone())
            .collect()
    }
}

impl AppState {
    /// The list's songs heard in this lap, for a queue about to be shuffled. A finished lap starts
    /// over here: turning shuffle on (or playing the list with it on) is the user asking for it.
    fn lap_for(&self, ctx: &str, items: &[SongItem], whole: bool) -> Vec<String> {
        let heard = self.db.shuffle_lap(ctx).ids;
        let known: HashSet<&str> = heard.iter().map(String::as_str).collect();
        let done = whole
            && items.iter().any(of_the_list)
            && items.iter().filter(|i| of_the_list(i)).all(|i| known.contains(&*i.video_id));
        if !done {
            return heard;
        }
        self.restart_lap(ctx);
        Vec::new()
    }

    fn restart_lap(&self, ctx: &str) {
        match self.db.shuffle_restart(ctx) {
            Ok(epoch) => self.announce_lap(&ShuffleLap {
                ctx: ctx.to_owned(),
                epoch,
                ids: Vec::new(),
                last: None,
            }),
            Err(e) => tracing::warn!(error = %e, "could not restart the shuffle's memory"),
        }
    }

    /// Tell the list's page, and whoever syncs the user's devices, that the lap moved. `ids` holds
    /// only what was added.
    fn announce_lap(&self, lap: &ShuffleLap) {
        let _ = self.app.emit(
            "shuffle-memory-changed",
            serde_json::json!({
                "ctx": lap.ctx, "epoch": lap.epoch, "add": lap.ids, "last": lap.last
            }),
        );
    }

    /// Before a list plays shuffled from no song in particular: choose where it opens. Reads on
    /// while every song loaded so far was already heard, so a long list opens on a new one.
    pub(super) async fn open_shuffled(
        self: &std::sync::Arc<Self>,
        items: &mut Vec<SongItem>,
        source_id: Option<&str>,
        continuation: &mut Option<String>,
    ) -> usize {
        let any = |len: usize| rand::Rng::gen_range(&mut rand::thread_rng(), 0..len);
        let Some(ctx) = source_id.and_then(|id| shuffle_context(id, items)) else {
            return any(items.len());
        };
        for _ in 0..=MAX_PAGES_AHEAD {
            let heard: HashSet<String> =
                self.lap_for(&ctx, items, continuation.is_none()).into_iter().collect();
            let fresh: Vec<usize> =
                (0..items.len()).filter(|&i| !heard.contains(&items[i].video_id)).collect();
            if !fresh.is_empty() {
                return fresh[any(fresh.len())];
            }
            let (Some(token), Some(client)) =
                (continuation.as_deref(), self.clients.get(innertube::METADATA_CLIENT))
            else {
                break;
            };
            match crate::discography::continuation(
                self,
                client,
                token,
                ::discography::prepared::Wait::Page,
            )
            .await
            {
                Ok(page) if !page.items.is_empty() => {
                    items.extend(page.items);
                    *continuation = page.continuation;
                }
                Ok(_) => *continuation = None,
                Err(e) => {
                    tracing::warn!(error = %e, "reading ahead for an unheard song failed");
                    break;
                }
            }
        }
        any(items.len())
    }

    /// Shuffle was just turned on for this queue, or a page of its list landed: what was already
    /// heard goes behind. `activated` is the user turning it on, which can start a new lap; `whole`
    /// says every song of the list is in the queue.
    pub(super) fn leave_out_heard(&self, q: &mut QueueState, activated: bool, whole: bool) {
        let Some(ctx) = q.shuffle_context().filter(|_| q.shuffle_orig.is_some()) else { return };
        let heard = if activated {
            self.lap_for(&ctx, &q.items, whole)
        } else {
            self.db.shuffle_lap(&ctx).ids
        };
        tuck_heard(q, &heard);
    }

    /// A song counted as played: remember it for its list, whatever the shuffle is at. A song added
    /// to the queue by hand, by autoplay or by a smart mix is not the list's.
    pub(super) fn remember_heard(&self, q: &QueueState) -> Option<ShuffleLap> {
        let item = q.items.get(q.current).filter(|i| of_the_list(i))?;
        let ctx = q.shuffle_context()?;
        let epoch = self.db.shuffle_mark(&ctx, &item.video_id).ok()?;
        let id = item.video_id.clone();
        Some(ShuffleLap { ctx, epoch, ids: vec![id.clone()], last: Some(id) })
    }

    pub(super) fn announce_heard(&self, lap: Option<ShuffleLap>) {
        if let Some(lap) = lap {
            self.announce_lap(&lap);
        }
    }

    /// The list's songs heard in this lap, for its page.
    pub fn shuffle_heard(&self, source_id: &str, items: &[SongItem]) -> Vec<String> {
        shuffle_context(source_id, items)
            .map(|ctx| self.db.shuffle_lap(&ctx).ids)
            .unwrap_or_default()
    }

    /// "Start over": the list's lap is forgotten here and on the user's other devices.
    pub fn restart_shuffle(&self, source_id: &str, items: &[SongItem]) {
        if let Some(ctx) = shuffle_context(source_id, items) {
            self.restart_lap(&ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: &str) -> SongItem {
        SongItem { video_id: id.into(), artists: artist.into(), ..Default::default() }
    }

    fn ids(items: &[SongItem]) -> Vec<&str> {
        items.iter().map(|i| i.video_id.as_str()).collect()
    }

    #[test]
    fn contexts_carry_the_names_the_other_devices_use() {
        let album = [SongItem { album_id: Some("MPREb_1".into()), ..Default::default() }];
        let ctx = |id: &str| shuffle_context(id, &album);
        assert_eq!(ctx("VLPLabc").as_deref(), Some("OL:PLabc"));
        assert_eq!(ctx("LM").as_deref(), Some("AP:liked"));
        assert_eq!(ctx("OLAK5uy_x").as_deref(), Some("AL:MPREb_1"));
        assert_eq!(ctx("LOCALPLAYLIST:7").as_deref(), Some("PL:LOCALPLAYLIST:7"));
        assert_eq!(ctx("RDAMVMx"), None);
        assert_eq!(ctx("VLRDCLAK5uy"), None);
        assert_eq!(ctx(ON_REPEAT_ID), None);
    }

    #[test]
    fn heard_songs_go_behind_and_the_primed_song_stays() {
        let mut q = QueueState {
            items: ["now", "primed", "x", "y", "z"].map(|i| song(i, "")).to_vec(),
            lookahead_loaded: Some(1),
            shuffle_orig: Some(Vec::new()),
            ..Default::default()
        };
        q.items[4].autoplay = true;
        tuck_heard(&mut q, &["z", "y", "primed", "x"].map(String::from));
        assert_eq!(ids(&q.items), ["y", "x", "now", "primed", "z"]);
        assert_eq!((q.current, q.lookahead_loaded), (2, Some(3)));
        // Turning shuffle off offers again what this queue never played.
        assert_eq!(q.played_here(), HashSet::from(["now".to_owned()]));
    }

    #[test]
    fn an_artist_is_kept_apart_from_itself() {
        let mut items: Vec<SongItem> = "AAAAABCDEF"
            .chars()
            .enumerate()
            .map(|(i, a)| song(&i.to_string(), &a.to_string()))
            .collect();
        space_artists(&mut items, &[]);
        assert!(items.windows(2).all(|w| w[0].artists != w[1].artists), "{:?}", ids(&items));
        let mut seen = ids(&items);
        seen.sort();
        assert_eq!(seen.len(), 10);
        seen.dedup();
        assert_eq!(seen.len(), 10);
    }

    #[test]
    fn what_played_before_counts_for_the_spacing() {
        let mut items = [song("1", "A"), song("2", "B"), song("3", "C")];
        space_artists(&mut items, &[song("0", "A")]);
        assert_ne!(items[0].artists, "A");
    }

    #[test]
    fn one_artist_is_left_as_random_as_it_came() {
        let mut items = [song("1", "A"), song("2", "A"), song("3", "A")];
        space_artists(&mut items, &[]);
        assert_eq!(ids(&items), ["1", "2", "3"]);
    }
}
