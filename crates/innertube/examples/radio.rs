//! Debug tool: what the smart queue's sources answer for a song.
//!   cargo run -p innertube --example radio -- <videoId> "<search>"

use innertube::{Clients, InnerTube, Session};

#[tokio::main]
async fn main() {
    let id = std::env::args().nth(1).expect("usage: radio <videoId> <search>");
    let query = std::env::args().nth(2).expect("usage: radio <videoId> <search>");
    let it = InnerTube::new(Session::default(), None).unwrap();
    let vd = it.fetch_visitor_data().await.ok();
    let it = InnerTube::new(Session { visitor_data: vd, ..Session::default() }, None).unwrap();
    let clients = Clients::bundled();
    let (c, web) = (clients.get("WEB_REMIX").unwrap(), clients.get("WEB").unwrap());

    let list = format!("RDAMVM{id}");
    let first = it.next(c, Some(&id), Some(&list)).await.unwrap();
    println!("radio: {} songs, more: {}", first.items.len(), first.continuation.is_some());
    if let Some(token) = first.continuation {
        let next = it.next_page(c, Some(&id), &list, &token).await.unwrap();
        println!("next page: {} songs, more: {}", next.items.len(), next.continuation.is_some());
    }
    println!("related: {} songs", it.related_songs(c, &id).await.unwrap().len());
    let page = it.search_songs_page(c, &query, None).await.unwrap();
    println!("search: {} songs, more: {}", page.items.len(), page.continuation.is_some());
    if let Some(token) = page.continuation {
        let next = it.search_songs_page(c, &query, Some(&token)).await.unwrap();
        println!("next page: {} songs, more: {}", next.items.len(), next.continuation.is_some());
    }
    for list in it.search_lists(c, &query).await.unwrap().iter().take(6) {
        println!("list: {} {}", list.id, list.title);
    }
    println!("made with AI: {:?}", it.made_with_ai(web, &id).await);
}
