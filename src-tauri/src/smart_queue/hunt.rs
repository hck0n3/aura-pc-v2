//! Where to look for the next songs, in what order, and how much to give in when there are few.
//! Port of `RadioContinuationEngine.kt`, the pages of `maybeLoadMoreQueuePages` and the first songs
//! of `playQueue`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aura_reco::artist_faith::Sources;
use aura_reco::collection_continuation as collection;
use aura_reco::exact_style::{holds_style, Site};
use aura_reco::genre_lane::{self, Genres};
use aura_reco::seed_song_faith::{secular_past, Chosen, Known, SeedSongFaith};
use aura_reco::style_continuity::MIN_MATCHES;
use aura_reco::types::{key, name_key, Song};
use aura_reco::{
    artist_spacing, context_pattern, context_profile, live_version, music_style, seed_artist_first,
    session_style,
};
use innertube::models::metadata::SongItem;
use rand::seq::SliceRandom;

use super::gate::{Pass, Rows, ENRICH_WAIT};
use super::rank::Shape;
use super::sources::{is_youtube, same_name};
use super::{lock, Found, Heard, QueueMemory, RadioCursor, SmartQueue, View, EMPTY_MEMORY};
use crate::{ai_music, music_facts, taste, taste::song_of};

const ENRICH_ARTISTS: usize = 20;
const PATTERN_ARTISTS: usize = 30;
const PATTERN_WAIT: Duration = Duration::from_secs(4);
const STUDY_ARTISTS: usize = 15;
const ENOUGH_TO_DROP: usize = 3;
const SEEDS: usize = 5;
const TAIL: usize = 24;
const SONGS_PER_SEED: usize = 12;
const SONGS_PER_SEED_STEERED: usize = 16;
const CATALOGUE_BATCH: usize = 25;
const CATALOGUE_TRIES: usize = 3;
const SEARCH_PAGES: usize = 4;
const AUTOPLAY_PAGES: usize = 4;
const PAGE_MIN_MATCHES: usize = 2;
/// YouTube did not answer: try again after these.
const RETRIES: [Duration; 2] = [Duration::from_millis(2_500), Duration::from_secs(5)];
const STUDY_WAIT: Duration = Duration::from_secs(3);
const ALBUMS_WAIT: Duration = Duration::from_secs(4);
/// The listener's own files whose twin on YouTube is looked for each time.
const TWINS: usize = 5;

type Landed = Option<Vec<SongItem>>;

/// One search for more songs.
struct Hunt {
    q: Arc<SmartQueue>,
    mem: Arc<QueueMemory>,
    view: View,
    heard: Heard,
    playing: Song,
    /// What is playing, on YouTube.
    current: Option<String>,
    /// 0: everything holds. 1: songs this list already brought may come back. 2: only the
    /// language, the family and the faith hold.
    relax: u8,
    failed: bool,
    answered: bool,
    style_left: bool,
    lock_spent: bool,
    catalogue: Option<Vec<SongItem>>,
    seed: Option<String>,
    pages: Vec<Vec<SongItem>>,
    cursor: Option<RadioCursor>,
    /// The mood whose songs are being judged now.
    mood: Option<String>,
    /// The mood these songs came from.
    title: Option<String>,
    /// Where the listener steered the queue to has nothing left: back to what it started from.
    let_go: bool,
    /// How often the queue had been made again when the batch began.
    rebuilds: u32,
    /// It was made again while this looked for songs of the other faith.
    rebuilt: bool,
}

impl SmartQueue {
    /// More songs for the end of the queue. One at a time: hold [`QueueMemory::turn`].
    pub async fn hunt(self: &Arc<Self>, mem: &Arc<QueueMemory>, view: View) -> Found {
        if view.items.get(view.at).is_none() {
            return Found::default();
        }
        let id = view.current().video_id.clone();
        let is_empty = |(of, at): &(String, Instant)| *of == id && at.elapsed() < EMPTY_MEMORY;
        if !view.parked && mem.state().empty_for.as_ref().is_some_and(is_empty) {
            return Found::default();
        }
        if let Some(songs) = self.next_page(mem, &view).await {
            return Found { songs, ..Found::default() };
        }
        let mut hunt = Hunt {
            q: self.clone(),
            mem: mem.clone(),
            heard: self.heard(&view.items).await,
            playing: song_of(view.current()),
            current: self.youtube_id(mem, view.current()).await,
            view,
            relax: 0,
            failed: false,
            answered: false,
            style_left: false,
            lock_spent: false,
            catalogue: None,
            seed: None,
            pages: Vec::new(),
            cursor: None,
            mood: None,
            title: None,
            let_go: false,
            rebuilds: mem.state().rebuilds,
            rebuilt: false,
        };
        hunt.study_collection().await;
        let songs = hunt.cascade().await;
        if mem.is_replaced() {
            return Found::default();
        }
        let mut st = mem.state();
        let Some(songs) = songs else {
            if !hunt.failed {
                st.empty_for = Some((id, Instant::now()));
            }
            return Found::default();
        };
        let left = hunt.style_left
            && self.mood().is_none()
            && !std::mem::replace(&mut st.told_style_left, true);
        Found { songs, left_the_style: left, title: hunt.title }
    }

    /// The radio this queue continues with, already read up to `token`.
    pub fn continue_radio(
        &self,
        mem: &QueueMemory,
        seed: &str,
        playlist: &str,
        token: Option<String>,
    ) {
        mem.state().radio =
            Some(RadioCursor { seed: seed.into(), playlist: playlist.into(), token });
    }

