//! The queue follows the styles the listener picks and finishes while it plays, and leaves the ones
//! they skip. Port of `reco/SessionStyle.kt` and `reco/SkipRunStyle.kt`.

use std::collections::HashSet;

use crate::context_lane::Families;
use crate::music_style::{self, Styles};
use crate::style_continuity::{self, Target, Verdict};
use crate::types::{counts, key};

const JOIN_MIN_KEPT: usize = 2;
const JOIN_MIN_SHARE: f64 = 0.25;
const FOLLOW_RUN: usize = 3;
pub const RECENT_PLAYS: usize = 12;
const KEPT_SEEDS: usize = 3;
pub const STYLE_LOOKUPS_PER_BATCH: usize = 5;
pub const STYLE_LOOKUPS_PER_QUEUE: usize = 20;
/// Two skips in a row of one style take it out of the queue.
pub const SKIP_RUN: usize = 2;

#[derive(Debug, Clone, Default)]
pub struct Play {
    pub id: String,
    pub artist_key: Option<String>,
    pub style: Option<String>,
    pub family: Option<String>,
    /// Heard to the end.
    pub kept: bool,
    /// The listener's own pick, not Aura's.
    pub chosen: bool,
}

/// Styles the session adds to the queue's own.
pub fn joined(plays: &[Play], have: &Styles) -> Styles {
    let new =
        |p: &Play| p.style.clone().filter(|s| p.kept && p.chosen && !music_style::is_yielding(s));
    let known: Vec<String> = plays.iter().filter_map(new).collect();
    let total = known.len() as f64;
    let mut out: Styles = counts(known)
        .into_iter()
        .filter(|(s, n)| {
            !have.contains(s) && *n >= JOIN_MIN_KEPT && *n as f64 / total >= JOIN_MIN_SHARE
        })
        .map(|(s, _)| s)
        .collect();
    if plays.len() >= FOLLOW_RUN {
        let run: Vec<Option<String>> = plays[plays.len() - FOLLOW_RUN..].iter().map(new).collect();
        if let Some(style) = run[0].clone().filter(|s| !have.contains(s)) {
            if run.iter().all(|s| s.as_ref() == Some(&style)) {
                out.insert(style);
            }
        }
    }
    out
}

/// The last songs heard to the end that still belong here: safe to search more from.
pub fn kept_seeds(
    plays: &[Play],
    styles: &Styles,
    families: &Families,
    own: &HashSet<String>,
) -> Vec<String> {
    let by_own = |p: &Play| p.artist_key.as_ref().is_some_and(|a| own.contains(a));
    let in_style = |p: &Play| p.style.as_ref().is_some_and(|s| styles.contains(s));
    let fits = |p: &Play| {
        by_own(p)
            || if styles.is_empty() {
                p.family.as_ref().is_some_and(|f| families.contains(f))
            } else {
                in_style(p)
            }
    };
    let mut ids = crate::text::distinct(
        plays
            .iter()
            .rev()
            .filter(|p| p.kept && fits(p) && (p.chosen || in_style(p) || by_own(p)))
            .map(|p| p.id.clone()),
    );
    ids.truncate(KEPT_SEEDS);
    ids
}

/// The next seed: one kept and not used yet, or the one used longest ago.
pub fn drift_proof_seed(current: Option<&str>, kept: &[String], used: &[String]) -> Option<String> {
    if let Some(fresh) = kept.iter().find(|k| !used.contains(k)) {
        return Some(fresh.clone());
    }
    let last_use = |k: &&String| used.iter().rposition(|u| u == *k);
    kept.iter().min_by_key(last_use).cloned().or_else(|| current.map(str::to_owned))
}

#[derive(Debug, Clone)]
pub struct Queued {
    pub id: String,
    pub style: Option<String>,
    pub own_artist: bool,
}

/// Queued songs proven to be of another style.
pub fn off_style_queued(queued: &[Queued], styles: &Styles) -> HashSet<String> {
    if styles.is_empty() {
        return HashSet::new();
    }
    let target = Target { styles: styles.clone(), ..Default::default() };
    let off = |q: &&Queued| {
        q.style.is_some()
            && style_continuity::verdict(
                &target,
                &style_continuity::Candidate {
                    learned_style: q.style.clone(),
                    own_artist: q.own_artist,
                    ..Default::default()
                },
            ) == Verdict::Off
    };
    queued.iter().filter(off).map(|q| q.id.clone()).collect()
}

/// Artists worth asking the style of, once each.
pub fn style_lookups(artists: &[String], asked: &HashSet<String>, max: usize) -> Vec<String> {
    let mut seen = asked.clone();
    artists
        .iter()
        .filter(|a| !a.trim().is_empty() && seen.insert(key(a)))
        .take(max)
        .cloned()
        .collect()
}

/// The style of a run of early skips, unless the queue is about that style.
pub fn skipped_style(run: &[Option<String>], kept: &Styles) -> Option<String> {
    let last = run.get(run.len().checked_sub(SKIP_RUN)?..)?;
    let style = last[0].clone()?;
    (last.iter().all(|s| s.as_ref() == Some(&style)) && !kept.contains(&style)).then_some(style)
}

pub fn keeps_out(style: Option<&str>, out: &HashSet<String>, asked: &Styles) -> bool {
    style.is_some_and(|s| out.contains(s) && !asked.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(id: &str, style: &str, kept: bool) -> Play {
        Play { id: id.into(), style: Some(style.into()), kept, chosen: true, ..Default::default() }
    }

    #[test]
    fn two_chosen_songs_heard_to_the_end_add_their_style() {
        let plays =
            [play("a", "salsa", true), play("b", "bachata", true), play("c", "salsa", true)];
        assert_eq!(
            joined(&plays, &Styles::from(["bachata".into()])),
            Styles::from(["salsa".into()])
        );
        assert!(joined(&[play("a", "salsa", true), play("b", "salsa", false)], &Styles::new())
            .is_empty());
    }

    #[test]
    fn the_next_seed_is_the_one_used_longest_ago() {
        let ids = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(drift_proof_seed(Some("x"), &ids(&["a", "b"]), &ids(&["a"])).unwrap(), "b");
        assert_eq!(drift_proof_seed(Some("x"), &ids(&["a", "b"]), &ids(&["b", "a"])).unwrap(), "b");
        assert_eq!(drift_proof_seed(Some("x"), &[], &[]).unwrap(), "x");
    }

    #[test]
    fn two_skips_of_one_style_take_it_out_unless_it_is_the_queues() {
        let run = [Some("salsa".to_string()), Some("salsa".to_string())];
        assert_eq!(skipped_style(&run, &Styles::new()).as_deref(), Some("salsa"));
        assert_eq!(skipped_style(&run, &Styles::from(["salsa".into()])), None);
        assert_eq!(skipped_style(&run[1..], &Styles::new()), None);
    }
}
