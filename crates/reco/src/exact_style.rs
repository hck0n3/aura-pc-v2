//! The gate every song passes before Aura adds it to a queue: it must fit the style, language, faith and
//! years of what the listener chose. Port of the decisions in `playback/ExactStyleGate.kt`; asking the
//! network for more songs is the caller's, between [`Gate::open`] and [`Gate::finish`].

use std::collections::{HashMap, HashSet, VecDeque};

use crate::artist_faith::{Evidence, Sources};
use crate::artist_spacing::MAX_PER_ARTIST;
use crate::context_lane::{self as lanes, Families, Lane, LangEvidence};
use crate::genre_lane::{self, lookup_genre, Genres, CHRISTIAN};
use crate::music_style::{self as style, GenreInfo, Styles};
use crate::request::era::{trustworthy_album_year, Range};
use crate::seed_artist_study::{own_words_christian, plainly_faith};
use crate::session_style as session;
use crate::style_continuity::{
    self as continuity, apply_override, fence_of, Fence, Override, Said, Steer, Target, Verdict,
};
use crate::types::{counts, key, name_key, Song};
use crate::{artist_language_memory as languages, artist_style_memory as styles_memory};

const SEED_FAITH_MIN_KNOWN: usize = 3;
const CONSENSUS_WINDOW: usize = 15;
const CONSENSUS_MIN_KNOWN: usize = 4;
const CONSENSUS_SHARE: f64 = 0.6;
const STYLE_SKIPS_TO_REJECT: u32 = 2;
const ERA_MIN_KNOWN: usize = 3;
const ERA_MAX_SPREAD: i32 = 20;
const ERA_MARGIN: i32 = 8;
const ERA_MIN_IN_ERA: usize = 8;
/// While fewer than this were added, a queue with a known style waits rather than take another one.
const STYLE_HOLD_SONGS: usize = 100;

// --- what is known ----------------------------------------------------------------------------

/// Everything stored about artists, read once for a batch.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub genres: Genres,
    /// Styles and languages learned from each artist's titles.
    pub styles: styles_memory::Memory,
    pub languages: languages::Memory,
    /// Styles by MusicBrainz's tags.
    pub tagged: HashMap<String, String>,
    pub faith: Sources,
    /// Artists whose neighbours are not Christian.
    pub secular_circle: HashSet<String>,
    /// Album id to year.
    pub years: HashMap<String, i32>,
}

impl Facts {
    pub fn artist_style(&self, artist: Option<&str>) -> Option<String> {
        styles_memory::style_of(&self.styles, artist)
            .or_else(|| self.tagged.get(&styles_memory::key(artist)?).cloned())
    }

    fn genre(&self, song: &Song) -> Option<&str> {
        lookup_genre(&self.genres, song.primary())
    }

    pub fn style_of(&self, song: &Song) -> Option<String> {
        let learned = self.artist_style(song.primary());
        continuity::track_style(Some(&song.text()), learned.as_deref(), self.genre(song))
    }

    pub fn style_or_learned(&self, song: &Song) -> Option<String> {
        self.style_of(song).or_else(|| style::learned_from_genre(self.genre(song)))
    }

    fn language(&self, song: &Song) -> LangEvidence {
        let artist = languages::language_of(&self.languages, song.primary());
        let spanish = self.genre(song).is_some_and(crate::context_profile::is_spanish_genre);
        lanes::candidate_language(lanes::language_of_text(&song.text()), artist.as_deref(), spanish)
    }

    pub fn family(&self, song: &Song, style_id: Option<&str>) -> Option<String> {
        let family = style_id.and_then(style::family_of);
        family.or_else(|| style::from_genre(self.genre(song)).family).map(str::to_owned)
    }

    pub fn faith_of(&self, song: &Song) -> Option<bool> {
        self.faith.of(song.primary())
    }

    pub fn faith_of_name(&self, artist: &str) -> Option<bool> {
        self.faith.of(Some(artist))
    }

    pub fn christian(&self, song: &Song) -> bool {
        let evidence = self.faith.evidence(song.primary());
        if evidence.vote() == Some(true) {
            return true;
        }
        let text = song.text();
        let lane = if evidence != Evidence::default() || self.genre(song).is_some() {
            genre_lane::lane_of(&[Some(&text)]).map(str::to_owned)
        } else {
            genre_lane::lane_of_track(&self.genres, song.primary(), Some(&text), None)
        };
        lane.as_deref() == Some(CHRISTIAN)
    }

    /// Stricter, for the song a whole queue starts from.
    pub fn seed_christian(&self, song: &Song) -> bool {
        let evidence = self.faith.evidence(song.primary());
        let proven_secular = evidence.vote() == Some(false) && !evidence.only_hints();
        let text = song.text();
        evidence.vote() == Some(true)
            || (own_words_christian(&text) && (!proven_secular || plainly_faith(&text)))
    }

    fn secular(&self, song: &Song) -> bool {
        !self.christian(song) && self.faith_of(song) == Some(false)
    }

    fn studied_secular(&self, song: &Song) -> bool {
        name_key(song.primary()).is_some_and(|k| {
            self.faith.study.get(&k) == Some(&false) || self.secular_circle.contains(&k)
        })
    }

    /// The styles these songs share.
    pub fn styles_of(&self, songs: &[Song], title: Option<&str>) -> Styles {
        let known: Vec<_> = songs.iter().map(|s| self.style_of(s)).collect();
        shared_styles(&known, title.and_then(style::from_text))
    }

    /// The year of a song's album, unless it is a reissue.
    fn year(&self, song: &Song) -> Option<i32> {
        const REISSUE: &[&str] = &[
            "remaster",
            "deluxe",
            "edition",
            "edicion",
            "edición",
            "anniversary",
            "aniversario",
            "expanded",
            "reissue",
            "reedicion",
            "reedición",
        ];
        let title = song.album_title.as_deref()?.to_lowercase();
        let year = self.years.get(song.album_id.as_ref()?).copied()?;
        let year = (!REISSUE.iter().any(|w| title.contains(w))).then_some(year);
        trustworthy_album_year(Some(&title), year)
    }

    /// What a song says about its artist, for the style and language memories:
    /// `(style observations, their evidence, language observations)`.
    #[allow(clippy::type_complexity)]
    pub fn observations(
        songs: &[Song],
        implied: Option<&str>,
        learned: &mut HashSet<String>,
    ) -> (Vec<(String, String)>, Vec<Option<String>>, Vec<(String, String)>) {
        let (mut said, mut evidence, mut spoken) = (Vec::new(), Vec::new(), Vec::new());
        for song in songs {
            let Some(artist) = song.primary().filter(|a| !a.trim().is_empty()) else { continue };
            let text = song.text();
            let own = style::from_text(&text);
            if let Some(style) = own.or(implied) {
                let source = match own {
                    Some(own) => styles_memory::evidence_of(
                        Some(&song.title),
                        song.album_title.as_deref(),
                        own,
                    ),
                    None => Some(song.id.clone()),
                };
                if source.is_some() && learned.insert(format!("s:{}", song.id)) {
                    said.push((artist.to_string(), style.to_string()));
                    evidence.push(source);
                }
            }
            if learned.insert(format!("l:{}", song.id)) {
                spoken.extend(
                    lanes::language_of_text(&text).map(|l| (artist.to_string(), l.to_string())),
                );
            }
        }
        (said, evidence, spoken)
    }
}

