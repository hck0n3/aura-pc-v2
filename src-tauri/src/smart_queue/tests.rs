//! The offline half: what counts as heard, what is learnt from a song that ends, and the order. The
//! live half, run by hand, builds real queues.

use aura_reco::ranking::Focus;
use aura_reco::style_continuity::Override;
use innertube::Session as Web;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

use super::*;

fn item(id: &str, title: &str, artist: &str) -> SongItem {
    serde_json::from_value(serde_json::json!({
        "video_id": id, "title": title, "artists": artist,
        "artist_runs": [{"text": artist, "id": format!("UC{artist}")}], "duration": "3:10",
    }))
    .expect("a queue row")
}

fn queue() -> (Arc<SmartQueue>, UnboundedReceiver<Event>) {
    queue_as(None)
}

fn queue_as(visitor_data: Option<String>) -> (Arc<SmartQueue>, UnboundedReceiver<Event>) {
    let db = Arc::new(Db::open(std::path::Path::new(":memory:")).expect("a database"));
    let (events, told) = unbounded_channel();
    let it = InnerTube::new(Web { visitor_data, ..Web::default() }, None).unwrap();
    (SmartQueue::new(db, it, Clients::bundled(), events), told)
}

fn view(items: Vec<SongItem>) -> View {
    View { items, at: 0, parked: false, reserve: false, shuffled: false }
}

fn radio_of(q: &SmartQueue, song: &SongItem) -> Arc<QueueMemory> {
    q.begin(Origin { anchor: Some(song.clone()), ..Origin::default() })
}

fn skipped_after(heard_ms: i64) -> Option<Ended> {
    Some(Ended {
        heard_ms,
        duration_ms: 190_000,
        how: How::Skip,
        app_moved_on: false,
        in_order: true,
    })
}

#[tokio::test]
async fn what_was_served_is_heard_even_after_a_restart() {
    let (q, _told) = queue();
    let seed = item("aaaaaaaaaaa", "Seed", "One");
    let mem = radio_of(&q, &seed);
    let given = item("bbbbbbbbbbb", "Given Song", "Two");
    q.serve(&mem, &[song_of(&given)]);
    let version = item("ccccccccccc", "Given Song (Official Video)", "Two");
    let other = item("ddddddddddd", "Another Song", "Two");
    let again = SmartQueue::new(q.db.clone(), q.it.clone(), q.clients.clone(), q.events.clone());
    for q in [&q, &again] {
        let heard = q.heard(&[]).await;
        assert!(heard.has(&song_of(&given)) && heard.has(&song_of(&version)));
        assert!(!heard.has(&song_of(&other)));
    }
}

#[tokio::test]
async fn a_second_quick_skip_of_a_singer_asks_for_a_new_order() {
    let (q, mut told) = queue();
    let mem = radio_of(&q, &item("aaaaaaaaaaa", "Seed", "One"));
    let songs = [
        item("bbbbbbbbbbb", "First", "Two"),
        item("ccccccccccc", "Second", "Two"),
        item("ddddddddddd", "Third", "Three"),
    ];
    mem.state().added.extend(songs.iter().map(|s| s.video_id.clone()));
    q.song_changed(None, Some(&songs[0]), false);
    q.song_changed(skipped_after(4_000), Some(&songs[1]), false);
    assert!(told.try_recv().is_err());
    q.song_changed(skipped_after(4_000), Some(&songs[2]), false);
    assert!(matches!(told.try_recv(), Ok(Event::Reorder)));
    assert_eq!(taste::quick_skips(&q.db).len(), 2);
    assert!(mem.state().skips.penalty(&["Two".into()]) > 0.0);
}

#[tokio::test]
async fn the_seeds_own_singer_is_not_punished() {
    let (q, _told) = queue();
    let mem = radio_of(&q, &item("aaaaaaaaaaa", "Seed", "One"));
    let other = item("bbbbbbbbbbb", "Other", "One");
    q.song_changed(None, Some(&other), false);
    for _ in 0..2 {
        q.song_changed(skipped_after(4_000), Some(&item("ccccccccccc", "Next", "One")), false);
        q.song_changed(skipped_after(4_000), Some(&other), false);
    }
    assert_eq!(mem.state().skips.penalty(&["One".into()]), 0.0);
}

