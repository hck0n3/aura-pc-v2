//! A playlist as a CSV file, with the columns Aura on Android writes (title and artists) and the
//! album behind them. Aura's own importer reads it back.

use std::sync::Arc;

use innertube::SongItem;
use tauri::State;
use tauri_plugin_dialog::DialogExt;

use crate::state::AppState;

fn to_csv(songs: &[SongItem]) -> Result<Vec<u8>, String> {
    // The mark is what makes Excel read the accents.
    let mut out = csv::Writer::from_writer(b"\xEF\xBB\xBF".to_vec());
    out.write_record(["Title", "Artists", "Album"]).map_err(|e| e.to_string())?;
    for s in songs {
        // Apart, so that a name with a comma in it comes back whole.
        let artists = s.artist_names().join("; ");
        out.write_record([s.title.as_str(), &artists, s.album.as_deref().unwrap_or_default()])
            .map_err(|e| e.to_string())?;
    }
    out.into_inner().map_err(|e| e.to_string())
}

/// A file name every system takes, out of a playlist's.
fn file_name(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = clean.trim_matches('.').trim();
    format!("{}.csv", if clean.is_empty() { "Playlist" } else { clean })
}

/// Ask where to save the playlist and write it, all its pages. How many songs, or `None` when the
/// user closed the save window.
#[tauri::command]
pub async fn export_playlist_csv(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: State<'_, Arc<AppState>>,
    id: String,
    title: String,
) -> Result<Option<usize>, String> {
    let songs = crate::commands::playlist_songs(state.inner(), &id).await?;
    let csv = to_csv(&songs)?;
    let dialog = app
        .dialog()
        .file()
        .set_parent(&window)
        .add_filter("CSV", &["csv"])
        .set_file_name(file_name(&title));
    let Some(file) = dialog.blocking_save_file() else { return Ok(None) };
    let path = file.into_path().map_err(|e| e.to_string())?;
    std::fs::write(path, csv).map_err(|e| e.to_string())?;
    Ok(Some(songs.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_exported_is_imported_back() {
        let song = |v: serde_json::Value| serde_json::from_value::<SongItem>(v).unwrap();
        let songs = [
            song(serde_json::json!({
                "video_id": "a", "title": "Say \"Hi\", María", "artists": "Uno, Dos & Tres",
                "album": "Álbum",
                "artist_runs": [{ "text": "Uno, Dos", "id": "UC1" }, { "text": " & " }, { "text": "Tres", "id": "UC2" }],
            })),
            song(serde_json::json!({ "video_id": "b", "title": "Sola", "artists": "Una" })),
        ];
        let lib = crate::spotify::read_file(&to_csv(&songs).unwrap(), "Mi lista.csv").unwrap();
        assert_eq!(lib.lists[0].name, "Mi lista");
        let t = &lib.lists[0].tracks;
        assert_eq!(t[0].title, "Say \"Hi\", María");
        assert_eq!(t[0].artists, ["Uno, Dos", "Tres"]);
        assert_eq!(t[0].album.as_deref(), Some("Álbum"));
        assert_eq!(t[1].artists, ["Una"]);
    }

    #[test]
    fn names_every_system_takes() {
        assert_eq!(file_name("Rock / Metal: 80's?"), "Rock Metal 80's.csv");
        assert_eq!(file_name("..."), "Playlist.csv");
    }
}