fn shared_styles(known: &[Option<String>], name: Option<&str>) -> Styles {
    let styles = continuity::collection_styles(known, name);
    if styles.is_empty() {
        lanes::few_known_styles(known)
    } else {
        styles
    }
}

// --- what the queue remembers -----------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RecentPlay {
    pub song: Song,
    pub kept: bool,
    pub chosen: bool,
}

/// What the queue is following, for the screen and for the searches that continue it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Follow {
    /// The styles recognised, before the listener said otherwise.
    pub detected: Vec<String>,
    pub styles: Vec<String>,
    pub christian: bool,
    pub language: Option<String>,
    #[serde(rename = "override")]
    pub said: Option<Override>,
    pub fence: Fence,
}

/// One queue's memory of its style. A new queue starts with a new one.
#[derive(Debug, Default)]
pub struct Session {
    pub locked_styles: Styles,
    locked_families: Families,
    pub locked_era: Option<Range>,
    pub era_decided: bool,
    faith_seen: bool,
    pub seed_faith: Option<bool>,
    pub start_faith: bool,
    /// Who Aura proposed first, to guess the faith of a seed nobody knows.
    start_artists: Vec<String>,
    pub lane_families: Families,
    pub skipped_artists: HashSet<String>,
    skipped_styles: HashMap<String, u32>,
    confirmed_styles: HashSet<String>,
    pub skip_run_styles: HashSet<String>,
    skip_run: Vec<Song>,
    pub recent_plays: VecDeque<RecentPlay>,
    pub kept_seeds: Vec<String>,
    pub lookups_asked: HashSet<String>,
    /// The songs this gate let in.
    pub gated: HashSet<String>,
    pub learned: HashSet<String>,
    /// `None` until a first batch was judged.
    pub follow: Option<Follow>,
    /// The listener's word on the style and on the faith.
    pub said_style: Option<Override>,
    pub said_faith: Option<bool>,
    /// The queue was made again for another faith than its seed's.
    pub faith_rebuilt: bool,
    /// The radio the listener steered this queue to.
    pub chip: Option<Steer>,
}

/// How the last song ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Natural,
    /// Skipped before half a minute.
    EarlySkip,
    LateSkip,
}

/// What a finished song asks of the caller.
#[derive(Debug, Default, PartialEq)]
pub struct Ended {
    /// Two early skips in a row: the style of these may have to leave.
    pub skip_run: Vec<Song>,
    /// The song was Aura's: remember the skip (`true`) or forgive the artist (`false`).
    pub remember: Option<bool>,
}

impl Session {
    pub fn song_ended(
        &mut self,
        song: &Song,
        end: End,
        chosen: bool,
        in_seed: bool,
        seed_artist: bool,
    ) -> Ended {
        let mut out = Ended::default();
        if !in_seed {
            let kept = end == End::Natural;
            self.recent_plays.push_back(RecentPlay { song: song.clone(), kept, chosen });
            if self.recent_plays.len() > session::RECENT_PLAYS {
                self.recent_plays.pop_front();
            }
        }
        if end == End::EarlySkip {
            self.skip_run.push(song.clone());
            let extra = self.skip_run.len().saturating_sub(session::SKIP_RUN);
            self.skip_run.drain(..extra);
            if self.skip_run.len() == session::SKIP_RUN {
                out.skip_run = self.skip_run.clone();
            }
        } else {
            self.skip_run.clear();
        }
        if !self.gated.contains(&song.id) {
            return out;
        }
        let own_style = style::from_text(&song.text()).map(str::to_owned);
        match end {
            End::EarlySkip if !seed_artist => {
                self.skipped_artists.extend(name_key(song.primary()));
                if let Some(s) = own_style {
                    *self.skipped_styles.entry(s).or_default() += 1;
                }
                out.remember = Some(true);
            }
            End::Natural => {
                self.confirmed_styles.extend(own_style);
                out.remember = Some(false);
            }
            _ => {}
        }
        out
    }

    /// The style two early skips in a row rule out, unless the queue is about it.
    pub fn exclude_skip_run(
        &mut self,
        facts: &Facts,
        run: &[Song],
        seeds: &[Song],
        asked: &Styles,
    ) -> Option<String> {
        let mut kept = self.locked_styles.clone();
        kept.extend(seeds.iter().filter_map(|s| facts.style_or_learned(s)));
        kept.extend(asked.iter().cloned());
        kept.extend(self.applied(self.locked_styles.clone()));
        if let Some(Steer::Artist(title) | Steer::Mix(title)) = &self.chip {
            kept.extend(style::from_text(title).map(str::to_owned));
        }
        let run: Vec<_> = run.iter().map(|s| facts.style_or_learned(s)).collect();
        let out = session::skipped_style(&run, &kept)?;
        self.skip_run_styles.insert(out.clone()).then_some(out)
    }

    /// These styles, or what the listener said instead.
    pub fn applied(&self, styles: Styles) -> Styles {
        let target = Target { styles, ..Target::default() };
        apply_override(target, self.said_style.as_ref()).styles
    }

    /// The styles the queue is held to now.
    pub fn held_styles(&self) -> Styles {
        match &self.follow {
            Some(follow) => follow.styles.iter().cloned().collect(),
            None => self.locked_styles.clone(),
        }
    }

    pub fn say_style(&mut self, said: Option<Override>) {
        self.said_style = said.clone();
        if let Some(mut follow) = self.follow.take() {
            follow.styles =
                self.applied(follow.detected.iter().cloned().collect()).into_iter().collect();
            follow.said = said;
            self.follow = Some(follow);
        }
    }

    pub fn say_faith(&mut self, christian: bool) {
        self.said_faith = Some(christian);
        self.faith_seen = christian;
        self.seed_faith = Some(christian);
        if let Some(follow) = &mut self.follow {
            follow.christian = christian;
        }
    }

    /// The seed's own page was read: hold on to its style now, if it was not known.
    pub fn lock_anchor(&mut self, facts: &Facts, anchor: &Song) {
        if self.chip.is_some() {
            return;
        }
        if self.locked_styles.iter().all(|s| style::is_learned(s)) {
            if let Some(style) = facts.style_of(anchor) {
                self.locked_styles = Styles::from([style]);
            }
        }
        if facts.faith_of(anchor) == Some(true) && self.said_faith.is_none() {
            self.start_faith = true;
            self.faith_seen = true;
            self.seed_faith = Some(true);
            if let Some(follow) = &mut self.follow {
                follow.christian = true;
            }
        }
    }

    /// What the queue will follow, told before anything was judged. `None` once it is steered.
    pub fn preview(&self, facts: &Facts, songs: &[Song], title: Option<&str>) -> Option<Follow> {
        if self.chip.is_some() || songs.is_empty() {
            return None;
        }
        let styles = facts.styles_of(songs, None);
        let christian = songs.iter().filter(|s| facts.christian(s)).count() * 2 >= songs.len()
            || title.is_some_and(own_words_christian);
        let spoken: Vec<_> = songs
            .iter()
            .map(|s| lanes::candidate_language(lanes::language_of_text(&s.title), None, false))
            .collect();
        let enough = if songs.len() > 1 { lanes::MIN_DECIDED_COLLECTION } else { 1 };
        Some(Follow {
            detected: styles.iter().cloned().collect(),
            styles: self.applied(styles).into_iter().collect(),
            christian: self.said_faith.unwrap_or(christian),
            language: lanes::context_language(&spoken, enough).code,
            said: self.said_style.clone(),
            fence: Fence::Style,
        })
    }

