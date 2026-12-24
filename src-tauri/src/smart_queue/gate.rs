//! Drives [`aura_reco::exact_style`]: brings it the facts it needs, searches for more songs of the
//! seed's style while there are too few, and reads the seed singer's page. Port of the host half of
//! `ExactStyleGate.kt`.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aura_reco::artist_faith::of_circle;
use aura_reco::exact_style::{Ask, Facts, Gate, Opened, Origin, Site};
use aura_reco::music_style;
use aura_reco::seed_artist_study as study;
use aura_reco::session_style::{
    style_lookups, STYLE_LOOKUPS_PER_BATCH as PER_BATCH, STYLE_LOOKUPS_PER_QUEUE as PER_QUEUE,
};
use aura_reco::skip_memory::rejected_artists;
use aura_reco::types::{key, name_key, Song};
use aura_reco::{artist_style_memory, context_lane};
use innertube::models::browse::ArtistPage;
use innertube::models::metadata::SongItem;
use rand::Rng;

use super::{Event, Heard, QueueMemory, SmartQueue};
use crate::music_facts::{self, now_ms};
use crate::taste::song_of;

/// How long a batch waits for what outside sources know.
pub(super) const ENRICH_WAIT: Duration = Duration::from_millis(1_500);
const FILL_PAGES: usize = 2;
const FAITH_LOOKUPS: usize = 15;
const FAITH_FILL_SEEDS: usize = 2;
/// iTunes answers so many questions a minute; past it the rest can be asked.
const ITUNES_WINDOW: Duration = Duration::from_secs(61);
const CIRCLE_ARTISTS: usize = 10;
const CIRCLE_LOOKUPS: usize = 6;
/// The first songs may still be on their way to the queue.
const FIRST_SONGS_LAND: Duration = Duration::from_secs(3);

/// How strict one pass is.
pub(super) struct Pass<'a> {
    pub site: Site,
    pub min_matches: usize,
    /// It may look for more songs.
    pub search: bool,
    pub language_only: bool,
    pub parked: bool,
    /// The songs come from this mood of the Home page.
    pub mood: Option<&'a str>,
    pub heard: &'a Heard,
    pub playing: &'a Song,
}