    /// The next page of the radio that is playing.
    async fn next_page(self: &Arc<Self>, mem: &Arc<QueueMemory>, view: &View) -> Landed {
        let (mut cursor, rebuilds) = {
            let st = mem.state();
            (st.radio.clone().filter(|r| r.token.is_some())?, st.rebuilds)
        };
        let page = self.radio_next(&mut cursor).await;
        // A page that did not answer is not asked for again: the cascade follows.
        if !mem.move_radio(rebuilds, cursor) {
            return None;
        }
        let page = page.ok()?;
        let playing = song_of(view.current());
        let heard = self.heard(&view.items).await;
        let cx = mem.context();
        let anchor = cx.anchor.clone().unwrap_or_else(|| playing.clone());
        let page = self.with_own(mem, &playing, page, &heard, !view.parked).await;
        self.know_genres(&anchor, &page, ENRICH_ARTISTS, (!view.parked).then_some(ENRICH_WAIT))
            .await;
        let disliked = taste::dislikes(&self.db);
        let hidden = self.hidden_artist_names();
        let mut page: Vec<SongItem> = page
            .into_iter()
            .filter(|i| {
                let s = song_of(i);
                let same = taste::same_song(&s.title, s.primary());
                !disliked.hides(&s, same.as_deref())
                    && !s.artists.iter().any(|a| {
                        disliked.hides_artist(&hidden, a.id.as_deref(), Some(a.name.as_str()))
                    })
            })
            .collect();
        let (in_lane, sunk) = self.lane_split(&page, &anchor);
        if sunk.is_empty() || in_lane.len() >= 2 {
            page = in_lane;
        }
        let played = self.played_in(mem);
        page.retain(|i| {
            !heard.has(&song_of(i))
                && !played.contains(&i.video_id)
                && !self.is_unavailable(&i.video_id)
        });
        if page.is_empty() {
            return None;
        }
        let pass = Pass {
            site: Site::Append,
            min_matches: PAGE_MIN_MATCHES,
            search: true,
            language_only: false,
            parked: view.parked,
            mood: None,
            heard: &heard,
            playing: &playing,
        };
        if let Some(styled) = self.styled(mem, page.clone(), pass).await {
            page = styled;
        }
        let page = self.in_order(mem, view, page, &heard, &Shape::default()).await;
        if mem.state().rebuilds != rebuilds {
            return None;
        }
        self.land(mem, page)
    }

    /// The songs behind the one the listener just chose, from its radio.
    pub async fn first_songs(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        chosen: &SongItem,
        radio: Vec<SongItem>,
    ) -> Vec<SongItem> {
        let seed = song_of(chosen);
        let heard = self.heard(std::slice::from_ref(chosen)).await;
        let radio = self.with_own(mem, &seed, radio, &heard, true).await;
        // The singer's page is what tells their style, so it is read next to the genres.
        self.start_study(mem);
        let mut study = mem.study.subscribe();
        let study = async {
            let studied = {
                let mut st = mem.state();
                st.study_awaited = st.studied;
                st.studied
            };
            if studied {
                let _ = tokio::time::timeout(ENRICH_WAIT, study.wait_for(|done| *done)).await;
            }
        };
        tokio::join!(self.know_genres(&seed, &radio, ENRICH_ARTISTS, Some(ENRICH_WAIT)), study);
        let (in_lane, sunk) = self.lane_split(&radio, &seed);
        let tail =
            if in_lane.len() >= 2 { in_lane } else { in_lane.into_iter().chain(sunk).collect() };
        let pass = Pass {
            site: Site::Start,
            min_matches: MIN_MATCHES,
            search: false,
            language_only: false,
            parked: false,
            mood: None,
            heard: &heard,
            playing: &seed,
        };
        let tail = self.styled(mem, tail.clone(), pass).await.unwrap_or(tail);

        let live = |s: &Song| live_version::is_live(&s.title, s.album_title.as_deref());
        let mode = if live(&seed) { live_version::Mode::Live } else { live_version::Mode::Studio };
        let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
        let fresh: Vec<SongItem> = tail
            .into_iter()
            .filter(|i| {
                let s = song_of(i);
                !heard.has(&s)
                    && !self.is_unavailable(&s.id)
                    && keys.insert(heard.key(&s))
                    && ids.insert(s.id)
            })
            .collect();
        let fresh = live_version::keep(Some(mode), fresh, |i| live(&song_of(i)));
        let primary = |i: &SongItem| song_of(i).primary().map(str::to_owned);
        let capped = artist_spacing::cap_per_artist(fresh, primary, &HashSet::new());
        let kept = self.without_ai(&seed, capped).await;
        self.serve(mem, &kept.iter().map(song_of).collect::<Vec<_>>());
        kept
    }

    /// Songs made with AI go, unless nothing else is left.
    pub async fn without_ai(&self, chosen: &Song, items: Vec<SongItem>) -> Vec<SongItem> {
        let songs: Vec<Song> = items.iter().map(song_of).collect();
        let chosen = std::slice::from_ref(chosen);
        let wait = ai_music::START_WAIT;
        let ai = ai_music::made_with_ai(&self.db, &self.it, &self.clients, chosen, &songs, wait);
        let ai = ai.await;
        if ai.len() >= items.len() {
            return items;
        }
        items.into_iter().filter(|i| !ai.contains(&i.video_id)).collect()
    }