    /// The words to look for more songs with, once the radios have none left.
    pub fn continuation_query(&self, playing_title: Option<&str>) -> Option<String> {
        let nothing = Follow::default();
        let follow = self.follow.as_ref().unwrap_or(&nothing);
        let spoken = playing_title.and_then(lanes::language_of_text);
        let language = follow.language.as_deref().or(spoken);
        let mut named: Vec<&String> =
            follow.styles.iter().filter(|s| !style::is_learned(s)).collect();
        named.sort();
        let base = named
            .first()
            .and_then(|s| continuity::search_query(s, language, follow.christian, &[]))
            .or_else(|| {
                family_query(&self.lane_families, language, follow.christian).map(str::to_owned)
            })?;
        Some(match self.locked_era {
            Some(era) => format!("{base} {}", era_words(era, language)),
            None => base,
        })
    }
}

fn era_words(era: Range, language: Option<&str>) -> String {
    let decade = (era.from + era.to) / 2 / 10 * 10;
    let short = if decade < 2000 { decade % 100 } else { decade };
    match language {
        Some("es") => format!("años {short}"),
        Some("pt") => format!("anos {short}"),
        _ => format!("{short}s"),
    }
}

/// A search for a family of styles, when the exact one is unknown.
pub fn family_query(
    families: &Families,
    language: Option<&str>,
    christian: bool,
) -> Option<&'static str> {
    let family = families.first().filter(|_| families.len() == 1)?.as_str();
    let (plain, faith) = match (language?, family) {
        ("es", style::FAMILY_URBAN) => ("música urbana", "música urbana cristiana"),
        ("es", style::FAMILY_TROPICAL) => ("música tropical", "música tropical cristiana"),
        ("es", style::FAMILY_REGIONAL) => ("regional mexicano", "regional mexicano cristiano"),
        ("es", style::FAMILY_ROCK) => ("rock en español", "rock cristiano en español"),
        ("es", style::FAMILY_POP) => ("pop en español", "pop cristiano en español"),
        ("es", style::FAMILY_ELECTRONIC) => ("música electrónica", "música electrónica cristiana"),
        ("es", "reggae") => ("reggae en español", "reggae cristiano"),
        ("es", style::FAMILY_WORSHIP) => ("adoración", "adoración"),
        ("en", style::FAMILY_WORSHIP) => ("worship", "worship"),
        ("pt", style::FAMILY_WORSHIP) => ("louvor e adoração", "louvor e adoração"),
        ("en", style::FAMILY_URBAN) => ("hip hop", "christian hip hop"),
        ("en", style::FAMILY_ROCK) => ("rock", "christian rock"),
        ("en", style::FAMILY_POP) => ("pop", "christian pop"),
        ("en", style::FAMILY_ELECTRONIC) => ("electronic", "christian electronic"),
        ("en", "rnb") => ("r&b", "christian r&b"),
        ("en", "reggae") => ("reggae", "christian reggae"),
        ("en", style::FAMILY_COUNTRY) => ("country", "christian country"),
        _ => return None,
    };
    Some(if christian { faith } else { plain })
}

/// Whether to stop rather than fill a queue of these styles with another one.
pub fn holds_style(styles: &Styles, added: usize) -> bool {
    styles.iter().any(|s| !style::is_learned(s)) && added < STYLE_HOLD_SONGS
}

fn mostly(yes: usize, no: usize) -> bool {
    yes + no >= SEED_FAITH_MIN_KNOWN && yes * 2 > yes + no
}

/// The years a context keeps to, when it does.
fn era_of(mut years: Vec<i32>, min_known: usize) -> Option<Range> {
    if years.is_empty() || years.len() < min_known {
        return None;
    }
    years.sort_unstable();
    let trim = years.len() / 10;
    let core = &years[trim..years.len() - trim];
    let (from, to) = (core[0], core[core.len() - 1]);
    (to - from <= ERA_MAX_SPREAD).then_some(Range { from: from - ERA_MARGIN, to: to + ERA_MARGIN })
}

// --- the gate ----------------------------------------------------------------------------------

/// What the queue started from.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// The one song a radio started from.
    pub anchor: Option<Song>,
    /// The album or list being continued, when there is one.
    pub pool: Vec<Song>,
    pub title: Option<String>,
    /// A music request says by itself what it wants.
    pub requested: Option<Target>,
}

impl Context {
    pub fn collection(&self) -> bool {
        !self.pool.is_empty()
    }

    fn songs(&self) -> &[Song] {
        if self.collection() {
            &self.pool
        } else {
            self.anchor.as_slice()
        }
    }

    /// The artists it is about, by key.
    pub fn own_artists(&self) -> HashSet<String> {
        self.songs().iter().flat_map(|s| &s.artists).map(|a| key(&a.name)).collect()
    }

    /// Its main artists that have a page: `(name, id)`.
    pub fn seed_artists(&self) -> Vec<(String, String)> {
        let paged = |a: &crate::types::Artist| {
            Some((a.name.clone(), a.id.clone().filter(|i| !i.is_empty())?))
        };
        let mut out: Vec<(String, String)> = if self.collection() {
            let all: Vec<_> = self.pool.iter().filter_map(|s| paged(s.artists.first()?)).collect();
            let mut by_count = counts(all.iter().map(|(n, _)| key(n)));
            by_count.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            by_count
                .iter()
                .filter_map(|(k, _)| all.iter().find(|(n, _)| key(n) == *k))
                .cloned()
                .collect()
        } else {
            self.anchor.iter().flat_map(|s| &s.artists).filter_map(paged).collect()
        };
        out.truncate(2);
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    /// The songs right after the one just chosen.
    Start,
    /// More songs for a queue that runs out.
    Append,
    /// The first look at a radio's page, before choosing another source.
    Peek,
    /// The songs already queued, after the listener said what to follow.
    Override,
}

pub struct Ask<'a> {
    pub site: Site,
    pub min_matches: usize,
    /// Give up on the style and hold on to the language only.
    pub language_only: bool,
    /// The style lookup of the seed artist is still running.
    pub seed_pending: bool,
    /// Artists skipped again and again in other queues.
    pub rejected: &'a HashSet<String>,
    /// Artists related to the seeds, by key.
    pub related: &'a HashSet<String>,
    /// Songs heard lately, by id: they do not count as found.
    pub heard: &'a HashSet<String>,
    /// How many songs Aura has added to this queue.
    pub added: usize,
    /// These songs come from the mood the listener chose on the Home page.
    pub mood: Option<&'a str>,
    /// The queue is held to one artist: every song of theirs counts.
    pub one_artist: bool,
}

/// Where a song came from.
#[derive(Debug, Clone, Copy, Default)]
pub struct Origin {
    /// A list or a search for this very style.
    pub listed: bool,
    /// A search for Christian music.
    pub faith: bool,
    /// The search named no style.
    pub generic: bool,
}

struct Judged {
    song: Song,
    candidate: lanes::Candidate,
}

/// A fill search: the words, the style they name, and whether they name none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FillQuery {
    pub words: String,
    pub style: Option<String>,
    pub generic: bool,
    pub faith: bool,
}

pub enum Opened<'a> {
    /// Nothing is known to hold on to. `Some`: still, only these may stay.
    Free(Option<Vec<Song>>),
    Gate(Box<Gate<'a>>),
}

