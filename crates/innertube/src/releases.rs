//! What an artist's own page says they have out, with the audio playlist behind each release, whose
//! feed has the day it was published. The page itself only has the year.

use serde_json::Value;

use crate::clients::YouTubeClient;
use crate::models::browse::{parse_two_row_item, BrowseItem};
use crate::models::metadata::find_all;
use crate::transport::{Error, InnerTube};

#[derive(Debug, Clone)]
pub struct ReleaseCard {
    pub item: BrowseItem,
    /// `OLAK5uy_…`.
    pub playlist_id: String,
    pub year: i64,
}

/// What an artist's page has of releases.
#[derive(Debug, Clone, Default)]
pub struct ArtistReleases {
    /// What the page's button subscribes: often not the channel the page was asked for by.
    pub channel: Option<String>,
    pub shelves: Vec<ReleaseShelf>,
}

/// One row of the page ("Albums", "Singles & EPs"), newest first.
#[derive(Debug, Clone, Default)]
pub struct ReleaseShelf {
    pub cards: Vec<ReleaseCard>,
    /// The full list (browseId and params), when the row shows only its beginning.
    pub more: Option<(String, Option<String>)>,
}

impl InnerTube {
    /// The rows of releases of an artist's page.
    pub async fn artist_releases(
        &self,
        client: &YouTubeClient,
        channel: &str,
    ) -> Result<ArtistReleases, Error> {
        let page = self.browse(client, Some(channel), None).await?;
        let button = find_all(&page, "subscribeButtonRenderer").into_iter().next();
        let channel = button.and_then(|b| b["channelId"].as_str()).map(str::to_owned);
        Ok(ArtistReleases { channel, shelves: shelves(&page) })
    }

    /// The full list behind [`ReleaseShelf::more`].
    pub async fn release_list(
        &self,
        client: &YouTubeClient,
        browse_id: &str,
        params: Option<&str>,
    ) -> Result<Vec<ReleaseCard>, Error> {
        Ok(cards(&self.browse(client, Some(browse_id), params).await?))
    }
}

fn shelves(root: &Value) -> Vec<ReleaseShelf> {
    let shelf = |node: &Value| {
        let button = find_all(node, "moreContentButton").into_iter().next();
        let more = button.and_then(|b| find_all(b, "browseEndpoint").into_iter().next());
        let text = |key: &str| more.and_then(|m| m[key].as_str()).map(str::to_owned);
        ReleaseShelf {
            cards: node.get("contents").map(cards).unwrap_or_default(),
            more: text("browseId").map(|id| (id, text("params"))),
        }
    };
    let rows = find_all(root, "musicCarouselShelfRenderer").into_iter().map(shelf);
    rows.filter(|s| !s.cards.is_empty()).collect()
}

fn cards(root: &Value) -> Vec<ReleaseCard> {
    find_all(root, "musicTwoRowItemRenderer").into_iter().filter_map(card).collect()
}

fn card(node: &Value) -> Option<ReleaseCard> {
    let item = parse_two_row_item(node).filter(|i| i.kind == "album")?;
    let playlist_id = find_all(node, "playlistId")
        .into_iter()
        .filter_map(Value::as_str)
        .find(|id| id.starts_with("OLAK"))?
        .to_owned();
    let year = year(item.subtitle.as_deref()?)?;
    Some(ReleaseCard { item, playlist_id, year })
}

/// The last run of exactly four digits: "Single • 2026", "2026年".
fn year(subtitle: &str) -> Option<i64> {
    subtitle.split(|c: char| !c.is_ascii_digit()).rfind(|d| d.len() == 4)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, playlist: &str, subtitle: &str) -> Value {
        serde_json::json!({ "musicTwoRowItemRenderer": {
            "title": { "runs": [{ "text": "Song" }] },
            "subtitle": { "runs": [{ "text": subtitle }] },
            "navigationEndpoint": { "browseEndpoint": { "browseId": id } },
            "thumbnailOverlay": { "playNavigationEndpoint": {
                "watchPlaylistEndpoint": { "playlistId": playlist } } }
        }})
    }

    #[test]
    fn a_page_gives_its_releases_their_playlist_and_the_full_list() {
        let page = serde_json::json!({ "contents": [
            { "musicCarouselShelfRenderer": {
                "header": { "moreContentButton": { "buttonRenderer": { "navigationEndpoint": {
                    "browseEndpoint": { "browseId": "MPADUC1", "params": "p" } } } } },
                "contents": [
                    node("MPREb_1", "OLAK5uy_1", "Sencillo • 2026"),
                    node("MPREb_2", "RDAMPL", "Sencillo • 2026"),
                    node("VLPL1", "PL1", "Playlist • 2026")
                ]
            }},
            { "musicCarouselShelfRenderer": { "contents": [node("VLPL2", "PL2", "Playlist")] } }
        ]});
        let shelves = shelves(&page);
        assert_eq!(shelves.len(), 1);
        assert_eq!(shelves[0].more, Some(("MPADUC1".into(), Some("p".into()))));
        let card = &shelves[0].cards[0];
        assert_eq!((card.item.id.as_str(), card.year), ("MPREb_1", 2026));
        assert_eq!(card.playlist_id, "OLAK5uy_1");
        assert_eq!(shelves[0].cards.len(), 1);
    }

    #[test]
    fn the_year_is_the_last_number_of_four_digits() {
        assert_eq!(year("1989 (Deluxe) • Album • 2023"), Some(2023));
        assert_eq!(year("2026年"), Some(2026));
        assert_eq!(year("Album"), None);
    }
}
