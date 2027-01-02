//! The search behind a request: which lists, radios, albums and searches are read, in which order,
//! until there are enough songs that answer it. `searchFallbackPlaylist` in Aura for Android.

use std::collections::HashSet;

use aura_reco::affinity_engine::AVOID;
use aura_reco::ai_music::asked_for;
use aura_reco::artist_style_memory::key as artist_key;
use aura_reco::genre_lane::{self, Genres};
use aura_reco::music_style;
use aura_reco::request::artist::{confirm, same_name, solo_id_match, solo_primary_match, Lock};
use aura_reco::request::era;
use aura_reco::request::intent::{self, Era, Intent};
use aura_reco::request::query::{self, Parsed};
use aura_reco::request::song::Song;
use aura_reco::request::style_gate::{judge_with_fallback, Check, Knowledge, MIN_RESULT};
use aura_reco::request::{live, matching, moods, named, ranking, region, titles};
use aura_reco::style_continuity::said_styles;
use aura_reco::text::{fold, has_word, Edge};
use rand::seq::SliceRandom;
use tokio::time::{timeout, Duration, Instant};

use super::produce::Ctx;
use super::youtube::{List, YouTube};
use super::{ai_music, years};
use crate::music_facts;

pub const POOL: usize = 60;
/// After this long no new step starts, unless nothing was found yet.
pub const STEPS: Duration = Duration::from_secs(11);
/// How long the check of each song waits for what iTunes says of the artists.
pub const GATE_WAIT: Duration = Duration::from_millis(2_500);
const AI_STEPS_WAIT: Duration = Duration::from_secs(3);
const AI_WAIT: Duration = Duration::from_secs(1);
const YEARS_WAIT: Duration = Duration::from_secs(6);
const LISTS_READ: usize = 6;
const LISTS_USED: usize = 2;
const SIMILAR_ARTISTS: usize = 4;
const SONGS_PER_SIMILAR: usize = 5;
const MAX_QUERY: usize = 80;

#[derive(Debug)]
pub struct Outcome {
    pub songs: Vec<Song>,
    /// The first is the very song asked for.
    pub pinned: bool,
    /// And nothing else was asked for.
    pub named: bool,
    /// The request named an artist.
    pub artist_locked: bool,
    pub lock: Option<Lock>,
}

/// The songs found so far, once each.
pub struct Pool {
    pub songs: Vec<Song>,
    seen: HashSet<String>,
    max: usize,
}

impl Pool {
    pub fn new(max: usize) -> Self {
        Self { songs: Vec::new(), seen: HashSet::new(), max }
    }

    pub fn add(&mut self, songs: Vec<Song>) {
        for song in songs {
            if self.songs.len() < self.max && self.seen.insert(song.id.clone()) {
                self.songs.push(song);
            }
        }
    }
}

/// What the check of each song needs to know, after asking iTunes about the artists it does not know.
pub async fn gate_knowledge(ctx: &Ctx<'_>, songs: &[Song], wait: Duration) -> Knowledge {
    let mut seen = HashSet::new();
    let names = songs.iter().filter_map(|s| s.primary()).filter(|n| !n.trim().is_empty());
    let names: Vec<String> =
        names.filter(|n| seen.insert(n.trim().to_lowercase())).map(String::from).collect();
    let db = ctx.youtube.db.clone();
    if !names.is_empty() {
        let asking = db.clone();
        let asking = tokio::spawn(async move { music_facts::enrich_genres(&asking, &names).await });
        let _ = timeout(wait, asking).await;
    }
    Knowledge {
        genres: music_facts::genres(&db),
        memory: music_facts::artist_styles(&db),
        ..Knowledge::default()
    }
}

fn words_are_qualifiers(words: &[String]) -> bool {
    let known = |w: &String| region::is_region_word(w) || music_style::is_sub_style_word(w);
    !words.is_empty() && words.iter().all(known)
}

struct Search<'a> {
    ctx: &'a Ctx<'a>,
    youtube: &'a YouTube,
    intent: &'a Intent,
    /// The request without what `intent` already says.
    prompt: &'a str,
    parsed: Parsed,
    query: String,
    target: usize,
    deadline: Instant,
    pool: Vec<Song>,
    seen: HashSet<String>,
    seen_titles: HashSet<String>,
    solo: Option<String>,
    solo_id: Option<String>,
    pinned: Option<Song>,
    /// `pinned` is the request itself, its title and its singer: no word of it is a style or a mood.
    named: bool,
    /// Words that narrow a style: a place, a sub-style.
    qualifiers: Vec<String>,
    ai_wanted: bool,
    ai_left_out: Vec<Song>,
    ai_wait_left: Duration,
    christian: bool,
    genres: Genres,
    /// By an artist of whose faith nothing is known yet.
    faith_pending: HashSet<String>,
    /// From a list whose title answers the request.
    list_faith: HashSet<String>,
    style_verified: HashSet<String>,
    list_songs: Vec<Song>,
    unconfirmed: HashSet<String>,
}