pub struct Gate<'a> {
    pub facts: Facts,
    ask: Ask<'a>,
    target: Target,
    /// Without the style once `language_only`.
    gate: Target,
    lane: Lane,
    requested: bool,
    context_kids: bool,
    own: HashSet<String>,
    secular_context: bool,
    era: Option<Range>,
    judged: Vec<Judged>,
    vouched: HashSet<String>,
    denied: HashSet<String>,
    said: Said,
    skipped_artists: HashSet<String>,
    off_styles: HashSet<String>,
    skip_run_styles: HashSet<String>,
    plays: Vec<session::Play>,
    steer: Option<Steer>,
    said_style: bool,
    faith_rebuilt: bool,
}

impl<'a> Gate<'a> {
    pub fn open(
        facts: Facts,
        ask: Ask<'a>,
        ctx: &Context,
        items: &[Song],
        st: &mut Session,
    ) -> Opened<'a> {
        let songs = ctx.songs();
        if songs.is_empty() {
            return Opened::Free(None);
        }
        let collection = ctx.collection();
        let own = ctx.own_artists();
        let anchor = ctx.anchor.as_ref().filter(|_| !collection);
        let title_christian = ctx.title.as_deref().is_some_and(own_words_christian);

        // Steered elsewhere, only the faith of the queue holds.
        let mood = ask.mood.map(|title| Steer::Mood(title.to_owned()));
        let steer = mood.or_else(|| st.chip.clone());
        let steered = steer.is_some();
        let said_style = st.said_style.clone();

        // What the context is.
        let mut mixed = false;
        let mut track_styles: Vec<_> = songs.iter().map(|s| facts.style_of(s)).collect();
        let detected = if collection {
            let name = ctx.title.as_deref().and_then(style::from_text);
            let mut styles = shared_styles(&track_styles, name);
            if styles.is_empty() {
                track_styles = songs.iter().map(|s| facts.style_or_learned(s)).collect();
                styles = shared_styles(&track_styles, name);
            }
            let mut votes: Vec<_> = songs.iter().map(|s| facts.language(s)).collect();
            let title_says = ctx.title.as_deref().and_then(lanes::language_of_text);
            votes.push(lanes::candidate_language(title_says, None, false));
            let spoken = lanes::context_language(&votes, lanes::MIN_DECIDED_COLLECTION);
            let texts: Vec<String> = songs.iter().map(Song::text).collect();
            let dominant = crate::collection_continuation::dominant_language(&texts);
            mixed = dominant.is_none() && spoken.mixed;
            let christian = songs.iter().filter(|s| facts.seed_christian(s)).count();
            Target {
                styles,
                language: dominant.map(str::to_owned).or(spoken.code),
                christian: christian * 2 >= songs.len() || title_christian,
                ..Default::default()
            }
        } else {
            Target {
                styles: facts.style_or_learned(&songs[0]).into_iter().collect(),
                language: lanes::context_language(&[facts.language(&songs[0])], 1).code,
                christian: facts.seed_christian(&songs[0]),
                ..Default::default()
            }
        };
        let track_families: Vec<_> =
            songs.iter().zip(&track_styles).map(|(s, st)| facts.family(s, st.as_deref())).collect();

        let asked = ctx.requested.as_ref();
        let requested =
            asked.filter(|t| !t.styles.is_empty() || t.language.is_some() || t.era.is_some());
        let kids = |s: &Song| style::is_kids_content(&s.text());
        let context_kids = requested.is_some_and(|t| t.styles.contains("infantil"))
            || songs.iter().filter(|s| kids(s)).count() * 3 >= songs.len();

        // The session may have moved on from where it started.
        let learned_too =
            st.locked_styles.iter().chain(&detected.styles).any(|s| style::is_learned(s));
        let plays: Vec<session::Play> = st
            .recent_plays
            .iter()
            .map(|p| {
                let s = &p.song;
                let style = if learned_too { facts.style_or_learned(s) } else { facts.style_of(s) };
                session::Play {
                    id: s.id.clone(),
                    artist_key: name_key(s.primary()),
                    family: facts.family(s, style.as_deref()),
                    style,
                    kept: p.kept,
                    chosen: p.chosen,
                }
            })
            .collect();
        let mut styles = Styles::new();
        if requested.is_none() {
            styles = if !st.locked_styles.is_empty() {
                st.locked_styles.clone()
            } else if !detected.styles.is_empty() {
                detected.styles.clone()
            } else {
                let finished =
                    plays.iter().filter(|p| p.kept && p.chosen).filter_map(|p| p.style.clone());
                let finished: Styles = finished.filter(|s| !style::is_yielding(s)).collect();
                if finished.len() == 1 {
                    finished
                } else {
                    Styles::new()
                }
            };
            if said_style.is_none() && !steered {
                styles.extend(session::joined(&plays, &styles));
            }
            st.locked_styles = styles.clone();
        }
        let base = match requested {
            Some(t) => t.clone(),
            None => Target {
                styles,
                excluded: asked.map(|t| t.excluded.clone()).unwrap_or_default(),
                ..detected
            },
        };
        let recognised: Vec<String> = base.styles.iter().cloned().collect();
        let mut target = apply_override(base, said_style.as_ref());

        // Faith: a queue that starts Christian stays so, and one that does not is not turned into it.
        let secular_request = asked.is_some_and(|t| t.secular);
        let said_faith = st.said_faith.or(secular_request.then_some(false));
        let secular_asked = said_faith == Some(false);
        let seed_secular_now = anchor.is_some_and(|s| {
            facts.secular(s)
                || (!facts.seed_christian(s)
                    && facts.studied_secular(s)
                    && facts.faith_of(s) == Some(false))
        });
        if seed_secular_now && st.start_faith && st.said_faith.is_none() {
            st.start_faith = false;
            st.faith_seen = false;
            st.seed_faith = Some(false);
        }
        let undecided = said_faith.is_none() && !steered && !st.start_faith;
        if anchor.is_some() && requested.is_none() && undecided {
            let guess = !target.christian
                && !seed_secular_now
                && !ask.seed_pending
                && ask.site != Site::Start;
            let votes: Vec<bool> =
                st.start_artists.iter().filter_map(|a| facts.faith.of(Some(a))).collect();
            let christian = votes.iter().filter(|v| **v).count();
            if guess && mostly(christian, votes.len() - christian) {
                st.start_faith = true;
                st.faith_seen = true;
                st.seed_faith = Some(true);
            }
            for artist in items.iter().filter_map(|s| name_key(s.primary())) {
                if !st.start_artists.contains(&artist) {
                    st.start_artists.push(artist);
                }
            }
        }
        if let Some(christian) = said_faith {
            target.christian = christian;
        } else if requested.is_none() && anchor.is_some() && !seed_secular_now && st.start_faith {
            target.christian = true;
        }
        if !steered {
            st.follow = Some(Follow {
                detected: recognised,
                styles: target.styles.iter().cloned().collect(),
                christian: target.christian,
                language: target.language.clone(),
                said: said_style.clone(),
                fence: st.follow.as_ref().map(|f| f.fence).unwrap_or_default(),
            });
        }
        let fence = |st: &mut Session, fence: Fence| {
            if let Some(follow) = st.follow.as_mut().filter(|_| !steered) {
                follow.fence = fence;
            }
        };

