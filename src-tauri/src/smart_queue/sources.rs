//! Where songs come from: a song's radio, its related songs, the lists and searches for a style,
//! and the artists' own pages.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use aura_reco::request::artist::{artist_matches, Lock as ArtistLock};
use aura_reco::style_continuity::{contiguous_run, list_answers, FILL_RUN};
use aura_reco::types::{key, Song};
use aura_reco::{no_repeat_key, song_chain};
use futures_util::StreamExt;
use innertube::models::browse::ArtistPage;
use innertube::models::metadata::SongItem;
use innertube::InnerTube;
use rand::seq::SliceRandom;
use rand::Rng;

use super::{lock, FillCursor, QueueMemory, RadioCursor, SmartQueue};
use crate::lookup;
use crate::taste::song_of;

const FILL_LISTS: usize = 10;
const LANE_REQUESTS_PER_QUEUE: usize = 6;
const LANE_REQUESTS_PER_CALL: usize = 3;
const LANE_RELATED: usize = 2;
const LANE_SONGS_PER_ARTIST: usize = 6;
const LANE_TAKE: usize = 14;
const CATALOGUE_PAGES: usize = 2;
/// The seed singer's list is read on while fewer songs than this are new.
const ENOUGH_OF_THE_SINGER: usize = 40;
const YEARS_WAIT: Duration = Duration::from_millis(3_500);
const YEARS_PER_BATCH: usize = 24;
const YEARS_AT_ONCE: usize = 5;
const YEARS_KEPT: usize = 600;

/// YouTube did not answer, which is not the same as having nothing.
#[derive(Debug)]
pub(super) struct Failed;

pub(super) fn is_youtube(id: &str) -> bool {
    !id.is_empty() && !crate::local::off_youtube(id)
}

/// What may join a queue by itself: only what YouTube Music calls a song or a music video.
fn auto_queue(mut items: Vec<SongItem>) -> Vec<SongItem> {
    items.retain(|i| !i.is_episode && !i.not_music && is_youtube(&i.video_id));
    items
}

impl SmartQueue {
    /// The first page of a song's radio.
    pub(super) async fn radio(&self, seed: &str) -> Result<(Vec<SongItem>, RadioCursor), Failed> {
        let own = format!("RDAMVM{seed}");
        let mut wait = Duration::from_millis(400);
        for attempt in 0..3 {
            match self.it.next(self.client(), Some(seed), Some(&own)).await {
                Ok(page) if page.items.len() > 1 => {
                    let cursor = RadioCursor {
                        seed: seed.to_owned(),
                        playlist: own,
                        token: page.continuation,
                    };
                    return Ok((self.without(page.items, seed), cursor));
                }
                // A dead radio: the song itself says which mix it belongs to.
                Ok(_) => return self.mix_of(seed).await,
                Err(e) => {
                    tracing::debug!(error = %e, attempt, "a radio did not answer");
                    tokio::time::sleep(wait).await;
                    wait *= 2;
                }
            }
        }
        Err(Failed)
    }

    /// The first page of a radio that is a playlist.
    pub(super) async fn radio_of(
        &self,
        playlist: &str,
    ) -> Result<(Vec<SongItem>, RadioCursor), Failed> {
        let page = self.it.next(self.client(), None, Some(playlist)).await.map_err(|_| Failed)?;
        let cursor = RadioCursor {
            seed: String::new(),
            playlist: playlist.to_owned(),
            token: page.continuation,
        };
        Ok((auto_queue(page.items), cursor))
    }

    async fn mix_of(&self, seed: &str) -> Result<(Vec<SongItem>, RadioCursor), Failed> {
        let bare = self.it.next(self.client(), Some(seed), None).await.map_err(|_| Failed)?;
        let mut cursor =
            RadioCursor { seed: seed.to_owned(), playlist: String::new(), token: None };
        let Some(mix) = bare.automix_playlist_id else {
            return Ok((self.without(bare.items, seed), cursor));
        };
        let page = self.it.next(self.client(), Some(seed), Some(&mix)).await.map_err(|_| Failed)?;
        cursor.playlist = mix;
        cursor.token = page.continuation;
        Ok((self.without(page.items, seed), cursor))
    }

    fn without(&self, mut items: Vec<SongItem>, seed: &str) -> Vec<SongItem> {
        items.retain(|i| i.video_id != seed);
        auto_queue(items)
    }

