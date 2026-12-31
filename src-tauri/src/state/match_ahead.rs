//! The next few songs of the endless queue, put in the order in which each goes well with the one
//! before, for the DJ transition that joins them. They are the songs the queue already chose: the
//! rules are in `aura_reco::match_order`.

use std::sync::Arc;

use aura_reco::match_order::GROUP;
use innertube::SongItem;

use super::endless::{is_music, MEASURED_SECS, MEASURING};
use super::{dj::saved_dj, parse_duration_ms, AppState, QueueState, RepeatMode};
use crate::smart_queue::{tempo, QueueMemory};

/// Where the next few songs are and what they are now: the one that comes next, which stays, and
/// the ones behind it.
#[derive(Debug, PartialEq)]
struct Ahead {
    first: usize,
    ids: Vec<String>,
}

impl AppState {
    /// While `playing` sounds: hear the ends of the songs that follow, once ever each, and put
    /// them in order, once each.
    pub(super) async fn match_ahead(self: &Arc<Self>, playing: &str) {
        let Some((memory, ahead, songs)) = self.songs_to_match(playing).await else { return };
        for song in &songs {
            if !self.smart.wants_key(&song.video_id) {
                continue;
            }
            if !self.hear_ends(song).await {
                return; // no connection: the next song tries again
            }
            // It takes a while. What was heard stays known.
            match self.songs_to_match(playing).await {
                Some((_, now, _)) if now == ahead => {}
                _ => return,
            }
        }
        if ahead.ids[1..].iter().filter(|id| !self.smart.wants_key(id)).count() < 2 {
            return; // nothing to compare: the next song tries again
        }
        let smart = self.smart.clone();
        let around = {
            let q = self.queue.lock().await;
            let from = ahead.first.saturating_sub(1);
            q.items.iter().skip(from).take(songs.len() + 3).cloned().collect::<Vec<_>>()
        };
        let before = 1 + usize::from(ahead.first > 0);
        let count = songs.len() - 1;
        let order = tokio::task::spawn_blocking(move || smart.match_order(&around, before, count));
        let Ok(order) = order.await else { return };
        {
            let mut q = self.queue.lock().await;
            if memory.is_replaced() || to_match(&q, playing, &memory).as_ref() != Some(&ahead) {
                return;
            }
            memory.matched(&ahead.ids[1..]);
            put_in_order(&mut q.items, ahead.first + 1, &order);
        }
        if order.iter().enumerate().any(|(place, song)| place != *song) {
            tracing::info!(songs = order.len(), "the next songs were matched to each other");
            self.emit_queue().await;
            self.persist_queue().await;
        }
    }

    async fn songs_to_match(
        &self,
        playing: &str,
    ) -> Option<(Arc<QueueMemory>, Ahead, Vec<SongItem>)> {
        // Saving data, songs are neither mixed nor heard ahead.
        let mixes = saved_dj(&self.db) && !crate::saver::is_on(&self.db);
        if !self.autoplay_enabled() || !mixes {
            return None;
        }
        let q = self.queue.lock().await;
        let memory = self.smart_memory(&q);
        let ahead = to_match(&q, playing, &memory)?;
        let songs = q.items[ahead.first..ahead.first + ahead.ids.len()].to_vec();
        Some((memory, ahead, songs))
    }

    /// `false`: nothing can be reached now.
    async fn hear_ends(&self, song: &SongItem) -> bool {
        let id = &song.video_id;
        let secs = parse_duration_ms(song.duration.as_deref()) / 1000;
        if secs > 0 && !MEASURED_SECS.contains(&(secs as f64)) {
            return true;
        }
        let stream = match self.resolve(id, song.is_upload, secs, song.own).await {
            Ok(stream) => stream,
            Err(e) => return !e.affects_every_track(),
        };
        let _one_at_a_time = MEASURING.lock().await;
        let measured = tokio::task::spawn_blocking(move || {
            tempo::measure(&stream.stream_url, &stream.headers)
        });
        match measured.await {
            Ok(Ok(ends)) => {
                self.smart.heard_ahead(id, ends);
                tracing::debug!(video_id = %id, ?ends, "heard ahead");
            }
            Ok(Err(e)) => tracing::debug!(error = %e, "a song could not be heard ahead"),
            Err(_) => {}
        }
        true
    }
}

