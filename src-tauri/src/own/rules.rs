//! Playlists that fill themselves: rules over the user's own music, asked again every time the list
//! is looked at. What is kept of one is its name and its rules, never its songs.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::Emitter;

use super::{fold, Ask, Index, Source, View, FACES, LOSSLESS, NONE};
use crate::db::Db;
use crate::local::ARTIST_PREFIX;
use crate::own_marks::{Marked, Marks};
use crate::state::AppState;

/// Two of the same kind are either of them (salsa or merengue); different ones are all of them. What
/// was done with a song always counts whole: liked, and not heard for months.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "lowercase")]
pub enum Rule {
    /// By the id of its card. The name is for the sentence: the card may be gone.
    Genre {
        id: String,
        #[serde(default)]
        name: String,
    },
    Artist {
        id: String,
        #[serde(default)]
        name: String,
    },
    /// "hires", "lossless", or a format as the songs say it: "FLAC".
    Sound {
        is: String,
    },
    Years {
        from: u16,
        to: u16,
    },
    /// In the last so many days.
    Added {
        days: i64,
    },
    Done {
        what: Done,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Done {
    Liked,
    /// Listened to a lot, or never.
    Often,
    Never,
    /// Heard this month, or not for half a year after having been.
    Lately,
    Forgotten,
}

const DAY: i64 = 86_400;
const LATELY: i64 = 30 * DAY;
const FORGOTTEN: i64 = 180 * DAY;
const OFTEN: u32 = 5;

impl Done {
    fn fits(self, m: Marked, now: i64) -> bool {
        match self {
            Done::Liked => m.liked.is_some(),
            Done::Often => m.plays >= OFTEN,
            Done::Never => m.plays == 0,
            Done::Lately => m.plays > 0 && m.last >= now - LATELY,
            Done::Forgotten => m.plays > 0 && m.last < now - FORGOTTEN,
        }
    }
}

impl Rule {
    pub(super) fn by_marks(&self) -> bool {
        matches!(self, Rule::Done { .. })
    }
}

impl Index {
    /// Leave in `rows` what the rules say.
    pub(super) fn keep_ruled(&self, rows: &mut Vec<u32>, rules: &[Rule], marks: &Marks, now: i64) {
        // Of each kind, what any of its rules lets through.
        let mut genres: Option<Vec<bool>> = None;
        let mut artists: Option<Vec<bool>> = None;
        let mut done: Vec<Done> = Vec::new();
        let (mut sounds, mut years, mut since) = (Vec::new(), Vec::new(), None::<i64>);
        let nothing = || vec![false; self.songs.len()];
        for rule in rules {
            match rule {
                Rule::Genre { id, .. } => {
                    let there = genres.get_or_insert_with(nothing);
                    if let Some(g) = self.genres.iter().position(|g| g.id == *id) {
                        self.of_genre[g].iter().for_each(|i| there[*i as usize] = true);
                    }
                }
                Rule::Artist { id, .. } => {
                    let there = artists.get_or_insert_with(nothing);
                    let name = id.strip_prefix(ARTIST_PREFIX).map(fold);
                    let named = |g: &super::Group| g.id == *id || Some(&g.folded) == name.as_ref();
                    let Some(a) = self.artists.iter().position(named) else { continue };
                    for (i, e) in self.songs.iter().enumerate() {
                        there[i] |= e.artist == a as u32;
                    }
                    self.guest_on[a].iter().for_each(|i| there[*i as usize] = true);
                }
                Rule::Sound { is } => sounds.push(is.as_str()),
                Rule::Years { from, to } => years.push((*from.min(to), *from.max(to))),
                Rule::Added { days } => {
                    // The longest of them holds the others.
                    let from = now - days.clamp(&0, &36_500) * DAY;
                    since = Some(since.map_or(from, |s: i64| s.min(from)));
                }
                Rule::Done { what } => done.push(*what),
            }
        }
        let sounds_like = |i: u32, is: &str| {
            let e = &self.songs[i as usize];
            match is {
                "hires" => e.hires,
                "lossless" => e.quality >= LOSSLESS,
                format => self.formats[e.format as usize].eq_ignore_ascii_case(format),
            }
        };
        rows.retain(|i| {
            let e = &self.songs[*i as usize];
            genres.as_ref().is_none_or(|g| g[*i as usize])
                && artists.as_ref().is_none_or(|a| a[*i as usize])
                && (sounds.is_empty() || sounds.iter().any(|s| sounds_like(*i, s)))
                && (years.is_empty() || years.iter().any(|(a, b)| (*a..=*b).contains(&e.year)))
                && since.is_none_or(|s| e.added >= s)
                && done.iter().all(|d| d.fits(self.marked(marks, *i), now))
        });
    }
}

// --- the lists ------------------------------------------------------------------------------------------

/// All of them, in one setting. It goes in the user's backup (backup.rs), and one with parts adds
/// its lists to these by their ids.
pub const KEY: &str = "own_auto_lists";
const MOST: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoList {
    #[serde(default)]
    pub id: String,
    pub source: Source,
    pub title: String,
    pub rules: Vec<Rule>,
}

pub fn lists(db: &Db) -> Vec<AutoList> {
    // One at a time: a rule this version doesn't know takes only its own list away.
    let kept: Vec<serde_json::Value> =
        db.get_setting(KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    kept.into_iter().filter_map(|l| serde_json::from_value(l).ok()).collect()
}

/// Change the list `id`, leaving those this version can't read as they are.
fn put(db: &Db, id: &str, list: Option<&AutoList>) -> Result<(), String> {
    let mut kept: Vec<serde_json::Value> =
        db.get_setting(KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let at = kept.iter().position(|l| l["id"] == id);
    let new = list.map(|l| serde_json::to_value(l).map_err(|e| e.to_string())).transpose()?;
    match (at, new) {
        (Some(at), Some(new)) => kept[at] = new,
        (Some(at), None) => drop(kept.remove(at)),
        (None, Some(_)) if kept.len() >= MOST => return Err("too many".into()),
        (None, Some(new)) => kept.insert(0, new),
        (None, None) => {}
    }
    db.set_setting(KEY, &serde_json::Value::from(kept).to_string());
    Ok(())
}

/// A list as its tile shows it.
#[derive(Debug, Serialize)]
pub struct AutoCard {
    #[serde(flatten)]
    list: AutoList,
    songs: usize,
    faces: Vec<String>,
}

type St<'a> = tauri::State<'a, Arc<AppState>>;

#[tauri::command]
pub async fn own_auto_lists(state: St<'_>, source: Source) -> Result<Vec<AutoCard>, String> {
    let st = state.inner().clone();
    let all: Vec<AutoList> = lists(&st.db).into_iter().filter(|l| l.source == source).collect();
    if all.is_empty() {
        return Ok(Vec::new());
    }
    let index = state.own.index(&state, source).await;
    let work = move || {
        let marks = match all.iter().any(|l| l.rules.iter().any(Rule::by_marks)) {
            true => Marks::read(&st.db, source),
            false => Marks::default(),
        };
        let card = |list: AutoList| {
            let ask = Ask { rules: list.rules.clone(), ..Ask::all(source, View::Songs) };
            let rows = index.left(&ask, &marks);
            let mut albums: Vec<u32> = Vec::new();
            for i in &rows {
                let album = index.songs[*i as usize].album;
                if album != NONE
                    && !albums.contains(&album)
                    && index.albums[album as usize].cover.is_some()
                {
                    albums.push(album);
                    if albums.len() == FACES {
                        break;
                    }
                }
            }
            let cover = |a: u32| index.albums[a as usize].cover.clone();
            let faces = albums.into_iter().filter_map(cover).collect();
            AutoCard { list, songs: rows.len(), faces }
        };
        all.into_iter().map(card).collect()
    };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())
}

/// One of them, to open its page. `None` when it was deleted.
#[tauri::command]
pub async fn own_auto_list(state: St<'_>, id: String) -> Result<Option<AutoList>, String> {
    Ok(lists(&state.db).into_iter().find(|l| l.id == id))
}

/// Make a list, or change the one with its id. Answers the id.
#[tauri::command]
pub async fn own_auto_save(state: St<'_>, mut list: AutoList) -> Result<String, String> {
    list.title = list.title.trim().to_owned();
    if list.title.is_empty() || list.rules.is_empty() {
        return Err("empty".into());
    }
    if list.id.is_empty() {
        list.id = format!("{:016x}", rand::random::<u64>());
    }
    put(&state.db, &list.id, Some(&list))?;
    let _ = state.app.emit("own-auto-lists", ());
    Ok(list.id)
}

#[tauri::command]
pub async fn own_auto_delete(state: St<'_>, id: String) -> Result<(), String> {
    put(&state.db, &id, None)?;
    let _ = state.app.emit("own-auto-lists", ());
    Ok(())
}

/// The formats there are songs in, the ones with most first.
#[tauri::command]
pub async fn own_formats(state: St<'_>, source: Source) -> Result<Vec<String>, String> {
    Ok(state.own.index(&state, source).await.formats_by_songs())
}

impl Index {
    fn formats_by_songs(&self) -> Vec<String> {
        let mut count = vec![0usize; self.formats.len()];
        self.songs.iter().for_each(|e| count[e.format as usize] += 1);
        let mut order: Vec<usize> =
            (0..count.len()).filter(|i| count[*i] > 0 && !self.formats[*i].is_empty()).collect();
        order.sort_by_key(|i| std::cmp::Reverse(count[*i]));
        order.into_iter().map(|i| self.formats[i].clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ask, collection, Bench};
    use super::*;

    fn rules(json: serde_json::Value) -> Vec<Rule> {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_list_holds_what_its_rules_say() {
        let b = Bench::new(collection().0);
        let of = |json| b.names(&Ask { rules: rules(json), ..ask(View::Songs) });
        let all = ["Ángel", "Candy", "Malamente", "Saoko", "zeta"];
        assert_eq!(of(serde_json::json!([])), all);
        let pop = serde_json::json!({ "by": "genre", "id": "pop" });
        assert_eq!(of(serde_json::json!([pop])), ["Malamente", "Saoko"]);
        let flac = serde_json::json!({ "by": "sound", "is": "flac" });
        assert_eq!(of(serde_json::json!([pop, flac])), ["Saoko"], "both");
        let mp3 = serde_json::json!({ "by": "sound", "is": "MP3" });
        assert_eq!(of(serde_json::json!([flac, mp3])), ["Malamente", "Saoko"], "either");
        assert_eq!(of(serde_json::json!([{ "by": "years", "from": 2020, "to": 2029 }])), ["Saoko"]);
        let guest = serde_json::json!([{ "by": "artist", "id": format!("{ARTIST_PREFIX}Otra") }]);
        assert_eq!(of(guest), ["Candy"]);
        assert!(of(serde_json::json!([{ "by": "genre", "id": "gone" }])).is_empty());
        assert!(of(serde_json::json!([{ "by": "added", "days": 7 }])).is_empty());
        assert_eq!(of(serde_json::json!([{ "by": "done", "what": "never" }])), all);
        assert_eq!(b.index.formats_by_songs().len(), 2);
    }

    #[test]
    fn what_was_done_counts_by_how_much_and_when() {
        let now = 1_000 * DAY;
        let m = |plays, days_ago| Marked { plays, last: now - days_ago * DAY, ..Marked::default() };
        assert!(Done::Often.fits(m(5, 1), now) && !Done::Often.fits(m(4, 1), now));
        assert!(Done::Lately.fits(m(1, 29), now) && !Done::Lately.fits(m(1, 31), now));
        assert!(Done::Forgotten.fits(m(1, 200), now) && !Done::Forgotten.fits(m(0, 200), now));
        assert!(Done::Never.fits(Marked::default(), now));
    }

    #[test]
    fn lists_are_kept_changed_and_deleted() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        db.set_setting(KEY, r#"[{"id":"x","from":"a later version"}]"#);
        let mut list = AutoList {
            id: "a".into(),
            source: Source::Cloud,
            title: "Salsa".into(),
            rules: vec![Rule::Genre { id: "salsa".into(), name: "Salsa".into() }],
        };
        put(&db, "a", Some(&list)).unwrap();
        assert_eq!(lists(&db), [list.clone()]);
        list.title = "Salsa en FLAC".into();
        put(&db, "a", Some(&list)).unwrap();
        assert_eq!(lists(&db), [list]);
        put(&db, "a", None).unwrap();
        assert!(lists(&db).is_empty());
        assert!(db.get_setting(KEY).unwrap().contains("a later version"));
    }
}