    /// The page after the cursor, which moves on.
    pub(super) async fn radio_next(
        &self,
        cursor: &mut RadioCursor,
    ) -> Result<Vec<SongItem>, Failed> {
        let Some(token) = cursor.token.take() else { return Ok(Vec::new()) };
        let video = Some(cursor.seed.as_str()).filter(|s| !s.is_empty());
        let mut wait = Duration::from_millis(400);
        for _ in 0..3 {
            match self.it.next_page(self.client(), video, &cursor.playlist, &token).await {
                Ok(page) => {
                    cursor.token = page.continuation;
                    return Ok(self.without(page.items, &cursor.seed));
                }
                Err(_) => tokio::time::sleep(wait).await,
            }
            wait *= 2;
        }
        Err(Failed)
    }

    pub(super) async fn related_songs(&self, seed: &str) -> Result<Vec<SongItem>, Failed> {
        let songs = self.it.related_songs(self.client(), seed).await.map_err(|_| Failed)?;
        Ok(self.without(songs, seed))
    }

    /// A search in the listener's language, as the account when YouTube does not answer without it.
    async fn look_up<T, F>(&self, search: impl Fn(InnerTube) -> F) -> Result<T, innertube::Error>
    where
        F: Future<Output = Result<T, innertube::Error>>,
    {
        let locale = lookup::locale(&self.db);
        let account = self.it.as_account_in(locale.clone());
        lookup::ask(&self.it.anonymous_in(locale), account.as_ref(), search).await
    }

    pub(super) async fn search(
        &self,
        query: &str,
        token: Option<&str>,
    ) -> Option<innertube::SongPage> {
        let page = self
            .look_up(|it| async move { it.search_songs_page(self.client(), query, token).await })
            .await
            .ok()?;
        Some(innertube::SongPage { items: auto_queue(page.items), ..page })
    }

    /// YouTube's id for a song that is not from there: one of the listener's files, or an episode.
    pub(super) async fn youtube_id(&self, mem: &QueueMemory, item: &SongItem) -> Option<String> {
        if is_youtube(&item.video_id) && !item.is_episode {
            return Some(item.video_id.clone());
        }
        if let Some(known) = mem.state().twins.get(&item.video_id) {
            return known.clone();
        }
        let song = song_of(item);
        let query = format!("{} {}", song.title, song.primary().unwrap_or_default());
        let page = self.search(query.trim(), None).await?;
        let twin = if crate::local::is_local_song(&item.video_id) {
            let wanted = no_repeat_key::version_of(&song.title, song.primary());
            page.items
                .iter()
                .map(song_of)
                .find(|s| no_repeat_key::version_of(&s.title, s.primary()) == wanted)
        } else {
            page.items.first().map(song_of)
        };
        let twin = twin.map(|s| s.id);
        mem.state().twins.insert(item.video_id.clone(), twin.clone());
        twin
    }

    /// A page of songs for a search in words: from the lists that answer it first, then from the
    /// songs. `true` when the lists were read, whose word counts for the style.
    pub(super) async fn fill_page(
        &self,
        mem: &QueueMemory,
        query: &str,
        which: fn(&mut super::QueueState) -> &mut FillCursor,
    ) -> (Vec<SongItem>, bool) {
        let mut asked = true;
        let new_words = which(&mut mem.state()).lists_for.as_deref() != Some(query);
        if new_words {
            let found =
                self.look_up(|it| async move { it.search_lists(self.client(), query).await }).await;
            asked = found.is_ok();
            let found = found.unwrap_or_default();
            let mut lists: Vec<_> =
                found.iter().filter(|l| list_answers(&l.title, query, false)).collect();
            if lists.is_empty() {
                lists = found.iter().filter(|l| list_answers(&l.title, query, true)).collect();
            }
            let mut seen = HashSet::new();
            let mut ids: Vec<String> =
                lists.iter().map(|l| l.id.clone()).filter(|id| seen.insert(id.clone())).collect();
            ids.truncate(FILL_LISTS);
            ids.shuffle(&mut rand::thread_rng());
            let mut st = mem.state();
            let cursor = which(&mut st);
            cursor.lists_found = !ids.is_empty();
            cursor.lists_for = (asked || cursor.lists_found).then(|| query.to_owned());
            cursor.lists = ids.into();
            cursor.unread.clear();
            cursor.listed.clear();
        }
        loop {
            let Some(id) = which(&mut mem.state()).lists.pop_front() else { break };
            let Ok(page) = self.it.playlist(self.client(), &id, None).await else { continue };
            let songs = auto_queue(page.items);
            if !songs.is_empty() {
                return (Self::run_of(which(&mut mem.state()), songs), true);
            }
        }
        let (token, proven) = {
            let mut st = mem.state();
            let cursor = which(&mut st);
            if let Some(songs) = cursor.unread.pop_front() {
                return (Self::run_of(cursor, songs), true);
            }
            let same = cursor.search_for.as_deref() == Some(query);
            let token = cursor.search_token.clone().filter(|_| same);
            let proven = asked && !cursor.lists_found && token.is_none();
            (token, proven)
        };
        let Some(page) = self.search(query, token.as_deref()).await else {
            return (Vec::new(), proven);
        };
        let mut st = mem.state();
        let cursor = which(&mut st);
        cursor.search_for = Some(query.to_owned());
        cursor.search_token = page.continuation;
        (page.items, proven)
    }