impl SmartQueue {
    /// The songs of the seed's style, language and faith. `None`: nothing to hold them to.
    pub(super) async fn styled(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        items: Vec<SongItem>,
        pass: Pass<'_>,
    ) -> Option<Vec<SongItem>> {
        let cx = mem.context();
        let requested = cx.requested.is_some();
        let mut rows = Rows::default();
        let songs: Vec<Song> = items.iter().map(|i| rows.add(i)).collect();
        let context: Vec<Song> = cx.pool.iter().cloned().chain(cx.anchor.clone()).collect();
        self.learn_from(mem, &context, None);
        self.learn_from(mem, &songs, None);
        self.start_study(mem);
        let first_time =
            || !std::mem::replace(&mut mem.state().study_awaited, true) && !*mem.study.borrow();
        if pass.site != Site::Start && !pass.parked && first_time() {
            let mut done = mem.study.subscribe();
            let _ = tokio::time::timeout(ENRICH_WAIT, done.wait_for(|d| *d)).await;
        }

        // The years: of the context, to know its era, and of the songs when there is one to keep.
        let albums = |songs: &[Song]| -> Vec<String> {
            songs.iter().filter_map(|s| s.album_id.clone()).collect()
        };
        let era_asked = cx.requested.as_ref().is_some_and(|t| t.era.is_some());
        let (era_decided, era_kept) = {
            let st = mem.state();
            (st.session.era_decided, st.session.locked_era.is_some())
        };
        if pass.site != Site::Start && !requested && !era_decided && !pass.language_only {
            let all = albums(&context);
            let step = (all.len() / 24).max(1);
            self.learn_years(all.into_iter().step_by(step)).await;
        }
        if era_asked || era_kept {
            self.learn_years(albums(&songs)).await;
        }

        let rejected = rejected_artists(&self.db.reco("continuation_skip_memory"), now_ms());
        let heard: HashSet<String> = if pass.search || pass.site == Site::Append {
            songs.iter().filter(|s| pass.heard.has(s)).map(|s| s.id.clone()).collect()
        } else {
            HashSet::new()
        };
        let seeds = cx.seed_artists();
        let seed_names: Vec<String> = seeds.iter().map(|(name, _)| name.clone()).collect();
        let related = self.related_keys(&seed_names);
        // Songs from a deeper look at lists of the very style asked for are told apart.
        let (from_lists, plain): (Vec<Song>, Vec<Song>) = if requested {
            let st = mem.state();
            songs.into_iter().partition(|s| st.continuation.listed.contains(&s.id))
        } else {
            (Vec::new(), songs)
        };
        let one_artist = mem.wanted.artist.is_some() && !self.steered(mem);
        let told = mem.state().session.follow.clone();
        let mut gate = {
            let mut st = mem.state();
            let ask = Ask {
                site: pass.site,
                min_matches: pass.min_matches,
                language_only: pass.language_only,
                seed_pending: st.studied && !*mem.study.borrow(),
                rejected: &rejected,
                related: &related,
                heard: &heard,
                added: st.added.len(),
                mood: pass.mood,
                one_artist,
            };
            match Gate::open(self.facts(), ask, &cx, &plain, &mut st.session) {
                Opened::Gate(gate) => gate,
                Opened::Free(only) => {
                    return only.map(|only| rows.items(only));
                }
            }
        };
        if mem.state().session.follow != told {
            let _ = self.events.send(Event::Steering);
        }
        if !era_kept && mem.state().session.locked_era.is_some() && pass.site != Site::Start {
            self.learn_years(albums(&plain)).await;
            gate.learn(self.facts());
        }
        if !from_lists.is_empty() {
            let listed = gate.trusts_list(&from_lists);
            let faith = listed && gate.christian();
            from_lists.into_iter().for_each(|s| {
                gate.judge(s, Origin { listed, faith, generic: false });
            });
        }

        let mut exempt = lock_profile(mem).map(|p| p.artist_set.clone()).unwrap_or_default();
        exempt.extend(name_key(mem.chip_artist().as_deref()));
        let mut faith = FaithLookups { wait: ENRICH_WAIT, late: Vec::new() };
        if pass.parked {
            faith.wait = Duration::ZERO;
        }
        let short = |gate: &Gate| !gate.enough(&exempt);
        let searched = pass.search && gate.may_search() && short(&gate);
        if searched {
            let played = self.played_in(mem);
            let new = |s: &Song| {
                !played.contains(&s.id) && !pass.heard.has(s) && !self.is_unavailable(&s.id)
            };
            let query = gate.fill_query(|named| rand::thread_rng().gen_range(0..named.len()));
            if let Some(query) = query {
                for _ in 0..FILL_PAGES {
                    if !short(&gate) {
                        break;
                    }
                    let (found, proven) =
                        self.fill_page(mem, &query.words, |st| &mut st.style_fill).await;
                    let found: Vec<Song> = found.iter().map(|i| rows.add(i)).collect();
                    if era_asked {
                        self.learn_years(albums(&found)).await;
                    }
                    let vouched = proven && gate.trusts_list(&found);
                    let implied = gate.implied_style(&query).filter(|_| vouched);
                    self.learn_from(mem, &found, implied);
                    if vouched {
                        gate.read_list(&found);
                    }
                    let fresh: Vec<Song> =
                        found.into_iter().filter(|s| !gate.has(&s.id) && new(s)).collect();
                    if query.faith {
                        self.ask_faith(&mut faith, gate.unknown_faith(&fresh)).await;
                    }
                    gate.learn(self.facts());
                    let origin =
                        Origin { listed: vouched, faith: query.faith, generic: query.generic };
                    for song in fresh {
                        if !gate.has(&song.id) {
                            // A Christian search also answers with singers called Cristiano.
                            let faith = origin.faith && !called_cristiano(&song);
                            gate.judge(song, Origin { faith, ..origin });
                        }
                    }
                }
            }
            if short(&gate) && gate.wants_artists() {
                let mut from = seeds.clone();
                if gate.christian() {
                    for artist in self.christian_played(mem, &gate.facts) {
                        if from.len() < 2 + FAITH_FILL_SEEDS
                            && !from.iter().any(|(_, id)| *id == artist.1)
                        {
                            from.push(artist);
                        }
                    }
                }
                let found =
                    self.lane_page(mem, &from, pass.playing, |name| gate.artist_fits(name)).await;
                let found: Vec<Song> = found.iter().map(|i| rows.add(i)).collect();
                self.learn_from(mem, &found, None);
                gate.learn(self.facts());
                for song in found {
                    if !gate.has(&song.id) && new(&song) {
                        gate.judge(song, Origin::default());
                    }
                }
            }
        }

        let mut near = HashSet::new();
        if gate.follows_the_seed() && !pass.language_only && !requested && !seed_names.is_empty() {
            near = related.clone();
            if near.is_empty() {
                let (db, names) = (self.db.clone(), seed_names.clone());
                let asking =
                    tokio::spawn(async move { music_facts::enrich_related(&db, &names).await });
                if pass.site != Site::Start && !pass.parked {
                    let _ = tokio::time::timeout(ENRICH_WAIT, asking).await;
                    near = self.related_keys(&seed_names);
                }
            }
        }
        let asked = {
            let mut st = mem.state();
            let room = PER_QUEUE.saturating_sub(st.session.lookups_asked.len()).min(PER_BATCH);
            let names = music_facts::without_tags(&self.db, &gate.worth_asking(&st.session));
            let asked = style_lookups(&names, &st.session.lookups_asked, room);
            st.session.lookups_asked.extend(asked.iter().map(|n| key(n)));
            asked
        };
        let kept = gate.finish(&near, searched, &mut mem.state().session);
        self.look_up_later(mem, asked, faith.late);
        Some(rows.items(kept))
    }