    /// Choosing one song also asks for its singer: more of theirs, to go right after it.
    pub async fn singers_songs(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        queue: &[SongItem],
    ) -> Vec<SongItem> {
        let cx = mem.context();
        let Some(anchor) = cx.anchor.filter(|_| cx.pool.is_empty() && mem.context_id.is_none())
        else {
            return Vec::new();
        };
        let Some(singer) = anchor.artists.first().cloned() else { return Vec::new() };
        let Some(id) = singer.id.clone().filter(|id| id.starts_with("UC")) else {
            return Vec::new();
        };
        self.start_study(mem);
        let heard = self.heard(queue).await;
        let Some(page) = self.seed_page(mem, &id).await else { return Vec::new() };
        let theirs = |s: &Song| s.artists.iter().any(|a| a.id.as_deref() == Some(id.as_str()));
        let songs = self.songs_by(&page, theirs, |s| heard.has(s)).await;
        let mut done = mem.study.subscribe();
        let _ = tokio::time::timeout(STUDY_WAIT, done.wait_for(|d| *d)).await;
        let disliked = taste::dislikes(&self.db);
        let moved_on = mem.is_replaced() || self.steered(mem);
        if songs.is_empty() || moved_on || disliked.artists.contains(&id) {
            return Vec::new();
        }

        let faith = self.facts().faith;
        let evidence = faith.evidence(Some(&singer.name));
        let past = secular_past(page.description.as_deref());
        let albums = if evidence.vote() == Some(true) && !past {
            Vec::new()
        } else {
            let asked = music_facts::albums_of(&singer.name);
            tokio::time::timeout(ALBUMS_WAIT, asked).await.unwrap_or_default()
        };
        let (locked, era, queue_faith) = {
            let st = mem.state();
            (st.session.locked_styles.clone(), st.session.locked_era, st.session.seed_faith)
        };
        let rule = SeedSongFaith::new(
            &Chosen { title: &anchor.title, album: anchor.album_title.as_deref() },
            &Known {
                corrected: None,
                queue: queue_faith,
                voted: evidence.vote(),
                hint_only: evidence.only_hints(),
                secular_past: past,
            },
            &albums,
        );
        let guest = |name: &str| {
            let theirs = faith.evidence(Some(name));
            theirs.vote().filter(|v| *v || !theirs.only_hints())
        };
        let styles = match music_style::from_text(&anchor.text()) {
            Some(style) => [style.to_owned()].into(),
            None => locked.into_iter().filter(|s| !music_style::is_learned(s)).collect(),
        };
        let live = |s: &Song| live_version::is_live(&s.title, s.album_title.as_deref());
        let backing =
            |s: &Song| seed_artist_first::is_backing_track(&s.title, s.album_title.as_deref());
        let years = lock(&self.years).clone();
        let year_of =
            |s: &Song| s.album_id.as_ref().and_then(|a| years.get(a)).copied().filter(|y| *y != 0);
        let mut rows = Rows::default();
        let songs: Vec<Song> = songs.iter().map(|i| rows.add(i)).collect();
        let picked = seed_artist_first::pick(
            songs,
            &styles,
            |s| seed_artist_first::style_named(&s.title, s.album_title.as_deref(), &styles),
            |s| {
                let of_era = match (era, year_of(s)) {
                    (Some(era), Some(year)) => era.contains(year),
                    _ => true,
                };
                live(s) == live(&anchor) && of_era
            },
            |s| {
                let same = taste::same_song(&s.title, s.primary());
                let guests: Vec<Option<bool>> = s
                    .artists
                    .iter()
                    .filter(|a| a.id != singer.id && a.name != singer.name)
                    .map(|a| guest(&a.name))
                    .collect();
                self.is_unavailable(&s.id)
                    || heard.has(s)
                    || disliked.hides(s, same.as_deref())
                    || !rule.fits(&s.title, s.album_title.as_deref(), &guests)
                    || (!backing(&anchor) && backing(s))
            },
        );
        let mut keys = HashSet::new();
        let picked: Vec<Song> = picked.into_iter().filter(|s| keys.insert(heard.key(s))).collect();
        self.serve(mem, &picked);
        let mut st = mem.state();
        st.added.extend(picked.iter().map(|s| s.id.clone()));
        st.in_place.extend(picked.iter().map(|s| s.id.clone()));
        drop(st);
        rows.items(picked)
    }

    /// The genres of the anchor's singers and of these songs', as far as they come in time.
    async fn know_genres(
        &self,
        anchor: &Song,
        items: &[SongItem],
        max: usize,
        wait: Option<Duration>,
    ) {
        let anchors = anchor.artist_names();
        let mut seen = HashSet::new();
        let names: Vec<String> = anchors
            .iter()
            .cloned()
            .chain(items.iter().flat_map(|i| song_of(i).artist_names()))
            .filter(|n| !n.trim().is_empty() && seen.insert(key(n)))
            .take(max)
            .collect();
        if names.is_empty() {
            return;
        }
        let db = self.db.clone();
        let asking = tokio::spawn(async move {
            music_facts::enrich_genres(&db, &anchors).await;
            music_facts::enrich_genres(&db, &names).await;
        });
        if let Some(wait) = wait {
            let _ = tokio::time::timeout(wait, asking).await;
        }
    }

    /// The songs in the anchor's lane, and the others.
    fn lane_split(&self, items: &[SongItem], anchor: &Song) -> (Vec<SongItem>, Vec<SongItem>) {
        let faith: Sources = self.facts().faith;
        let singers: Vec<String> =
            items.iter().filter_map(|i| song_of(i).primary().map(str::to_owned)).collect();
        let genres = faith.lane_genres(&singers, anchor.primary());
        let lane = genre_lane::anchor_of(
            &genres,
            anchor.primary(),
            Some(&anchor.title),
            anchor.album_title.as_deref(),
        );
        if lane.lane.is_none() {
            return (items.to_vec(), Vec::new());
        }
        items.iter().cloned().partition(|i| {
            let s = song_of(i);
            genre_lane::keeps(&lane, &genres, s.primary(), Some(&s.title), s.album_title.as_deref())
        })
    }

    /// These go to the end of the queue, unless another queue has taken its place.
    pub(super) fn land(&self, mem: &QueueMemory, items: Vec<SongItem>) -> Landed {
        if items.is_empty() || mem.is_replaced() {
            return None;
        }
        let songs: Vec<Song> = items.iter().map(song_of).collect();
        self.serve(mem, &songs);
        mem.state().added.extend(songs.into_iter().map(|s| s.id));
        Some(items)
    }
}

