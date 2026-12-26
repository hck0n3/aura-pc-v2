//! What the listener says about the queue: the mood or the radio it should turn to, the style, the
//! faith and the moment it should keep to. Port of `selectAutoplayChip`, `setExactStyleOverride`,
//! `setExactFaithOverride`, `rebuildQueueForFaith` and `refreshStylePreview`.

use std::collections::HashSet;
use std::sync::Arc;

use aura_reco::exact_style::{proven_christian, Follow, Site};
use aura_reco::ranking::Focus;
use aura_reco::session_moment::Moment;
use aura_reco::style_continuity::{Override, Steer, MIN_MATCHES};
use aura_reco::types::Song;
use aura_reco::{exact_style, music_style};
use innertube::models::metadata::SongItem;
use serde::{Deserialize, Serialize};

use super::gate::Pass;
use super::rank::Shape;
use super::sources::Failed;
use super::{lock, Event, QueueMemory, RadioCursor, SmartQueue, View};
use crate::music_facts::{self, now_ms};
use crate::taste::{self, song_of};

/// How many songs of a list tell what it is about before it is judged.
const PREVIEW_SONGS: usize = 60;
const PREVIEW_LOOKUPS: usize = 3;
const CHIPS_OF_A_KIND: usize = 5;

/// Whether someone who reads the app in this language can read the label: other people's playlists
/// come with names in any script.
fn readable(label: &str, locale: &str) -> bool {
    const OTHER_SCRIPTS: [&str; 13] =
        ["ar", "bg", "he", "ja", "ko", "ml", "ru", "si", "ta", "th", "uk", "zh", "hi"];
    let language = locale.split(['_', '-']).next().unwrap_or_default();
    OTHER_SCRIPTS.contains(&language)
        || !label.chars().any(|c| c.is_alphabetic() && c > '\u{24F}')
        || label.chars().filter(char::is_ascii_alphabetic).count() * 2
            > label.chars().filter(|c| c.is_alphabetic()).count()
}

/// A mood of YouTube's Home page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mood {
    pub params: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChipKind {
    /// What goes with the song playing.
    Related,
    Artist,
    Mix,
}

/// A radio the queue can be turned to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chip {
    pub kind: ChipKind,
    #[serde(default)]
    pub label: String,
    /// The radio's playlist. The song playing says which one, for [`ChipKind::Related`].
    #[serde(default)]
    pub radio: Option<String>,
}

impl Chip {
    fn related() -> Self {
        Self { kind: ChipKind::Related, label: String::new(), radio: None }
    }

    fn steer(&self) -> Option<Steer> {
        match self.kind {
            ChipKind::Related => None,
            ChipKind::Artist => Some(Steer::Artist(self.label.clone())),
            ChipKind::Mix => Some(Steer::Mix(self.label.clone())),
        }
    }
}

/// A style and the name a person reads.
#[derive(Debug, Serialize)]
pub struct StyleName {
    pub id: String,
    pub name: String,
}

/// Everything the listener can see and change about where the queue goes.
#[derive(Debug, Serialize)]
pub struct Steering {
    pub follow: Option<Follow>,
    pub moment: Option<Moment>,
    pub focus: Focus,
    /// From A to Z.
    pub styles: Vec<StyleName>,
    pub chip: Chip,
}

impl QueueMemory {
    /// The singer whose radio the listener chose.
    pub(super) fn chip_artist(&self) -> Option<String> {
        match &self.state().session.chip {
            Some(Steer::Artist(name)) => Some(name.clone()),
            _ => None,
        }
    }

    /// The radio goes on from here, unless the queue was made again meanwhile.
    pub(super) fn move_radio(&self, rebuilds: u32, cursor: RadioCursor) -> bool {
        let mut st = self.state();
        let same = st.rebuilds == rebuilds;
        if same {
            st.radio = Some(cursor);
        }
        same
    }
}

impl SmartQueue {
    pub(super) fn mood(&self) -> Option<Mood> {
        lock(&self.mood).clone()
    }

    /// The mood the listener opened on the Home page, or none. The next songs are of it.
    pub fn set_mood(&self, mood: Option<Mood>) {
        *lock(&self.mood) = mood;
        if let Some(mem) = self.memory() {
            mem.state().empty_for = None;
        }
    }

    /// The queue goes somewhere else than what it started from.
    pub(super) fn steered(&self, mem: &QueueMemory) -> bool {
        lock(&self.mood).is_some() || mem.state().session.chip.is_some()
    }

    pub(super) async fn songs_of_mood(&self, mood: &Mood) -> Result<Vec<SongItem>, Failed> {
        self.it.mood_songs(self.client(), &mood.params).await.map_err(|_| Failed)
    }

