//! Pictures of the user's own music: kept at a size worth keeping, and handed to the page at the size
//! it draws them. A wall of covers decodes hundreds at once, and an embedded one can be 3000 pixels
//! wide and several megabytes.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tauri::http::{Request, Response};
use tauri::{Manager, UriSchemeContext, UriSchemeResponder};

/// `auracover://localhost/<percent-encoded path>`, or `http://auracover.localhost/…` on Windows.
pub const SCHEME: &str = "auracover";

/// Over this many bytes an embedded picture is stored again at [`KEEP`] pixels: two terabytes of
/// music is some twenty thousand of them.
const HEAVY: usize = 600 * 1024;
const KEEP: u32 = 1200;
const SMALL: u32 = 480;
/// How many are made small at once.
const AT_ONCE: usize = 3;

/// `data` at a size worth keeping, or `None` when it is one already, or can't be read.
pub fn shrunk(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() <= HEAVY {
        return None;
    }
    smaller(data, KEEP, 88).filter(|small| small.len() < data.len())
}

/// Any picture this can read, as a JPEG of a size worth keeping.
pub fn jpeg(data: &[u8]) -> Option<Vec<u8>> {
    smaller(data, KEEP, 90)
}

/// A JPEG no bigger than `side` either way.
fn smaller(data: &[u8], side: u32, quality: u8) -> Option<Vec<u8>> {
    let img = image::load_from_memory(data).ok()?;
    let img = if img.width() > side || img.height() > side {
        img.resize(side, side, image::imageops::FilterType::CatmullRom)
    } else {
        img
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), quality)
        .encode_image(&img.to_rgb8())
        .ok()?;
    Some(out)
}

/// Write a picture whole or not at all: two songs of an album are read at the same time, and the
/// page may ask for it meanwhile.
pub fn write(out: &Path, data: &[u8]) -> Option<()> {
    std::fs::create_dir_all(out.parent()?).ok()?;
    let id = std::thread::current().id();
    let part = out.with_extension(format!("{id:?}.part").replace(['(', ')'], ""));
    std::fs::write(&part, data).ok()?;
    if std::fs::rename(&part, out).is_err() {
        let _ = std::fs::remove_file(&part);
        return out.is_file().then_some(());
    }
    Some(())
}

/// The small one of the cover at `path`, made the first time it is asked for.
fn small(path: &Path, dir: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    let stamp = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let name = crate::local::short_digest(&format!("{}|{stamp}|{}", path.display(), meta.len()));
    let kept = dir.join("small").join(format!("{name}.jpg"));
    if let Ok(bytes) = std::fs::read(&kept) {
        return Some(bytes);
    }
    let data = std::fs::read(path).ok()?;
    // One of a kind this can't read goes as it is: the page may.
    let Some(bytes) = smaller(&data, SMALL, 85) else { return Some(data) };
    write(&kept, &bytes);
    Some(bytes)
}

/// Answer the page. Only what the asset protocol would hand over is read.
pub fn answer(
    ctx: UriSchemeContext<'_, tauri::Wry>,
    req: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    static TURNS: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    let app = ctx.app_handle().clone();
    let path = percent_encoding::percent_decode_str(req.uri().path().trim_start_matches('/'))
        .decode_utf8_lossy()
        .into_owned();
    tauri::async_runtime::spawn(async move {
        let _turn = TURNS.get_or_init(|| tokio::sync::Semaphore::new(AT_ONCE)).acquire().await;
        let found = tauri::async_runtime::spawn_blocking(move || {
            let path = PathBuf::from(path);
            if !app.asset_protocol_scope().is_allowed(&path) {
                return None;
            }
            small(&path, &crate::local::covers_dir(&app))
        });
        let answer = Response::builder().header("access-control-allow-origin", "*");
        let answer = match found.await.ok().flatten() {
            Some(bytes) => answer.header("cache-control", "max-age=86400").body(bytes),
            None => answer.status(404).body(Vec::new()),
        };
        responder.respond(answer.expect("a static response"));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(side: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(side, side, |x, y| {
            image::Rgb([(x * 7 % 251) as u8, (y * 13 % 241) as u8, ((x ^ y) % 255) as u8])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 95)
            .encode_image(&img)
            .unwrap();
        out
    }

    #[test]
    fn a_heavy_cover_is_kept_lighter_and_a_light_one_as_it_is() {
        let heavy = picture(1600);
        assert!(heavy.len() > HEAVY);
        let kept = shrunk(&heavy).unwrap();
        assert!(kept.len() < heavy.len());
        assert_eq!(image::load_from_memory(&kept).unwrap().width(), KEEP);
        assert!(shrunk(&picture(64)).is_none());
        assert!(shrunk(&vec![0; HEAVY + 1]).is_none(), "not a picture: left alone");
    }

    #[test]
    fn a_small_one_is_made_once() {
        let dir = std::env::temp_dir().join(format!("aura-small-{}", std::process::id()));
        let cover = dir.join("cover.jpg");
        write(&cover, &picture(900)).unwrap();
        let made = small(&cover, &dir).unwrap();
        assert_eq!(image::load_from_memory(&made).unwrap().width(), SMALL);
        assert_eq!(std::fs::read_dir(dir.join("small")).unwrap().count(), 1);
        assert_eq!(small(&cover, &dir).unwrap(), made);
        assert!(small(&dir.join("none.jpg"), &dir).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
