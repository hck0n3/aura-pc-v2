//! Debug tool: open stores' lists against the live services and say how long their songs take.
//!   cargo run -p discography --example list -- <folder to keep them in> sp:<id> ap:us:pl.<id> …

use std::path::PathBuf;
use std::time::Instant;

use discography::engine::Engine;
use discography::memory::Memory;
use discography::prepared::{Lists, Wait};
use discography::youtube::YouTube;
use innertube::{Clients, InnerTube, Session, METADATA_CLIENT};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let folder: PathBuf = args.next().expect("usage: list <folder> <id>…").into();
    let lists = Lists(&folder);
    let it = InnerTube::new(Session::default(), None).unwrap();
    let visitor_data = it.fetch_visitor_data().await.ok();
    let it = InnerTube::new(Session { visitor_data, ..Session::default() }, None).unwrap();
    let clients = Clients::bundled();
    let yt = YouTube { it: &it, client: clients.get(METADATA_CLIENT).unwrap() };
    let web = reqwest::Client::new();
    let memory = Memory::default();
    let engine = Engine { yt: &yt, web: &web, memory: &memory, region: "us", language: "en" };
    for id in args {
        println!("{id}");
        let start = Instant::now();
        let job = memory.searches.claim(&id, 0).expect("each list once");
        let pages = async {
            let (mut at, mut songs) = (0, 0);
            while let Some((page, next)) = memory.list_page(&id, at, Wait::First).await {
                songs += page.len();
                println!("  [{:>7.1?}] {songs} songs", start.elapsed());
                let Some(next) = next.filter(|n| *n < 60) else { break };
                at = next;
            }
        };
        tokio::join!(engine.search(&lists, job), pages);
        println!("  [{:>7.1?}] searched", start.elapsed());
    }
}
