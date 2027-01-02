//! What the listener did that the YouTube account still has to hear about: likes, dislikes, saved
//! albums and follows. Written down before it is sent, so one made without a connection, or right
//! before closing the app, still reaches the account. Port of Android's `utils/AccountPush.kt`.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use innertube::models::metadata::Rating;
use innertube::{InnerTube, YouTubeClient};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::db::Db;

const STORE: &str = "account_push";
/// YouTube's own lists lag behind: for this long after an unlike they can still show the like.
const CONFIRMED_GRACE_MS: i64 = 10 * 60_000;
/// Older than this is given up on.
const MAX_AGE_MS: i64 = 7 * 24 * 60 * 60_000;
/// Refusals (not a missing connection) before giving up.
const MAX_REFUSALS: u32 = 6;
/// Between two calls, so a whole artist's likes never go out as a burst.
const SPACING: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Like,
    Unlike,
    Dislike,
    SaveAlbum,
    UnsaveAlbum,
    Follow,
    Unfollow,
}

impl Op {
    /// A later action on the same thing replaces the earlier one.
    fn group(self) -> &'static str {
        match self {
            Op::Like | Op::Unlike | Op::Dislike => "r",
            Op::SaveAlbum | Op::UnsaveAlbum => "p",
            Op::Follow | Op::Unfollow => "s",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    op: Op,
    id: String,
    /// Who it is for: another account must never receive it.
    account: String,
    seq: i64,
    created_at: i64,
    #[serde(default)]
    failures: u32,
    #[serde(default)]
    refusals: u32,
    #[serde(default)]
    next_at: i64,
    /// When the account took it; 0 while it waits.
    #[serde(default)]
    confirmed_at: i64,
}

impl Entry {
    fn key(&self) -> String {
        key(self.op, &self.id)
    }

    fn is_over(&self, now: i64) -> bool {
        if self.confirmed_at != 0 {
            now - self.confirmed_at >= CONFIRMED_GRACE_MS
        } else {
            self.refusals >= MAX_REFUSALS || now - self.created_at > MAX_AGE_MS
        }
    }
}

fn key(op: Op, id: &str) -> String {
    format!("{}:{id}", op.group())
}

/// 30 s, 1 min, 2 min… and never more than 6 h.
fn backoff_ms(failures: u32) -> i64 {
    (30_000i64 << failures.saturating_sub(1).min(10)).min(6 * 60 * 60_000)
}

/// Files on disk and podcast addresses mean nothing to YouTube.
pub fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The account signed in now, as a name that says nothing about it. `None` when signed out.
pub fn account(db: &Db, it: &InnerTube) -> Option<String> {
    it.is_logged_in().then(|| {
        crate::state::persisted_data_sync_id(db)
            .map_or_else(|| "signed-in".to_owned(), |id| crate::state::identity_selection_key(&id))
    })
}

#[derive(Default)]
pub struct AccountPush {
    wake: Notify,
    seq: AtomicI64,
}

impl AccountPush {
    /// Write these down for `account` and start sending them.
    pub fn submit(&self, db: &Db, account: &str, actions: &[(Op, &str)]) {
        let now = crate::music_facts::now_ms();
        let rows: Vec<(String, String)> = actions
            .iter()
            .filter(|(op, id)| !id.is_empty() && (op.group() != "r" || is_video_id(id)))
            .map(|(op, id)| {
                let last = self.seq.fetch_max(now, Ordering::SeqCst).max(now);
                self.seq.fetch_max(last + 1, Ordering::SeqCst);
                let entry = Entry {
                    op: *op,
                    id: (*id).to_owned(),
                    account: account.to_owned(),
                    seq: last + 1,
                    created_at: now,
                    failures: 0,
                    refusals: 0,
                    next_at: 0,
                    confirmed_at: 0,
                };
                (entry.key(), serde_json::to_string(&entry).unwrap_or_default())
            })
            .collect();
        if !rows.is_empty() {
            db.reco_put(STORE, &rows);
            self.wake.notify_one();
        }
    }

