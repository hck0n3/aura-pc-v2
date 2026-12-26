//! "Pedir música": a request in plain words becomes a queue, as in Aura for Android. What the words
//! mean and which songs answer them is decided in `aura_reco::request`; here is what it is asked of.

pub mod ai;
mod ai_music;
mod karaoke;
pub mod listener;
mod produce;
mod search;
pub mod session;
pub mod targets;
mod years;
pub mod youtube;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::listener::Taste;
    use super::produce::{produce, Ctx};
    use super::youtube::YouTube;
    use crate::db::Db;

    /// `ASK="rock de los 80|solo Queen" cargo test -p aura-app live_requests -- --ignored --nocapture`
    /// `REFUSED=1`: as if YouTube refused every search.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "asks YouTube Music"]
    async fn live_requests() {
        let locale = innertube::Locale { gl: "HN".into(), hl: "es".into() };
        let session = innertube::Session { locale, ..Default::default() };
        let it = innertube::InnerTube::new(session, None).unwrap();
        let db = Arc::new(Db::open(std::path::Path::new(":memory:")).unwrap());
        let youtube = YouTube::new(it, innertube::Clients::bundled(), db);
        let taste = Taste::read(&youtube.db);
        let ctx = Ctx { youtube: &youtube, taste: &taste, year: 2026, on_found: &|| {} };
        let asked = std::env::var("ASK").unwrap_or("rock en español de los 80".into());
        let mut nothing = Vec::new();
        for asked in asked.split('|') {
            if std::env::var("REFUSED").is_ok() {
                crate::lookup::refuse();
            }
            let from = std::time::Instant::now();
            let found = produce(&ctx, asked, 12, None, None).await.unwrap_or_default();
            println!(
                "\n## {asked} -> {} in {:.1?}, ai={} lock={:?} karaoke={:?}",
                found.name,
                from.elapsed(),
                found.from_ai,
                found.lock.as_ref().map(|l| &l.name),
                found.karaoke
            );
            for song in &found.songs {
                println!("   {} - {} ({})", song.names().join(", "), song.title, song.id);
            }
            if found.songs.is_empty() {
                nothing.push(asked);
            }
        }
        assert!(nothing.is_empty(), "nothing for {nothing:?}");
    }
}