#[tokio::test]
async fn a_card_without_its_singer_learns_it_from_the_radio() {
    let (q, _told) = queue();
    let full = item("aaaaaaaaaaa", "Seed", "One");
    let mut card = SongItem { artists: "3:10".into(), ..full.clone() };
    card.artist_runs.clear();
    let mem = radio_of(&q, &card);
    assert!(mem.context().seed_artists().is_empty());
    card.adopt_credit(&full);
    mem.credit(&card);
    assert_eq!(mem.context().seed_artists(), [("One".to_owned(), "UCOne".to_owned())]);
    mem.credit(&item("bbbbbbbbbbb", "Other", "Two"));
    assert_eq!(mem.context().seed_artists().len(), 1, "another song is not the seed");
}

#[tokio::test]
async fn songs_heard_before_their_turn_are_put_in_the_order_that_goes_well() {
    let (q, _told) = queue();
    let songs = ["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc", "ddddddddddd"]
        .map(|id| item(id, "Song", &format!("Singer {id}")));
    let edge = |key| tempo::Edge { tempo: None, key: Some(key) };
    assert!(q.wants_key("bbbbbbbbbbb"));
    for (song, key) in songs.iter().zip([8, 8, 2, 9]) {
        q.heard_ahead(&song.video_id, (edge(key), edge(key)));
    }
    assert!(q.wants_tempo("bbbbbbbbbbb"), "nobody listened to it yet");
    assert!(!q.wants_key("bbbbbbbbbbb"));
    assert_eq!(q.match_order(&songs, 2, 2), [1, 0]);
}

#[tokio::test]
async fn a_disliked_song_leaves_the_queue_and_the_rest_keeps_its_order() {
    let (q, _told) = queue();
    let seed = item("aaaaaaaaaaa", "Seed", "One");
    let mem = radio_of(&q, &seed);
    let items = vec![
        seed,
        item("bbbbbbbbbbb", "Next", "Two"),
        item("ccccccccccc", "Unwanted", "Three"),
        item("ddddddddddd", "Last", "Four"),
    ];
    mem.state().added.extend(items[1..].iter().map(|s| s.video_id.clone()));
    q.reorder(&mem, &view(items.clone())).await;
    taste::edit_dislikes(&q.db, |d| d.songs.insert("ccccccccccc".into()));
    q.taste_changed();
    let plan = q.reorder(&mem, &view(items)).await.expect("something to do");
    assert_eq!(plan.target, vec![0, 1, 3]);
}

#[test]
fn a_queue_that_was_replaced_knows_it() {
    let (q, _told) = queue();
    let first = radio_of(&q, &item("aaaaaaaaaaa", "Seed", "One"));
    assert_eq!(q.focus(), Focus::Balanced);
    radio_of(&q, &item("bbbbbbbbbbb", "Other", "Two"));
    assert!(first.is_replaced() && !q.memory().unwrap().is_replaced());
}

#[tokio::test]
async fn an_opened_mood_steers_until_a_list_plays() {
    let (q, _told) = queue();
    let mood = || Some(Mood { params: "x".into(), title: "Party".into() });
    let mem = radio_of(&q, &item("aaaaaaaaaaa", "Seed", "One"));
    assert!(!q.steered(&mem));
    q.set_mood(mood());
    assert!(q.steered(&mem));
    let next = radio_of(&q, &item("bbbbbbbbbbb", "Other", "Two"));
    assert!(q.steered(&next), "a song's radio keeps it");
    let pool = vec![item("ccccccccccc", "A", "One"), item("ddddddddddd", "B", "Two")];
    let list = q.begin(Origin { pool, ..Origin::default() });
    assert!(!q.steered(&list));
}

#[tokio::test]
async fn the_corrected_style_is_shown_and_learnt() {
    let (q, _told) = queue();
    let seed = item("aaaaaaaaaaa", "Cumbia Sampuesana", "One");
    let mem = radio_of(&q, &seed);
    let before = q.steering(&mem).follow.expect("a preview");
    assert_eq!(before.styles, ["cumbia"]);
    q.say_style(&mem, Some(&seed), Some(Override::Exact("salsa".into())));
    let after = q.steering(&mem);
    let follow = after.follow.expect("a preview");
    assert_eq!((follow.detected, follow.styles), (before.detected, vec!["salsa".to_owned()]));
    assert_eq!(q.facts().artist_style(Some("One")).as_deref(), Some("salsa"));
    assert!(after.styles.windows(2).any(|w| w[0].name < w[1].name));
}

#[tokio::test]
async fn a_queue_that_is_not_christian_lets_go_of_the_singers_known_to_be() {
    let (q, _told) = queue();
    let seed = item("aaaaaaaaaaa", "Seed", "One");
    let mem = radio_of(&q, &seed);
    let tail = [item("bbbbbbbbbbb", "Praise", "Two"), item("ccccccccccc", "Song", "Three")];
    mem.state().added.extend(tail.iter().map(|i| i.video_id.clone()));
    crate::music_facts::record_user_faith(&q.db, "Two", true);
    assert!(q.unfit(&mem, &seed, &tail).await.is_empty());
    q.say_faith(&mem, false);
    assert_eq!(q.unfit(&mem, &seed, &tail).await, HashSet::from(["bbbbbbbbbbb".to_owned()]));
    assert_eq!(q.facts().faith_of_name("One"), Some(false));
}

