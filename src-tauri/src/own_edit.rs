//! "Correct details": what a file of the user's own says of itself, written into the file, so any
//! other player and Aura on the phone read the same.
//!
//! The file is never written over. A copy beside it gets the tags, is read back, and only then takes
//! its place: a full disk or an unplugged drive leaves the song as it was.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lofty::config::WriteOptions;
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{ItemKey, Tag, TagExt};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::local::{self, UNKNOWN_ARTIST};
use crate::own::{self, Source};
use crate::state::AppState;

/// What can be corrected, as text. Empty is "says nothing".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Details {
    title: String,
    artist: String,
    album_artist: String,
    album: String,
    year: String,
    genre: String,
    track: String,
    disc: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sheet {
    details: Details,
    cover: Option<String>,
    /// The songs that share its cover, itself included.
    on_album: usize,
}

type Refused = &'static str;

/// What the copy being written is called, after the name of the file.
const PART: &str = ".aura-part";

const TEXTS: [(ItemKey, fn(&mut Details) -> &mut String); 7] = [
    (ItemKey::TrackTitle, |d| &mut d.title),
    (ItemKey::TrackArtist, |d| &mut d.artist),
    (ItemKey::AlbumArtist, |d| &mut d.album_artist),
    (ItemKey::AlbumTitle, |d| &mut d.album),
    (ItemKey::Genre, |d| &mut d.genre),
    (ItemKey::TrackNumber, |d| &mut d.track),
    (ItemKey::DiscNumber, |d| &mut d.disc),
];

fn read(path: &Path) -> Result<lofty::file::TaggedFile, Refused> {
    let read = || lofty::probe::Probe::open(path).ok()?.guess_file_type().ok()?.read().ok();
    // Some broken files make the reader panic.
    let tagged = std::panic::catch_unwind(read).ok().flatten().ok_or("format")?;
    // These two are told by a pattern that turns up by chance in files of other kinds, FLAC inside
    // Ogg among them, and their tags would spoil those.
    let guessed = matches!(tagged.file_type(), FileType::Aac | FileType::Mpeg);
    if guessed && FileType::from_ext(kind_of(path)) != Some(tagged.file_type()) {
        return Err("format");
    }
    Ok(tagged)
}

