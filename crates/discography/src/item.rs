//! A release as the completion works with it: an album, a playlist standing in for one, or any
//! other card of the list it came from. Kept on disk with the finished list, which
//! [`BrowseItem`] (serialize-only) can't be.

use innertube::models::metadata::ArtistRun;
use innertube::{BrowseItem, SongItem};
use serde::{Deserialize, Serialize};

use crate::titles::{credit_parts, fold};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Album,
    Playlist,
    Song,
    Artist,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    /// Who it is credited to. Empty on the artist's own page, whose cards name nobody.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credits: Vec<ArtistRun>,
    /// A search row's first word: "Album", "Single", "Sencillo".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_text: Option<String>,
    #[serde(default)]
    pub explicit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_count: Option<String>,
    #[serde(default)]
    pub is_video: bool,
    #[serde(default)]
    pub is_upload: bool,
}

fn year_of(part: &str) -> Option<i32> {
    let p = part.trim();
    (p.len() == 4 && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok()).flatten()
}

fn parts(subtitle: Option<&str>) -> Vec<&str> {
    subtitle.unwrap_or_default().split('•').map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// The year at the end of "Album • 2020".
pub(crate) fn year_in(subtitle: &str) -> Option<i32> {
    parts(Some(subtitle)).last().and_then(|p| year_of(p))
}

impl Item {
    pub fn album(id: &str, title: &str) -> Self {
        Self {
            kind: Kind::Album,
            id: id.to_owned(),
            title: title.to_owned(),
            subtitle: None,
            thumbnail: None,
            year: None,
            credits: Vec::new(),
            type_text: None,
            explicit: false,
            duration: None,
            album_id: None,
            play_count: None,
            is_video: false,
            is_upload: false,
        }
    }

    /// A card of a shelf or a grid. Its subtitle ends with the year; it credits only linked artists.
    pub fn card(b: &BrowseItem) -> Self {
        Self {
            kind: match b.kind {
                "album" => Kind::Album,
                "song" => Kind::Song,
                "artist" => Kind::Artist,
                _ => Kind::Playlist,
            },
            id: b.id.clone(),
            title: b.title.clone(),
            subtitle: b.subtitle.clone(),
            thumbnail: b.thumbnail.clone(),
            year: b.subtitle.as_deref().and_then(year_in),
            credits: b.artist_runs.clone(),
            type_text: None,
            explicit: b.explicit,
            duration: b.duration.clone(),
            album_id: b.album_id.clone(),
            play_count: b.play_count.clone(),
            is_video: b.is_video,
            is_upload: b.is_upload,
        }
    }

    /// A row of an album or playlist search: "Album • Artist • 2020", "Someone • 40K views".
    pub fn search_row(b: &BrowseItem) -> Self {
        let mut item = Self::card(b);
        let parts = parts(b.subtitle.as_deref());
        if item.kind == Kind::Album && parts.len() >= 2 {
            item.type_text = Some(parts[0].to_owned());
        }
        if item.credits.is_empty() {
            let name = match item.kind {
                Kind::Album => parts.get(1),
                Kind::Playlist => parts.first(),
                _ => None,
            };
            if let Some(name) = name.filter(|n| year_of(n).is_none()) {
                item.credits = vec![ArtistRun { text: (*name).to_owned(), id: None }];
            }
        }
        item
    }

    pub fn to_browse(&self) -> BrowseItem {
        BrowseItem {
            kind: match self.kind {
                Kind::Album => "album",
                Kind::Playlist => "playlist",
                Kind::Song => "song",
                Kind::Artist => "artist",
            },
            id: self.id.clone(),
            title: self.title.clone(),
            subtitle: self.subtitle.clone(),
            thumbnail: self.thumbnail.clone(),
            duration: self.duration.clone(),
            album_id: self.album_id.clone(),
            // Unlinked names came from the subtitle, which still says them.
            artist_runs: if self.credits.iter().any(|c| c.id.is_some()) {
                self.credits.clone()
            } else {
                Vec::new()
            },
            play_count: self.play_count.clone(),
            is_video: self.is_video,
            is_upload: self.is_upload,
            explicit: self.explicit,
        }
    }

    pub fn is_album(&self) -> bool {
        self.kind == Kind::Album
    }

    /// An album or the playlist standing in for one.
    pub fn is_release(&self) -> bool {
        matches!(self.kind, Kind::Album | Kind::Playlist)
    }

    /// YouTube types this search hit as a single (English and Spanish; unknown elsewhere).
    pub fn typed_single(&self) -> bool {
        self.type_text
            .as_deref()
            .is_some_and(|t| matches!(t.to_lowercase().as_str(), "single" | "sencillo"))
    }

    fn lead(&self) -> String {
        self.credits.first().map(|c| fold(&c.text)).unwrap_or_default()
    }

    /// One release under several ids: title, year and first artist agree.
    pub fn release_key(&self) -> String {
        format!("{}|{}|{}", fold(&self.title), self.year.unwrap_or(0), self.lead())
    }
}

/// Who an artist is, for telling their credits from a namesake's.
#[derive(Clone, Debug, Default)]
pub struct Artist {
    pub id: String,
    pub name: String,
}

impl Artist {
    pub fn new(id: &str, name: &str) -> Self {
        Self { id: id.to_owned(), name: name.trim().to_owned() }
    }

    fn channel(&self) -> Option<&str> {
        self.id.starts_with("UC").then_some(self.id.as_str())
    }

    /// `credits` are this artist's: by channel when they carry ids (a namesake shares the name,
    /// never the channel), else by one whole name, or the first of an unlinked "A & B".
    pub fn owns(&self, credits: &[ArtistRun]) -> bool {
        if let Some(channel) = self.channel() {
            if credits.iter().any(|c| c.id.is_some()) {
                return credits.iter().any(|c| c.id.as_deref() == Some(channel));
            }
        }
        let name = fold(&self.name);
        !name.is_empty()
            && credits.iter().any(|c| {
                fold(&c.text) == name
                    || (c.id.is_none()
                        && credit_parts(&c.text).first().is_some_and(|f| fold(f) == name))
            })
    }

    /// [`Self::owns`] for an album: one that credits nobody is the artist's (their page lists its
    /// own so).
    pub fn owns_album(&self, album: &Item) -> bool {
        album.credits.is_empty() || self.owns(&album.credits)
    }

    pub fn owns_song(&self, song: &SongItem) -> bool {
        self.owns(&song_credits(song))
    }
}

pub fn song_credits(song: &SongItem) -> Vec<ArtistRun> {
    if song.artist_runs.is_empty() {
        vec![ArtistRun { text: song.artists.clone(), id: song.artist_id.clone() }]
    } else {
        song.artist_runs.clone()
    }
}

/// "3:47" or "1:02:03" in seconds; `None` when absent or zero.
pub fn seconds(duration: Option<&str>) -> Option<u32> {
    let mut total = 0u32;
    for part in duration?.split(':') {
        total = total.checked_mul(60)?.checked_add(part.trim().parse().ok()?)?;
    }
    (total > 0).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, id: Option<&str>) -> ArtistRun {
        ArtistRun { text: text.into(), id: id.map(str::to_owned) }
    }

    fn row(kind: &'static str, subtitle: &str) -> BrowseItem {
        Item {
            kind: if kind == "album" { Kind::Album } else { Kind::Playlist },
            subtitle: Some(subtitle.into()),
            ..Item::album("x", "X")
        }
        .to_browse()
    }

    #[test]
    fn a_namesake_shares_the_name_but_not_the_channel() {
        let mora = Artist::new("UCurban", "Mora");
        assert!(mora.owns(&[run("Mora", Some("UCurban"))]));
        assert!(!mora.owns(&[run("Mora", Some("UCelectronic"))]));
        assert!(mora.owns(&[run("Mora & Jhayco", None)]));
        assert!(!mora.owns(&[run("Jhayco & Mora", None)]));
        assert!(!mora.owns(&[run("Morat", None)]));
        assert!(!Artist::new("UCj", "Joy").owns(&[run("Jesse & Joy", None)]));
    }

    #[test]
    fn a_search_row_gives_its_type_artist_and_year() {
        let i = Item::search_row(&row("album", "Single • Alex Campos • 2024"));
        assert!(i.typed_single());
        assert_eq!((i.credits[0].text.as_str(), i.year), ("Alex Campos", Some(2024)));
        let p = Item::search_row(&row("playlist", "Someone • 40K views"));
        assert_eq!((p.credits[0].text.as_str(), p.year), ("Someone", None));
    }

    #[test]
    fn a_card_of_the_artists_page_credits_nobody() {
        let i = Item::card(&row("album", "Album • 2021"));
        assert_eq!((i.credits.len(), i.year), (0, Some(2021)));
        assert!(Artist::new("UCa", "Anyone").owns_album(&i));
    }

    #[test]
    fn durations_read_in_seconds() {
        assert_eq!(seconds(Some("3:47")), Some(227));
        assert_eq!(seconds(Some("1:02:03")), Some(3723));
        assert_eq!(seconds(Some("0:00")), None);
        assert_eq!(seconds(None), None);
    }
}