        let is_own = |s: &Song| s.by_any_of(&own);
        let proven_christian = |s: &Song| facts.faith_of(s) == Some(true);
        let stands_down = |st: &Session| {
            let few = items.iter().filter(|s| proven_christian(s)).count() * 2 < items.len();
            let seed = if collection {
                let christian = songs.iter().filter(|s| proven_christian(s)).count();
                christian * 20 < songs.len()
                    && mostly(
                        songs.iter().filter(|s| facts.secular(s)).count(),
                        songs.iter().filter(|s| facts.christian(s)).count(),
                    )
            } else {
                seed_secular_now && !facts.seed_christian(&songs[0])
            };
            requested.is_none() && !st.faith_seen && few && seed
        };
        // With nothing to hold on to, the songs only leave for the faith or for a style just skipped.
        let free = |st: &Session| {
            let secular = secular_asked || stands_down(st);
            let rebuilt = st.faith_rebuilt && !collection;
            let keeps = |s: &&Song| {
                (!secular || !proven_christian(s) || (!rebuilt && is_own(s)))
                    && (is_own(s)
                        || steered
                        || !session::keeps_out(
                            facts.style_or_learned(s).as_deref(),
                            &st.skip_run_styles,
                            &target.styles,
                        ))
            };
            let kept: Vec<Song> = items.iter().filter(keeps).cloned().collect();
            Opened::Free((kept.len() < items.len()).then_some(kept))
        };

        let neighbours: Families =
            style::neighbour_families(&target.styles).into_iter().map(str::to_owned).collect();
        if ask.language_only
            && target.language.is_none()
            && !target.christian
            && neighbours.is_empty()
            && st.locked_families.is_empty()
        {
            fence(st, Fence::None);
            return free(st);
        }
        let gate = if ask.language_only || steered {
            Target {
                language: target.language.clone().filter(|_| !steered),
                christian: target.christian,
                ..Default::default()
            }
        } else {
            target.clone()
        };
        let seed_families = if said_style.is_some() || steered {
            Families::new()
        } else if ask.language_only {
            if neighbours.is_empty() {
                lanes::family_hint(&Styles::new(), &track_families)
            } else {
                neighbours
            }
        } else if requested.is_some() {
            Families::new()
        } else {
            let hint = lanes::family_hint(&target.styles, &track_families);
            if hint.is_empty() {
                neighbours
            } else {
                hint
            }
        };
        let mut families = seed_families.clone();
        if said_style.is_some() || steered {
            // Only the listener's word counts.
        } else if families.is_empty() && ask.language_only {
            families = st.locked_families.clone();
        } else if families.is_empty() && requested.is_none() && target.styles.is_empty() {
            if st.locked_families.is_empty() {
                let circle: HashSet<String> = own.union(ask.related).cloned().collect();
                let batch: Vec<_> = items
                    .iter()
                    .map(|s| (s.artist_names(), facts.family(s, facts.style_of(s).as_deref())))
                    .collect();
                st.locked_families = lanes::circle_families(
                    &batch,
                    &circle,
                    CONSENSUS_WINDOW,
                    CONSENSUS_MIN_KNOWN,
                    CONSENSUS_SHARE,
                );
            }
            families = st.locked_families.clone();
        }
        let lane = Lane {
            language: gate.language.clone(),
            mixed: mixed && requested.is_none(),
            christian: gate.christian,
            families,
            styles_known: !gate.styles.is_empty(),
            family_from_seed: !seed_families.is_empty(),
        };
        if !ask.language_only && !steered {
            st.lane_families = lane.families.clone();
        }
        let gate_off = !gate.active() && lane.families.is_empty() && !lane.christian;
        let known = !target.styles.is_empty();
        fence(st, fence_of(gate_off, lane.styles_known, known, !lane.families.is_empty()));
        if gate_off {
            return free(st);
        }

        let context_faith = !secular_asked
            && (gate.christian
                || if collection {
                    songs.iter().filter(|s| proven_christian(s)).count() * 20 >= songs.len()
                } else {
                    facts.seed_christian(&songs[0])
                });
        if secular_asked {
            st.faith_seen = false;
        }
        st.faith_seen |= context_faith;
        let batch_faith = !items.is_empty()
            && items.iter().filter(|s| proven_christian(s)).count() * 2 >= items.len();
        let seed_secular = if collection {
            mostly(
                songs.iter().filter(|s| facts.secular(s)).count(),
                songs.iter().filter(|s| facts.christian(s)).count(),
            )
        } else {
            facts.secular(&songs[0])
        };
        let page_secular = anchor.is_some_and(|s| {
            !facts.seed_christian(s) && facts.studied_secular(s) && facts.faith_of(s) == Some(false)
        });
        let secular_context = secular_asked
            || (requested.is_none()
                && !st.faith_seen
                && (!batch_faith || page_secular)
                && !items.is_empty()
                && (seed_secular || page_secular));
        if requested.is_none() {
            if said_faith.is_some() {
                st.seed_faith = said_faith;
            } else if st.faith_seen {
                st.seed_faith = Some(true);
            } else if seed_secular || page_secular {
                st.seed_faith = Some(false);
            }
        }