    /// The account just took this by another way: nothing older about it goes after it.
    pub fn forget(&self, db: &Db, op: Op, id: &str) {
        db.reco_edit(STORE, |rows| rows.remove(&key(op, id)));
    }

    /// Something is waiting, or was only just done, about this song: what YouTube says of it is old.
    pub fn knows_better(&self, db: &Db, video_id: &str) -> bool {
        db.reco_get(STORE, &key(Op::Like, video_id))
            .and_then(|json| serde_json::from_str::<Entry>(&json).ok())
            .is_some_and(|e| !e.is_over(crate::music_facts::now_ms()))
    }

    /// Send what is waiting, for as long as the app runs. `gave_up` hears of each one that never
    /// made it.
    pub async fn run(&self, db: &Db, it: &InnerTube, client: &YouTubeClient, gave_up: impl Fn()) {
        loop {
            let due = match self.next(db, account(db, it).as_deref()) {
                Next::Send(entry) => {
                    let sent = send(it, client, &entry).await;
                    self.settle(db, entry, sent, &gave_up);
                    tokio::time::sleep(SPACING).await;
                    continue;
                }
                Next::At(at) => at,
            };
            let woken = self.wake.notified();
            match due {
                None => woken.await,
                Some(at) => {
                    let wait = (at - crate::music_facts::now_ms()).max(1_000) as u64;
                    let _ = tokio::time::timeout(Duration::from_millis(wait), woken).await;
                }
            }
        }
    }

    fn next(&self, db: &Db, account: Option<&str>) -> Next {
        let now = crate::music_facts::now_ms();
        // Signed out, or on another account: what was waiting is not theirs to receive.
        let waiting: Vec<Entry> = db.reco_edit(STORE, |rows| {
            rows.retain(|_, json| {
                serde_json::from_str::<Entry>(json)
                    .is_ok_and(|e| !e.is_over(now) && Some(e.account.as_str()) == account)
            });
            let all = rows.values().filter_map(|j| serde_json::from_str::<Entry>(j).ok());
            all.filter(|e| e.confirmed_at == 0).collect()
        });
        match waiting.iter().filter(|e| e.next_at <= now).min_by_key(|e| e.seq) {
            Some(entry) => Next::Send(entry.clone()),
            None => Next::At(waiting.iter().map(|e| e.next_at).min()),
        }
    }