impl Hunt {
    fn in_collection(&self) -> bool {
        self.mem.collection()
            && collection::is_collection(self.mem.context().anchor.is_some(), self.mem.pool().len())
    }

    fn stale(&self) -> bool {
        self.mem.is_replaced()
    }

    /// The last sources have nothing to say about a queue held to one artist.
    fn may_search(&self) -> bool {
        self.mem.wanted.artist.is_none() && (self.let_go || !self.steered()) && !self.stale()
    }

    fn steered(&self) -> bool {
        self.q.steered(&self.mem)
    }

    /// The next batch is about what the queue started from.
    fn as_it_started(&mut self) {
        self.mood = None;
        self.mem.state().off_context = false;
    }

    async fn study_collection(&mut self) {
        if !self.mem.collection() {
            return;
        }
        let cx = self.mem.context();
        let built = context_profile::build(&cx.pool, &music_facts::genres(&self.q.db));
        *lock(&self.mem.profile) = built.map(Arc::new);
        let primary: Vec<String> =
            cx.pool.iter().filter_map(|s| s.primary().map(str::to_owned)).collect();
        let mut names = context_pattern::study_artists(&primary, STUDY_ARTISTS);
        let everyone = cx.pool.iter().flat_map(Song::artist_names);
        names.extend(everyone);
        let mut seen = HashSet::new();
        names.retain(|n| !n.trim().is_empty() && seen.insert(key(n)));
        let db = self.q.db.clone();
        tokio::spawn(async move { music_facts::enrich_genres(&db, &names).await });
        self.find_twins(&cx.pool).await;
    }

    /// Some of the listener's own files, one per singer first, looked for on YouTube.
    async fn find_twins(&mut self, pool: &[Song]) {
        let items = self.mem.pool();
        let (known, open): (Vec<&SongItem>, Vec<&SongItem>) = {
            let st = self.mem.state();
            items
                .iter()
                .filter(|i| crate::local::is_local_song(&i.video_id))
                .partition(|i| st.twins.contains_key(&i.video_id))
        };
        let used = self.mem.state().seeds_used.clone();
        let unspent = known.iter().filter_map(|i| self.seed_of(&i.video_id));
        let unspent = unspent.filter(|id| !used.contains(id)).count();
        if open.is_empty() || unspent >= TWINS {
            return;
        }
        let singer_of: HashMap<&str, Option<String>> =
            pool.iter().map(|s| (s.id.as_str(), name_key(s.primary()))).collect();
        let mut open = open;
        open.shuffle(&mut rand::thread_rng());
        let mut singers = HashSet::new();
        let is_new =
            |i: &&SongItem| singers.insert(singer_of.get(i.video_id.as_str()).cloned().flatten());
        let (mut first, rest): (Vec<&SongItem>, Vec<&SongItem>) =
            open.into_iter().partition(is_new);
        first.extend(rest);
        let asked = first.into_iter().take(TWINS - unspent);
        futures_util::future::join_all(asked.map(|i| self.q.youtube_id(&self.mem, i))).await;
    }

    /// The id on YouTube of a song of the queue, as far as it is known.
    fn seed_of(&self, id: &str) -> Option<String> {
        if is_youtube(id) {
            return Some(id.to_owned());
        }
        self.mem.state().twins.get(id).cloned().flatten()
    }

    fn fallback_seed(&self) -> Option<String> {
        let cx = self.mem.context();
        let seeds: Vec<String> = cx.pool.iter().filter_map(|s| self.seed_of(&s.id)).collect();
        let only_files = cx.pool.iter().any(|s| crate::local::is_local_song(&s.id));
        if cx.anchor.is_none() && seeds.len() <= 1 && only_files {
            return seeds.into_iter().next();
        }
        let current = if self.in_collection() { self.current.clone() } else { self.drift_proof() };
        collection::fallback_seed(
            current.as_deref(),
            &seeds,
            &self.mem.state().seeds_used,
            cx.anchor.is_some(),
            &mut rand::thread_rng(),
        )
    }

    fn drift_proof(&self) -> Option<String> {
        let anchor = self.anchor_id();
        let st = self.mem.state();
        let used: Vec<String> = anchor.into_iter().chain(st.seeds_used.iter().cloned()).collect();
        session_style::drift_proof_seed(self.current.as_deref(), &st.session.kept_seeds, &used)
    }

    fn anchor_id(&self) -> Option<String> {
        self.mem.context().anchor.map(|a| a.id).filter(|id| is_youtube(id))
    }

    fn use_seed(&self, seed: &str) {
        let used = &mut self.mem.state().seeds_used;
        used.retain(|s| s != seed);
        used.push(seed.to_owned());
    }

    fn keep_radio(&self, cursor: Option<RadioCursor>) {
        self.mem.state().radio = cursor;
    }