        let by_era = requested.is_none() && said_style.is_none() && !ask.language_only;
        if by_era && !st.era_decided {
            let mut seen = HashSet::new();
            let albums = songs
                .iter()
                .filter(|s| s.album_id.as_ref().is_some_and(|a| seen.insert(a.clone())));
            let years: Vec<i32> = albums.filter_map(|s| facts.year(s)).collect();
            let min_known = if collection { ERA_MIN_KNOWN } else { 1 };
            st.era_decided = years.len() >= min_known || !collection;
            st.locked_era = era_of(years, min_known);
        }
        let texts: Vec<_> = songs
            .iter()
            .map(|s| {
                (s.primary().map(str::to_owned), vec![Some(s.title.clone()), s.album_title.clone()])
            })
            .collect();
        let off_styles = st.skipped_styles.iter().filter(|(s, n)| {
            **n >= STYLE_SKIPS_TO_REJECT
                && !target.styles.contains(*s)
                && !st.confirmed_styles.contains(*s)
        });
        let mut gate = Gate {
            said: if requested.is_some() {
                continuity::said_styles(&texts, &gate.styles)
            } else {
                Said::new()
            },
            era: st.locked_era.filter(|_| by_era),
            requested: requested.is_some(),
            skipped_artists: st.skipped_artists.clone(),
            off_styles: off_styles.map(|(s, _)| s.clone()).collect(),
            skip_run_styles: st.skip_run_styles.clone(),
            judged: Vec::new(),
            vouched: HashSet::new(),
            denied: HashSet::new(),
            facts,
            ask,
            target,
            gate,
            lane,
            context_kids,
            own,
            secular_context,
            plays,
            steer,
            said_style: said_style.is_some(),
            faith_rebuilt: st.faith_rebuilt && !collection,
        };
        for song in items {
            gate.judge(song.clone(), Origin::default());
        }
        Opened::Gate(Box::new(gate))
    }

    /// Nothing the listener said takes the queue away from what it started from.
    pub fn follows_the_seed(&self) -> bool {
        self.steer.is_none() && !self.said_style
    }

    fn is_own(&self, song: &Song) -> bool {
        song.by_any_of(&self.own)
    }

    /// Judge again what was judged, after learning more about the artists.
    pub fn learn(&mut self, facts: Facts) {
        self.facts = facts;
    }

    pub fn judge(&mut self, song: Song, origin: Origin) {
        let listed = origin.listed && self.requested;
        let own = self.is_own(&song);
        let text = song.text();
        let facts = &self.facts;
        let mut said = style::from_text(&text);
        if listed {
            said = continuity::listed_text_style(said, &text, &self.gate.styles);
        }
        let artist = song.primary();
        let mut genre = style::from_genre(facts.genre(&song));
        let learned_genre = (genre.style.is_none() && genre.family.is_none())
            .then(|| style::learned_from_genre(facts.genre(&song)))
            .flatten();
        let mut learned = facts.artist_style(artist);
        if learned.is_none()
            && self.requested
            && genre == GenreInfo::default()
            && learned_genre.is_none()
        {
            learned = style::from_artist_name(artist);
        }
        let known = said
            .map(str::to_owned)
            .or(learned.clone())
            .or(genre.style.map(str::to_owned))
            .or(learned_genre.clone());
        let denied = self.requested && {
            let any = known.is_some() || genre.family.is_some();
            let titles = styles_memory::key(artist).and_then(|k| self.said.get(&k));
            continuity::list_denied(&self.gate.styles, artist, &text, any, titles)
        };
        if denied {
            self.denied.insert(song.id.clone());
        }
        let artist_key = name_key(artist);
        let skipped = |set: &HashSet<String>| artist_key.as_ref().is_some_and(|k| set.contains(k));
        let known_id = known.as_deref();
        let rejected = (!own
            && ((!self.context_kids
                && style::is_kids_content(&text)
                && !self.target.styles.contains("infantil"))
                || skipped(self.ask.rejected)
                || (self.steer.is_none()
                    && session::keeps_out(known_id, &self.skip_run_styles, &self.target.styles))
                || (self.secular_context && facts.faith_of(&song) == Some(true))))
            || skipped(&self.skipped_artists)
            || (!self.ask.language_only && known_id.is_some_and(|k| self.off_styles.contains(k)))
            || known_id.is_some_and(|k| self.target.excluded.contains(k))
            || (self.faith_rebuilt && self.secular_context && facts.faith_of(&song) == Some(true));
        let language = facts.language(&song);
        let from_search = listed && !denied;
        // A learned genre ("new:…") is compared like a learned style.
        if learned.is_none() {
            learned = learned_genre;
        }
        if learned.is_some() {
            genre.style = None;
        }
        let verdict = if rejected {
            Verdict::Off
        } else if !self.gate.active() {
            Verdict::Unknown
        } else {
            let candidate = continuity::Candidate {
                text_style: said.map(str::to_owned),
                learned_style: learned,
                genre,
                language: language.code.clone().filter(|_| language.strong),
                own_artist: own && !denied,
                from_search,
                rejected,
                year: self.gate.era.and_then(|_| facts.year(&song)),
            };
            continuity::verdict(&self.gate, &candidate)
        };
        let family = facts.family(&song, known_id);
        let evidence = facts.christian(&song);
        let revoked = origin.faith
            && !own
            && !evidence
            && facts.faith.evidence(artist).search_vouch_revoked(facts.genre(&song));
        let candidate = lanes::Candidate {
            verdict,
            language,
            christian: (evidence
                || (self.lane.christian && (origin.faith || (own && !self.faith_rebuilt))))
                && !revoked,
            generic_unknown: origin.generic && family.is_none(),
            language_only: !self.ask.language_only
                && self.gate.styles.is_empty()
                && !own
                && !from_search,
            family,
        };
        if from_search {
            self.vouched.insert(song.id.clone());
        }
        self.judged.push(Judged { song, candidate });
    }

    /// A list of songs the caller found for this very style. `false` when it mostly holds others.
    pub fn trusts_list(&self, songs: &[Song]) -> bool {
        let known: Vec<_> = songs
            .iter()
            .map(|s| self.facts.style_of(s).or_else(|| style::from_artist_name(s.primary())))
            .collect();
        !(self.requested
            && !self.gate.styles.is_empty()
            && continuity::list_is_mixed(&known, &self.gate.styles))
    }

    /// Remember what the titles of a list say about its singers.
    pub fn read_list(&mut self, songs: &[Song]) {
        if !self.requested {
            return;
        }
        let texts: Vec<_> = songs
            .iter()
            .map(|s| {
                (s.primary().map(str::to_owned), vec![Some(s.title.clone()), s.album_title.clone()])
            })
            .collect();
        for (singer, styles) in continuity::said_styles(&texts, &self.gate.styles) {
            let have = self.said.entry(singer).or_default();
            for (style, titles) in styles {
                have.entry(style).or_default().extend(titles);
            }
        }
    }

    pub fn has(&self, id: &str) -> bool {
        self.judged.iter().any(|j| j.song.id == id)
    }

    fn tier(&self, j: &Judged) -> Option<u8> {
        lanes::tier(&self.lane, &j.candidate)
    }

    /// Whether enough songs fit exactly, counting two of each artist.
    pub fn enough(&self, exempt: &HashSet<String>) -> bool {
        let wide = Lane { family_from_seed: true, ..self.lane.clone() };
        let mut per_artist: HashMap<String, usize> = HashMap::new();
        let fits = |j: &&Judged| {
            if self.ask.heard.contains(&j.song.id) {
                return false;
            }
            let alone = lanes::Candidate {
                language_only: j.candidate.language_only && self.lane.family_from_seed,
                ..j.candidate.clone()
            };
            let wider = lanes::tier(&wide, &alone);
            let fits = wider == Some(0) || (self.steer.is_some() && wider.is_some());
            if self.tier(j) != Some(0) && !fits {
                return false;
            }
            if self.ask.one_artist {
                return true;
            }
            let Some(artist) = name_key(j.song.primary()).filter(|a| !exempt.contains(a)) else {
                return true;
            };
            let n = per_artist.entry(artist).or_default();
            *n += 1;
            *n <= MAX_PER_ARTIST
        };
        self.judged.iter().filter(fits).count() >= self.ask.min_matches
    }

    /// Whether the caller may search for more songs of the lane.
    pub fn may_search(&self) -> bool {
        (!self.ask.language_only && self.steer.is_none()) || self.lane.christian
    }

    /// The words to search more songs with. `pick` chooses among several styles.
    pub fn fill_query(&self, pick: impl FnOnce(&[&String]) -> usize) -> Option<FillQuery> {
        if let Some(steer) = &self.steer {
            let search = continuity::steer_search(steer, self.target.language.as_deref());
            let faith = self.gate.christian && search.proves_faith;
            return Some(FillQuery { words: search.words?, style: None, generic: false, faith });
        }
        let named: Vec<&String> =
            self.gate.styles.iter().filter(|s| !style::is_learned(s)).collect();
        let chosen = (!named.is_empty()).then(|| named[pick(&named) % named.len()].clone());
        let language = self.gate.language.as_deref();
        let faith = self.gate.christian;
        let words = chosen
            .as_deref()
            .and_then(|s| continuity::search_query(s, language, faith, &[]))
            .or_else(|| {
                family_query(&self.lane.families, language, true)
                    .filter(|_| faith)
                    .map(str::to_owned)
            });
        let generic = words.is_none();
        let words = words.or_else(|| {
            continuity::christian_query(language).filter(|_| faith).map(str::to_owned)
        })?;
        Some(FillQuery { words, style: chosen, generic, faith })
    }

    /// Only a list for a music request teaches the style it was found with.
    pub fn implied_style<'q>(&self, query: &'q FillQuery) -> Option<&'q str> {
        query.style.as_deref().filter(|_| self.requested && !self.gate.christian)
    }

    /// Whether the seed's artists and their neighbours are worth reading.
    pub fn wants_artists(&self) -> bool {
        self.lane.christian
            || self.lane.mixed
            || self.lane.language.is_some()
            || !self.lane.families.is_empty()
            || self.lane.styles_known
    }

    pub fn christian(&self) -> bool {
        self.lane.christian
    }

    /// Whether a neighbour of the seed's artists may be from the same lane.
    pub fn artist_fits(&self, name: &str) -> bool {
        let Some(k) = name_key(Some(name)) else { return false };
        if self.skipped_artists.contains(&k) || self.ask.rejected.contains(&k) {
            return false;
        }
        let spoken = languages::language_of(&self.facts.languages, Some(name));
        if self.lane.language.is_some() && spoken.is_some() && spoken != self.lane.language {
            return false;
        }
        let known = self.facts.artist_style(Some(name));
        let family = known.as_deref().and_then(style::family_of);
        if !self.lane.families.is_empty() && family.is_some_and(|f| !self.lane.families.contains(f))
        {
            return false;
        }
        if !self.gate.styles.is_empty() && known.is_some_and(|s| !self.gate.styles.contains(&s)) {
            return false;
        }
        !(self.gate.christian && self.facts.faith.of(Some(name)) == Some(false))
    }

    /// Singers found by a Christian search about whose faith nothing is known, those of the style first.
    pub fn unknown_faith(&self, songs: &[Song]) -> Vec<String> {
        let mut unknown: Vec<&Song> = songs
            .iter()
            .filter(|s| {
                !self.is_own(s)
                    && !self.facts.christian(s)
                    && self.facts.faith.evidence(s.primary()) == Evidence::default()
            })
            .collect();
        unknown.sort_by_key(|s| {
            !self.facts.style_of(s).is_some_and(|x| self.gate.styles.contains(&x))
        });
        crate::text::distinct(
            unknown.iter().filter_map(|s| s.primary()).map(|a| a.trim().to_string()),
        )
    }

    /// Singers of the batch whose style or faith is worth asking MusicBrainz about.
    pub fn worth_asking(&self, st: &Session) -> Vec<String> {
        if self.requested {
            return Vec::new();
        }
        let named =
            self.steer.is_none() && self.target.styles.iter().any(|s| !style::is_learned(s));
        let no_style = |s: &Song| {
            named
                && style::from_text(&s.text()).is_none()
                && self.facts.artist_style(s.primary()).is_none()
                && style::from_genre(self.facts.genre(s)).style.is_none()
        };
        let no_faith = |s: &Song| {
            let e = self.facts.faith.evidence(s.primary());
            st.seed_faith.is_some()
                && (e.vote().is_none() || e.only_hints())
                && !e.strong_conflict()
        };
        let songs = self.judged.iter().map(|j| &j.song).filter(|s| !self.is_own(s));
        let (style, faith): (Vec<&Song>, Vec<&Song>) =
            songs.filter(|s| no_style(s) || no_faith(s)).partition(|s| no_style(s));
        let names = style.into_iter().chain(faith).filter_map(|s| s.primary()).map(str::to_owned);
        crate::text::distinct(names)
    }

    /// The songs that stay, the best first. `near`: artists related to the seed, by key.
    pub fn finish(mut self, near: &HashSet<String>, searched: bool, st: &mut Session) -> Vec<Song> {
        let heard: Vec<bool> =
            self.judged.iter().map(|j| self.ask.heard.contains(&j.song.id)).collect();
        let is_near = |s: &Song| self.is_own(s) || s.by_any_of(near);
        let in_style = |s: &Song| {
            self.facts.artist_style(s.primary()).is_some_and(|x| self.gate.styles.contains(&x))
        };
        let own_song = |s: &Song| !self.denied.contains(&s.id) && self.is_own(s);
        let enough = self.ask.min_matches.min(continuity::ENOUGH_TO_DROP_UNKNOWN);
        let mut vouched: HashSet<String> = HashSet::new();
        let mut dropped = HashSet::new();
        if !self.ask.language_only
            && self.steer.is_none()
            && !(self.requested && self.gate.styles.is_empty() && self.gate.language.is_none())
        {
            let step = |i: usize| self.tier(&self.judged[i]).filter(|_| !heard[i]);
            let all = 0..self.judged.len();
            let doubtful: Vec<usize> =
                all.clone().filter(|i| step(*i).is_some_and(|t| t >= 1)).collect();
            let weak: Vec<usize> = doubtful
                .iter()
                .copied()
                .filter(|i| {
                    let s = &self.judged[*i].song;
                    let fits = self.facts.artist_style(s.primary()).is_some()
                        && self.artist_fits(s.primary().unwrap_or(""));
                    step(*i).is_some_and(|t| t >= 2) && !fits && !is_near(s)
                })
                .collect();
            let steps: Vec<u8> = weak.iter().filter_map(|i| step(*i)).collect();
            let family = |i: &usize| {
                self.judged[*i]
                    .candidate
                    .family
                    .as_ref()
                    .is_some_and(|f| self.lane.families.contains(f))
            };
            let family_fit: Vec<bool> = weak.iter().map(family).collect();
            let staying = all.clone().filter(|i| step(*i).is_some() && !weak.contains(i)).count();
            let drop: HashSet<usize> = lanes::weakest_to_drop(&steps, &family_fit, staying, enough)
                .into_iter()
                .map(|n| weak[n])
                .collect();
            for i in doubtful.iter().filter(|i| !weak.contains(i)) {
                let s = &self.judged[*i].song;
                if own_song(s) || in_style(s) {
                    vouched.insert(s.id.clone());
                }
            }
            if all.filter(|i| step(*i).is_some() && !drop.contains(i)).count() >= enough {
                dropped = drop;
            }
        }
        let style_tiers: Vec<Option<u8>> = (0..self.judged.len())
            .map(|i| self.tier(&self.judged[i]).filter(|_| !heard[i] && !dropped.contains(&i)))
            .collect();
        let outside = |i: usize| {
            let s = &self.judged[i].song;
            self.era.is_some_and(|era| {
                !self.is_own(s) && self.facts.year(s).is_some_and(|y| !era.contains(y))
            })
        };
        let proven_in_era = (0..style_tiers.len())
            .filter(|i| style_tiers[*i].is_some_and(|t| t <= 1) && !outside(*i))
            .count();
        let tiers: Vec<Option<u8>> = if proven_in_era >= ERA_MIN_IN_ERA {
            let later = |(i, t): (usize, &Option<u8>)| {
                t.map(|t| {
                    if !outside(i) {
                        t
                    } else if t <= 1 {
                        t + 1
                    } else {
                        lanes::MAX_TIER
                    }
                })
            };
            style_tiers.iter().enumerate().map(later).collect()
        } else {
            style_tiers.clone()
        };
        let whole = self.ask.language_only || self.steer.is_some();
        let enough = if whole { usize::MAX } else { enough };
        let faith: Vec<bool> =
            self.judged.iter().map(|j| self.lane.christian && j.candidate.christian).collect();
        let mut kept =
            lanes::cap_unproven(lanes::choose(&tiers, &faith, enough), |i| tiers[*i], enough);
        if self.lane.styles_known && !whole && self.ask.site != Site::Override {
            let from_start = |i: &usize| {
                let s = &self.judged[*i].song;
                vouched.contains(&s.id) || own_song(s) || (is_near(s) && in_style(s))
            };
            let spare: Vec<usize> = (0..tiers.len())
                .filter(|i| style_tiers[*i].is_some() && from_start(i) && !kept.contains(i))
                .collect();
            let hold =
                self.ask.site == Site::Append && holds_style(&self.gate.styles, self.ask.added);
            kept = lanes::keep_style(kept, |i| style_tiers[*i], from_start, &spare, hold);
        }
        let narrows = searched || self.ask.site == Site::Start;
        if !near.is_empty()
            && self.follows_the_seed()
            && self.gate.styles.is_empty()
            && !self.lane.families.is_empty()
            && narrows
        {
            let song = |i: &usize| &self.judged[*i].song;
            let close: Vec<usize> =
                kept.iter().copied().filter(|i| is_near(song(i)) && !heard[*i]).collect();
            if close.iter().filter(|i| song(i).by_any_of(near)).count() >= continuity::MIN_MATCHES {
                kept = close;
            }
        }
        if !self.requested && self.steer.is_none() && !st.faith_rebuilt {
            let plays: Vec<session::Play> =
                self.plays.iter().filter(|p| !p.id.contains(':')).cloned().collect();
            st.kept_seeds =
                session::kept_seeds(&plays, &self.target.styles, &self.lane.families, &self.own);
        }
        let mut songs: Vec<Option<Song>> = self.judged.drain(..).map(|j| Some(j.song)).collect();
        let kept: Vec<Song> = kept.into_iter().filter_map(|i| songs[i].take()).collect();
        st.gated.extend(kept.iter().map(|s| s.id.clone()));
        kept
    }
}

