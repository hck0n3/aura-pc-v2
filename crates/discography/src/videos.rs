//! The artist's music videos (`ArtistMusicVideos`): only official ones, and the ones Apple Music
//! lists that the page lacks.

use std::collections::HashSet;
use std::sync::LazyLock;

use innertube::models::metadata::ArtistRun;
use innertube::{ArtistCarousel, BrowseItem, SongItem};
use regex::Regex;

use crate::item::{song_credits, Artist, Item, Kind};
use crate::titles::fold;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).expect("a constant"));
    };
}

re!(BRACKETED, r"[(\[]([^)\]]*)[)\]]");
re!(
    OFFICIAL_TAG,
    concat!(
        r"^(?:official (?:music )?video(?: clip)?|official (?:hd|4k) video|video ?clip oficial|",
        r"video oficial|clip officiel)(?: (?:hd|4k))?$"
    )
);
// What says an upload isn't the music video wherever it stands in the title, and what says so only
// in brackets or after a dash or a bar. On folded text.
re!(
    NOT_ANYWHERE,
    concat!(
        r"\b(?:lyrics?|video ?lyrics?|video lirico|lirik|paroles|visuali[sz]er|karaoke|",
        r"official audio|audio oficial|audio official|instrumental oficial|8d audio|sped up|slowed|",
        r"official trailer|behind the scenes|making of)\b"
    )
);
re!(
    NOT_IN_A_PART,
    concat!(
        r"^(?:(?:con |video (?:con )?|official |oficial )?letras?|(?:official |oficial )?audio|",
        r"visualizador|instrumental|pista|playback|(?:official )?teaser|(?:official )?trailer|",
        r"detras de camaras)\b"
    )
);
re!(
    LYRICS_LIST,
    r"\b(?:lyrics?|video ?lyrics?|videos? (?:con )?letras?|con letras?|videos? liricos?)\b"
);
// In the languages whose word differs, so the page's shelf isn't doubled. On lowercase text.
re!(VIDEO_WORD, "v[ií]deo|видео|відео|ビデオ|動画|동영상|视频|影片|فيديو");
re!(LIVE_WORD, r"\b(?:live|vivo|directo|concert|concierto)\b");

/// Whether a video's title is that of a music video: not a lyric video, an audio-only upload, a
/// visualizer or a karaoke, which YouTube Music files as the artist's videos too.
pub fn is_official_title(title: &str) -> bool {
    if NOT_ANYWHERE.is_match(&fold(title)) {
        return false;
    }
    let bracketed = BRACKETED.captures_iter(title).map(|c| c.get(1).map_or("", |m| m.as_str()));
    let after = title.split(" - ").flat_map(|p| p.split(" | ")).skip(1);
    !bracketed.chain(after).any(|p| NOT_IN_A_PART.is_match(&fold(p)))
}

/// A playlist of lyric videos.
fn is_lyrics_list(title: &str) -> bool {
    LYRICS_LIST.is_match(&fold(title))
}

/// What two titles of a video are compared by: without a leading "<artist> - " and the brackets
/// that only say it is official. Any other bracket stays: "WE PRAY (TINI Version)" is not "WE PRAY".
fn title_key(title: &str, artist: &str) -> String {
    let title = match title.split_once(" - ") {
        Some((head, rest)) if !head.is_empty() && fold(head) == fold(artist) => rest,
        _ => title,
    };
    fold(&BRACKETED.replace_all(title, |c: &regex::Captures| {
        if OFFICIAL_TAG.is_match(&fold(&c[1])) {
            " ".to_owned()
        } else {
            c[0].to_owned()
        }
    }))
}

/// A shelf whose title says videos (or live ones) and that holds some. "Latest episodes" does too, and
/// isn't one.
fn is_videos(s: &ArtistCarousel) -> bool {
    let titled =
        VIDEO_WORD.is_match(&s.title.to_lowercase()) || LIVE_WORD.is_match(&fold(&s.title));
    titled && s.items.iter().all(|i| i.kind == "song") && s.items.iter().any(|i| i.is_video)
}

/// The shelf of music videos, not the one of live performances.
pub fn is_music_videos(s: &ArtistCarousel) -> bool {
    is_videos(s) && !LIVE_WORD.is_match(&fold(&s.title))
}

pub fn is_live_videos(s: &ArtistCarousel) -> bool {
    is_videos(s) && !is_music_videos(s)
}

/// Take what isn't an official video out of the page's shelves. `uploads` are the ids of the
/// videos YouTube says a user uploaded.
pub fn official_only(sections: &mut Vec<ArtistCarousel>, uploads: &[String]) {
    for s in sections.iter_mut() {
        let videos = is_videos(s);
        s.items.retain(|i| match i.kind {
            "playlist" => !is_lyrics_list(&i.title),
            "song" if videos && i.is_video => {
                is_official_title(&i.title) && !uploads.contains(&i.id)
            }
            _ => true,
        });
    }
    sections.retain(|s| !s.items.is_empty());
}

/// The titles still to look for: Apple's that no shelf of the page shows, each once.
pub fn wanted(apple: &[String], sections: &[ArtistCarousel], artist: &str) -> Vec<String> {
    let shown = sections.iter().filter(|s| is_music_videos(s)).flat_map(|s| &s.items);
    let mut keys: HashSet<String> = shown.map(|i| title_key(&i.title, artist)).collect();
    keys.insert(String::new());
    let official = apple.iter().filter(|t| is_official_title(t));
    official.filter(|t| keys.insert(title_key(t, artist))).cloned().collect()
}