    fn settle(&self, db: &Db, sent: Entry, outcome: Outcome, gave_up: &impl Fn()) {
        let now = crate::music_facts::now_ms();
        let lost = db.reco_edit(STORE, |rows| {
            let row = rows.get(&sent.key()).and_then(|j| serde_json::from_str::<Entry>(j).ok());
            // Changed their mind while it was on its way: the newer one goes next.
            let Some(mut entry) = row.filter(|e| e.seq == sent.seq) else { return false };
            if outcome == Outcome::Done {
                entry.confirmed_at = now;
            } else {
                entry.failures += 1;
                entry.refusals += u32::from(outcome == Outcome::Refused);
                entry.next_at = now + backoff_ms(entry.failures);
            }
            rows.insert(sent.key(), serde_json::to_string(&entry).unwrap_or_default());
            entry.is_over(now)
        });
        tracing::info!(op = ?sent.op, ?outcome, "told the account");
        if lost {
            gave_up();
        }
    }
}

enum Next {
    Send(Entry),
    /// Nothing to send until then, or until something new comes.
    At(Option<i64>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Done,
    Refused,
    Unreachable,
}

/// No connection, or YouTube is not answering: worth sending again.
pub fn unreachable(error: &innertube::Error) -> bool {
    matches!(error, innertube::Error::Http(e) if e.status().is_none_or(|s| s.is_server_error()))
}

async fn send(it: &InnerTube, client: &YouTubeClient, entry: &Entry) -> Outcome {
    let id = entry.id.as_str();
    let sent = match entry.op {
        Op::Like => it.rate(client, id, Rating::Like).await,
        Op::Unlike => it.rate(client, id, Rating::Indifferent).await,
        Op::Dislike => it.rate(client, id, Rating::Dislike).await,
        Op::SaveAlbum => it.like_playlist(client, id, true).await,
        Op::UnsaveAlbum => it.like_playlist(client, id, false).await,
        Op::Follow => it.subscribe(client, id, true).await,
        Op::Unfollow => it.subscribe(client, id, false).await,
    };
    match sent {
        Ok(()) => Outcome::Done,
        Err(e) if unreachable(&e) => Outcome::Unreachable,
        Err(innertube::Error::SessionExpired) => Outcome::Unreachable,
        Err(_) => Outcome::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONG: &str = "abcdefghijk";

    fn db() -> Db {
        Db::open(std::path::Path::new(":memory:")).unwrap()
    }

    fn sending(push: &AccountPush, db: &Db, account: Option<&str>) -> Option<Entry> {
        match push.next(db, account) {
            Next::Send(entry) => Some(entry),
            Next::At(_) => None,
        }
    }

    #[test]
    fn the_last_action_on_a_song_is_the_one_sent() {
        let (db, push) = (db(), AccountPush::default());
        push.submit(&db, "a", &[(Op::Like, SONG), (Op::SaveAlbum, "OLAK5uy_x")]);
        push.submit(&db, "a", &[(Op::Dislike, SONG)]);
        let first = sending(&push, &db, Some("a")).unwrap();
        assert_eq!(first.op, Op::SaveAlbum);
        push.settle(&db, first, Outcome::Done, &|| ());
        let second = sending(&push, &db, Some("a")).unwrap();
        assert_eq!(second.op, Op::Dislike);
        push.settle(&db, second, Outcome::Done, &|| ());
        assert!(sending(&push, &db, Some("a")).is_none());
        assert!(push.knows_better(&db, SONG));
    }

    #[test]
    fn a_change_of_mind_on_the_way_is_not_lost() {
        let (db, push) = (db(), AccountPush::default());
        push.submit(&db, "a", &[(Op::Like, SONG)]);
        let like = sending(&push, &db, Some("a")).unwrap();
        push.submit(&db, "a", &[(Op::Unlike, SONG)]);
        push.settle(&db, like, Outcome::Done, &|| ());
        assert_eq!(sending(&push, &db, Some("a")).unwrap().op, Op::Unlike);
    }

    #[test]
    fn another_account_never_receives_it() {
        let (db, push) = (db(), AccountPush::default());
        push.submit(&db, "a", &[(Op::Like, SONG)]);
        assert!(sending(&push, &db, Some("b")).is_none());
        assert!(sending(&push, &db, Some("a")).is_none());
    }

    #[test]
    fn waits_after_a_failure_and_gives_up_after_enough_refusals() {
        let (db, push) = (db(), AccountPush::default());
        push.submit(&db, "a", &[(Op::Like, SONG), (Op::Like, "/a/file.flac")]);
        let entry = sending(&push, &db, Some("a")).unwrap();
        let lost = std::cell::Cell::new(0);
        push.settle(&db, entry.clone(), Outcome::Unreachable, &|| lost.set(lost.get() + 1));
        assert!(matches!(push.next(&db, Some("a")), Next::At(Some(_))));
        for _ in 0..MAX_REFUSALS {
            push.settle(&db, entry.clone(), Outcome::Refused, &|| lost.set(lost.get() + 1));
        }
        assert_eq!(lost.get(), 1);
        assert!(!push.knows_better(&db, SONG));
    }

    #[test]
    fn waits_longer_each_time() {
        assert_eq!(backoff_ms(1), 30_000);
        assert_eq!(backoff_ms(3), 120_000);
        assert_eq!(backoff_ms(40), 6 * 60 * 60_000);
    }
}