    /// Some songs of a list in a row; the others wait for the next time.
    fn run_of(cursor: &mut FillCursor, songs: Vec<SongItem>) -> Vec<SongItem> {
        let run = contiguous_run(&songs, FILL_RUN, rand::thread_rng().gen::<u32>().into());
        let given: HashSet<&str> = run.iter().map(|s| s.video_id.as_str()).collect();
        let left: Vec<SongItem> =
            songs.iter().filter(|s| !given.contains(s.video_id.as_str())).cloned().collect();
        if !left.is_empty() {
            cursor.unread.push_back(left);
        }
        cursor.listed.extend(run.iter().map(|s| s.video_id.clone()));
        run
    }

    async fn artist_page(&self, id: &str) -> Option<Arc<ArtistPage>> {
        self.it.artist(self.client(), id).await.ok().map(Arc::new)
    }

    /// The seed singer's own page, read once per queue.
    pub(super) async fn seed_page(&self, mem: &QueueMemory, id: &str) -> Option<Arc<ArtistPage>> {
        if let Some((_, page)) = mem.state().seed_page.as_ref().filter(|(of, _)| of == id) {
            return Some(page.clone());
        }
        let page = self.artist_page(id).await?;
        mem.state().seed_page = Some((id.to_owned(), page.clone()));
        Some(page)
    }

    /// Songs by the seed's artists and by their neighbours, a few at a time.
    pub(super) async fn lane_page(
        &self,
        mem: &QueueMemory,
        seeds: &[(String, String)],
        playing: &Song,
        fits: impl Fn(&str) -> bool,
    ) -> Vec<SongItem> {
        if mem.state().lane_pool.is_empty() {
            let mut spent = 0;
            let mut related: Vec<(String, String)> = Vec::new();
            for (_, id) in seeds {
                let Some(page) = self.lane_artist(mem, id, &mut spent).await else { continue };
                let artists = page.sections.iter().flat_map(|s| &s.items);
                let artists = artists.filter(|i| i.kind == "artist");
                related.extend(artists.map(|a| (a.title.clone(), a.id.clone())));
            }
            let after = song_chain::learned_after(
                &self.db.reco("song_chain_memory"),
                Some(&playing.id),
                playing.primary(),
                crate::music_facts::now_ms(),
            );
            let blocked = crate::taste::dislikes(&self.db).artists;
            let is_seed = |id: &str| seeds.iter().any(|(_, s)| s == id);
            let mut near: Vec<String> = Vec::new();
            for (name, id) in after.artist_ids.iter().chain(&related) {
                if id.starts_with("UC")
                    && !is_seed(id)
                    && !blocked.contains(id)
                    && !near.contains(id)
                    && fits(name)
                {
                    near.push(id.clone());
                }
            }
            for id in near.iter().take(LANE_RELATED) {
                if self.lane_artist(mem, id, &mut spent).await.is_none() {
                    break;
                }
            }
        }
        let mut st = mem.state();
        let n = st.lane_pool.len().min(LANE_TAKE);
        st.lane_pool.drain(..n).collect()
    }

    async fn lane_artist(
        &self,
        mem: &QueueMemory,
        id: &str,
        spent: &mut usize,
    ) -> Option<Arc<ArtistPage>> {
        let read = {
            let mut st = mem.state();
            if st.lane_requests >= LANE_REQUESTS_PER_QUEUE
                || *spent >= LANE_REQUESTS_PER_CALL
                || !st.lane_read.insert(id.to_owned())
            {
                return None;
            }
            st.seed_page.as_ref().filter(|(of, _)| of == id).map(|(_, p)| p.clone())
        };
        let page = match read {
            Some(page) => page,
            None => {
                mem.state().lane_requests += 1;
                *spent += 1;
                self.artist_page(id).await?
            }
        };
        let songs = auto_queue(page.top_songs.clone());
        mem.state().lane_pool.extend(songs.into_iter().take(LANE_SONGS_PER_ARTIST));
        Some(page)
    }