/// The queued songs that have to leave after learning more: of another style, or of the other faith.
/// `queued`: only songs Aura added.
pub fn no_longer_fit(
    facts: &Facts,
    queued: &[Song],
    own: &HashSet<String>,
    st: &Session,
) -> HashSet<String> {
    let rows: Vec<session::Queued> = queued
        .iter()
        .map(|s| session::Queued {
            id: s.id.clone(),
            style: facts.style_or_learned(s),
            own_artist: s.by_any_of(own),
        })
        .collect();
    let mut out = if st.chip.is_some() {
        HashSet::new()
    } else {
        session::off_style_queued(&rows, &st.applied(st.locked_styles.clone()))
    };
    let skipped = |q: &&session::Queued| {
        st.chip.is_none()
            && !q.own_artist
            && session::keeps_out(q.style.as_deref(), &st.skip_run_styles, &Styles::new())
    };
    out.extend(rows.iter().filter(skipped).map(|q| q.id.clone()));
    let revoked = |s: &&Song| {
        if s.by_any_of(own) {
            return false;
        }
        let said = genre_lane::lane_of(&[Some(&s.text())]) == Some(CHRISTIAN);
        let evidence = facts.faith.evidence(s.primary());
        let christian = st.follow.as_ref().is_some_and(|f| f.christian);
        (st.start_faith && st.said_faith.is_none() && evidence.vote() == Some(false))
            || (christian && !said && evidence.search_vouch_revoked(facts.genre(s)))
    };
    out.extend(queued.iter().filter(revoked).map(|s| s.id.clone()));
    out
}

