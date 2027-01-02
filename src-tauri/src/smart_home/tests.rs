//! The shelves of this computer's history, and by hand those YouTube is asked for.

use innertube::{Session, SongItem};

use super::*;
use crate::db::now_secs;
use crate::smart_queue::SmartQueue;

const DAY: i64 = 86_400;

fn reach(visitor_data: Option<String>) -> (Reach, Arc<SmartQueue>) {
    let db = Arc::new(Db::open(std::path::Path::new(":memory:")).expect("a database"));
    let it = InnerTube::new(Session { visitor_data, ..Session::default() }, None).unwrap();
    let clients = Clients::bundled();
    let (events, _) = tokio::sync::mpsc::unbounded_channel();
    let smart = SmartQueue::new(db.clone(), it.clone(), clients.clone(), events);
    (Reach { db, it, clients }, smart)
}

fn play(db: &Db, id: &str, title: &str, artist: &str, at: i64) {
    let song = serde_json::json!({
        "video_id": id, "title": title, "artists": artist, "duration": "3:10",
        "artist_runs": [{"text": artist, "id": format!("UC{artist}")}],
    });
    db.record_listen(id, &song.to_string(), at, 190);
}

fn song(i: usize) -> String {
    format!("song{i:07}")
}

fn find<'a>(shelves: &'a [Shelf], id: &str) -> Option<&'a Shelf> {
    shelves.iter().find(|s| s.id == id)
}

#[tokio::test]
async fn history_makes_the_shelves_of_this_computer() {
    let (from, smart) = reach(None);
    let now = now_secs();
    for i in 0..6 {
        play(&from.db, &song(i), &format!("Old {i}"), &format!("Then {i}"), now - 365 * DAY);
        play(&from.db, &song(i), &format!("Old {i}"), &format!("Then {i}"), now - 364 * DAY);
        // The same weekday and hour, three weeks in a row.
        for week in 1..=3 {
            let at = now - week * 7 * DAY;
            play(&from.db, &song(10 + i), &format!("Now {i}"), &format!("Now {i}"), at);
        }
    }
    let me = Arc::new(smart.listener().await);
    let out = shelves(&from, me.clone(), Group::Local, true, false).await;
    assert_eq!(find(&out, "one_year_ago").expect("a year ago").items.len(), 6);
    assert_eq!(find(&out, "on_repeat").expect("this month").items.len(), 6);
    let mix = find(&out, "day_mix").expect("a mix of the day");
    assert!(mix.name.as_ref().unwrap().contains(':'));
    assert!(mix.items.iter().take(6).any(|c| c.title.starts_with("Now")));

    from.db.reco_put("dislikes", &[]);
    crate::taste::edit_dislikes(&from.db, |d| d.dislike_song(&song(0), None));
    smart.taste_changed();
    let me = Arc::new(smart.listener().await);
    let out = shelves(&from, me, Group::Local, true, false).await;
    let left = find(&out, "one_year_ago").expect("five are enough");
    assert!(left.items.len() == 5 && left.items.iter().all(|c| c.id != song(0)));
}

#[tokio::test]
async fn nobody_new_gets_an_empty_shelf() {
    let (from, smart) = reach(None);
    let me = Arc::new(smart.listener().await);
    assert_eq!(shelves(&from, me, Group::Local, true, false).await, []);
}

#[tokio::test]
async fn a_shelf_kept_for_today_is_not_asked_for_again() {
    let (from, smart) = reach(None);
    let me = Arc::new(smart.listener().await);
    let day = me.clock.day_of(me.clock.now_ms);
    let card: BrowseItem =
        SongItem { video_id: song(1), title: "Kept".into(), ..SongItem::default() }.into();
    let list = Shelf { id: "seasonal".into(), items: vec![card], ..Shelf::default() };
    let stamp = format!("{day}::es");
    keep(&from.db, "seasonal", &Kept { stamp, shelves: vec![list.clone()], ..Kept::default() });
    assert_eq!(shelves(&from, me, Group::Seasonal, true, false).await, [list]);
}

/// `cargo test live_home -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "asks YouTube"]
async fn live_home() {
    let visitor = InnerTube::new(Session::default(), None).unwrap().fetch_visitor_data().await;
    let (from, smart) = reach(visitor.ok());
    let client = from.client().unwrap();
    // A listener who has played three songs and some of what follows them.
    for (n, seed) in ["5anLPw0Efmo", "kJQP7kiw5Fk", "dQw4w9WgXcQ"].into_iter().enumerate() {
        let page = from.it.next(client, Some(seed), None).await.expect("YouTube answers");
        for (i, item) in page.items.iter().take(4).enumerate() {
            let json = serde_json::to_string(item).unwrap();
            let at = now_secs() - (3 + n as i64 + i as i64) * DAY;
            from.db.record_listen(&item.video_id, &json, at, 200);
        }
    }
    let me = Arc::new(smart.listener().await);
    for group in
        [Group::Local, Group::Mixes, Group::Similar, Group::Seasonal, Group::Weekly, Group::Daily]
    {
        let at = std::time::Instant::now();
        let out = shelves(&from, me.clone(), group, true, false).await;
        println!("==== {group:?} {:?}", at.elapsed());
        for s in out {
            println!("== {} {:?} {:?}: {}", s.id, s.name, s.label, s.items.len());
            for c in s.items {
                println!("  {} · {} · {}", c.kind, c.title, c.subtitle.unwrap_or_default());
            }
        }
    }
}