/// The next song and up to [`GROUP`] behind it that Aura chose and nobody has put in order yet.
fn to_match(q: &QueueState, playing: &str, memory: &QueueMemory) -> Option<Ahead> {
    let is_playing = q.items.get(q.current).is_some_and(|i| i.video_id == playing);
    if !is_playing || q.shuffle_orig.is_some() || q.repeat == RepeatMode::One {
        return None;
    }
    let first = q.current + 1;
    let next = q.items.get(first).filter(|i| is_music(i))?;
    let free = |i: &&SongItem| {
        let id = &i.video_id;
        !i.queued && !i.queued_end && is_music(i) && memory.can_match(id)
    };
    let group = q.items[first + 1..].iter().take_while(free).take(GROUP);
    let ids: Vec<String> = std::iter::once(next).chain(group).map(|i| i.video_id.clone()).collect();
    (ids.len() > 2).then_some(Ahead { first, ids })
}

/// `order`: the old places of the songs from `at` on.
fn put_in_order(items: &mut [SongItem], at: usize, order: &[usize]) {
    let old = items[at..at + order.len()].to_vec();
    for (place, song) in order.iter().enumerate() {
        items[at + place] = old[*song].clone();
    }
}

#[cfg(test)]
mod tests {
    use innertube::{Clients, InnerTube, Session};

    use super::*;
    use crate::smart_queue::{Origin, SmartQueue};

    fn queue(ids: &str) -> QueueState {
        let song = |id: char| SongItem { video_id: id.into(), ..Default::default() };
        QueueState { items: ids.chars().map(song).collect(), ..Default::default() }
    }

    fn memory(smart: &str) -> Arc<QueueMemory> {
        let db = Arc::new(crate::db::Db::open(std::path::Path::new(":memory:")).unwrap());
        let it = InnerTube::new(Session::default(), None).unwrap();
        let events = tokio::sync::mpsc::unbounded_channel().0;
        let memory = SmartQueue::new(db, it, Clients::bundled(), events).begin(Origin::default());
        memory.were_smart(smart.chars().map(String::from));
        memory
    }

    fn ids(ahead: Option<Ahead>) -> String {
        ahead.map(|a| a.ids.concat()).unwrap_or_default()
    }

    #[tokio::test]
    async fn only_the_next_songs_aura_chose_are_put_in_order_and_once() {
        let mut q = queue("abcdefghi");
        let aura = memory("bcdefghi");
        assert_eq!(ids(to_match(&q, "a", &aura)), "bcdef");
        assert_eq!(ids(to_match(&q, "b", &aura)), "", "another song plays by now");
        aura.matched(&["c", "d", "e", "f"].map(String::from));
        q.current = 1;
        assert_eq!(ids(to_match(&q, "b", &aura)), "", "they are done, and those behind wait");
        q.current = 4;
        assert_eq!(ids(to_match(&q, "e", &aura)), "fghi");
        q.items[7].queued = true;
        assert_eq!(ids(to_match(&q, "e", &aura)), "", "the listener's own stay where they are");
        let mut q = queue("abcdefghi");
        assert_eq!(ids(to_match(&q, "a", &memory("bcdfghi"))), "bcd");
        q.repeat = RepeatMode::One;
        assert_eq!(ids(to_match(&q, "a", &memory("bcdefghi"))), "");
        q.repeat = RepeatMode::Off;
        q.shuffle_orig = Some(q.items.clone());
        assert_eq!(ids(to_match(&q, "a", &memory("bcdefghi"))), "");
    }

    #[test]
    fn the_same_songs_stay_in_the_queue() {
        let mut q = queue("abcdefg");
        put_in_order(&mut q.items, 2, &[2, 0, 3, 1]);
        let now: String = q.items.iter().map(|i| i.video_id.as_str()).collect();
        assert_eq!(now, "abecfdg");
    }
}
