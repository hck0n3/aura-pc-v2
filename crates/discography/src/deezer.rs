//! Deezer's public discography of an artist.

use serde_json::Value;

use crate::itunes::parse;
use crate::release::{distinct, number, rows, text, year, Release, Track, DEEZER};
use crate::titles::{fold, ReleaseKind};
use crate::web::{Request, Web};

const API: &str = "https://api.deezer.com/";

/// Deezer reports a failure as a 200 with an `error` in it.
async fn read(web: &impl Web, url: String) -> Option<Value> {
    parse(&web.send(Request::get(url)).await?.ok()?).filter(|v| v.get("error").is_none())
}

fn digits(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

/// `None` when Deezer did not answer; empty when it has no artist of exactly this name, or has
/// several and nothing says which.
pub async fn releases(web: &impl Web, artist: &str) -> Option<Vec<Release>> {
    let search =
        read(web, format!("{API}search/artist?q={}&limit=5", urlencoding::encode(artist))).await?;
    let wanted = fold(artist);
    let ids: Vec<String> = rows(&search, "/data")
        .iter()
        .filter(|r| fold(&text(r, "/name").unwrap_or_default()) == wanted)
        .filter_map(|r| text(r, "/id").filter(|id| digits(id)))
        .collect();
    let [id] = &distinct(ids, String::clone)[..] else { return Some(Vec::new()) };
    let mut out = Vec::new();
    let mut next = Some(format!("{API}artist/{id}/albums?limit=100"));
    for _ in 0..2 {
        let Some(url) = next else { break };
        let page = read(web, url).await?;
        out.extend(rows(&page, "/data").iter().filter_map(release));
        next = text(&page, "/next").filter(|n| n.starts_with(API));
    }
    Some(distinct(out, |r: &Release| r.id.clone()))
}

fn release(row: &Value) -> Option<Release> {
    let kind = match text(row, "/record_type").unwrap_or_default().to_lowercase().as_str() {
        "album" => Some(ReleaseKind::Album),
        "ep" => Some(ReleaseKind::Ep),
        "single" => Some(ReleaseKind::Single),
        // Its compilations are other people's as often as the artist's.
        "compile" | "compilation" => return None,
        _ => None,
    };
    let id = text(row, "/id").filter(|id| digits(id))?;
    let date = text(row, "/release_date").filter(|d| d.len() == 10);
    let mut r = Release::new(
        format!("{DEEZER}{id}"),
        &text(row, "/title")?,
        date.as_deref().and_then(year),
    );
    r.date = date.filter(|d| r.year.is_some() && !d.contains("-00"));
    r.artwork = text(row, "/cover_xl");
    r.kind = kind;
    Some(r)
}

pub async fn tracks(web: &impl Web, id: &str) -> Option<Vec<Track>> {
    let page = read(web, format!("{API}album/{id}/tracks?limit=200")).await?;
    Some(
        rows(&page, "/data")
            .iter()
            .filter_map(|r| {
                Some(Track {
                    title: text(r, "/title")?,
                    artists: text(r, "/artist/name").into_iter().collect(),
                    ms: number(r, "/duration").filter(|s| *s > 0).map(|s| s * 1000),
                })
            })
            .collect(),
    )
}