    /// The radios offered for the song playing.
    pub async fn chips(&self, playing: &str) -> Vec<Chip> {
        let mut known = self.chips.lock().await;
        if let Some((_, chips)) = known.as_ref().filter(|(of, _)| of == playing) {
            return chips.clone();
        }
        let mut chips = vec![Chip::related()];
        if super::sources::is_youtube(playing) {
            let Ok(radios) = self.it.related_radios(self.client(), playing).await else {
                return chips; // asked again the next time
            };
            let disliked = taste::dislikes(&self.db);
            let locale = self.db.get_setting("locale").unwrap_or_default();
            let of = |list: Vec<innertube::RadioCard>, kind, hidden: &dyn Fn(&str) -> bool| {
                let cards =
                    list.into_iter().filter(|c| !hidden(&c.id) && readable(&c.title, &locale));
                let cards = cards.take(CHIPS_OF_A_KIND);
                cards
                    .map(|c| Chip { kind, label: c.title, radio: Some(c.radio) })
                    .collect::<Vec<_>>()
            };
            chips.extend(of(radios.artists, ChipKind::Artist, &|id| disliked.artists.contains(id)));
            chips
                .extend(of(radios.playlists, ChipKind::Mix, &|id| disliked.playlists.contains(id)));
        }
        *known = Some((playing.to_owned(), chips.clone()));
        chips
    }

    /// Turn the queue to this radio: the songs that take the place of what was coming. `kept`: how
    /// many of the upcoming ones stay before them, those the listener put there. Hold
    /// [`QueueMemory::turn`].
    pub async fn turn_to(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        view: &View,
        kept: Vec<SongItem>,
        chip: Chip,
    ) -> Option<Vec<SongItem>> {
        let (items, cursor) = match &chip.radio {
            Some(playlist) => self.radio_of(playlist).await.ok()?,
            None => {
                let seed = self.youtube_id(mem, view.current()).await?;
                self.radio(&seed).await.ok()?
            }
        };
        let playing = song_of(view.current());
        let items: Vec<SongItem> = items
            .into_iter()
            .filter(|i| i.video_id != playing.id && !self.is_unavailable(&i.video_id))
            .collect();
        if items.is_empty() || mem.is_replaced() {
            return None;
        }
        let (before, rebuilds) = {
            let mut st = mem.state();
            let steer = chip.steer();
            let off = std::mem::replace(&mut st.off_context, steer.is_some());
            let was = std::mem::replace(&mut st.session.chip, steer);
            ((was, off, st.chip.replace(chip)), st.rebuilds)
        };
        let songs = self.turned(mem, view, kept, items, &playing).await;
        let mut st = mem.state();
        if mem.is_replaced() || st.rebuilds != rebuilds || songs.is_empty() {
            (st.session.chip, st.off_context, st.chip) = before;
            return None;
        }
        st.radio = Some(cursor);
        st.empty_for = None;
        drop(st);
        self.land(mem, songs)
    }

    async fn turned(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        view: &View,
        kept: Vec<SongItem>,
        items: Vec<SongItem>,
        playing: &Song,
    ) -> Vec<SongItem> {
        let heard = self.heard(&view.items).await;
        let pass = Pass {
            site: Site::Peek,
            min_matches: MIN_MATCHES,
            search: true,
            language_only: false,
            parked: false,
            mood: None,
            heard: &heard,
            playing,
        };
        let items = self.styled(mem, items.clone(), pass).await.unwrap_or(items);
        if items.is_empty() {
            return items;
        }
        let mut before = view.clone();
        before.items.truncate(view.at + 1);
        before.items.extend(kept);
        self.in_order(mem, &before, items, &heard, &Shape::default()).await
    }

    /// What the queue follows, to be shown.
    pub fn steering(self: &Arc<Self>, mem: &Arc<QueueMemory>) -> Steering {
        let judged = mem.state().session.follow.clone();
        let follow = judged.or_else(|| self.preview(mem));
        let said = follow.as_ref().and_then(|f| match &f.said {
            Some(Override::Exact(style)) => Some(style.as_str()),
            _ => None,
        });
        let learned = follow
            .iter()
            .flat_map(|f| f.detected.iter().chain(&f.styles).map(String::as_str))
            .chain(said);
        let styles = music_style::picker_order(learned)
            .into_iter()
            .map(|id| StyleName { name: music_style::display_name(&id), id })
            .collect();
        Steering {
            styles,
            follow,
            moment: lock(&self.listening).moment.moment(),
            focus: self.focus(),
            chip: mem.state().chip.clone().unwrap_or_else(Chip::related),
        }
    }

