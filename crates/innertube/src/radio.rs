//! What the smart queue asks YouTube Music for beyond a radio's first page: its next pages, the
//! songs of the Related tab, more pages of a song search, and the lists a search finds.

use std::collections::HashSet;

use serde::Serialize;
use serde_json::Value;

use crate::clients::YouTubeClient;
use crate::endpoints::{FILTER_COMMUNITY_PLAYLIST, FILTER_FEATURED_PLAYLIST, FILTER_SONG};
use crate::models::browse::{self, BrowseItem};
use crate::models::context::Context;
use crate::models::metadata::{self, find_all, find_first_str, NextResult, SongItem};
use crate::transport::{Error, InnerTube};

/// YouTube's «How this was made» note, the only part of the answer worth its bytes (~1 KB of 350).
const HOW_THIS_WAS_MADE_FIELDS: &str = "engagementPanels.engagementPanelSectionListRenderer.content.structuredDescriptionContentRenderer.items.howThisWasMadeSectionViewModel";

/// The help article YouTube links from «altered or synthetic content»; the note itself comes in
/// the user's language.
const SYNTHETIC_CONTENT_ARTICLE: &str = "answer/15447836";

/// Whether the answer carries YouTube's AI note. `None` when it has no description to read.
fn read_made_with_ai(json: &str) -> Option<bool> {
    json.contains("structuredDescriptionContentRenderer").then(|| {
        json.contains("howThisWasMadeSectionViewModel") && json.contains(SYNTHETIC_CONTENT_ARTICLE)
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Body<'a> {
    context: Context,
    #[serde(skip_serializing_if = "Option::is_none")]
    query: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    video_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    playlist_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    browse_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    continuation: Option<&'a str>,
}

impl<'a> Body<'a> {
    fn new(context: Context) -> Self {
        Body {
            context,
            query: None,
            params: None,
            video_id: None,
            playlist_id: None,
            browse_id: None,
            continuation: None,
        }
    }
}

/// One page of songs, and where the next one is.
#[derive(Debug, Clone, Default)]
pub struct SongPage {
    pub items: Vec<SongItem>,
    pub continuation: Option<String>,
}

/// An artist or a playlist of the Related tab that has a radio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadioCard {
    /// As dislikes name it: the artist's channel, or the playlist without its `VL`.
    pub id: String,
    pub title: String,
    pub radio: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelatedRadios {
    pub artists: Vec<RadioCard>,
    pub playlists: Vec<RadioCard>,
}

/// The cards whose menu offers to start their radio.
fn read_radios(page: &Value) -> RelatedRadios {
    let mut out = RelatedRadios::default();
    for card in find_all(page, "musicTwoRowItemRenderer") {
        let Some(item) = browse::parse_two_row_item(card) else { continue };
        let entries = card.get("menu").map(|m| find_all(m, "menuNavigationItemRenderer"));
        let radio = entries.into_iter().flatten().find_map(|entry| {
            let icon = find_first_str(entry.get("icon")?, "iconType")?;
            (icon == "MIX").then(|| find_first_str(entry, "playlistId"))?
        });
        let Some(radio) = radio else { continue };
        let list = match item.kind {
            "artist" => &mut out.artists,
            "playlist" => &mut out.playlists,
            _ => continue,
        };
        let id = item.id.strip_prefix("VL").unwrap_or(&item.id).to_owned();
        list.push(RadioCard { id, title: item.title, radio });
    }
    out
}

/// The songs on the shelves of a home page, each once.
fn read_mood_songs(page: &Value) -> Vec<SongItem> {
    let mut seen = HashSet::new();
    find_all(page, "musicCarouselShelfRenderer")
        .into_iter()
        .filter_map(|shelf| shelf.get("contents")?.as_array())
        .flatten()
        .filter(|card| card.as_object().is_some_and(|c| c.values().any(metadata::is_music_row)))
        .filter_map(browse::parse_carousel_item)
        .filter(|card| card.kind == "song" && seen.insert(card.id.clone()))
        .map(BrowseItem::into_song)
        .collect()
}

impl InnerTube {
    /// The songs home offers for a mood, by the `params` of its chip.
    pub async fn mood_songs(
        &self,
        client: &YouTubeClient,
        params: &str,
    ) -> Result<Vec<SongItem>, Error> {
        let page = self.browse(client, Some("FEmusic_home"), Some(params)).await?;
        let mut songs = read_mood_songs(&page);
        self.keep_wanted(&mut songs);
        Ok(songs)
    }

    /// More of a radio [`InnerTube::next`] opened, with the token it gave.
    pub async fn next_page(
        &self,
        client: &YouTubeClient,
        video_id: Option<&str>,
        playlist_id: &str,
        token: &str,
    ) -> Result<NextResult, Error> {
        let body = Body {
            video_id,
            playlist_id: Some(playlist_id),
            continuation: Some(token),
            ..Body::new(self.context_for(client))
        };
        let value = self.post("next", client, &body, true).await?;
        let mut next = metadata::parse_next(&value);
        self.keep_wanted(&mut next.items);
        Ok(next)
    }

    /// The songs of the Related tab. Empty when the song has none.
    pub async fn related_songs(
        &self,
        client: &YouTubeClient,
        video_id: &str,
    ) -> Result<Vec<SongItem>, Error> {
        let Some(page) = self.related_page(client, video_id).await? else {
            return Ok(Vec::new());
        };
        let mut items = metadata::parse_search(&page).items;
        items.retain(|i| !i.is_video);
        self.keep_wanted(&mut items);
        Ok(items)
    }

    /// Everything the Related tab shows, as cards: songs, albums, artists and playlists.
    pub async fn related_cards(
        &self,
        client: &YouTubeClient,
        video_id: &str,
    ) -> Result<Vec<BrowseItem>, Error> {
        let Some(page) = self.related_page(client, video_id).await? else {
            return Ok(Vec::new());
        };
        let sections = browse::parse_home(&page).sections;
        let mut cards: Vec<BrowseItem> = sections.into_iter().flat_map(|s| s.items).collect();
        cards.retain(|c| self.may_show(c));
        Ok(cards)
    }

    /// The radios of the artists and playlists of the Related tab.
    pub async fn related_radios(
        &self,
        client: &YouTubeClient,
        video_id: &str,
    ) -> Result<RelatedRadios, Error> {
        let page = self.related_page(client, video_id).await?;
        Ok(page.as_ref().map(read_radios).unwrap_or_default())
    }

    async fn related_page(
        &self,
        client: &YouTubeClient,
        video_id: &str,
    ) -> Result<Option<Value>, Error> {
        let body = Body { video_id: Some(video_id), ..Body::new(self.context_for(client)) };
        let next = self.post("next", client, &body, true).await?;
        let tab = find_all(&next, "browseEndpoint").into_iter().find_map(|e| {
            let kind = find_first_str(e, "pageType")?;
            (kind == "MUSIC_PAGE_TYPE_TRACK_RELATED").then(|| find_first_str(e, "browseId"))?
        });
        let Some(tab) = tab else { return Ok(None) };
        let body = Body { browse_id: Some(&tab), ..Body::new(self.context_for(client)) };
        self.post("browse", client, &body, true).await.map(Some)
    }

    /// A song search, one page at a time. Only the client of [`InnerTube::as_account_in`] sends the
    /// account, which writes it to the account's search history.
    pub async fn search_songs_page(
        &self,
        client: &YouTubeClient,
        query: &str,
        token: Option<&str>,
    ) -> Result<SongPage, Error> {
        let (context, login) = self.search_context(client);
        let value = match token {
            Some(token) => {
                let enc = urlencoding::encode(token);
                let path = format!("search?ctoken={enc}&continuation={enc}&type=next");
                self.post(&path, client, &Body::new(context), login).await?
            }
            None => {
                let body =
                    Body { query: Some(query), params: Some(FILTER_SONG), ..Body::new(context) };
                self.post("search", client, &body, login).await?
            }
        };
        let mut items = metadata::parse_search(&value).items;
        self.keep_wanted(&mut items);
        let continuation = find_all(&value, "nextContinuationData")
            .into_iter()
            .find_map(|n| find_first_str(n, "continuation"));
        Ok(SongPage { items, continuation })
    }

    /// The playlists a search finds: YouTube Music's own first, then the community's.
    pub async fn search_lists(
        &self,
        client: &YouTubeClient,
        query: &str,
    ) -> Result<Vec<BrowseItem>, Error> {
        let ask = |params: &'static str| async move {
            let (context, login) = self.search_context(client);
            let body = Body { query: Some(query), params: Some(params), ..Body::new(context) };
            let value = self.post("search", client, &body, login).await?;
            Ok::<_, Error>(browse::parse_search_cards(&value))
        };
        let (featured, community) = futures_util::future::join(
            ask(FILTER_FEATURED_PLAYLIST),
            ask(FILTER_COMMUNITY_PLAYLIST),
        )
        .await;
        match (featured, community) {
            (Err(e), Err(_)) => Err(e),
            (featured, community) => {
                let mut lists = featured.unwrap_or_default();
                lists.extend(community.unwrap_or_default());
                lists.retain(|l| l.kind == "playlist");
                Ok(lists)
            }
        }
    }

    /// Whether YouTube says this song was made with AI. `None` when it did not say either way.
    pub async fn made_with_ai(
        &self,
        web: &YouTubeClient,
        video_id: &str,
    ) -> Result<Option<bool>, Error> {
        let body = Body { video_id: Some(video_id), ..Body::new(self.context_anonymous(web)) };
        let text = self.ask_youtube("next", web, &body, HOW_THIS_WAS_MADE_FIELDS).await?;
        Ok(read_made_with_ai(&text))
    }

    /// The context of a search, and whether it carries the account.
    fn search_context(&self, client: &YouTubeClient) -> (Context, bool) {
        match self.searches_as_account() {
            true => (self.context_for(client), true),
            false => (self.context_anonymous(client), false),
        }
    }

    fn keep_wanted(&self, items: &mut Vec<SongItem>) {
        if self.hide_videos() {
            items.retain(|i| !i.is_video);
        }
        crate::blocklist::retain_songs(items, &self.blocked(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_card_with_a_radio_in_its_menu_is_offered() {
        let card = |id: &str, title: &str, menu: Value| {
            serde_json::json!({ "musicTwoRowItemRenderer": {
                "title": { "runs": [{ "text": title }] },
                "navigationEndpoint": { "browseEndpoint": { "browseId": id } },
                "menu": { "menuRenderer": { "items": menu } },
            }})
        };
        let entry = |icon: &str, playlist: &str| {
            serde_json::json!({ "menuNavigationItemRenderer": {
                "icon": { "iconType": icon },
                "navigationEndpoint": { "watchPlaylistEndpoint": { "playlistId": playlist } },
            }})
        };
        let page = serde_json::json!({ "contents": [
            card("UCone", "One", serde_json::json!([entry("MUSIC_SHUFFLE", "RDAOa"), entry("MIX", "RDEMa")])),
            card("UCtwo", "Two", serde_json::json!([entry("MUSIC_SHUFFLE", "RDAOb")])),
            card("VLRDCLAKx", "List", serde_json::json!([entry("MIX", "RDAMPLx")])),
        ]});
        let made = |id: &str, title: &str, radio: &str| RadioCard {
            id: id.into(),
            title: title.into(),
            radio: radio.into(),
        };
        let radios = read_radios(&page);
        assert_eq!(radios.artists, [made("UCone", "One", "RDEMa")]);
        assert_eq!(radios.playlists, [made("RDCLAKx", "List", "RDAMPLx")]);
    }

    #[test]
    fn a_mood_gives_music_and_never_episodes() {
        let card = |id: &str, kind: Option<&str>| {
            let config = kind.map(
                |k| serde_json::json!({ "watchEndpointMusicConfig": { "musicVideoType": k } }),
            );
            serde_json::json!({ "musicTwoRowItemRenderer": {
                "title": { "runs": [{ "text": id }] },
                "navigationEndpoint": { "watchEndpoint": {
                    "videoId": id,
                    "watchEndpointMusicSupportedConfigs": config,
                } },
            }})
        };
        let page = serde_json::json!({ "musicCarouselShelfRenderer": { "contents": [
            card("song", Some("MUSIC_VIDEO_TYPE_ATV")),
            card("video", Some("MUSIC_VIDEO_TYPE_OMV")),
            card("episode", Some("MUSIC_VIDEO_TYPE_PODCAST_EPISODE")),
            card("tutorial", None),
            card("song", Some("MUSIC_VIDEO_TYPE_ATV")),
        ]}});
        let ids: Vec<_> = read_mood_songs(&page).into_iter().map(|s| s.video_id).collect();
        assert_eq!(ids, ["song", "video"]);
    }

    #[test]
    fn the_ai_note_is_read_only_from_a_description() {
        assert_eq!(read_made_with_ai("{}"), None);
        let d = r#"{"structuredDescriptionContentRenderer":{}}"#;
        assert_eq!(read_made_with_ai(d), Some(false));
        let ai = r#"{"structuredDescriptionContentRenderer":{"howThisWasMadeSectionViewModel":"answer/15447836"}}"#;
        assert_eq!(read_made_with_ai(ai), Some(true));
        let other = r#"{"structuredDescriptionContentRenderer":{"howThisWasMadeSectionViewModel":"answer/1"}}"#;
        assert_eq!(read_made_with_ai(other), Some(false));
    }
}
