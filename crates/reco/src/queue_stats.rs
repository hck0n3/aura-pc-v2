//! Whether the smart queue works: weekly hits and skips by reason, and the coin-flip comparison of
//! batches with and without the model. Port of `reco/QueueHitStats.kt` and of the part of
//! `reco/QueueTuning.kt` the player uses (its lift strengths are fixed at 1).

use std::collections::BTreeMap;

use crate::types::{Clock, Prefs, DAY_MS};

const WEEKS_KEPT: usize = 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lift {
    Hour,
    Chain,
    Route,
    Outcome,
    Energy,
    Taste,
    Genre,
    Sound,
}

impl Lift {
    const ALL: [(Lift, &'static str); 8] = [
        (Lift::Hour, "HOUR"),
        (Lift::Chain, "CHAIN"),
        (Lift::Route, "ROUTE"),
        (Lift::Outcome, "OUTCOME"),
        (Lift::Energy, "ENERGY"),
        (Lift::Taste, "TASTE"),
        (Lift::Genre, "GENRE"),
        (Lift::Sound, "SOUND"),
    ];

    pub fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// The song was Aura's own proposal.
pub const AURA_BIT: u32 = 1 << 30;

/// ISO week of a local day, as `2026-W52`.
pub fn week_key(clock: Clock) -> String {
    // The Thursday of the week decides its year.
    let day = clock.day_of(clock.now_ms);
    let thursday = day - (day + 3).rem_euclid(7) + 3;
    let (year, day_of_year) = year_of(thursday);
    format!("{year:04}-W{:02}", day_of_year / 7 + 1)
}

/// Year and zero-based day of the year of a day since the epoch.
fn year_of(day: i64) -> (i64, i64) {
    let start = |y: i64| {
        let p = y - 1;
        p * 365 + p.div_euclid(4) - p.div_euclid(100) + p.div_euclid(400) - 719_162
    };
    let mut year = 1970 + day.div_euclid(366);
    while start(year + 1) <= day {
        year += 1;
    }
    (year, day - start(year))
}

fn tally(value: Option<&String>) -> BTreeMap<String, (u32, u32)> {
    value
        .into_iter()
        .flat_map(|v| v.split(';'))
        .filter_map(|part| {
            let (name, nums) = part.split_once('=')?;
            let (hits, skips) = nums.split_once(',')?;
            Some((name.to_owned(), (hits.parse().ok()?, skips.parse().ok()?)))
        })
        .collect()
}

/// A smart-queue song ended: `hit` when it was heard.
pub fn record(prefs: &mut Prefs, hit: bool, flags: u32, reason: Option<&str>, clock: Clock) {
    let week = week_key(clock);
    let mut counts = tally(prefs.get(&week));
    let mut names = vec!["all".to_owned()];
    names.extend(
        Lift::ALL.iter().filter(|(l, _)| flags & l.bit() != 0).map(|(_, n)| format!("l.{n}")),
    );
    names.extend(reason.map(|r| format!("r.{r}")));
    if flags & AURA_BIT != 0 {
        names.push("aura".into());
    }
    for name in names {
        let c = counts.entry(name).or_default();
        if hit {
            c.0 += 1
        } else {
            c.1 += 1
        }
    }
    let text: Vec<String> = counts.iter().map(|(n, (h, s))| format!("{n}={h},{s}")).collect();
    prefs.insert(week, text.join(";"));
    while prefs.len() > WEEKS_KEPT {
        prefs.pop_first();
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Week {
    pub week: String,
    pub hits: u32,
    pub total: u32,
    pub aura_hits: u32,
    pub aura_total: u32,
}

/// Newest week first.
pub fn weeks(prefs: &Prefs) -> Vec<Week> {
    prefs
        .iter()
        .rev()
        .map(|(week, v)| {
            let counts = tally(Some(v));
            let of = |n: &str| counts.get(n).copied().unwrap_or_default();
            let (all, aura) = (of("all"), of("aura"));
            Week {
                week: week.clone(),
                hits: all.0,
                total: all.0 + all.1,
                aura_hits: aura.0,
                aura_total: aura.0 + aura.1,
            }
        })
        .collect()
}

/// Only the first songs of a batch judge the model.
pub const FIRST_K: usize = 5;
const MIN_BATCH_PLAYS: u32 = 2;
const OPEN_MAX_AGE_MS: i64 = DAY_MS;
const MAX_OPEN: usize = 8;
/// Android's bit for «the model took part in this batch».
const MODEL_BIT: u32 = 1 << 16;
const CLOSED: &str = "closed_up_to";
const OPEN: &str = "o.";

/// Batches with the model on or off: how many, the sum of their hit rates and of the squares.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Agg {
    n: u32,
    sum: f64,
    sum_sq: f64,
}

impl Agg {
    fn read(prefs: &Prefs, key: &str) -> Self {
        let decode = |v: &String| {
            let p: Vec<&str> = v.split(',').collect();
            let [n, sum, sum_sq] = p[..] else { return None };
            Some(Self { n: n.parse().ok()?, sum: sum.parse().ok()?, sum_sq: sum_sq.parse().ok()? })
        };
        prefs.get(key).and_then(decode).unwrap_or_default()
    }
}

fn agg_key(model_on: bool) -> &'static str {
    if model_on {
        "s.MODEL.ON"
    } else {
        "s.MODEL.OFF"
    }
}

#[derive(Debug, Clone, Copy)]
struct Open {
    model_on: bool,
    plays: u32,
    hits: u32,
    last_ms: i64,
}

impl Open {
    fn decode(v: &str) -> Option<Self> {
        let p: Vec<&str> = v.split(',').collect();
        let [mask, plays, hits, last_ms, _] = p[..] else { return None };
        Some(Self {
            model_on: mask.parse::<u32>().ok()? & MODEL_BIT != 0,
            plays: plays.parse().ok()?,
            hits: hits.parse().ok()?,
            last_ms: last_ms.parse().ok()?,
        })
    }

    fn encode(&self) -> String {
        let mask = if self.model_on { MODEL_BIT } else { 0 };
        format!("{mask},{},{},{},{MODEL_BIT}", self.plays, self.hits, self.last_ms)
    }
}

/// Counts the batches that are over and forgets them.
fn close(prefs: &mut Prefs, current: i64, now_ms: i64) {
    let open: BTreeMap<i64, Open> = prefs
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix(OPEN)?.parse().ok()?, Open::decode(v)?)))
        .collect();
    let over = |id: i64, o: &Open| id < current || now_ms - o.last_ms >= OPEN_MAX_AGE_MS;
    let (mut ids, left): (Vec<i64>, Vec<i64>) = open.keys().partition(|id| over(**id, &open[id]));
    ids.extend(left.iter().take(left.len().saturating_sub(MAX_OPEN)));
    for id in &ids {
        prefs.remove(&format!("{OPEN}{id}"));
        let o = open[id];
        if o.plays < MIN_BATCH_PLAYS {
            continue;
        }
        let rate = f64::from(o.hits) / f64::from(o.plays);
        let key = agg_key(o.model_on);
        let a = Agg::read(prefs, key);
        prefs
            .insert(key.into(), format!("{},{},{}", a.n + 1, a.sum + rate, a.sum_sq + rate * rate));
    }
    if let Some(closed) = closed_up_to(prefs).into_iter().chain(ids).max() {
        prefs.insert(CLOSED.into(), closed.to_string());
    }
}