    fn related_keys(&self, names: &[String]) -> HashSet<String> {
        let [deezer, listenbrainz] = music_facts::related_by_source(&self.db, names);
        deezer.into_iter().chain(listenbrainz).collect()
    }

    /// Ask iTunes about singers whose faith nobody knows. Past the time left, it is known later.
    async fn ask_faith(&self, faith: &mut FaithLookups, names: Vec<String>) {
        let mut names = music_facts::without_genre(&self.db, &names);
        names.truncate(FAITH_LOOKUPS);
        if names.is_empty() {
            return;
        }
        let (db, asked) = (self.db.clone(), names.clone());
        let asking =
            tokio::spawn(async move { music_facts::enrich_genres_reserved(&db, &asked).await });
        let from = Instant::now();
        let in_time =
            !faith.wait.is_zero() && tokio::time::timeout(faith.wait, asking).await.is_ok();
        faith.wait = faith.wait.saturating_sub(from.elapsed());
        faith.late.extend(if in_time {
            music_facts::without_genre(&self.db, &names)
        } else {
            names
        });
    }

    /// What this batch could not wait for. Queued songs it proves wrong leave then.
    fn look_up_later(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        styles: Vec<String>,
        faith: Vec<String>,
    ) {
        if !styles.is_empty() {
            let (me, mem) = (self.clone(), mem.clone());
            tokio::spawn(async move {
                music_facts::enrich_tagged_styles(&me.db, &styles, || !mem.is_replaced()).await;
                let _ = me.events.send(Event::Refit(mem));
            });
        }
        if !faith.is_empty() {
            let (me, mem) = (self.clone(), mem.clone());
            tokio::spawn(async move {
                tokio::time::sleep(FIRST_SONGS_LAND).await;
                let _ = me.events.send(Event::Refit(mem.clone()));
                let left = music_facts::without_genre(&me.db, &faith);
                if left.is_empty() {
                    return;
                }
                tokio::time::sleep(ITUNES_WINDOW).await;
                if !mem.is_replaced() {
                    music_facts::enrich_genres_reserved(&me.db, &left).await;
                    let _ = me.events.send(Event::Refit(mem));
                }
            });
        }
    }

    /// What the songs' own words say about their singers' style and language.
    fn learn_from(&self, mem: &QueueMemory, songs: &[Song], implied: Option<&str>) {
        const CAP: usize = 5_000;
        let (styles, evidence, languages) = {
            let learned = &mut mem.state().session.learned;
            if learned.len() > CAP {
                learned.clear();
            }
            Facts::observations(songs, implied, learned)
        };
        if !styles.is_empty() {
            music_facts::learn_styles(&self.db, &styles, &evidence);
        }
        if !languages.is_empty() {
            music_facts::learn_languages(&self.db, &languages);
        }
    }

    /// Read, once per queue, the page of the singer the queue started from.
    pub(super) fn start_study(self: &Arc<Self>, mem: &Arc<QueueMemory>) {
        let cx = mem.context();
        let Some((name, id)) = cx.seed_artists().into_iter().find(|(_, id)| id.starts_with("UC"))
        else {
            return;
        };
        if std::mem::replace(&mut mem.state().studied, true) {
            return;
        }
        let (me, mem) = (self.clone(), mem.clone());
        tokio::spawn(async move {
            let names = [name.clone()];
            tokio::join!(
                music_facts::enrich_tagged_styles(&me.db, &names, || !mem.is_replaced()),
                me.study_singer(&mem, &name, &id),
            );
            let follows = cx.requested.is_none() && me.mood().is_none();
            if let Some(anchor) = cx.anchor.filter(|_| follows) {
                let facts = me.facts();
                mem.state().session.lock_anchor(&facts, &anchor);
            }
            mem.study.send_replace(true);
            let _ = me.events.send(Event::Refit(mem.clone()));
            tokio::time::sleep(FIRST_SONGS_LAND).await;
            let _ = me.events.send(Event::Refit(mem));
        });
    }

