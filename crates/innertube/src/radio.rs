//! What the smart queue asks YouTube Music for beyond a radio's first page: its next pages, the
//! songs of the Related tab, more pages of a song search, and the lists a search finds.

use serde::Serialize;

use crate::clients::YouTubeClient;
use crate::endpoints::{FILTER_COMMUNITY_PLAYLIST, FILTER_SONG};
use crate::models::browse::{self, BrowseItem};
use crate::models::context::Context;
use crate::models::metadata::{self, find_all, find_first_str, NextResult, SongItem};
use crate::transport::{Error, InnerTube};

/// Playlists made by YouTube Music itself.
const FILTER_FEATURED_PLAYLIST: &str = "EgeKAQQoADgBagwQDhAKEAMQBRAJEAQ%3D";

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

impl InnerTube {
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
        let body = Body { video_id: Some(video_id), ..Body::new(self.context_for(client)) };
        let next = self.post("next", client, &body, true).await?;
        let tab = find_all(&next, "browseEndpoint").into_iter().find_map(|e| {
            let kind = find_first_str(e, "pageType")?;
            (kind == "MUSIC_PAGE_TYPE_TRACK_RELATED").then(|| find_first_str(e, "browseId"))?
        });
        let Some(tab) = tab else { return Ok(Vec::new()) };
        let body = Body { browse_id: Some(&tab), ..Body::new(self.context_for(client)) };
        let page = self.post("browse", client, &body, true).await?;
        let mut items = metadata::parse_search(&page).items;
        items.retain(|i| !i.is_video);
        self.keep_wanted(&mut items);
        Ok(items)
    }

    /// A song search, one page at a time. Not written to the account's search history.
    pub async fn search_songs_page(
        &self,
        client: &YouTubeClient,
        query: &str,
        token: Option<&str>,
    ) -> Result<SongPage, Error> {
        let context = self.context_anonymous(client);
        let value = match token {
            Some(token) => {
                let enc = urlencoding::encode(token);
                let path = format!("search?ctoken={enc}&continuation={enc}&type=next");
                self.post(&path, client, &Body::new(context), false).await?
            }
            None => {
                let body =
                    Body { query: Some(query), params: Some(FILTER_SONG), ..Body::new(context) };
                self.post("search", client, &body, false).await?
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
            let context = self.context_anonymous(client);
            let body = Body { query: Some(query), params: Some(params), ..Body::new(context) };
            let value = self.post("search", client, &body, false).await?;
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