    /// The singer's whole list of songs, most played first.
    pub(super) async fn songs_by(
        &self,
        page: &ArtistPage,
        by: impl Fn(&Song) -> bool,
        is_heard: impl Fn(&Song) -> bool,
    ) -> Vec<SongItem> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut take = |items: Vec<SongItem>, out: &mut Vec<SongItem>| {
            let own = auto_queue(items).into_iter().filter(|i| by(&song_of(i)));
            out.extend(own.filter(|i| seen.insert(i.video_id.clone())));
        };
        take(page.top_songs.clone(), &mut out);
        let Some(list) = &page.top_songs_id else { return out };
        let Ok(first) = self.it.playlist(self.client(), list, None).await else { return out };
        take(first.items, &mut out);
        let mut token = first.continuation;
        for _ in 0..CATALOGUE_PAGES {
            let fresh = out.iter().filter(|i| !is_heard(&song_of(i))).count();
            let Some(next) = token.take().filter(|_| fresh < ENOUGH_OF_THE_SINGER) else { break };
            let Ok(page) = self.it.playlist_continuation(self.client(), &next).await else { break };
            take(page.items, &mut out);
            token = page.continuation;
        }
        out
    }

    /// Everything by the one artist a request is for.
    pub(super) async fn catalogue(&self, artist: &ArtistLock) -> Result<Vec<SongItem>, Failed> {
        let admits = |s: &Song| {
            let credits: Vec<_> = s
                .artists
                .iter()
                .map(|a| aura_reco::request::song::Artist {
                    name: a.name.clone(),
                    id: a.id.clone(),
                })
                .collect();
            aura_reco::request::artist::admits(Some(artist), &credits)
        };
        if let Some(id) = artist.id.as_deref().filter(|id| id.starts_with("UC")) {
            if let Some(page) = self.artist_page(id).await {
                let songs = self.songs_by(&page, admits, |_| false).await;
                if !songs.is_empty() {
                    return Ok(songs);
                }
            }
        }
        self.search_two_pages(&artist.name, admits).await
    }

    /// Songs a singer of the listener's own files has on YouTube.
    pub(super) async fn songs_of_singer(&self, name: &str) -> Result<Vec<SongItem>, Failed> {
        self.search_two_pages(name, |s| s.artists.iter().any(|a| artist_matches(&a.name, name)))
            .await
    }

    async fn search_two_pages(
        &self,
        name: &str,
        by: impl Fn(&Song) -> bool,
    ) -> Result<Vec<SongItem>, Failed> {
        let first = self.search(name, None).await.ok_or(Failed)?;
        let mut songs = first.items;
        if let Some(token) = first.continuation {
            songs
                .extend(self.search(name, Some(&token)).await.map(|p| p.items).unwrap_or_default());
        }
        let mut seen = HashSet::new();
        songs.retain(|i| by(&song_of(i)) && seen.insert(i.video_id.clone()));
        Ok(songs)
    }

    /// Learn the years of these albums, as many as answer in time.
    pub(super) async fn learn_years(&self, albums: impl IntoIterator<Item = String>) {
        let mut seen = HashSet::new();
        let unknown: Vec<String> = {
            let known = lock(&self.years);
            let new = |id: &String| !known.contains_key(id) && seen.insert(id.clone());
            albums.into_iter().filter(new).take(YEARS_PER_BATCH).collect()
        };
        if unknown.is_empty() {
            return;
        }
        let mut answers = futures_util::stream::iter(unknown)
            .map(|id| async move {
                let page = self.it.album(self.client(), &id).await.ok()?;
                Some((id, page.subtitle.as_deref().and_then(year_in).unwrap_or(0)))
            })
            .buffer_unordered(YEARS_AT_ONCE);
        let _ = tokio::time::timeout(YEARS_WAIT, async {
            while let Some(answer) = answers.next().await {
                let mut years = lock(&self.years);
                if years.len() > YEARS_KEPT {
                    years.clear();
                }
                years.extend(answer);
            }
        })
        .await;
    }
}

/// The year in "Album • 2026".
fn year_in(subtitle: &str) -> Option<i32> {
    let mut parts = subtitle.split(|c: char| !c.is_ascii_digit()).filter(|p| p.len() == 4);
    parts.find_map(|p| p.parse().ok().filter(|y| (1900..2100).contains(y)))
}

/// The same name, however it is written.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    key(a) == key(b)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_year_of_an_album() {
        assert_eq!(super::year_in("Album • 1998"), Some(1998));
        assert_eq!(super::year_in("18 songs • 1 hour"), None);
    }
}