/// The queued songs by singers known to be Christian, which leave a queue the listener said is not.
pub fn proven_christian(facts: &Facts, queued: &[Song], own: &HashSet<String>) -> HashSet<String> {
    let out = queued.iter().filter(|s| !s.by_any_of(own) && facts.faith_of(s) == Some(true));
    out.map(|s| s.id.clone()).collect()
}

/// Queued songs whose faith is not the seed's, which rank last.
pub fn off_faith(facts: &Facts, songs: &[Song], seed_faith: Option<bool>) -> HashSet<String> {
    let Some(christian) = seed_faith else { return HashSet::new() };
    let off = |s: &&Song| match facts.faith_of(s) {
        Some(true) => !christian,
        Some(false) => christian && genre_lane::lane_of(&[Some(&s.text())]) != Some(CHRISTIAN),
        None => false,
    };
    songs.iter().filter(off).map(|s| s.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Artist;

    fn song(id: &str, title: &str, singer: &str) -> Song {
        let artists = vec![Artist { id: Some(format!("UC{singer}")), name: singer.into() }];
        Song { id: id.into(), title: title.into(), artists, ..Song::default() }
    }

    fn facts() -> Facts {
        let genres = [
            ("salsero", "Salsa y Tropical"),
            ("salsera", "Salsa y Tropical"),
            ("urbano", "Reggaeton"),
            ("rockero", "Rock"),
            ("salmista", "Christian & Gospel"),
            ("adorador", "Christian & Gospel"),
        ];
        let genres: Genres = genres.map(|(a, g)| (a.to_owned(), g.to_owned())).into();
        let faith = Sources { itunes_albums: genres.clone(), ..Sources::default() };
        Facts { genres, faith, ..Facts::default() }
    }

    fn admitted(anchor: Song, found: &[Song]) -> Vec<String> {
        let nobody = HashSet::new();
        let ask = Ask {
            site: Site::Append,
            min_matches: 3,
            language_only: false,
            seed_pending: false,
            rejected: &nobody,
            related: &nobody,
            heard: &nobody,
            added: 0,
            mood: None,
            one_artist: false,
        };
        let ctx = Context { anchor: Some(anchor), ..Context::default() };
        let mut st = Session::default();
        let Opened::Gate(gate) = Gate::open(facts(), ask, &ctx, found, &mut st) else {
            panic!("the style of the seed is known");
        };
        gate.finish(&nobody, true, &mut st).into_iter().map(|s| s.id).collect()
    }

    #[test]
    fn a_salsa_queue_lets_in_salsa_only() {
        let found = [
            song("s1", "Salsa de la noche", "Salsera"),
            song("s2", "Mi salsa", "Salsero"),
            song("s3", "Salsa de la calle", "Otro"),
            song("r1", "Reggaeton viejo", "Urbano"),
            song("k1", "Heavy metal night", "Rockero"),
        ];
        let ids = admitted(song("seed", "Salsa de amor", "Salsero"), &found);
        assert!(ids.contains(&"s1".into()) && ids.contains(&"s3".into()), "{ids:?}");
        assert!(!ids.contains(&"r1".into()) && !ids.contains(&"k1".into()), "{ids:?}");
    }

    #[test]
    fn a_christian_queue_lets_in_christian_music_only() {
        let found = [
            song("c1", "Adoración a mi Dios", "Adorador"),
            song("c2", "Alabanza a Jesús", "Salmista"),
            song("x1", "Fuego en la disco", "Urbano"),
            song("x2", "Perreo toda la noche", "Rockero"),
        ];
        let ids = admitted(song("seed", "Adoración a Cristo", "Salmista"), &found);
        assert!(ids.contains(&"c1".into()), "{ids:?}");
        assert!(!ids.contains(&"x1".into()) && !ids.contains(&"x2".into()), "{ids:?}");
    }

    #[test]
    fn two_quick_skips_of_one_style_rule_it_out() {
        let mut st = Session::default();
        let (a, b) = (song("a", "Reggaeton uno", "X"), song("b", "Reggaeton dos", "Y"));
        assert!(st.song_ended(&a, End::EarlySkip, false, false, false).skip_run.is_empty());
        let run = st.song_ended(&b, End::EarlySkip, false, false, false).skip_run;
        let out = st.exclude_skip_run(&facts(), &run, &[], &Styles::new());
        assert_eq!(out.as_deref(), Some("reggaeton"));
        let asked = Styles::from(["reggaeton".to_owned()]);
        assert_eq!(Session::default().exclude_skip_run(&facts(), &run, &[], &asked), None);
    }
}