/// The artist's own video of this title. `found` says of each hit whether it is the official one.
pub fn pick(title: &str, found: &[(SongItem, bool)], artist: &Artist) -> Option<Item> {
    let key = title_key(title, &artist.name);
    found
        .iter()
        .find(|(s, official)| {
            *official && credited(s, artist) && title_key(&s.title, &artist.name) == key
        })
        .map(|(s, _)| card(s))
}

/// The videos of a search for the artist's name that are theirs, for a page with no such shelf.
pub fn theirs(found: &[(SongItem, bool)], artist: &Artist) -> Vec<Item> {
    const SHELF: usize = 20;
    found
        .iter()
        .filter(|(s, _)| s.is_video && artist.owns_song(s) && is_official_title(&s.title))
        .take(SHELF)
        .map(|(s, _)| card(s))
        .collect()
}

fn credited(song: &SongItem, artist: &Artist) -> bool {
    let name = fold(&artist.name);
    song_credits(song)
        .iter()
        .any(|c: &ArtistRun| c.id.as_deref() == Some(&artist.id) || fold(&c.text) == name)
}

fn card(s: &SongItem) -> Item {
    Item {
        kind: Kind::Song,
        subtitle: Some(s.artists.clone()).filter(|a| !a.is_empty()),
        thumbnail: s.thumbnail.clone(),
        credits: s.artist_runs.clone(),
        explicit: s.explicit,
        duration: s.duration.clone(),
        album_id: s.album_id.clone(),
        play_count: s.play_count.clone(),
        is_video: true,
        ..Item::album(&s.video_id, &s.title)
    }
}

/// Add `videos` after the ones the page shows, or as a shelf called `title`.
pub fn place(sections: &mut Vec<ArtistCarousel>, videos: &[Item], artist: &str, title: &str) {
    let shown = || sections.iter().filter(|s| is_music_videos(s)).flat_map(|s| &s.items);
    let mut ids: HashSet<String> = shown().map(|i| i.id.clone()).collect();
    let mut keys: HashSet<String> = shown().map(|i| title_key(&i.title, artist)).collect();
    let new: Vec<BrowseItem> = videos
        .iter()
        .filter(|v| is_official_title(&v.title))
        .filter(|v| ids.insert(v.id.clone()) && keys.insert(title_key(&v.title, artist)))
        .map(Item::to_browse)
        .collect();
    if new.is_empty() {
        return;
    }
    match sections.iter_mut().find(|s| is_music_videos(s)) {
        Some(s) => s.items.extend(new),
        None => sections.push(ArtistCarousel {
            title: title.to_owned(),
            items: new,
            more_browse_id: None,
            more_params: None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, title: &str, by: &str) -> SongItem {
        SongItem {
            video_id: id.into(),
            title: title.into(),
            artists: by.into(),
            is_video: true,
            ..SongItem::default()
        }
    }

    #[test]
    fn lyric_videos_and_audio_uploads_are_no_music_videos() {
        for no in [
            "Light Of The World (Lyric Video)",
            "Lauren Daigle - Ego (Official Lyric Video)",
            "Natan El Profeta - Olvidarla (video lyric)",
            "Bendecido (Audio Oficial)",
            "Mi Canción (Letra)",
            "Mi Canción | Video Letra",
        ] {
            assert!(!is_official_title(no), "{no}");
        }
        for yes in
            ["Rescue (Official Music Video)", "Audio", "Letra y Música", "Tu Poeta (En Vivo)"]
        {
            assert!(is_official_title(yes), "{yes}");
        }
    }

    #[test]
    fn a_video_is_matched_by_its_title_and_its_artist() {
        let tini = Artist::new("UCt", "TINI");
        let found = [
            (video("fan", "We Pray", "TINI"), false),
            (video("other", "We Pray (TINI Version)", "TINI"), true),
            (video("alien", "We Pray", "Coldplay"), true),
            (video("it", "TINI - We Pray (Official Video)", "TINI"), true),
        ];
        assert_eq!(pick("WE PRAY", &found, &tini).unwrap().id, "it");
        assert!(pick("Cupido", &found, &tini).is_none());
    }

    #[test]
    fn the_page_keeps_official_videos_and_gets_the_missing_ones() {
        let shelf = |title: &str, items: Vec<Item>| ArtistCarousel {
            title: title.into(),
            items: items.iter().map(Item::to_browse).collect(),
            more_browse_id: None,
            more_params: None,
        };
        let v = |id: &str, title: &str| card(&video(id, title, "X"));
        let mut page =
            vec![shelf("Vídeos", vec![v("a", "Uno"), v("b", "Dos (Letra)"), v("c", "Tres")])];
        official_only(&mut page, &["c".to_owned()]);
        assert_eq!(page[0].items.len(), 1);
        let apple = [
            "UNO".to_owned(),
            "Cinco (Lyric Video)".to_owned(),
            "Cuatro".to_owned(),
            "cuatro".to_owned(),
        ];
        assert_eq!(wanted(&apple, &page, "X"), ["Cuatro"]);
        place(&mut page, &[v("z", "X - Uno"), v("d", "Cuatro")], "X", "Videos");
        let ids: Vec<&str> = page[0].items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["a", "d"]);
        let mut none = Vec::new();
        place(&mut none, &[v("d", "Cuatro")], "X", "Videos");
        assert_eq!(none[0].title, "Videos");
    }
}