fn closed_up_to(prefs: &Prefs) -> Option<i64> {
    prefs.get(CLOSED)?.parse().ok()
}

/// One of the first songs ended, in a batch that drew whether the model took part.
pub fn record_first_play(prefs: &mut Prefs, batch: i64, model_on: bool, hit: bool, now_ms: i64) {
    if closed_up_to(prefs).is_some_and(|c| batch <= c) {
        return;
    }
    let key = format!("{OPEN}{batch}");
    let mut o = prefs.get(&key).and_then(|v| Open::decode(v)).unwrap_or(Open {
        model_on,
        plays: 0,
        hits: 0,
        last_ms: now_ms,
    });
    o.plays += 1;
    o.hits += u32::from(hit);
    o.last_ms = now_ms;
    prefs.insert(key, o.encode());
    close(prefs, batch, now_ms);
}

/// Hit rate with the model and without it, once both have five batches.
pub fn model_test(prefs: &Prefs) -> Option<(f64, f64)> {
    let of = |on| {
        Some(Agg::read(prefs, agg_key(on))).filter(|a| a.n >= 5).map(|a| a.sum / f64::from(a.n))
    };
    Some((of(true)?, of(false)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: i64) -> Clock {
        Clock { now_ms: ms, offset_ms: 0 }
    }

    #[test]
    fn iso_weeks() {
        for (day, week) in [
            (0, "1970-W01"),
            (20_446, "2025-W52"), // 2025-12-24
            (20_454, "2026-W01"), // 2026-01-01
            (20_820, "2026-W53"), // 2027-01-02
        ] {
            assert_eq!(week_key(at(day * DAY_MS)), week);
        }
    }

    #[test]
    fn a_batch_counts_when_the_next_one_starts() {
        let mut p = Prefs::new();
        record_first_play(&mut p, 10, true, true, 0);
        record_first_play(&mut p, 10, true, false, 1);
        record_first_play(&mut p, 11, false, true, 2);
        assert_eq!(p["s.MODEL.ON"], "1,0.5,0.25");
        record_first_play(&mut p, 10, true, true, 3);
        assert_eq!(p["s.MODEL.ON"], "1,0.5,0.25");
        assert!(!p.contains_key("o.10") && p.contains_key("o.11"));
    }

    #[test]
    fn weekly_counts() {
        let mut p = Prefs::new();
        record(&mut p, true, Lift::Hour.bit() | AURA_BIT, Some("SIMILAR"), at(0));
        record(&mut p, false, 0, None, at(0));
        assert_eq!(p["1970-W01"], "all=1,1;aura=1,0;l.HOUR=1,0;r.SIMILAR=1,0");
        assert_eq!(
            weeks(&p)[0],
            Week { week: "1970-W01".into(), hits: 1, total: 2, aura_hits: 1, aura_total: 1 }
        );
    }
}