#[tokio::test]
async fn a_queue_made_again_drops_the_radio_it_was_reading() {
    let (q, _told) = queue();
    let mem = radio_of(&q, &item("aaaaaaaaaaa", "Seed", "One"));
    q.continue_radio(&mem, "aaaaaaaaaaa", "RDAMVMaaaaaaaaaaa", Some("next".into()));
    assert!(mem.has_next_page());
    let (cursor, rebuilds) = {
        let st = mem.state();
        (st.radio.clone().unwrap(), st.rebuilds)
    };
    q.rebuild_for(&mem, true);
    assert!(!mem.has_next_page());
    assert!(!mem.move_radio(rebuilds, cursor), "a page asked for before is thrown away");
    assert!(!mem.has_next_page());
}

/// `SMART_SEED=<videoId> cargo test live_queue -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "asks YouTube"]
async fn live_queue() {
    let visitor = InnerTube::new(Web::default(), None).unwrap().fetch_visitor_data().await;
    let (q, _told) = queue_as(visitor.ok());
    let id = std::env::var("SMART_SEED").unwrap_or_else(|_| "5anLPw0Efmo".into());
    let seed = q.it.next(q.client(), Some(&id), None).await.expect("YouTube answers");
    let seed = seed.items.into_iter().find(|i| i.video_id == id).expect("the song itself");
    let show = |label: &str, songs: &[SongItem], mem: &QueueMemory| {
        let reasons = mem.reasons();
        println!("== {label}: {}", songs.len());
        for s in songs {
            let why = reasons.get(&s.video_id).map_or("-", Reason::key);
            println!("  {} · {} [{why}]", s.title, s.artists);
        }
    };
    let mem = radio_of(&q, &seed);
    let at = Instant::now();
    let (radio, cursor) = q.radio(&seed.video_id).await.expect("a radio");
    q.continue_radio(&mem, &cursor.seed, &cursor.playlist, cursor.token);
    let first = q.first_songs(&mem, &seed, radio).await;
    show(&format!("{} · {} ({:?})", seed.title, seed.artists, at.elapsed()), &first, &mem);
    let mut items = vec![seed];
    let singer = q.singers_songs(&mem, &items).await;
    show("the singer's own", &singer, &mem);
    items.extend(singer.into_iter().chain(first));
    for round in 1..=3 {
        let at = Instant::now();
        let view = View {
            at: items.len() - 1,
            items: items.clone(),
            parked: false,
            reserve: false,
            shuffled: false,
        };
        let found = q.hunt(&mem, view).await;
        show(&format!("round {round} ({:?})", at.elapsed()), &found.songs, &mem);
        items.extend(found.songs);
    }
    let ids: HashSet<&String> = items.iter().map(|i| &i.video_id).collect();
    assert_eq!(ids.len(), items.len(), "nothing twice");
    let chips = q.chips(&items[0].video_id).await;
    println!("== radios: {chips:?}");
    if let Some(chip) = chips.into_iter().find(|c| c.radio.is_some()) {
        let label = chip.label.clone();
        let view = View { at: 0, items: items.clone(), ..view(Vec::new()) };
        let turned = q.turn_to(&mem, &view, Vec::new(), chip).await;
        show(&format!("turned to {label}"), &turned.unwrap_or_default(), &mem);
    }
    let home = q.it.home(q.client(), None).await.expect("a home page");
    if let Some(mood) = home.chips.first() {
        println!("mood: {}", mood.title);
        q.set_mood(Some(Mood { params: mood.params.clone(), title: mood.title.clone() }));
        let mem = radio_of(&q, &items[0]);
        let found = q.hunt(&mem, view(vec![items[0].clone()])).await;
        show(&format!("the mood, named {:?}", found.title), &found.songs, &mem);
        q.set_mood(None);
    }
    let list = q.begin(Origin {
        pool: items[..items.len().min(12)].to_vec(),
        context_id: Some("VLtest".into()),
        ..Origin::default()
    });
    let view =
        View { at: 11.min(items.len() - 1), items, parked: false, reserve: false, shuffled: false };
    let at = Instant::now();
    let found = q.hunt(&list, view).await;
    show(&format!("after a list ({:?})", at.elapsed()), &found.songs, &list);
}