    async fn study_singer(&self, mem: &QueueMemory, name: &str, id: &str) {
        if music_facts::is_studied(&self.db, id) {
            return;
        }
        let Some(page) = self.seed_page(mem, id).await else { return };
        let catalogue = catalogue(&page, name, id);
        let texts: Vec<String> = catalogue
            .iter()
            .map(|(title, album)| {
                album.as_ref().map_or_else(|| title.clone(), |a| format!("{title} {a}"))
            })
            .collect();
        let said: Vec<(String, Option<String>)> = catalogue
            .iter()
            .zip(&texts)
            .filter_map(|((title, album), text)| {
                let style = music_style::from_text(text)?;
                let source = artist_style_memory::evidence_of(
                    Some(title.as_str()),
                    album.as_deref(),
                    style,
                )?;
                Some((style.to_owned(), Some(source)))
            })
            .collect();
        let styles: Vec<_> = said.iter().map(|(s, _)| (name.to_owned(), s.clone())).collect();
        let evidence: Vec<_> = said.into_iter().map(|(_, e)| e).collect();
        music_facts::learn_styles(&self.db, &styles, &evidence);
        let spoken: Vec<_> = texts
            .iter()
            .filter_map(|t| Some((name.to_owned(), context_lane::language_of_text(t)?.to_owned())))
            .collect();
        music_facts::learn_languages(&self.db, &spoken);

        let bio = page.description.as_deref();
        let christian = study::christian_bio(bio)
            || study::christian_catalogue(&texts)
            || study::christian_labels(&catalogue);
        let faith =
            if christian { Some(true) } else { study::secular_bio(bio, &texts).then_some(false) };
        let circle = match faith {
            None => self.faith_of_neighbours(&page, name).await,
            Some(_) => None,
        };
        let faith = faith.or(circle.filter(|c| *c));
        music_facts::record_study(&self.db, id, name, faith, circle == Some(false));
    }

    /// Nothing says it about the singer: whether the ones around them are Christian.
    async fn faith_of_neighbours(&self, page: &ArtistPage, name: &str) -> Option<bool> {
        let cards = page.sections.iter().flat_map(|s| &s.items).filter(|i| i.kind == "artist");
        let names: Vec<String> = cards
            .map(|a| a.title.trim().to_owned())
            .filter(|a| !a.is_empty() && !super::sources::same_name(a, name))
            .take(CIRCLE_ARTISTS)
            .collect();
        let before = self.facts().faith;
        if names.is_empty() || !before.evidence(Some(name)).only_hints() {
            return None;
        }
        let unknown: Vec<String> = names
            .iter()
            .filter(|n| before.evidence(Some(n)).vote().is_none())
            .take(CIRCLE_LOOKUPS)
            .cloned()
            .collect();
        music_facts::enrich_genres_reserved(&self.db, &unknown).await;
        let after = self.facts().faith;
        of_circle(&names.iter().map(|n| after.evidence(Some(n))).collect::<Vec<_>>())
    }
}

struct FaithLookups {
    wait: Duration,
    late: Vec<String>,
}

/// The rows behind the songs the rules work with.
#[derive(Default)]
pub(super) struct Rows(std::collections::HashMap<String, SongItem>);

impl Rows {
    pub(super) fn add(&mut self, item: &SongItem) -> Song {
        self.0.entry(item.video_id.clone()).or_insert_with(|| item.clone());
        song_of(item)
    }

    pub(super) fn items(&self, songs: Vec<Song>) -> Vec<SongItem> {
        songs.iter().filter_map(|s| self.0.get(&s.id).cloned()).collect()
    }
}

fn lock_profile(mem: &QueueMemory) -> Option<Arc<aura_reco::context_profile::Profile>> {
    super::lock(&mem.profile).clone()
}

fn called_cristiano(song: &Song) -> bool {
    let names = song.artist_names().join(", ");
    aura_reco::genre_lane::names_cristiano(&format!("{}, {names}", song.text()))
}

/// The singer's songs and records on their page: `(title, album)`.
fn catalogue(page: &ArtistPage, name: &str, id: &str) -> Vec<(String, Option<String>)> {
    const GUEST: [&str; 3] = ["aparece en", "appears on", "featured on"];
    let ours = |song: &Song| {
        song.artists
            .iter()
            .any(|a| a.id.as_deref() == Some(id) || super::sources::same_name(&a.name, name))
    };
    let songs = page.top_songs.iter().map(song_of).filter(|s| ours(s));
    let mut out: Vec<(String, Option<String>)> = songs.map(|s| (s.title, s.album_title)).collect();
    for section in &page.sections {
        if section.items.iter().any(|i| i.kind == "artist") {
            break;
        }
        if GUEST.contains(&section.title.trim().to_lowercase().as_str()) {
            continue;
        }
        let records = section.items.iter().filter(|i| i.kind == "album" || i.kind == "song");
        let own = records.filter(|i| {
            i.artist_runs.is_empty() || i.artist_runs.iter().any(|r| r.id.as_deref() == Some(id))
        });
        out.extend(own.map(|i| (i.title.clone(), None)));
    }
    let mut seen = HashSet::new();
    out.retain(|row| seen.insert(row.clone()));
    out
}