/// The extension that tells its kind, also in the copy being written.
fn kind_of(path: &Path) -> String {
    let name = path.to_string_lossy();
    let name = name.strip_suffix(PART).unwrap_or(&name);
    Path::new(name).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What the library shows of the file, without what it made up for want of a tag.
fn shown(tagged: &lofty::file::TaggedFile, path: &Path) -> Details {
    let (t, has_album) = local::named(Some(tagged), path, "", 0);
    let number = |n: i64| if n > 0 { n.to_string() } else { String::new() };
    Details {
        title: t.title,
        artist: if t.artist == UNKNOWN_ARTIST { String::new() } else { t.artist },
        album_artist: t.album_artist.unwrap_or_default(),
        album: if has_album { t.album } else { String::new() },
        year: number(t.facts.year),
        genre: t.facts.genre,
        track: number(t.track_no),
        disc: number(t.disc_no),
    }
}

/// Put `new` in a tag that held `old`. What didn't change stays as it was written, however that was.
fn correct(tag: &mut Tag, old: &mut Details, new: &mut Details) {
    for (key, field) in TEXTS {
        let (was, now) = (field(old).clone(), field(new).trim().to_owned());
        let said = tag.get_string(&key).map(str::to_owned);
        if was == now && said.is_some() {
            continue;
        }
        if now.is_empty() {
            tag.remove_key(&key);
            continue;
        }
        // "3/12" is track 3 of twelve.
        let of = said.as_deref().and_then(|s| s.split_once('/')).map(|(_, of)| of);
        let counted = matches!(key, ItemKey::TrackNumber | ItemKey::DiscNumber);
        let text = match of.filter(|_| counted) {
            Some(of) => format!("{now}/{of}"),
            None => now,
        };
        tag.insert_text(key, text);
    }
    let now = new.year.trim();
    if now != old.year {
        for key in [ItemKey::RecordingDate, ItemKey::Year, ItemKey::OriginalReleaseDate] {
            tag.remove_key(&key);
        }
        if !now.is_empty() && !tag.insert_text(ItemKey::RecordingDate, now.to_owned()) {
            tag.insert_text(ItemKey::Year, now.to_owned());
        }
    }
}

/// The picture as it goes into a file: JPEG or PNG, which every player reads.
fn picture_of(file: &Path) -> Result<Picture, Refused> {
    let data = std::fs::read(file).map_err(|_| "picture")?;
    let (mime, data) = match image::guess_format(&data) {
        Ok(image::ImageFormat::Jpeg) => (MimeType::Jpeg, data),
        Ok(image::ImageFormat::Png) => (MimeType::Png, data),
        _ => (MimeType::Jpeg, crate::small_covers::jpeg(&data).ok_or("picture")?),
    };
    image::load_from_memory(&data).map_err(|_| "picture")?;
    let (mime, data) = match crate::small_covers::shrunk(&data) {
        Some(small) => (MimeType::Jpeg, small),
        None => (mime, data),
    };
    Ok(Picture::new_unchecked(PictureType::CoverFront, Some(mime), None, data))
}

/// Write the corrections and the cover, whichever there are, into the file at `path`.
fn write(path: &Path, new: Option<&Details>, cover: Option<&Picture>) -> Result<(), Refused> {
    // A link stays one: what it points at is what changes.
    let file = path.canonicalize().map_err(|_| "missing")?;
    let mut tagged = read(&file)?;
    let mut old = shown(&tagged, &file);
    let kind = tagged.primary_tag_type();
    if tagged.primary_tag().is_none() {
        // The other one it has is what was being read.
        let mut tag = Tag::new(kind);
        if let Some(first) = tagged.first_tag() {
            first.items().cloned().for_each(|i| {
                tag.insert(i);
            });
            first.pictures().iter().cloned().for_each(|p| tag.push_picture(p));
        }
        tagged.insert_tag(tag);
    }
    if let Some(new) = new {
        let mut new = new.clone();
        let kinds: Vec<_> = tagged.tags().iter().map(Tag::tag_type).collect();
        for kind in kinds {
            if let Some(tag) = tagged.tag_mut(kind) {
                correct(tag, &mut old, &mut new);
            }
        }
    }
    if let (Some(cover), Some(tag)) = (cover, tagged.primary_tag_mut()) {
        while !tag.pictures().is_empty() {
            tag.remove_picture(0);
        }
        tag.push_picture(cover.clone());
    }

    let part = PathBuf::from(format!("{}{PART}", file.display()));
    let done = (|| {
        std::fs::copy(&file, &part).map_err(disk)?;
        for tag in tagged.tags().iter().filter(|t| !t.is_empty()) {
            tag.save_to_path(&part, WriteOptions::default()).map_err(|_| "format")?;
        }
        let again = read(&part)?;
        let whole = again.properties().duration().abs_diff(tagged.properties().duration());
        if whole.as_secs() > 1 || again.file_type() != tagged.file_type() {
            return Err("format");
        }
        std::fs::File::options()
            .write(true)
            .open(&part)
            .and_then(|f| f.sync_all())
            .map_err(disk)?;
        std::fs::rename(&part, &file).map_err(disk)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

fn disk(e: std::io::Error) -> Refused {
    match e.kind() {
        // Windows doesn't replace a file that is being played.
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ResourceBusy => "locked",
        std::io::ErrorKind::ReadOnlyFilesystem => "locked",
        std::io::ErrorKind::NotFound => "missing",
        // ERROR_SHARING_VIOLATION
        _ if cfg!(windows) && e.raw_os_error() == Some(32) => "locked",
        _ => "disk",
    }
}

/// The songs that show one cover with this one. Without an album in its tags, only itself.
fn album_of(state: &AppState, path: &str, details: &Details) -> Vec<String> {
    match state.db.own_track(path) {
        Some(track) if !details.album.trim().is_empty() => {
            state.db.local_tracks(Some(&track.album_key)).into_iter().map(|t| t.path).collect()
        }
        _ => vec![path.to_owned()],
    }
}

/// Read the file again into the library. Its volume was measured, and is still what it was.
fn reread(state: &AppState, path: &str, level: Option<Option<f64>>) {
    let file = Path::new(path);
    let covers = local::covers_dir(&state.app);
    let track = local::read_track(file, path, local::mtime_of(file), &covers);
    state.db.put_scanned(&[track], local::SCAN_VERSION);
    state.db.forget_twins(&[path.to_owned()]);
    if let (Some(level), Some(key)) = (level, crate::own_level::key_of(file)) {
        crate::own_level::keep(&state.db, &key, level);
    }
}

fn save(
    state: &AppState,
    path: &str,
    details: &Details,
    cover: Option<&Path>,
) -> Result<Vec<String>, Refused> {
    let level = |path: &str| {
        crate::own_level::key_of(Path::new(path))
            .and_then(|key| crate::own_level::known(&state.db, &key))
    };
    let picture = cover.map(picture_of).transpose()?;
    let known = level(path);
    write(Path::new(path), Some(details), picture.as_ref())?;
    reread(state, path, known);
    let mut changed = vec![path.to_owned()];
    let Some(picture) = picture else { return Ok(changed) };

    // One cover an album: every song of it has it, whichever is read first.
    let mut refused = None;
    for other in album_of(state, path, details).into_iter().filter(|p| p != path) {
        let known = level(&other);
        match write(Path::new(&other), None, Some(&picture)) {
            Ok(()) => {
                reread(state, &other, known);
                changed.push(other);
            }
            Err(e) => refused = Some(e),
        }
    }
    if let Some(e) = refused {
        tracing::warn!(error = e, "own music: a cover did not reach every song of its album");
    }
    let songs = album_of(state, path, details);
    let key = match state.db.own_track(path) {
        Some(track) if !details.album.trim().is_empty() => track.album_key,
        _ => local::file_cover_key(path),
    };
    if let Some(cover) = local::replace_cover(&key, &picture, &local::covers_dir(&state.app)) {
        state.db.set_covers(&songs, &cover);
    }
    let rest: Vec<String> = songs.into_iter().filter(|p| !changed.contains(p)).collect();
    changed.extend(rest);
    Ok(changed)
}

type St<'a> = State<'a, Arc<AppState>>;

/// What the file says of itself. `Err` is `missing` or `format`: a kind nobody writes tags in.
#[tauri::command]
pub async fn own_details(state: St<'_>, file: String) -> Result<Sheet, String> {
    let st = state.inner().clone();
    let work = move || {
        let track = st.db.own_track(&file).ok_or("missing")?;
        if !Path::new(&file).is_file() {
            return Err("missing");
        }
        let details = shown(&read(Path::new(&file))?, Path::new(&file));
        let on_album = album_of(&st, &file, &details).len();
        Ok(Sheet { details, cover: track.cover, on_album })
    };
    let read = tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?;
    Ok(read?)
}

/// Let the page draw a picture the user just picked, before it is anybody's cover.
#[tauri::command]
pub async fn own_picture(state: St<'_>, path: String) -> Result<(), String> {
    use tauri::Manager;
    let file = PathBuf::from(&path);
    let read = tauri::async_runtime::spawn_blocking(move || picture_of(&file)).await;
    read.map_err(|e| e.to_string())??;
    state.app.asset_protocol_scope().allow_file(&path).map_err(|e| e.to_string())
}

/// Correct a file. `cover` is a picture on this computer, for it and the rest of its album.
#[tauri::command]
pub async fn own_correct(
    state: St<'_>,
    file: String,
    details: Details,
    cover: Option<String>,
) -> Result<(), String> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ONE_AT_A_TIME.lock().await;
    if !state.db.own_has(&file) || file.starts_with(crate::cloud::SCHEME) {
        return Err("missing".into());
    }
    let st = state.inner().clone();
    let work = move || save(&st, &file, &details, cover.as_deref().map(Path::new));
    let changed = tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())??;
    own::changed(Source::Local);
    state.own.renew(&state, Source::Local).await;
    for path in changed {
        state.own_song_read(&path).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ffmpeg(args: &[&str], out: &Path) -> bool {
        let run = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=3"])
            .args(args)
            .arg(out)
            .status();
        run.is_ok_and(|s| s.success())
    }

    fn details() -> Details {
        Details {
            title: "Vivir Mi Vida".into(),
            artist: "Marc Anthony".into(),
            album_artist: "Marc Anthony".into(),
            album: "3.0".into(),
            year: "2013".into(),
            genre: "Salsa".into(),
            track: "1".into(),
            disc: "2".into(),
        }
    }

    #[test]
    fn every_format_keeps_what_is_corrected_and_what_is_not() {
        let dir = std::env::temp_dir().join(format!("aura-own-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("new.png");
        image::RgbImage::from_pixel(40, 40, image::Rgb([200, 30, 30])).save(&png).unwrap();
        let cover = picture_of(&png).unwrap();
        for ext in ["mp3", "flac", "m4a", "ogg", "opus", "wav", "aiff"] {
            let file = dir.join(format!("Somebody - A Song.{ext}"));
            let tags = [
                "-metadata",
                "comment=keep me",
                "-metadata",
                "genre=Pop",
                "-metadata",
                "track=7/9",
            ];
            // Without this encoder ffmpeg puts FLAC in an Ogg file.
            let vorbis: &[&str] = if ext == "ogg" { &["-c:a", "libvorbis"] } else { &[] };
            if !ffmpeg(&[&tags, vorbis].concat(), &file) {
                eprintln!("no ffmpeg for {ext}, skipped");
                continue;
            }
            let was = shown(&read(&file).unwrap(), &file);
            assert_eq!((was.title.as_str(), was.artist.as_str()), ("A Song", "Somebody"), "{ext}");
            assert_eq!(was.album, "", "{ext}: the folder's name is not an album");

            write(&file, Some(&details()), Some(&cover)).unwrap_or_else(|e| panic!("{ext}: {e}"));
            let tagged = read(&file).unwrap();
            assert_eq!(shown(&tagged, &file), details(), "{ext}");
            let tag = tagged.primary_tag().unwrap();
            assert_eq!(tag.pictures().len(), 1, "{ext}");
            if ext != "aiff" && ext != "wav" {
                let kept = tag.items().any(|i| i.value().text().is_some_and(|t| t == "keep me"));
                assert!(kept, "{ext}: {:?}", tag.items().collect::<Vec<_>>());
            }

            // Emptied, it says nothing; and the cover it had stays.
            let bare = Details { year: String::new(), genre: String::new(), ..details() };
            write(&file, Some(&bare), None).unwrap();
            let tagged = read(&file).unwrap();
            assert_eq!(shown(&tagged, &file), bare, "{ext}");
            assert_eq!(tagged.primary_tag().unwrap().pictures().len(), 1, "{ext}");
        }
        let left = std::fs::read_dir(&dir).unwrap().flatten();
        let parts = left.filter(|f| f.file_name().to_string_lossy().ends_with(".aura-part"));
        assert_eq!(parts.count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn flac_inside_ogg_is_left_as_it_was() {
        let dir = std::env::temp_dir().join(format!("aura-own-edit-ogg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.ogg");
        if ffmpeg(&["-c:a", "flac", "-metadata", "title=Mine"], &file) {
            let before = std::fs::read(&file).unwrap();
            assert_eq!(write(&file, Some(&details()), None), Err("format"));
            assert!(std::fs::read(&file).unwrap() == before);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_nobody_can_tag_is_left_as_it_was() {
        let dir = std::env::temp_dir().join(format!("aura-own-edit-no-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.wma");
        std::fs::write(&file, b"\x30\x26\xB2\x75 not for us").unwrap();
        assert_eq!(write(&file, Some(&details()), None), Err("format"));
        assert_eq!(std::fs::read(&file).unwrap(), b"\x30\x26\xB2\x75 not for us");
        assert_eq!(write(&dir.join("gone.mp3"), Some(&details()), None), Err("missing"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
