//! The songs the user has more than one file of: which files, where each one is, and which sounds
//! best. It only tells; nothing here deletes.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;

use super::{Answer, Index, Line, SongRow, Source, View, NONE, OLD};
use crate::local::SONG_PREFIX;
use crate::local_web::title_key;
use crate::state::AppState;

/// Between two files of one recording: the silence at the end, or how each was ripped.
const SLACK: u32 = 3;

impl Index {
    /// The songs with several files, by name, and in each the best one first.
    fn twice(&self) -> Vec<Vec<u32>> {
        let mut same: HashMap<(String, u32), Vec<u32>> = HashMap::new();
        for (i, e) in self.songs.iter().enumerate() {
            // Without its length there is no telling a song from another version of it.
            if e.download || e.secs == 0 {
                continue;
            }
            let artist = &self.artists[e.artist as usize].folded;
            let key = title_key(self.title(i as u32), artist);
            same.entry((key, e.artist)).or_default().push(i as u32);
        }
        let e = |i: &u32| &self.songs[*i as usize];
        let mut out: Vec<Vec<u32>> = Vec::new();
        for mut songs in same.into_values().filter(|s| s.len() > 1) {
            songs.sort_by_key(|i| e(i).secs);
            let mut from = 0;
            for at in 1..=songs.len() {
                if at < songs.len() && e(&songs[at]).secs - e(&songs[from]).secs <= SLACK {
                    continue;
                }
                if at - from > 1 {
                    let mut group = songs[from..at].to_vec();
                    group.sort_by_key(|i| (Reverse((e(i).quality, e(i).size)), e(i).by_title));
                    out.push(group);
                }
                from = at;
            }
        }
        out.sort_by_key(|g| e(&g[0]).by_title);
        out
    }
}

#[derive(Debug, Serialize)]
pub struct TwiceFound {
    token: u64,
    /// Songs, not files.
    songs: usize,
    /// What the copies that are not the best one take up.
    extra: i64,
}

#[derive(Debug, Serialize)]
pub struct Copy {
    #[serde(flatten)]
    row: SongRow,
    /// The folder it is in: here, or in its cloud.
    folder: String,
}

type St<'a> = tauri::State<'a, Arc<AppState>>;

#[tauri::command]
pub async fn own_twice(state: St<'_>, source: Source) -> Result<TwiceFound, String> {
    let index = state.own.index(&state, source).await;
    let of = index.clone();
    let groups = tauri::async_runtime::spawn_blocking(move || of.twice())
        .await
        .map_err(|e| e.to_string())?;
    let size = |i: &u32| index.songs[*i as usize].size;
    let extra = groups.iter().flat_map(|g| g[1..].iter().map(size)).sum();
    let (songs, mut ends) = (groups.len(), Vec::with_capacity(groups.len()));
    let mut rows = Vec::new();
    for group in groups {
        rows.extend(group);
        ends.push(rows.len());
    }
    let token = state.own.keep(Answer { index, source, view: View::Songs, rows, ends });
    Ok(TwiceFound { token, songs, extra })
}

/// The copies of songs `from` to `to` of that list.
#[tauri::command]
pub async fn own_twice_rows(
    state: St<'_>,
    token: u64,
    from: usize,
    to: usize,
) -> Result<Vec<Vec<Copy>>, String> {
    let answer = state.own.answer(token).ok_or(OLD)?;
    let st = state.inner().clone();
    let work = move || {
        let to = to.min(answer.ends.len()).min(from + 200);
        (from..to).map(|g| answer.copies(&st.db, g)).filter(|c| c.len() > 1).collect()
    };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())
}

impl Answer {
    /// Those deleted since the list was made are left out.
    fn copies(&self, db: &crate::db::Db, group: usize) -> Vec<Copy> {
        let from = group.checked_sub(1).map_or(0, |g| self.ends[g]);
        let rows = &self.rows[from..self.ends[group]];
        let folder = |i: u32| match self.index.songs[i as usize].folder {
            NONE => String::new(),
            at => self.index.folders[at as usize].group.id.clone(),
        };
        let lines = self.songs(db, rows).into_iter().zip(rows);
        lines
            .filter_map(|(line, i)| {
                let Line::Song(mut row) = line else { return None };
                // By its own file: a song known on the web plays from whichever file is found first.
                row.song.video_id = format!("{SONG_PREFIX}{}", row.file);
                Some(Copy { row: *row, folder: folder(*i) })
            })
            .collect()
    }
}

/// Open the folder a file of the user's is in, with the file picked where the system can.
#[tauri::command]
pub async fn own_show_file(state: St<'_>, file: String) -> Result<(), String> {
    if !state.db.own_has(&file) || file.starts_with(crate::cloud::SCHEME) {
        return Err("missing".into());
    }
    crate::lastfm::show_in_folder(Path::new(&file))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{song, Bench};
    use super::*;
    use crate::db::{Db, Facts, LocalTrack};

    #[test]
    fn copies_are_the_same_recording_and_the_best_goes_first() {
        let t = |path: &str, title: &str, artist: &str, secs: i64, format: &str| LocalTrack {
            duration_secs: secs,
            facts: Facts {
                format: format.into(),
                bits: 16,
                hz: 44_100,
                kbps: 320,
                size: 10,
                ..Facts::default()
            },
            ..song(path, title, artist, "Album")
        };
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.put_local_tracks(&[
            t("/m/a/1.mp3", "Vivir Mi Vida", "Marc Anthony", 250, "MP3"),
            t("/m/b/1.flac", "Vivir mi vida", "Marc Anthony feat. Otro", 252, "FLAC"),
            t("/m/c/1.flac", "Vivir Mi Vida (En Vivo)", "Marc Anthony", 251, "FLAC"),
            t("/m/d/1.mp3", "Vivir Mi Vida", "Marc Anthony", 300, "MP3"),
            t("/m/e/1.mp3", "Vivir Mi Vida", "Otra Banda", 250, "MP3"),
            t("/m/f/1.mp3", "Sola", "Alguien", 0, "MP3"),
            t("/m/f/2.mp3", "Sola", "Alguien", 0, "MP3"),
        ]);
        let b = Bench::new(db);
        let groups = b.index.twice();
        assert_eq!(groups.len(), 1);
        let answer = Answer {
            index: b.index.clone(),
            source: Source::Local,
            view: View::Songs,
            ends: vec![groups[0].len()],
            rows: groups.concat(),
        };
        let copies = answer.copies(&b.db, 0);
        let files: Vec<_> = copies.iter().map(|c| c.row.file.as_str()).collect();
        assert_eq!(files, ["/m/b/1.flac", "/m/a/1.mp3"]);
        assert_eq!(copies[0].folder, "/m/b");
        assert_eq!(copies[0].row.song.video_id, "LOCAL:/m/b/1.flac");
    }
}