    async fn cascade(&mut self) -> Landed {
        let mut last_tried = false;
        if self.mem.state().fallback_landed {
            last_tried = true;
            let landed = self.last_sources().await;
            if landed.is_some() {
                return landed;
            }
            self.relax = 0;
        }
        let mut landed = self.sources().await;
        for wait in RETRIES {
            let worth = (self.failed || !self.answered) && !self.view.reserve;
            if landed.is_some() || self.lock_spent || !worth || self.stale() {
                break;
            }
            tokio::time::sleep(wait).await;
            landed = self.sources().await;
        }
        if landed.is_some() || self.lock_spent || self.stale() {
            return landed;
        }
        if self.view.reserve {
            return if last_tried { None } else { self.last_sources().await };
        }
        self.relax = 1;
        landed = self.sources().await;
        if landed.is_none() && !self.lock_spent && !last_tried {
            landed = self.last_sources().await;
        }
        if landed.is_some() || self.lock_spent {
            return landed;
        }
        landed = self.own_file_singer(true).await;
        let holds = {
            let st = self.mem.state();
            !st.style_hold_spent && holds_style(&st.session.held_styles(), st.added.len())
        };
        if landed.is_none() && holds {
            landed = self.search_more().await;
            if landed.is_none() {
                landed = self.search_more().await;
            }
            self.mem.state().style_hold_spent = landed.is_none();
        }
        if landed.is_none() {
            self.relax = 2;
            landed = self.sources().await;
        }
        if landed.is_none() && !self.lock_spent {
            landed = self.autoplay(2).await;
        }
        if landed.is_none() && !self.lock_spent && self.may_follow_the_last() {
            self.seed = self.current.clone();
            self.pages.clear();
            self.cursor = None;
            landed = self.autoplay(1).await;
            if landed.is_some() {
                self.keep_radio(None);
            }
        }
        if landed.is_none() && !self.lock_spent && self.steered() && !self.stale() {
            landed = self.let_go_of_the_steer().await;
        }
        landed
    }

    async fn let_go_of_the_steer(&mut self) -> Landed {
        let chip = self.mem.state().session.chip.take().is_some();
        self.let_go = true;
        self.relax = 0;
        let mut landed = None;
        if chip {
            self.mem.state().chip = None;
            landed = self.radios().await;
        }
        if landed.is_none() {
            landed = self.last_sources().await;
        }
        if landed.is_none() {
            landed = self.autoplay(2).await;
        }
        landed
    }

    async fn last_sources(&mut self) -> Landed {
        match self.search_more().await {
            None => self.autoplay(1).await,
            landed => landed,
        }
    }

    async fn sources(&mut self) -> Landed {
        if self.stale() {
            return None;
        }
        let mut landed = if self.rebuilt { self.search_more().await } else { None };
        if landed.is_none() {
            landed = self.mood_songs().await;
        }
        if landed.is_none() {
            landed = self.artist_catalogue().await;
        }
        if landed.is_none() && !self.lock_spent {
            landed = self.radios().await;
        }
        landed
    }

    async fn radios(&mut self) -> Landed {
        let mut landed = self.context_radio().await;
        if landed.is_none() {
            landed = self.song_radio().await;
        }
        if landed.is_none() {
            landed = self.related().await;
        }
        landed
    }

    /// The songs of the mood the listener has open on the Home page.
    async fn mood_songs(&mut self) -> Landed {
        let mood = self.q.mood()?;
        self.mem.state().off_context = true;
        let Ok(songs) = self.q.songs_of_mood(&mood).await else {
            self.failed = true;
            return None;
        };
        self.mood = Some(mood.title.clone());
        let landed = self.append(songs, HashMap::new(), false, true).await;
        self.mood = None;
        if landed.is_some() {
            self.keep_radio(None);
            self.title = Some(mood.title).filter(|t| !t.is_empty());
        }
        landed
    }

    /// The song playing was chosen by the listener or kept to its end, so its radio is fair game.
    fn may_follow_the_last(&self) -> bool {
        let Some(current) = self.current.as_ref().filter(|c| Some(*c) != self.seed.as_ref()) else {
            return false;
        };
        let kept = self.mem.state().session.kept_seeds.contains(current);
        self.may_search() && !self.in_collection() && (kept || !self.mem.is_smart(current))
    }

    /// Only the one artist the request asked for.
    async fn artist_catalogue(&mut self) -> Landed {
        let mem = self.mem.clone();
        let artist = mem.wanted.artist.as_ref().filter(|_| !self.steered())?;
        self.as_it_started();
        if self.catalogue.is_none() {
            match self.q.catalogue(artist).await {
                Ok(songs) => self.catalogue = Some(songs),
                Err(_) => self.failed = true,
            }
        }
        let songs = self.catalogue.clone()?;
        let landed = self.in_batches(songs, true).await;
        self.lock_spent = landed.is_none();
        landed
    }

    async fn in_batches(&mut self, songs: Vec<SongItem>, search: bool) -> Landed {
        let playing = self.playing.id.clone();
        let fresh: Vec<SongItem> = songs
            .into_iter()
            .filter(|i| i.video_id != playing && !self.heard.has(&song_of(i)))
            .collect();
        for batch in fresh.chunks(CATALOGUE_BATCH).take(CATALOGUE_TRIES) {
            let landed = self.append(batch.to_vec(), HashMap::new(), false, search).await;
            if landed.is_some() {
                self.keep_radio(None);
                return landed;
            }
        }
        None
    }

    /// For the listener's own files: the singer they are all by, from the computer and from YouTube.
    async fn own_file_singer(&mut self, any: bool) -> Landed {
        let cx = self.mem.context();
        if (cx.pool.is_empty() && cx.anchor.is_some_and(|a| is_youtube(&a.id)))
            || self.mem.wanted.artist.is_some()
            || self.steered()
            || self.stale()
        {
            return None;
        }
        let songs = if cx.pool.is_empty() { vec![self.playing.clone()] } else { cx.pool };
        let singer = singer_of_files(&self.playing.id, &songs, any)?;
        let own = crate::local::artist_page(&self.q.db, &singer).items;
        let landed = self.in_batches(own, false).await;
        if landed.is_some() {
            return landed;
        }
        match self.q.songs_of_singer(&singer).await {
            Ok(songs) => self.in_batches(songs, false).await,
            Err(_) => {
                self.failed = true;
                None
            }
        }
    }