    /// A list is only judged near its end; until then this is what is recognised of it.
    fn preview(self: &Arc<Self>, mem: &Arc<QueueMemory>) -> Option<Follow> {
        if self.steered(mem) {
            return None;
        }
        let cx = mem.context();
        let songs: Vec<Song> = match &cx.anchor {
            Some(anchor) => vec![anchor.clone()],
            None => {
                let step = cx.pool.len().div_ceil(PREVIEW_SONGS).max(1);
                cx.pool.iter().step_by(step).cloned().collect()
            }
        };
        let follow = mem.state().session.preview(&self.facts(), &songs, cx.title.as_deref())?;
        if !std::mem::replace(&mut mem.state().preview_studied, true) {
            let mut seen = HashSet::new();
            let singers: Vec<String> = songs
                .iter()
                .filter_map(|s| s.primary().map(str::to_owned))
                .filter(|a| seen.insert(aura_reco::types::key(a)))
                .collect();
            let mut unknown = music_facts::without_genre(&self.db, &singers);
            unknown.truncate(PREVIEW_LOOKUPS);
            if !unknown.is_empty() {
                let me = self.clone();
                tokio::spawn(async move {
                    music_facts::enrich_genres(&me.db, &unknown).await;
                    let _ = me.events.send(Event::Steering);
                });
            }
        }
        Some(follow)
    }

    /// The listener chose the moment, or said there is none.
    pub fn choose_moment(&self, moment: Option<Moment>) {
        lock(&self.listening).moment.choose(moment, now_ms());
    }

    /// The listener corrected the style. `None`: back to what was recognised. Naming one also
    /// teaches it about the singer the queue is about.
    pub fn say_style(&self, mem: &QueueMemory, playing: Option<&SongItem>, said: Option<Override>) {
        mem.state().session.say_style(said.clone());
        let Some(Override::Exact(style)) = said else { return };
        let song = mem.context().anchor.or_else(|| playing.map(song_of));
        let artist = song.and_then(|s| s.primary().map(str::to_owned));
        if let Some(artist) = artist.filter(|_| !music_style::is_learned(&style)) {
            // Twice: one word alone does not decide a singer's style.
            let twice = [(artist.clone(), style.clone()), (artist, style)];
            music_facts::learn_styles(&self.db, &twice, &[None, None]);
        }
    }

    /// The listener said whether the queue is Christian, and so its singer.
    pub fn say_faith(&self, mem: &QueueMemory, christian: bool) {
        mem.state().session.say_faith(christian);
        let cx = mem.context();
        if let Some(artist) = cx.anchor.as_ref().filter(|_| !cx.collection()) {
            if let Some(artist) = artist.primary() {
                music_facts::record_user_faith(&self.db, artist, christian);
            }
        }
    }

    /// The queued songs that do not fit what the listener just said.
    pub async fn unfit(
        self: &Arc<Self>,
        mem: &Arc<QueueMemory>,
        playing: &SongItem,
        upcoming: &[SongItem],
    ) -> HashSet<String> {
        let tail: Vec<SongItem> = {
            let st = mem.state();
            upcoming.iter().filter(|i| st.session.gated.contains(&i.video_id)).cloned().collect()
        };
        let mut out = HashSet::new();
        if !tail.is_empty() {
            let heard = self.heard(&[]).await;
            let playing = song_of(playing);
            let pass = Pass {
                site: Site::Override,
                min_matches: usize::MAX,
                search: false,
                language_only: false,
                parked: false,
                mood: None,
                heard: &heard,
                playing: &playing,
            };
            if let Some(kept) = self.styled(mem, tail.clone(), pass).await {
                let kept: HashSet<String> = kept.into_iter().map(|i| i.video_id).collect();
                out.extend(tail.into_iter().map(|i| i.video_id).filter(|id| !kept.contains(id)));
            }
        }
        if mem.state().session.said_faith == Some(false) {
            let smart: Vec<Song> =
                upcoming.iter().filter(|i| mem.is_smart(&i.video_id)).map(song_of).collect();
            out.extend(proven_christian(&self.facts(), &smart, &mem.context().own_artists()));
        }
        out
    }

    /// The listener wants this queue made again with Christian music, or without it. What Aura
    /// queued has to go; what is being looked for now is thrown away.
    pub fn rebuild_for(&self, mem: &QueueMemory, christian: bool) {
        let mut st = mem.state();
        let session: &mut exact_style::Session = &mut st.session;
        session.say_faith(christian);
        session.faith_rebuilt = true;
        session.kept_seeds.clear();
        st.rebuilds += 1;
        st.fallback_landed = true;
        st.radio = None;
        st.empty_for = None;
    }
}

#[cfg(test)]
mod tests {
    use super::readable;

    #[test]
    fn a_radio_is_offered_in_a_script_the_listener_reads() {
        assert!(readable("Música para correr", "es"));
        assert!(readable("Los 90 ★", "es"));
        assert!(readable("BTS 방탄소년단 best songs", "es"));
        assert!(!readable("運動背景音樂", "es"));
        assert!(!readable("اغاني مليار مشاهدة", "en"));
        assert!(readable("運動背景音樂", "zh_Hant"));
    }
}
