//! What the queue of a music request has to keep playing: the styles, the artist, or nothing more.
//! Kept by the queue's `source_id`, in memory only, for the latest requests.

use std::collections::VecDeque;
use std::sync::Mutex;

use aura_reco::request::artist::Lock;
use aura_reco::style_continuity::Target;

const KEPT: usize = 16;
const PREFIX: &str = "MR:";

#[derive(Debug, Clone, Default)]
pub struct Aim {
    pub style: Option<Target>,
    pub artist: Option<Lock>,
    /// The karaoke of one song was asked for: what follows it is originals, not more karaoke.
    pub closed: bool,
}

static AIMS: Mutex<VecDeque<(String, Aim)>> = Mutex::new(VecDeque::new());

/// Whether a queue's `source_id` is a music request's.
pub fn is_request(source_id: &str) -> bool {
    source_id.starts_with(PREFIX)
}

/// Whether `source_id` is the list of the request `ctx`, or its second option.
pub fn is_of(source_id: &str, ctx: &str) -> bool {
    source_id.strip_prefix(ctx).is_some_and(|rest| matches!(rest, "" | ":alt"))
}

pub(super) fn new_context() -> String {
    format!("{PREFIX}{:032x}", rand::random::<u128>())
}

pub(super) fn alternate_context(ctx: &str) -> String {
    format!("{ctx}:alt")
}

pub(super) fn put(ctx: &str, aim: Aim) {
    let mut aims = AIMS.lock().unwrap_or_else(|e| e.into_inner());
    aims.retain(|(c, _)| c != ctx);
    aims.push_back((ctx.to_string(), aim));
    while aims.len() > KEPT {
        aims.pop_front();
    }
}

/// `None` for a queue that is no request's, or for one from before the app was restarted.
pub fn get(ctx: &str) -> Option<Aim> {
    let mut aims = AIMS.lock().unwrap_or_else(|e| e.into_inner());
    let at = aims.iter().position(|(c, _)| c == ctx)?;
    let found = aims.remove(at)?;
    let aim = found.1.clone();
    aims.push_back(found);
    Some(aim)
}

pub fn style(ctx: &str) -> Option<Target> {
    get(ctx)?.style
}

pub fn artist(ctx: &str) -> Option<Lock> {
    get(ctx)?.artist
}

pub fn is_closed(ctx: &str) -> bool {
    get(ctx).is_some_and(|a| a.closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_requests_are_remembered() {
        let ctx = new_context();
        assert!(is_request(&ctx) && !is_request("VLPL123"));
        put(&ctx, Aim { closed: true, ..Aim::default() });
        assert!(is_closed(&ctx));
        for i in 0..KEPT {
            assert!(get(&ctx).is_some(), "one just read is not the oldest");
            put(&format!("MR:{i}"), Aim::default());
        }
        assert!(get(&ctx).is_some());
        assert!(get("MR:0").is_none());
    }
}