    /// For a list: the radios of several of its songs, in the proportions of the list.
    async fn context_radio(&mut self) -> Landed {
        let landed = self.own_file_singer(false).await;
        if landed.is_some() {
            return landed;
        }
        let pool = self.mem.context().pool;
        if pool.len() <= 1 {
            return None;
        }
        self.as_it_started();
        let taste = self.q.taste().await;
        let profile = lock(&self.mem.profile).clone();
        let steered = profile.as_ref().is_some_and(|p| p.active());
        let ids: HashSet<&str> = pool.iter().map(|s| s.id.as_str()).collect();
        let from = self.view.at.saturating_sub(TAIL);
        let mut order: Vec<Song> = self.view.items[from..=self.view.at]
            .iter()
            .rev()
            .filter(|i| ids.contains(i.video_id.as_str()))
            .map(song_of)
            .collect();
        let tail: HashSet<String> = order.iter().map(|s| s.id.clone()).collect();
        order.extend(pool.iter().rev().filter(|s| !tail.contains(&s.id)).cloned());

        let best_first = |songs: &mut Vec<&Song>| {
            songs.sort_by(|a, b| taste.score(b).total_cmp(&taste.score(a)));
        };
        let mut singers = HashSet::new();
        let mut per_artist: Vec<&Song> = order
            .iter()
            .filter(|s| self.seed_of(&s.id).is_some())
            .filter(|s| s.primary().is_some_and(|p| singers.insert(p.to_lowercase())))
            .collect();
        best_first(&mut per_artist);
        let mut clusters: Vec<(String, Vec<&Song>)> = Vec::new();
        if steered {
            let genres: Genres = music_facts::genres(&self.q.db);
            for s in pool.iter().filter(|s| self.seed_of(&s.id).is_some()) {
                let album = s.album_title.as_deref();
                let lane = genre_lane::lane_of_track(&genres, s.primary(), Some(&s.title), album);
                let Some(lane) = lane else { continue };
                match clusters.iter_mut().find(|(l, _)| *l == lane) {
                    Some((_, songs)) => songs.push(s),
                    None => clusters.push((lane, vec![s])),
                }
            }
            clusters.iter_mut().for_each(|(_, songs)| best_first(songs));
        }

        let used = self.mem.state().seeds_used.clone();
        let mut lane_of_seed: HashMap<String, String> = HashMap::new();
        let mut seeds: Vec<String> = Vec::new();
        let mut chosen_singers = HashSet::new();
        let shares = profile.as_ref().map(|p| p.genre_share.clone()).unwrap_or_default();
        let lanes = if clusters.is_empty() {
            Vec::new()
        } else {
            context_pattern::seed_lanes(&shares, SEEDS)
        };
        for lane in lanes {
            let Some((_, songs)) = clusters.iter().find(|(l, _)| *l == lane) else { continue };
            let open: Vec<(&Song, String)> = songs
                .iter()
                .filter_map(|s| Some((*s, self.seed_of(&s.id)?)))
                .filter(|(_, id)| !seeds.contains(id))
                .collect();
            let unused = preferring(open, |(_, id)| !used.contains(id));
            let new = preferring(unused, |(s, _)| {
                name_key(s.primary()).is_none_or(|a| !chosen_singers.contains(&a))
            });
            let Some((song, id)) = new[..new.len().min(3)].choose(&mut rand::thread_rng()).cloned()
            else {
                continue;
            };
            seeds.push(id.clone());
            lane_of_seed.insert(id, lane);
            chosen_singers.extend(name_key(song.primary()));
        }
        let patterned = !seeds.is_empty();
        let ids_of = |songs: Vec<&Song>| -> Vec<String> {
            songs.into_iter().filter_map(|s| self.seed_of(&s.id)).collect()
        };
        let per_artist = ids_of(per_artist);
        let all = ids_of(order.iter().collect());
        if !patterned {
            let mut bigger: Vec<&(String, Vec<&Song>)> = clusters.iter().collect();
            bigger.sort_by_key(|(_, songs)| std::cmp::Reverse(songs.len()));
            let mut reps: Vec<&Song> = bigger
                .iter()
                .filter_map(|(_, s)| s[..s.len().min(2)].choose(&mut rand::thread_rng()).copied())
                .collect();
            reps.shuffle(&mut rand::thread_rng());
            let current = self.current.clone().filter(|c| ids.contains(c.as_str()));
            let candidates: Vec<String> =
                current.into_iter().chain(ids_of(reps)).chain(per_artist).chain(all).collect();
            seeds = collection::rotate_seeds(&candidates, &used, SEEDS);
        } else if seeds.len() < 2 {
            let more = per_artist.into_iter().chain(all).find(|id| !seeds.contains(id));
            seeds.extend(more);
        }
        seeds.iter().for_each(|s| self.use_seed(s));
        if seeds.len() < 2 {
            return None;
        }

        let cap = if steered { SONGS_PER_SEED_STEERED } else { SONGS_PER_SEED };
        let asked = futures_util::future::join_all(seeds.iter().map(|s| self.q.radio(s))).await;
        let mut pages: Vec<Vec<SongItem>> = Vec::new();
        for page in asked {
            let mut songs = page.map(|(songs, _)| songs).unwrap_or_else(|_| {
                self.failed = true;
                Vec::new()
            });
            songs.retain(|i| i.video_id != self.playing.id);
            songs.truncate(cap);
            pages.push(songs);
        }
        let inherited = if patterned {
            let lanes: Vec<Option<String>> =
                seeds.iter().map(|s| lane_of_seed.get(s).cloned()).collect();
            let ids: Vec<Vec<String>> =
                pages.iter().map(|p| p.iter().map(|i| i.video_id.clone()).collect()).collect();
            context_pattern::inherited_lanes(&lanes, &ids)
        } else {
            HashMap::new()
        };
        let landed = self.append(one_of_each(pages), inherited, true, true).await;
        if landed.is_some() {
            self.keep_radio(None);
        }
        landed
    }

