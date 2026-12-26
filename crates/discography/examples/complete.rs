//! Debug tool: complete an artist against the live services and print what was added.
//!   cargo run -p discography --example complete -- "<artist>" [region] [folder to keep it in]

use std::sync::Mutex;
use std::time::Instant;

use discography::engine::Engine;
use discography::item::{Artist, Item};
use discography::kept::{Shelf, View};
use discography::list::Ask;
use discography::lists::Listed;
use discography::memory::Memory;
use discography::page::{is_singles_shelf, Labels};
use discography::prepared::{Lists, Wait};
use discography::youtube::{Catalog, YouTube};
use innertube::{Clients, InnerTube, Session, METADATA_CLIENT};

fn show(label: &str, items: &[Item]) {
    println!("\n== {label}: {}", items.len());
    for i in items {
        println!(
            "  {:<5} {:<60} {}",
            i.year.map_or(String::new(), |y| y.to_string()),
            i.title,
            i.id
        );
    }
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let name = args.next().expect("usage: complete <artist> [region] [folder]");
    let region = args.next().unwrap_or_else(|| "us".to_owned());
    let folder =
        args.next().map_or_else(|| std::env::temp_dir().join("aura-discography"), Into::into);

    let language = std::env::var("AURA_LANG").unwrap_or_else(|_| "en".to_owned());

    let it = InnerTube::new(Session::default(), None).unwrap();
    let visitor_data = it.fetch_visitor_data().await.ok();
    let it = InnerTube::new(Session { visitor_data, ..Session::default() }, None).unwrap();
    let clients = Clients::bundled();
    let client = clients.get(METADATA_CLIENT).unwrap();
    let found = it.search_cards(client, &name, "artists").await.expect("artist search");
    let id = found.first().expect("no such artist").id.clone();
    let page = it.artist(client, &id).await.expect("artist page");
    let artist = Artist::new(&id, page.name.as_deref().unwrap_or(&name));
    println!("{} ({id})", artist.name);

    let memory = Memory::default();
    let web = reqwest::Client::new();
    let yt = YouTube { it: &it, client };
    let engine =
        Engine { yt: &yt, web: &web, memory: &memory, region: &region, language: &language };
    let shelf = Shelf(&folder);
    for s in &page.sections {
        println!("  shelf {:<30} {}", s.title, s.items.len());
    }
    let start = Instant::now();
    let labels = Labels {
        albums: "Albums".into(),
        singles: "Singles & EPs".into(),
        live: "Live albums".into(),
        compilations: "Compilations".into(),
        playlists: "Playlists".into(),
        videos: "Music videos".into(),
        similar: "Fans might also like".into(),
    };
    let last: Mutex<Option<View>> = Mutex::new(None);
    engine
        .open_page(&shelf, &artist, &page, &[], &labels, &|v| {
            println!("  [{:>5.1?}] page", start.elapsed());
            *last.lock().unwrap() = Some(v);
        })
        .await;
    let view = last.into_inner().unwrap().expect("a page");
    let titles = |songs: &[innertube::SongItem]| {
        songs.iter().map(|s| s.title.clone()).collect::<Vec<_>>().join(" / ")
    };
    println!("popular before: {}", titles(&page.top_songs));
    println!("popular after:  {}", titles(view.top_songs.as_deref().unwrap_or_default()));
    let lists = view.sections.iter().flat_map(|s| &s.items);
    for list in lists.filter(|i| i.id.starts_with(discography::lists::PREFIX)).take(2) {
        let id = list.id.trim_start_matches(discography::lists::PREFIX);
        if let Some(job) = memory.searches.claim(id, 0) {
            engine.search(&Lists(&folder.join("lists")), job).await;
        }
        let found = memory.list_page(id, 0, Wait::Page).await;
        let (songs, next) = found.unwrap_or_default();
        println!("list {}: {} songs, next {next:?}: {}", list.title, songs.len(), titles(&songs));
    }
    if let Some(id) = &page.top_songs_id {
        let listed: Vec<Listed> = yt
            .playlist(id)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|s| Listed { id: s.video_id, title: s.title, by: s.artists })
            .collect();
        let found = engine.missing_songs(&artist, &listed).await.unwrap_or_default();
        println!("songs: {} listed, {} missing: {}", listed.len(), found.len(), titles(&found));
    }
    println!("latest: {:?}", view.latest.as_ref().map(|l| (&l.title, &l.subtitle, &l.id)));
    for e in &view.essentials {
        println!("essential: {} ({}): {:?}", e.item.title, e.item.id, e.note);
    }
    println!("bio (settled: {}): {:?}", view.bio_settled, view.bio);
    for (n, s) in view.sections.iter().enumerate() {
        if n == view.tail {
            println!("\n-- Appears on goes here --");
        }
        show(&s.title, &s.items.iter().map(Item::card).collect::<Vec<_>>());
    }
    show("Appears on", &view.appears_on.iter().map(Item::card).collect::<Vec<_>>());

    for s in &page.sections {
        let Some(more) = &s.more_browse_id else { continue };
        if !s.items.iter().all(|i| i.kind == "album") {
            continue;
        }
        let grid = it.browse_grid(client, more, s.more_params.as_deref()).await.expect("grid");
        let ask = Ask {
            artist: artist.clone(),
            base: grid.iter().map(Item::card).collect(),
            singles: is_singles_shelf(&page.sections, &s.title),
        };
        let start = Instant::now();
        let last = Mutex::new(Vec::new());
        engine
            .open_list(&shelf, &ask, &|items| {
                println!("  [{:>5.1?}] {} -> {}", start.elapsed(), ask.base.len(), items.len());
                *last.lock().unwrap() = items;
            })
            .await;
        let items = last.into_inner().unwrap();
        let new: Vec<Item> =
            items.iter().filter(|i| !ask.base.iter().any(|b| b.id == i.id)).cloned().collect();
        show(&format!("{} (see all) new", s.title), &new);
        let gone: Vec<Item> =
            ask.base.iter().filter(|b| !items.iter().any(|i| b.id == i.id)).cloned().collect();
        show(&format!("{} (see all) replaced or merged", s.title), &gone);
    }
}
