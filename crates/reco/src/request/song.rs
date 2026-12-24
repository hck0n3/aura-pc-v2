//! The song these modules judge: what they need of it and nothing else.

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Artist {
    pub name: String,
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artists: Vec<Artist>,
    pub album: Option<String>,
    pub album_id: Option<String>,
}

impl Song {
    pub fn primary(&self) -> Option<&str> {
        self.artists.first().map(|a| a.name.as_str())
    }

    pub fn names(&self) -> Vec<&str> {
        self.artists.iter().map(|a| a.name.as_str()).collect()
    }

    /// Title and album, the text a style or a language is read from.
    pub fn text(&self) -> String {
        match &self.album {
            Some(album) => format!("{} {album}", self.title),
            None => self.title.clone(),
        }
    }
}