    async fn song_radio(&mut self) -> Landed {
        self.as_it_started();
        let mut seeds: Vec<String> = self.anchor_id().into_iter().collect();
        seeds.extend(self.fallback_seed().filter(|s| !seeds.contains(s)));
        for seed in seeds {
            if self.stale() {
                return None;
            }
            let Ok((songs, cursor)) = self.q.radio(&seed).await else {
                self.failed = true;
                return None;
            };
            let kept = self.mem.state().session.kept_seeds.contains(&seed);
            if self.in_collection() || kept {
                self.use_seed(&seed);
            }
            let landed = self.append(songs, HashMap::new(), true, true).await;
            if landed.is_some() {
                self.keep_radio(Some(cursor).filter(|_| !self.in_collection()));
                return landed;
            }
        }
        None
    }

    async fn related(&mut self) -> Landed {
        self.as_it_started();
        let seed = self.fallback_seed()?;
        let Ok(songs) = self.q.related_songs(&seed).await else {
            self.failed = true;
            return None;
        };
        let landed = self.append(songs, HashMap::new(), true, true).await?;
        if self.in_collection() {
            self.use_seed(&seed);
            self.keep_radio(None);
        } else {
            let radio = self.q.radio(&seed).await;
            self.keep_radio(radio.ok().map(|(_, cursor)| cursor));
        }
        Some(landed)
    }

    /// Lists and songs that answer to the queue's style, in words.
    async fn search_more(&mut self) -> Landed {
        if !self.may_search() {
            return None;
        }
        let query =
            self.mem.state().session.continuation_query(Some(self.playing.title.as_str()))?;
        self.as_it_started();
        let settled = self.mem.state().continuation_level == Some(1);
        let levels: &[u8] = match (&self.mem.context_id, settled) {
            (None, _) => &[0],
            (_, true) => &[1],
            _ => &[0, 1],
        };
        for _ in 0..SEARCH_PAGES {
            if self.stale() {
                return None;
            }
            let (page, _) = self.q.fill_page(&self.mem, &query, |st| &mut st.continuation).await;
            if page.is_empty() {
                continue;
            }
            for level in levels {
                self.relax = *level;
                let landed = self.append(page.clone(), HashMap::new(), false, true).await;
                if landed.is_some() {
                    self.keep_radio(None);
                    let mut st = self.mem.state();
                    st.fallback_landed = true;
                    st.continuation_level = Some(*level);
                    return landed;
                }
            }
        }
        None
    }

    /// YouTube's own next songs, a few pages deep.
    async fn autoplay(&mut self, level: u8) -> Landed {
        if !self.may_search() {
            return None;
        }
        if self.seed.is_none() {
            self.seed = self.drift_proof().or_else(|| self.fallback_seed());
        }
        let seed = self.seed.clone()?;
        self.relax = level;
        self.as_it_started();
        for n in 0..AUTOPLAY_PAGES {
            if self.stale() {
                return None;
            }
            if self.pages.len() <= n {
                let page = match &mut self.cursor {
                    None => self.q.radio(&seed).await.map(|(songs, cursor)| {
                        self.cursor = Some(cursor);
                        songs
                    }),
                    Some(cursor) if cursor.token.is_some() => self.q.radio_next(cursor).await,
                    Some(_) => break,
                };
                let Ok(page) = page else {
                    self.failed = true;
                    return None;
                };
                self.pages.push(page);
            }
            self.use_seed(&seed);
            let page = self.pages[n].clone();
            if page.is_empty() {
                continue;
            }
            let landed = self.append(page, HashMap::new(), true, true).await;
            if landed.is_some() {
                self.keep_radio(self.cursor.clone());
                self.mem.state().fallback_landed = true;
                return landed;
            }
        }
        None
    }

    /// Put what a source gave through every rule. `None`: nothing is left of it.
    async fn append(
        &mut self,
        items: Vec<SongItem>,
        inherited: HashMap<String, String>,
        weave: bool,
        search: bool,
    ) -> Landed {
        let (q, mem) = (self.q.clone(), self.mem.clone());
        let on_context = !mem.state().off_context;
        self.rebuilds = mem.state().rebuilds;
        let parked = self.view.parked;
        let mut items = items;
        if weave {
            items = q.with_own(&mem, &self.playing, items, &self.heard, !parked).await;
        }
        items.retain(|i| i.video_id != self.playing.id && !q.is_unavailable(&i.video_id));
        if items.is_empty() {
            return None;
        }
        self.answered = true;
        if self.relax < 1 || self.view.reserve {
            let played = q.played_in(&mem);
            items.retain(|i| !played.contains(&i.video_id));
        }
        if items.is_empty() {
            return None;
        }

        let cx = mem.context();
        let pattern = mem.profile().filter(|p| !p.genre_share.is_empty());
        let anchor = cx.anchor.clone().unwrap_or_else(|| self.playing.clone());
        let anchored = on_context && cx.anchor.is_some();
        if pattern.is_some() || anchored {
            let (max, wait) = match pattern {
                Some(_) => (PATTERN_ARTISTS, PATTERN_WAIT),
                None => (ENRICH_ARTISTS, ENRICH_WAIT),
            };
            q.know_genres(&anchor, &items, max, (!parked).then_some(wait)).await;
        }
        let mut sunk: HashSet<String> = HashSet::new();
        if let Some(profile) = &pattern {
            let genres = music_facts::genres(&q.db);
            let (inside, outside) = items.into_iter().partition(|i| {
                let s = song_of(i);
                if s.by_any_of(&profile.artist_set) {
                    return true;
                }
                let album = s.album_title.as_deref();
                let lane = genre_lane::lane_of_track(&genres, s.primary(), Some(&s.title), album);
                lane.is_none_or(|lane| {
                    profile.genre_share.get(&lane).is_some_and(|share| *share > 0.0)
                        || (lane == genre_lane::CHRISTIAN
                            && !genre_lane::is_keyword_christian(Some(&s.title), None, album))
                })
            });
            items = drop_or_sink(inside, outside, ENOUGH_TO_DROP, &mut sunk);
        } else if anchored {
            let (inside, outside) = q.lane_split(&items, &anchor);
            items = drop_or_sink(inside, outside, 2, &mut sunk);
        }
        if on_context && self.in_collection() {
            items = self.fit_the_collection(items, &mut sunk);
        }

        let pass = Pass {
            site: Site::Append,
            min_matches: MIN_MATCHES,
            search,
            language_only: self.relax >= 2,
            parked,
            mood: self.mood.as_deref(),
            heard: &self.heard,
            playing: &self.playing,
        };
        if let Some(styled) = q.styled(&mem, items.clone(), pass).await {
            if styled.is_empty() {
                return None;
            }
            items = styled;
        }
        let off_style = if self.relax >= 2 { self.off_style(&items) } else { HashSet::new() };
        let shape = Shape { sunk, follow_pattern: pattern.is_some(), inherited };
        let items = q.in_order(&mem, &self.view, items, &self.heard, &shape).await;
        if mem.state().rebuilds != self.rebuilds {
            self.failed = true;
            self.rebuilt = true;
            return None;
        }
        let landed = q.land(&mem, items);
        self.style_left |= landed.iter().flatten().any(|i| off_style.contains(&i.video_id));
        landed
    }

