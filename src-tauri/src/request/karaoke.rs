//! "Karaoke de Amor eterno": the backing tracks of a song, an artist or a style.

use aura_reco::request::karaoke::{label, select, Ask, Kind, SONG_LIST_MAX};
use aura_reco::request::song::Song;

use super::produce::{Ctx, Produced, MAX_NAME};
use super::search::{Pool, POOL, STEPS};
use tokio::time::Instant;

pub async fn search(ctx: &Ctx<'_>, ask: &Ask, target: usize) -> Option<Produced> {
    let youtube = &ctx.youtube;
    let deadline = Instant::now() + STEPS;
    let in_budget = || Instant::now() < deadline;
    let mut pool = Pool::new(POOL * 2);
    let wide = if ask.style_only { (target * 2).max(20) } else { target.max(SONG_LIST_MAX) };
    let pick = |pool: &Pool| select(ask, &pool.songs, wide);
    let thin = |found: &Option<(Kind, Vec<usize>)>| match found {
        None => true,
        Some((Kind::Song, at)) => at.len() < 3,
        Some((_, at)) => at.len() < target.min(10),
    };
    let mut found = None;
    for query in [ask.query(), ask.alt_query(), ask.backing_query()] {
        let (songs, videos) = tokio::join!(youtube.songs(&query), youtube.videos(&query));
        pool.add(songs);
        pool.add(videos);
        found = pick(&pool);
        if !thin(&found) || !in_budget() {
            break;
        }
    }
    let one_song = matches!(found, Some((Kind::Song, _)));
    if (ask.style_only || !one_song) && thin(&found) && in_budget() {
        for list in youtube.playlists(&format!("{} karaoke", ask.subject), 2).await {
            if !in_budget() {
                break;
            }
            pool.add(youtube.playlist(&list.id).await.unwrap_or_default());
        }
        found = pick(&pool);
    }
    let (kind, at) = found.filter(|(_, at)| !at.is_empty())?;
    let mut songs: Vec<Song> = at.iter().map(|i| pool.songs[*i].clone()).collect();
    let name = label(ask, kind, Some(&songs[0].title), MAX_NAME);
    if kind == Kind::Song {
        songs.truncate(target.min(SONG_LIST_MAX));
    } else {
        let fresh: Vec<Song> = songs.iter().filter(|s| !ctx.is_recent(&s.id)).cloned().collect();
        if fresh.len() >= 3 {
            songs = fresh;
        }
        songs.truncate(target);
        ctx.mark_served(&songs);
    }
    Some(Produced { name, songs, karaoke: Some(kind), ..Produced::default() })
}
