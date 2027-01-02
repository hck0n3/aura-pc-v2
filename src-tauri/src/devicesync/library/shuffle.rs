//! The shuffle that does not repeat, shared: the songs of a list heard on one device do not come
//! round again on another until the whole list has played. The memory is `Db::shuffle_laps`; the
//! room keeps one lap per list, and the later lap always wins (`mergeShuffle` in the server).

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::{Library, Out};
use crate::db::{Db, ShuffleLap};
use crate::state::LOCAL_PLAYLIST_PREFIX;

const CHUNK: usize = 500;

fn lap(m: &Value, ids: &str) -> Option<ShuffleLap> {
    let list = m[ids].as_array().into_iter().flatten();
    Some(ShuffleLap {
        ctx: m["ctx"].as_str().filter(|c| !c.is_empty())?.to_owned(),
        epoch: m["epoch"].as_i64().unwrap_or(0),
        ids: list.filter_map(|i| i.as_str().map(str::to_owned)).collect(),
        last: m["last"].as_str().map(str::to_owned),
    })
}

/// A playlist is `PL:` and the name every device knows it by. The same list opened from the YouTube
/// account is `OL:` here.
fn to_room(db: &Db, ctx: &str) -> Option<String> {
    let Some((kind, id)) = ctx.split_once(':') else { return Some(ctx.to_owned()) };
    if id.starts_with(crate::local::ALBUM_PREFIX) {
        return None; // files on this computer
    }
    let copy = match kind {
        "PL" => id.strip_prefix(LOCAL_PLAYLIST_PREFIX)?.parse().ok(),
        "OL" => db.synced_copy(id),
        _ => None,
    };
    match copy {
        Some(local) => db.synced_name(local).map(|name| format!("PL:{name}")),
        None => (kind != "PL").then(|| ctx.to_owned()),
    }
}

/// `None` for a list this computer does not have.
fn from_room(db: &Db, ctx: &str) -> Option<String> {
    let Some(key) = ctx.strip_prefix("PL:") else { return Some(ctx.to_owned()) };
    match db.synced_list(key) {
        Some(local) if !db.synced_duplicates().contains(&local) => {
            Some(format!("PL:{LOCAL_PLAYLIST_PREFIX}{local}"))
        }
        None if super::reg::is_own_playlist(key) => None,
        _ => Some(format!("OL:{}", key.strip_prefix("VL").unwrap_or(key))),
    }
}

impl Library {
    /// On every connection: learn what the room holds, then tell it what it is missing.
    pub(super) fn ask_shuffle(&mut self) {
        self.shuffle_asked = true;
        (self.out)(Out::Send(json!({ "t": "shuffle_get" })));
    }

    /// A song counted as heard here, or a lap started over (`shuffle-memory-changed`).
    pub(super) fn shuffle_heard(&self, change: &Value) {
        // Before the room has answered, what it is missing is still to be worked out from the store.
        if !self.connected || self.room.is_none() || self.shuffle_asked {
            return;
        }
        if let Some(lap) = lap(change, "add") {
            self.send_lap(&lap);
        }
    }

    /// `shuffle`: another device moved on. `shuffle_full`: all the room holds, or one list this
    /// computer was behind on.
    pub(super) fn shuffle_message(&mut self, m: &Value) -> rusqlite::Result<()> {
        if m["t"] == "shuffle" {
            return self.merge_lap(lap(m, "add"));
        }
        let theirs: Vec<ShuffleLap> =
            m["items"].as_array().into_iter().flatten().filter_map(|i| lap(i, "ids")).collect();
        for l in &theirs {
            self.merge_lap(Some(l.clone()))?;
        }
        if std::mem::take(&mut self.shuffle_asked) {
            let held: HashMap<&str, &ShuffleLap> =
                theirs.iter().map(|l| (l.ctx.as_str(), l)).collect();
            for mut ours in self.db.shuffle_laps() {
                let Some(name) = to_room(&self.db, &ours.ctx) else { continue };
                match held.get(name.as_str()) {
                    Some(l) if l.epoch > ours.epoch => continue,
                    Some(l) if l.epoch == ours.epoch => {
                        let known: HashSet<&String> = l.ids.iter().collect();
                        ours.ids.retain(|id| !known.contains(id));
                        if ours.ids.is_empty() {
                            continue;
                        }
                    }
                    None if ours.epoch == 0 && ours.ids.is_empty() => continue,
                    _ => {}
                }
                self.send_lap(&ours);
            }
        }
        Ok(())
    }

    fn merge_lap(&self, lap: Option<ShuffleLap>) -> rusqlite::Result<()> {
        let Some(mut lap) = lap else { return Ok(()) };
        if let Some(ctx) = from_room(&self.db, &lap.ctx) {
            lap.ctx = ctx;
            if self.db.shuffle_merge(&lap)? {
                (self.out)(Out::ShuffleMoved);
            }
        }
        Ok(())
    }

    fn send_lap(&self, lap: &ShuffleLap) {
        let Some(ctx) = to_room(&self.db, &lap.ctx) else { return };
        let ids: Vec<&String> =
            lap.ids.iter().filter(|id| super::host::travels(id.as_str())).collect();
        if ids.is_empty() && !lap.ids.is_empty() {
            return;
        }
        let last = lap.last.as_ref().filter(|id| super::host::travels(id.as_str()));
        // A lap with nothing in it is still news: the list started over.
        let empty: [&[&String]; 1] = [&[]];
        let chunks: Vec<&[&String]> =
            if ids.is_empty() { empty.to_vec() } else { ids.chunks(CHUNK).collect() };
        for add in chunks {
            (self.out)(Out::Send(json!({
                "t": "shuffle", "ctx": ctx, "epoch": lap.epoch, "add": add, "last": last,
            })));
        }
    }
}