/// `asked` is the whole request; `intent` may have been changed by the caller.
pub async fn search(
    ctx: &Ctx<'_>,
    asked: &str,
    solo: Option<&str>,
    target: usize,
    intent: &Intent,
) -> Outcome {
    let prompt = intent.clean_prompt.as_str();
    let parsed = query::build(prompt);
    let whole: String = prompt.trim().chars().take(MAX_QUERY).collect();
    let only_like = parsed.query.trim().is_empty() && intent.like_artist.is_some();
    let query = match parsed.query.trim() {
        "" if only_like => String::new(),
        "" => whole.clone(),
        _ => parsed.query.clone(),
    };
    if query.is_empty() && !only_like {
        return Outcome {
            songs: Vec::new(),
            pinned: false,
            named: false,
            artist_locked: false,
            lock: None,
        };
    }
    let mut s = Search {
        ctx,
        youtube: ctx.youtube,
        intent,
        prompt,
        query,
        target,
        deadline: Instant::now() + STEPS,
        pool: Vec::new(),
        seen: HashSet::new(),
        seen_titles: HashSet::new(),
        solo: solo.map(String::from),
        solo_id: None,
        pinned: None,
        named: false,
        qualifiers: Vec::new(),
        ai_wanted: asked_for(asked) || asked_for(prompt),
        ai_left_out: Vec::new(),
        ai_wait_left: AI_STEPS_WAIT,
        christian: !intent.secular
            && (moods::requires_christian_content(prompt) || intent.christian),
        genres: music_facts::genres(&ctx.youtube.db),
        faith_pending: HashSet::new(),
        list_faith: HashSet::new(),
        style_verified: HashSet::new(),
        list_songs: Vec::new(),
        unconfirmed: HashSet::new(),
        parsed,
    };
    let candidates = s.find_named(asked).await;
    if !s.named {
        s.find_solo_id().await;
    }
    s.run(solo, &whole, only_like, candidates).await
}