    /// Those that are not of the style the queue is about.
    fn off_style(&self, items: &[SongItem]) -> HashSet<String> {
        let cx = self.mem.context();
        if self.steered() {
            return HashSet::new();
        }
        let held = self.mem.state().session.held_styles();
        let styles = cx.requested.as_ref().map_or(held, |t| t.styles.clone());
        if styles.is_empty() {
            return HashSet::new();
        }
        let (facts, own) = (self.q.facts(), cx.own_artists());
        let songs = items.iter().map(song_of);
        songs
            .filter(|s| {
                !s.by_any_of(&own)
                    && facts.style_or_learned(s).is_none_or(|style| !styles.contains(&style))
            })
            .map(|s| s.id)
            .collect()
    }

    /// A list keeps its own language and its own styles.
    fn fit_the_collection(
        &self,
        items: Vec<SongItem>,
        sunk: &mut HashSet<String>,
    ) -> Vec<SongItem> {
        let cx = self.mem.context();
        let facts = self.q.facts();
        let genres = music_facts::genres(&self.q.db);
        let titles: Vec<String> = cx.pool.iter().map(Song::text).collect();
        let language = collection::dominant_language(&titles);
        let style_of = |s: &Song| {
            let album = s.album_title.as_deref();
            genre_lane::style_of_track(&genres, s.primary(), Some(&s.title), album)
        };
        let named = cx
            .title
            .as_deref()
            .and_then(|t| genre_lane::style_of_track(&Genres::new(), None, Some(t), None));
        let styles: Vec<Option<String>> = cx.pool.iter().map(style_of).collect();
        let exact: HashSet<String> =
            cx.pool.iter().filter_map(|s| facts.style_or_learned(s)).collect();
        let allowed = collection::allowed_styles(&styles, named.as_deref())
            .filter(|a| !collection::label_hides_style(Some(a), named.as_deref(), Some(&exact)))
            .filter(|_| self.mem.state().session.said_style.is_none());
        let own = cx.own_artists();
        let (fits, misfits) = items.into_iter().partition(|i| {
            let s = song_of(i);
            s.by_any_of(&own)
                || (!collection::off_language(language, &s.text())
                    && !collection::off_style(allowed.as_ref(), style_of(&s).as_deref()))
        });
        drop_or_sink(fits, misfits, ENOUGH_TO_DROP, sunk)
    }
}

/// The misfits go, or to the end when little else is left.
fn drop_or_sink(
    mut fits: Vec<SongItem>,
    misfits: Vec<SongItem>,
    enough: usize,
    sunk: &mut HashSet<String>,
) -> Vec<SongItem> {
    if fits.len() < enough {
        sunk.extend(misfits.iter().map(|i| i.video_id.clone()));
        fits.extend(misfits);
    }
    fits
}

/// Those that pass, or all when none does.
fn preferring<T: Clone>(items: Vec<T>, wanted: impl Fn(&T) -> bool) -> Vec<T> {
    let some: Vec<T> = items.iter().filter(|i| wanted(i)).cloned().collect();
    if some.is_empty() {
        items
    } else {
        some
    }
}

/// The first of each page, then the second of each, without repeats.
fn one_of_each(pages: Vec<Vec<SongItem>>) -> Vec<SongItem> {
    let longest = pages.iter().map(Vec::len).max().unwrap_or(0);
    let mut seen = HashSet::new();
    (0..longest)
        .flat_map(|i| pages.iter().filter_map(move |p| p.get(i)))
        .filter(|i| seen.insert(i.video_id.clone()))
        .cloned()
        .collect()
}

/// The singer every song is by, when some are the listener's own files. `any`: the last one's.
fn singer_of_files(playing: &str, songs: &[Song], any: bool) -> Option<String> {
    let names = |s: &Song| -> Vec<String> {
        let mut names = s.artist_names();
        names.retain(|n| {
            !n.trim().is_empty() && !matches!(key(n).as_str(), "unknown artist" | "<unknown>")
        });
        names
    };
    let own: Vec<&Song> = songs.iter().filter(|s| crate::local::is_local_song(&s.id)).collect();
    let last = songs.iter().rev().find(|s| s.id == playing).or(own.last().copied())?;
    if own.is_empty() {
        return None;
    }
    let mut named = names(last).into_iter().chain(own.iter().rev().flat_map(|s| names(s)));
    if any {
        return named.next();
    }
    named.find(|n| songs.iter().all(|s| names(s).iter().any(|o| same_name(o, n))))
}