impl Search<'_> {
    fn in_budget(&self) -> bool {
        Instant::now() < self.deadline
    }

    fn room(&self) -> bool {
        self.pool.len() < POOL
    }

    fn nothing_found(&self) -> bool {
        self.pool.is_empty() && self.ai_left_out.is_empty()
    }

    async fn find_solo_id(&mut self) {
        if let (Some(name), None) = (&self.solo, &self.solo_id) {
            self.solo_id = self.youtube.artist_named(name).await.and_then(|a| a.id);
        }
    }

    async fn absorb(&mut self, songs: Vec<Song>) {
        let before = self.pool.len();
        for song in songs {
            if !self.room() {
                break;
            }
            let title = titles::dedup_key(&song.title, song.primary());
            if self.seen.insert(song.id.clone())
                && self.seen_titles.insert(title)
                && solo_primary_match(&song.names(), self.solo.as_deref())
                && solo_id_match(&song.artists, self.solo.as_deref(), self.solo_id.as_deref())
            {
                self.pool.push(song);
            }
        }
        if !self.ai_wanted && self.solo.is_none() && self.pool.len() > before {
            ai_music::learn(self.youtube, &self.pool[before..], Duration::ZERO).await;
        }
    }

    /// Leaves out what is known by now to be made with AI.
    async fn drop_ai(&mut self, wait: Duration) {
        if self.ai_wanted || self.solo.is_some() || self.pool.is_empty() {
            return;
        }
        let pinned = self.pinned.as_ref().map(|p| p.id.clone());
        let spare = |s: &Song| Some(&s.id) == pinned.as_ref();
        let human = ai_music::without(self.youtube, self.pool.clone(), wait, spare).await;
        if human.len() == self.pool.len() {
            return;
        }
        let kept: HashSet<&str> = human.iter().map(|s| s.id.as_str()).collect();
        let out = self.pool.iter().filter(|s| !kept.contains(s.id.as_str())).cloned();
        self.ai_left_out.extend(out.collect::<Vec<_>>());
        self.pool = human;
    }

    async fn drop_ai_between_steps(&mut self) {
        let from = Instant::now();
        self.drop_ai(self.ai_wait_left.min(self.deadline.saturating_duration_since(from))).await;
        self.ai_wait_left = self.ai_wait_left.saturating_sub(from.elapsed());
    }

    /// AI music is better than nothing at all.
    fn only_ai_was_found(&mut self) {
        if self.pool.is_empty() && self.pinned.is_none() {
            self.pool.append(&mut self.ai_left_out);
        }
    }

    /// For a request of Christian music: the songs that are, and the ones that may be.
    fn christian_only(&mut self, songs: Vec<Song>) -> Vec<Song> {
        if !self.christian {
            return songs;
        }
        let mut out = Vec::new();
        for song in songs {
            let sings = |name: &str| {
                moods::looks_christian_artist(name) || sings_christian(&self.genres, name)
            };
            let sure = moods::looks_christian(&song.title) || song.names().into_iter().any(sings);
            if !sure {
                if song.names().into_iter().all(|n| artist_key(Some(n)).is_none()) {
                    continue;
                }
                self.faith_pending.insert(song.id.clone());
            }
            out.push(song);
        }
        out
    }

    async fn absorb_faithful(&mut self, songs: Vec<Song>) {
        let songs = self.christian_only(songs);
        self.absorb(songs).await;
    }

    async fn absorb_list(&mut self, songs: Vec<Song>) {
        let before = self.pool.len();
        self.absorb_faithful(songs).await;
        if self.christian {
            self.list_faith.extend(self.pool[before..].iter().map(|s| s.id.clone()));
        }
    }

    async fn absorb_verified(&mut self, songs: Vec<Song>) {
        let before = self.pool.len();
        self.absorb_list(songs).await;
        self.style_verified.extend(self.pool[before..].iter().map(|s| s.id.clone()));
    }

    fn names_excluded(&self, title: &str) -> bool {
        music_style::styles_in(title).iter().any(|s| self.intent.excluded_styles.contains(s))
            || intent::mentions_excluded(self.intent, title)
    }

    /// Lists whose title says the style asked for and every one of `words`. `moment`: said in the
    /// request's own words instead ("para correr").
    async fn style_lists(&mut self, words: &[String], force: bool, moment: &[String]) {
        let mut groups: Vec<Vec<String>> = words.iter().map(|w| region::group(w)).collect();
        if !moment.is_empty() {
            groups.push(moment.to_vec());
        }
        let styles: Vec<String> = self.intent.styles.iter().take(2).cloned().collect();
        for style in styles {
            if !self.room() || (!force && !self.in_budget()) {
                break;
            }
            let text = if moment.is_empty() {
                intent::style_query(self.intent, &style, words)
            } else {
                Some(self.query.clone()).filter(|q| !q.trim().is_empty())
            };
            let Some(text) = text else { continue };
            let found = self.youtube.playlists(&text, LISTS_READ).await;
            let christian = self.intent.christian;
            let mut lists: Vec<List> = found
                .into_iter()
                .filter(|l| {
                    intent::playlist_matches(&l.title, &style, christian, &groups)
                        && !self.names_excluded(&l.title)
                })
                .collect();
            let only = |l: &List| music_style::names_only(&l.title, &self.intent.styles);
            if lists.iter().any(only) {
                lists.retain(only);
            }
            // "Rock de los 90" is no answer to "rock en español de los 90", though it says the style.
            let in_language = |l: &List| {
                self.intent.language.is_none_or(|lang| intent::names_language(&l.title, lang))
            };
            let sure_of_language = lists.iter().any(in_language);
            if sure_of_language {
                lists.retain(in_language);
            }
            let mut seen = HashSet::new();
            lists.retain(|l| seen.insert(l.id.clone()));
            if let Some(year) = self.intent.year.map(|y| y.to_string()) {
                lists.sort_by_key(|l| !l.title.contains(&year));
            }
            let mut leftovers = Vec::new();
            for list in lists.into_iter().take(LISTS_USED + 1) {
                if !self.room() || (!self.nothing_found() && !self.in_budget()) {
                    break;
                }
                let Some(mut songs) = self.youtube.playlist(&list.id).await else { continue };
                if !sure_of_language {
                    self.absorb_faithful(songs).await;
                    continue;
                }
                self.list_songs.extend(songs.iter().cloned());
                songs.shuffle(&mut rand::thread_rng());
                if self.christian && songs.len() > POOL / (LISTS_USED + 1) {
                    leftovers.extend(songs.split_off(POOL / (LISTS_USED + 1)));
                }
                self.absorb_verified(songs).await;
                if !self.room() {
                    self.drop_ai_between_steps().await;
                }
            }
            if !leftovers.is_empty() {
                self.drop_ai_between_steps().await;
            }
            self.absorb_verified(leftovers).await;
        }
    }

    /// Pins the song the request names with its singer. What YouTube completes the names to is looked at
    /// too: it knows the official one by heart, also misspelt or misheard, and answers when a search
    /// does not. Returns the search made, when it is of the request's own words.
    async fn find_named(&mut self, asked: &str) -> Option<Vec<Song>> {
        let lookups = named::lookups(asked);
        let names = lookups.first()?;
        let refines = !self.intent.excluded_terms.is_empty()
            || !self.intent.excluded_styles.is_empty()
            || self.intent.like_artist.is_some();
        let residual = query::residual_beyond_category(asked);
        if !refines && !query::has_substance(&residual) {
            return None;
        }
        let words: String = asked.trim().chars().take(MAX_QUERY).collect();
        let found = self.youtube.songs(&words).await;
        let mut song = named::find(asked, &found, true).map(|at| found[at].clone());
        let by: Vec<Option<&str>> = found.iter().map(|s| s.primary()).collect();
        if song.is_none() && confirm(names, &by).is_none() {
            let completed = lookups.iter().map(|words| self.youtube.completed(words));
            let mut all = futures_util::future::join_all(completed).await.concat();
            all.extend(found.iter().cloned());
            let at = named::find(asked, &all, true).or_else(|| named::find(asked, &all, false));
            song = at.map(|at| all[at].clone());
        }
        if let Some(song) = song {
            self.named = true;
            self.solo = None;
            self.pin(song).await;
        }
        (words == self.specific()).then_some(found)
    }

    /// What is searched for to find the song or the artist in the request.
    fn specific(&self) -> String {
        if self.parsed.prefer_playlists {
            self.prompt.trim().chars().take(MAX_QUERY).collect()
        } else {
            self.query.clone()
        }
    }

    /// First and always, with what YouTube plays after it behind.
    async fn pin(&mut self, song: Song) {
        self.seen.insert(song.id.clone());
        self.seen_titles.insert(titles::dedup_key(&song.title, song.primary()));
        let radio = self.youtube.radio(&song.id).await;
        self.pinned = Some(song);
        self.absorb_faithful(radio).await;
    }

    /// The artist a name alone leads to.
    async fn probe(&self, name: &str) -> Option<String> {
        let songs = self.youtube.songs(name).await;
        let artists: Vec<Option<&str>> = songs.iter().map(|s| s.primary()).collect();
        if let Some(sure) = confirm(name, &artists) {
            return Some(sure);
        }
        let artist = artists.into_iter().flatten().find(|a| same_name(a, name))?;
        self.youtube.artist_named(name).await.map(|_| artist.to_string())
    }

    /// What the words beyond the style and the mood are: an artist, a song, a place or a theme.
    /// Returns whether it is an artist, whether it is a theme, and the search already made.
    async fn read_the_rest(
        &mut self,
        solo: Option<&str>,
        residual: &str,
        searched: Option<Vec<Song>>,
    ) -> (bool, bool, Option<Vec<Song>>) {
        let prefer_lists = self.parsed.prefer_playlists;
        let own_words = live::without_live_words(self.prompt);
        let artist_residual = query::residual_beyond_category(&own_words);
        let specific = self.specific();
        let candidates = match searched {
            Some(songs) => songs,
            None => self.youtube.songs(&specific).await,
        };
        let cache = (specific == self.query).then(|| candidates.clone());
        let artist_name = query::name_residual(&artist_residual);
        let confirmed = {
            let by: Vec<Option<&str>> = candidates.iter().map(|s| s.primary()).collect();
            confirm(&artist_residual, &by)
                .or_else(|| {
                    (artist_name != artist_residual).then(|| confirm(&artist_name, &by)).flatten()
                })
                .or_else(|| confirm(&query::without_lead_in(self.prompt), &by))
                .or_else(|| confirm(&query::without_lead_in(&own_words), &by))
                .or_else(|| {
                    let named =
                        |s: &&str| same_name(s, &artist_residual) || same_name(s, &artist_name);
                    solo.filter(named).map(String::from)
                })
        };
        let words = query::residual_words(residual);
        let artist_words = query::residual_words(&artist_residual);
        let long_enough = |s: &str| s.encode_utf16().count() >= 4;
        let mut artist = confirmed;
        if artist.is_none()
            && (1..=4).contains(&artist_words.len())
            && long_enough(&artist_residual)
            && self.in_budget()
            && !words_are_qualifiers(&artist_words)
        {
            artist = self.probe(&artist_residual).await;
            if artist.is_none()
                && artist_name != artist_residual
                && long_enough(&artist_name)
                && self.in_budget()
            {
                artist = self.probe(&artist_name).await;
            }
        }
        let no_style = self.intent.styles.is_empty();
        let mut theme = false;
        if words_are_qualifiers(&words) {
            self.qualifiers = words;
            theme = !prefer_lists && no_style;
        } else if let Some(artist) = artist {
            self.solo.get_or_insert(artist);
            self.find_solo_id().await;
            self.absorb_faithful(candidates).await;
            return (true, false, cache);
        } else if prefer_lists && words.len() == 1 {
            match titles::exact_title_match(residual, &candidates) {
                Some(at) => self.pinned = Some(candidates[at].clone()),
                None => self.qualifiers = words,
            }
        } else {
            let best = titles::best_specific_match(residual, &candidates).map(|at| &candidates[at]);
            let by_solo = |s: &&Song| solo_primary_match(&s.names(), self.solo.as_deref());
            self.pinned = best.filter(by_solo).cloned();
            if self.pinned.is_none() && (prefer_lists || (no_style && !words.is_empty())) {
                theme = !prefer_lists;
                self.qualifiers = words;
            }
        }
        if let Some(song) = self.pinned.clone() {
            self.pin(song).await;
        }
        (false, theme, cache)
    }

    /// "Parecido a X": songs of the artists YouTube calls similar, then X's radio.
    async fn like(&mut self, artist: &str) {
        let songs = self.youtube.songs(artist).await;
        let by = |s: &Song| s.names().into_iter().any(|n| same_name(n, artist));
        let Some(seed) = songs.iter().find(|s| by(s)) else { return };
        let radio = self.youtube.radio(&seed.id).await;
        let own = seed.artists.iter().find(|a| same_name(&a.name, artist));
        let id = own.and_then(|a| a.id.clone()).filter(|id| id.starts_with("UC"));
        let mut similar = Vec::new();
        if let Some(id) = id.filter(|_| self.in_budget()) {
            if let Some(page) = self.youtube.artist_page(&id).await {
                similar = page.similar;
                similar.retain(|a| {
                    a.id.as_ref().is_some_and(|id| id.starts_with("UC"))
                        && !same_name(&a.name, artist)
                });
                similar.truncate(SIMILAR_ARTISTS);
            }
        }
        let mut by_similar = Vec::new();
        for id in similar.iter().filter_map(|a| a.id.as_ref()) {
            if !self.in_budget() {
                break;
            }
            if let Some(page) = self.youtube.artist_page(id).await {
                by_similar.extend(page.songs.into_iter().take(SONGS_PER_SIMILAR));
            }
        }
        let (own, others): (Vec<Song>, Vec<Song>) = radio.into_iter().partition(|s| by(s));
        let of_similar =
            |s: &Song| s.names().into_iter().any(|n| similar.iter().any(|a| same_name(n, &a.name)));
        let near: Vec<Song> = others.iter().filter(|s| of_similar(s)).cloned().collect();
        self.absorb_faithful(by_similar).await;
        self.absorb_faithful(near).await;
        self.absorb_faithful(others.into_iter().chain(own.into_iter().take(1)).collect()).await;
    }

    /// The lists of YouTube Music's mood or genre that answers the request.
    async fn category_lists(&self) -> Vec<List> {
        let moods = self.youtube.categories().await;
        let names: Vec<&str> = moods.iter().map(|(title, _)| title.as_str()).collect();
        let of = |words: &[String]| moods::pick_category(&names, self.prompt, &self.parsed, words);
        // Without searches the category of the style is close enough, if not to the last word.
        let broad = || of(&[]).filter(|_| self.youtube.refused());
        let at = of(&self.qualifiers).or_else(broad);
        match at {
            Some(at) => self.youtube.category_lists(&moods[at].1).await,
            None => Vec::new(),
        }
    }

    async fn run(
        mut self,
        solo: Option<&str>,
        whole: &str,
        only_like: bool,
        searched: Option<Vec<Song>>,
    ) -> Outcome {
        let intent = self.intent;
        let residual = query::residual_beyond_category(self.prompt);
        let has_substance = query::has_substance(&residual);
        let (mut artist_locked, mut theme, mut song_search) = (false, false, None);
        if !self.named && residual.encode_utf16().count() >= 3 && has_substance {
            (artist_locked, theme, song_search) =
                self.read_the_rest(solo, &residual, searched).await;
        }

        let style_lists = !intent.styles.is_empty() && self.solo.is_none() && self.pinned.is_none();
        if style_lists {
            self.lists_of_the_style().await;
        }
        if let Some(artist) = intent.like_artist.as_ref().filter(|_| self.room() && !self.named) {
            if self.in_budget() {
                self.like(artist).await;
            }
        }
        let free = self.solo.is_none() && self.pinned.is_none();
        if let Some(range) = intent.era_range.filter(|_| free && self.room() && self.in_budget()) {
            let mut styles = intent.styles.iter();
            let text = styles.find_map(|s| intent::style_query(intent, s, &self.qualifiers));
            let text = text.unwrap_or_else(|| format!("{} {}", self.query, range.search_word()));
            let songs = years::songs_in(self.youtube, &text, range).await;
            self.absorb_faithful(songs).await;
        }
        let newest_only = intent.era == Some(Era::New)
            && !self.parsed.prefer_playlists
            && intent.styles.is_empty()
            && !self.christian
            && intent.era_range.is_none()
            && intent.like_artist.is_none()
            && free
            && !has_substance;
        self.drop_ai_between_steps().await;
        let by_lists = self.parsed.prefer_playlists || !intent.styles.is_empty() || theme;
        if by_lists && !self.named && self.solo.is_none() && self.in_budget() {
            self.matching_lists().await;
        }
        self.drop_ai_between_steps().await;
        let may_search =
            |s: &Self| (s.in_budget() || s.nothing_found()) && !s.query.trim().is_empty();
        if self.room() && may_search(&self) {
            let songs = match song_search.take() {
                Some(songs) => songs,
                None => self.youtube.songs(&self.query).await,
            };
            self.absorb_faithful(songs).await;
        }
        if let Some(artist) = self.solo.clone().filter(|_| artist_locked) {
            if self.room() && self.in_budget() {
                let songs = self.youtube.songs(&artist).await;
                self.absorb_faithful(songs).await;
            }
        }
        self.drop_ai_between_steps().await;
        let few = if self.parsed.prefer_playlists || theme {
            self.pool.is_empty()
        } else {
            self.pool.len() < self.target
        };
        if few && may_search(&self) {
            let videos = self.youtube.videos(&self.query).await;
            self.absorb_faithful(videos).await;
        }
        if style_lists
            && !self.qualifiers.is_empty()
            && self.pool.len() < MIN_RESULT
            && (self.in_budget() || self.nothing_found())
        {
            self.style_lists(&[], true, &[]).await;
        }
        if let Some(artist) = intent.like_artist.as_ref().filter(|_| only_like) {
            if self.pool.is_empty() {
                let songs = self.youtube.songs(artist).await;
                self.absorb_faithful(songs).await;
            }
        }
        if self.pool.is_empty()
            && (self.in_budget() || self.nothing_found())
            && self.query != whole
            && !only_like
        {
            let songs = self.youtube.songs(whole).await;
            self.absorb_faithful(songs).await;
        }
        if self.pool.len() < self.target && self.in_budget() {
            if let Some(artist) = titles::dominant_artist(&self.pool) {
                let songs = self.youtube.songs(&artist).await;
                self.absorb_faithful(songs).await;
            }
        }
        if self.pool.len() < MIN_RESULT && self.youtube.refused() {
            self.go_on_from_little().await;
        }
        if let Some(song) = &self.pinned {
            let base = titles::base_title_key(&song.title);
            if !base.trim().is_empty() && !titles::wants_version(&residual) {
                self.pool.retain(|s| titles::base_title_key(&s.title) != base);
            }
        }
        tracing::info!(
            pinned = self.pinned.is_some(),
            named = self.named,
            artist_locked,
            theme,
            qualifiers = self.qualifiers.len(),
            pool = self.pool.len(),
            "request: searched"
        );
        self.check_and_rank(artist_locked, solo.is_some(), newest_only).await
    }

    async fn lists_of_the_style(&mut self) {
        let moment = moods::moment_words(self.prompt);
        if !moment.is_empty() && self.qualifiers.is_empty() {
            self.style_lists(&[], false, &moment).await;
        }
        let words = self.qualifiers.clone();
        self.style_lists(&words, false, &[]).await;
        let (places, sub): (Vec<String>, Vec<String>) =
            words.into_iter().partition(|w| region::is_region_word(w));
        if places.is_empty() || sub.is_empty() {
            return;
        }
        for words in [sub, places] {
            self.drop_ai_between_steps().await;
            let sure = self.pool.iter().filter(|s| self.style_verified.contains(&s.id)).count();
            if sure < self.target {
                self.style_lists(&words, false, &[]).await;
            }
        }
    }

    /// The words that say what is asked: "alabanza" of "alabanza para empezar el día". What is left
    /// when YouTube refuses to search completes those, and not a whole sentence.
    fn key_words(&self) -> Vec<String> {
        let said = fold(self.prompt);
        let groups = moods::concept_groups_for(self.prompt, &self.parsed, &self.qualifiers);
        let said = |g: &Vec<String>| {
            g.iter().find(|w| has_word(&said, w, Edge::Both)).or(g.first()).cloned()
        };
        groups.iter().filter_map(said).collect()
    }

    /// With searches refused and next to nothing found: what YouTube plays after it.
    async fn go_on_from_little(&mut self) {
        let mut seeds: Vec<String> = self.pool.iter().take(2).map(|s| s.id.clone()).collect();
        let mut words = self.key_words();
        while seeds.is_empty() && !words.is_empty() {
            let songs = self.youtube.songs(&words.join(" ")).await;
            seeds.extend(songs.into_iter().take(2).map(|s| s.id));
            words.pop();
        }
        for seed in seeds {
            let radio = self.youtube.radio(&seed).await;
            self.absorb_faithful(radio).await;
        }
    }

    /// The lists of the mood, and the lists whose title answers the request.
    async fn matching_lists(&mut self) {
        let mut lists = self.category_lists().await;
        lists.retain(|l| !self.names_excluded(&l.title));
        for list in lists.into_iter().take(LISTS_USED) {
            if self.room() {
                let songs = self.youtube.playlist(&list.id).await.unwrap_or_default();
                self.absorb_faithful(songs).await;
            }
        }
        self.drop_ai_between_steps().await;
        if !self.room() || self.query.trim().is_empty() {
            return;
        }
        let groups = moods::concept_groups_for(self.prompt, &self.parsed, &self.qualifiers);
        let ranked = |found: &[List]| {
            let names: Vec<&str> = found.iter().map(|l| l.title.as_str()).collect();
            matching::ranked_indices(&names, &self.parsed, &groups)
        };
        let mut found = self.youtube.playlists(&self.query, LISTS_READ).await;
        let mut best = ranked(&found);
        if best.is_empty() && self.youtube.refused() {
            found = self.youtube.playlists(&self.key_words().join(" "), LISTS_READ).await;
            best = ranked(&found);
        }
        let best = best.into_iter().filter(|i| !self.names_excluded(&found[*i].title));
        for i in best.take(LISTS_USED).collect::<Vec<_>>() {
            if self.room() {
                let songs = self.youtube.playlist(&found[i].id).await.unwrap_or_default();
                self.absorb_list(songs).await;
            }
        }
    }

    /// Each song against what was asked, first the style and then the faith.
    async fn check_each(&mut self, wait: Duration, protect_all: bool, gate_from: Instant) {
        if !self.pool.is_empty() {
            let mut protected: HashSet<String> =
                self.pinned.iter().map(|song| song.id.clone()).collect();
            if protect_all {
                protected.extend(self.pool.iter().map(|s| s.id.clone()));
            }
            let order =
                ranking::lookup_order(&self.pool, |s: &Song| self.faith_pending.contains(&s.id));
            let wait = if self.intent.checkable() { wait } else { wait / 2 };
            let knowledge = gate_knowledge(self.ctx, &order, wait).await;
            self.drop_ai(GATE_WAIT.saturating_sub(gate_from.elapsed()).min(AI_WAIT)).await;
            self.only_ai_was_found();
            let titles_of = |s: &Song| {
                let texts = vec![Some(s.title.clone()), s.album.clone()];
                (s.primary().map(String::from), texts)
            };
            let listed: Vec<_> = self.list_songs.iter().map(titles_of).collect();
            let check = Check {
                intent: self.intent,
                verified: &self.style_verified,
                protected: &protected,
                knowledge: &knowledge,
                said: &said_styles(&listed, &self.intent.styles),
            };
            let outcome = judge_with_fallback(&check, &self.pool, self.target);
            let kept: HashSet<&String> = outcome.kept.iter().collect();
            self.pool.retain(|s| kept.contains(&s.id));
            let unsure = self.pool.iter().filter(|s| !outcome.confirmed.contains(&s.id));
            self.unconfirmed.extend(unsure.map(|s| s.id.clone()));
            self.pool.sort_by_key(|s| self.unconfirmed.contains(&s.id));
        }
        if !self.faith_pending.is_empty() {
            self.check_faith();
        }
    }

    fn check_faith(&mut self) {
        let genres = music_facts::genres(&self.youtube.db);
        let pinned = self.pinned.as_ref().map(|p| &p.id);
        let unproven: Vec<&Song> = self
            .pool
            .iter()
            .filter(|s| {
                self.faith_pending.contains(&s.id)
                    && Some(&s.id) != pinned
                    && !s.names().into_iter().any(|n| sings_christian(&genres, n))
            })
            .collect();
        let enough = if self.intent.styles.is_empty() { MIN_RESULT } else { 1 };
        let mut mercy: HashSet<String> = HashSet::new();
        if self.pool.len() - unproven.len() < enough {
            // From a list that says Christian, unless iTunes says the artist sings something else.
            let denied = |name: &str| {
                genre_lane::lookup_genre(&genres, Some(name)).is_some_and(|g| {
                    !genre_lane::is_christian_genre(g)
                        && genre_lane::style_family(g).as_deref() != Some(genre_lane::STYLE_WORSHIP)
                })
            };
            let spared = unproven
                .iter()
                .filter(|s| self.list_faith.contains(&s.id) && !s.names().into_iter().any(denied));
            mercy.extend(spared.map(|s| s.id.clone()));
        }
        let out: HashSet<String> =
            unproven.iter().map(|s| s.id.clone()).filter(|id| !mercy.contains(id)).collect();
        self.pool.retain(|s| !out.contains(&s.id));
        self.unconfirmed.extend(mercy);
    }

    async fn check_and_rank(
        mut self,
        artist_locked: bool,
        solo_asked: bool,
        newest_only: bool,
    ) -> Outcome {
        let one_artist = !self.named && (artist_locked || solo_asked);
        let range = self.intent.era_range.filter(|_| !self.named);
        let gate_from = Instant::now();
        self.only_ai_was_found();
        self.check_each(GATE_WAIT, one_artist || self.named, gate_from).await;
        if self.pool.is_empty() && !self.ai_left_out.is_empty() {
            self.only_ai_was_found();
            let wait = if range.is_none() { GATE_WAIT } else { Duration::ZERO };
            self.check_each(wait, one_artist || self.named, gate_from).await;
        }
        let pinned = self.pinned.clone();
        let is_pinned = |s: &Song| pinned.as_ref().is_some_and(|p| p.id == s.id);
        if let Some(range) = range.filter(|_| !self.pool.is_empty()) {
            years::learn(self.youtube, &self.pool, YEARS_WAIT).await;
            self.pool = era::select(&self.pool, years::year_of, range, is_pinned);
        }
        let newest_first =
            self.intent.era == Some(Era::New) && range.is_none() && (newest_only || one_artist);
        if newest_first && self.pool.len() > 1 {
            years::learn(self.youtube, &self.pool, YEARS_WAIT).await;
            self.pool.sort_by_cached_key(|s| std::cmp::Reverse(years::year_of(s).unwrap_or(0)));
        }
        if !self.ai_wanted && self.solo.is_none() && !newest_first && range.is_none() {
            let known = ai_music::known(&self.youtube.db);
            self.pool.sort_by_cached_key(|s| !ai_music::is_answered(&known, s));
        }
        let ctx = self.ctx;
        let fresh: Vec<Song> =
            self.pool.iter().filter(|s| is_pinned(s) || !ctx.is_recent(&s.id)).cloned().collect();
        // Two new songs are no answer: the ones served a while ago come back behind them.
        let pool = if fresh.len() < self.target.min(MIN_RESULT) { &self.pool } else { &fresh };
        let taste = |song: &Song| {
            let fit = ctx.taste.score(song);
            if newest_first && fit > AVOID / 2.0 {
                0.0
            } else {
                fit
            }
        };
        let picked = ranking::pick(
            pool,
            self.target - usize::from(pinned.is_some()).min(self.target),
            |s| s.primary().map(String::from),
            taste,
            AVOID,
            |s| u8::from(self.unconfirmed.contains(&s.id)) + 2 * u8::from(ctx.is_recent(&s.id)),
        );
        let songs: Vec<Song> = pinned.iter().cloned().chain(picked).collect();
        ctx.mark_served(&songs);
        let lock = self.solo.filter(|_| one_artist).map(|name| Lock { name, id: self.solo_id });
        let named = self.named;
        Outcome { songs, pinned: pinned.is_some(), named, artist_locked, lock }
    }
}

fn sings_christian(genres: &Genres, name: &str) -> bool {
    let lane = genre_lane::lane_of_track(genres, Some(name), None, None);
    lane.as_deref() == Some(genre_lane::CHRISTIAN)
}
