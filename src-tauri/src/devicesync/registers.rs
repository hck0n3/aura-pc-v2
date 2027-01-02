//! The pure rules of the library sync: the port of Android's `LibrarySyncCore.kt`.
//!
//! Every synced fact is a register: a key, the time of its last change and a value, where `"0"`
//! means gone. The newest change wins, and a tie goes to the larger value, so every device settles
//! on the same answer. The formats and the arithmetic are the wire contract with the phone.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value;

pub const ON: &str = "1";
pub const OFF: &str = "0";

#[derive(Debug, Clone, PartialEq)]
pub struct Reg {
    pub key: String,
    pub ts: i64,
    pub value: String,
    /// Not acknowledged by the room yet.
    pub pending: bool,
    /// Taken from the room but not placed here: its playlist or song has not arrived, or this
    /// computer has nowhere to keep it. Never sent back as a removal.
    pub parked: bool,
}

impl Reg {
    pub fn new(key: impl Into<String>, ts: i64, value: impl Into<String>) -> Self {
        Self { key: key.into(), ts, value: value.into(), pending: false, parked: false }
    }

    /// A removal the brake kept from this computer: the copy here is neither deleted nor sent back.
    pub fn held(&self) -> bool {
        self.parked && self.value == OFF
    }

    /// The id the room acknowledges one by one: the same change always carries the same one.
    pub fn op_id(&self) -> String {
        let mut h: u32 = 0x811c_9dc5;
        let mut mix = |c: u32| h = (h ^ c).wrapping_mul(0x0100_0193);
        self.key.encode_utf16().for_each(|c| mix(c.into()));
        mix(0);
        self.value.encode_utf16().for_each(|c| mix(c.into()));
        format!("{}.{}", base36(self.ts.max(0) as u64), base36(h.into()))
    }
}

fn base36(mut n: u64) -> String {
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Like(String),
    Dislike {
        set: String,
        id: String,
    },
    Playlist(String),
    Member {
        list: String,
        song: String,
    },
    Song(String),
    Listen {
        song: String,
        second: i64,
    },
    Link(String),
    Order {
        list: String,
        song: String,
    },
    /// An artist followed, by the channel their button subscribes. See [`is_tap`].
    Follow(String),
    /// An album saved. See [`is_tap`].
    Album(String),
    /// What a saved album is.
    AlbumInfo(String),
    /// A pin, which Android keeps and this app has no store for.
    Other,
}

const DISLIKE_SETS: [&str; 6] = ["song", "artist", "album", "playlist", "softsong", "softartist"];

/// Whether an id can be part of a key.
pub fn syncable(id: &str) -> bool {
    !id.is_empty() && !id.contains(':') && id.len() <= 80
}

pub fn parse(key: &str) -> Option<Key> {
    let (kind, rest) = key.split_once(':')?;
    let id = || syncable(rest).then(|| rest.to_owned());
    let pair = || {
        let (a, b) = rest.split_once(':')?;
        (!a.is_empty() && !b.is_empty()).then(|| (a.to_owned(), b.to_owned()))
    };
    match kind {
        "lk" => id().map(Key::Like),
        "sg" => id().map(Key::Song),
        "pl" => id().map(Key::Playlist),
        "pb" => id().map(Key::Link),
        "pm" => pair().map(|(list, song)| Key::Member { list, song }),
        "po" => pair().map(|(list, song)| Key::Order { list, song }),
        "dk" => pair()
            .filter(|(set, _)| DISLIKE_SETS.contains(&set.as_str()))
            .map(|(set, id)| Key::Dislike { set, id }),
        "hv" => {
            let (song, second) = rest.rsplit_once(':')?;
            let second = second.parse().ok().filter(|s| *s >= 0)?;
            syncable(song).then(|| Key::Listen { song: song.to_owned(), second })
        }
        "fo" => id().map(Key::Follow),
        "ab" => id().map(Key::Album),
        "ag" => id().map(Key::AlbumInfo),
        "pn" => Some(Key::Other),
        _ => None,
    }
}

/// Registers that only describe something: sent once, never changed, never removed by a difference.
pub fn is_meta(key: &str) -> bool {
    ["sg:", "ag:", "hv:", "pb:"].iter().any(|p| key.starts_with(p))
}

pub fn is_order(key: &str) -> bool {
    key.starts_with("po:")
}

/// What a tap said, on or off. The list itself belongs to the YouTube account, so one that is not
/// here says nothing: only a tap takes it away, never a difference.
pub fn is_tap(key: &str) -> bool {
    key.starts_with("fo:") || key.starts_with("ab:")
}

/// Text order as the phone and the Worker compare it (UTF-16).
fn larger(a: &str, b: &str) -> bool {
    a.encode_utf16().cmp(b.encode_utf16()) == Ordering::Greater
}

pub fn accepts(known: Option<&Reg>, incoming: &Reg) -> bool {
    known.map_or(true, |k| {
        incoming.ts > k.ts || (incoming.ts == k.ts && larger(&incoming.value, &k.value))
    })
}

pub type Ledger = HashMap<String, Reg>;
/// What is here now: key → value, only the facts that are "on".
pub type Facts = HashMap<String, String>;

/// The registers that win over the ledger, in arrival order; a key sent twice keeps the winner.
pub fn accepted_from(ledger: &Ledger, incoming: Vec<Reg>) -> Vec<Reg> {
    let mut won: HashMap<String, Reg> = HashMap::new();
    for reg in &incoming {
        if accepts(won.get(&reg.key).or_else(|| ledger.get(&reg.key)), reg) {
            won.insert(reg.key.clone(), reg.clone());
        }
    }
    incoming
        .into_iter()
        .filter(|r| won.get(&r.key) == Some(r) && won.remove(&r.key).is_some())
        .collect()
}

/// What changed here since the ledger was written. Its time is always newer than the ledger's, so
/// the room never discards a deliberate change because a clock differs.
pub fn local_ops(current: &Facts, ledger: &Ledger, now: i64) -> Vec<Reg> {
    let mut ops: HashMap<String, Reg> = HashMap::new();
    let mut linked = Vec::new();
    let mut op = |key: &str, ts: i64, value: &str| {
        ops.insert(key.to_owned(), Reg { pending: true, ..Reg::new(key, ts, value) });
    };
    for (key, value) in current {
        let known = ledger.get(key);
        if is_meta(key) {
            if known.is_none() {
                op(key, now, value);
                if let Some(list) = key.strip_prefix("pb:") {
                    linked.push(format!("pl:{list}"));
                }
            }
            continue;
        }
        if known.is_some_and(Reg::held) || known.is_some_and(|k| &k.value == value) {
            continue;
        }
        op(key, now.max(known.map_or(0, |k| k.ts) + 1), value);
    }
    for (key, known) in ledger {
        let kept = is_meta(key) || is_order(key) || is_tap(key);
        let stays = kept || known.value == OFF || known.parked;
        if !stays && !current.contains_key(key) && parse(key).is_some() {
            op(key, now.max(known.ts + 1), OFF);
        }
    }
    // A new link goes out before the list it names, and the list's unchanged name once more after
    // it. One tick newer than what is known, so any real change made elsewhere still wins.
    for key in linked {
        let Some(known) = ledger.get(&key).filter(|k| !k.held()) else { continue };
        if current.get(&key) == Some(&known.value) && !ops.contains_key(&key) {
            let again = Reg { pending: true, ..Reg::new(&*key, known.ts + 1, &*known.value) };
            ops.insert(key, again);
        }
    }
    ops.into_values().collect()
}

/// Parents before children.
pub fn rank(key: &str) -> u8 {
    match key.split(':').next().unwrap_or_default() {
        "sg" | "ag" | "pb" => 0,
        "pl" => 1,
        "pm" | "ab" => 2,
        "lk" => 3,
        _ => 4,
    }
}

/// More removals at once than a person tidying up makes: a bug, or an emptied account elsewhere.
pub fn brake_trips(removals: usize, known: usize) -> bool {
    removals > 25 && removals as f64 > known as f64 * 0.30
}

/// An item of the library, as opposed to a description, a position or a tap.
pub fn is_item(key: &str) -> bool {
    !is_meta(key) && !is_order(key) && !is_tap(key)
}

// ── playlist identity ────────────────────────────────────────────────────────────────────────────

/// One playlist here: its own id (`LP` + 8 letters) and the YouTube playlist it is linked to.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub browse_id: Option<String>,
}

/// `LP` + 8 letters names a playlist that lives only in the app; anything else is YouTube's.
pub fn is_own_playlist(key: &str) -> bool {
    key.chars().count() == 10
        && key.strip_prefix("LP").is_some_and(|r| r.chars().all(char::is_alphabetic))
}

/// The names each playlist has in the room and the one it travels under. A list keeps the key it
/// first travelled under for life; a YouTube link is another name of it, not a new list.
#[derive(Default)]
pub struct PlaylistIds {
    lists: HashMap<String, (String, bool)>,
    links: HashMap<String, String>,
    linked_to: HashMap<String, Vec<String>>,
    orders: HashMap<String, HashMap<String, String>>,
}

impl PlaylistIds {
    /// From the ledger, with `accepted` written over it.
    pub fn of<'a>(ledger: &'a Ledger, accepted: impl IntoIterator<Item = &'a Reg>) -> Self {
        let mut out = Self::default();
        for reg in ledger.values().chain(accepted) {
            match parse(&reg.key) {
                Some(Key::Playlist(k)) => {
                    out.lists.insert(k, (reg.value.clone(), reg.held()));
                }
                Some(Key::Link(k)) if syncable(&reg.value) => {
                    out.links.insert(k, reg.value.clone());
                }
                Some(Key::Order { list, song }) => {
                    let songs = out.orders.entry(list).or_default();
                    if order::valid(&reg.value) {
                        songs.insert(song, reg.value.clone());
                    } else {
                        songs.remove(&song);
                    }
                }
                _ => {}
            }
        }
        for (key, browse) in &out.links {
            out.linked_to.entry(browse.clone()).or_default().push(key.clone());
        }
        out
    }

    fn live(&self, key: &str) -> bool {
        self.lists.get(key).is_some_and(|(v, _)| v != OFF)
    }

    fn held(&self, key: &str) -> bool {
        self.lists.get(key).is_some_and(|(_, held)| *held)
    }

    pub fn link(&self, key: &str) -> Option<&String> {
        self.links.get(key)
    }

    fn group(&self, name: &str) -> BTreeSet<String> {
        let browse = self.links.get(name).map_or(name, String::as_str);
        let mut out: BTreeSet<_> = [name.to_owned(), browse.to_owned()].into();
        out.extend(self.linked_to.get(browse).into_iter().flatten().cloned());
        out
    }

    fn names(&self, row: &Row) -> BTreeSet<String> {
        let mut out = self.group(&row.id);
        out.extend(row.browse_id.iter().flat_map(|b| self.group(b)));
        out
    }

    /// The name every device picks: a live app id first, then the smallest live one.
    fn canonical(&self, names: &BTreeSet<String>) -> Option<String> {
        let live = || names.iter().filter(|n| self.live(n));
        live().find(|n| is_own_playlist(n)).or_else(|| live().next()).cloned()
    }

    pub fn key_of(&self, row: &Row) -> String {
        self.canonical(&self.names(row))
            .or_else(|| self.held(&row.id).then(|| row.id.clone()))
            .or_else(|| row.browse_id.clone())
            .unwrap_or_else(|| row.id.clone())
    }

    /// Nothing in the room names it: `key_of` is only a guess.
    fn guessed(&self, row: &Row) -> bool {
        self.canonical(&self.names(row)).is_none() && !self.held(&row.id)
    }

    /// The one row that speaks for each key, when several share it: row id → key.
    pub fn sources(&self, rows: &[Row]) -> HashMap<String, String> {
        let mut row_of: HashMap<String, String> = HashMap::new();
        for row in rows {
            let key = self.key_of(row);
            let taken = row_of.get(&key);
            if taken.map_or(true, |t| *t != key && row.id == key) {
                row_of.insert(key, row.id.clone());
            }
        }
        row_of.into_iter().map(|(key, row)| (row, key)).collect()
    }

    /// The list lives on under another of its names: a removal under this one is not a deletion.
    pub fn renamed(&self, key: &str) -> bool {
        self.canonical(&self.group(key)).is_some_and(|c| c != key)
    }

    pub fn order_of(&self, key: &str) -> HashMap<String, String> {
        self.orders.get(key).cloned().unwrap_or_default()
    }

    /// The `pb:` fact of a row: its link, once the list has travelled under its own id.
    pub fn link_fact(&self, row: &Row) -> Option<(String, String)> {
        let browse = row.browse_id.as_ref().filter(|b| syncable(b))?;
        self.lists.contains_key(&row.id).then(|| (format!("pb:{}", row.id), browse.clone()))
    }
}

/// Where the playlist registers of one batch land among the rows here.
pub struct Targets<'a> {
    before: &'a PlaylistIds,
    after: &'a PlaylistIds,
    rows: Vec<Row>,
}

impl<'a> Targets<'a> {
    pub fn new(rows: Vec<Row>, before: &'a PlaylistIds, after: &'a PlaylistIds) -> Self {
        Self { before, after, rows }
    }

    pub fn add(&mut self, row: Row) {
        self.rows.push(row);
    }

    /// Every row whose key it is after the batch, the one named by the key first.
    pub fn rows_of(&self, key: &str) -> Vec<String> {
        let mut out: Vec<_> = self
            .rows
            .iter()
            .filter(|r| self.after.key_of(r) == key)
            .map(|r| r.id.clone())
            .collect();
        out.sort_by_key(|id| id != key);
        out
    }

    pub fn for_addition(&self, key: &str) -> Option<String> {
        self.rows_of(key).into_iter().next().or_else(|| {
            self.rows.iter().find(|r| self.after.names(r).contains(key)).map(|r| r.id.clone())
        })
    }

    pub fn for_removal(&self, key: &str) -> Vec<String> {
        let named = |r: &Row| {
            self.before.key_of(r) == key
                || (self.before.guessed(r) && (r.id == key || r.browse_id.as_deref() == Some(key)))
        };
        let gone = |r: &Row| self.after.canonical(&self.after.names(r)).map_or(true, |c| c == key);
        self.rows.iter().filter(|r| named(r) && gone(r)).map(|r| r.id.clone()).collect()
    }

    /// Rows whose list another device linked to YouTube: row id → browseId.
    pub fn unlinked(&self) -> Vec<(String, String)> {
        let link = |r: &Row| Some((r.id.clone(), self.after.link(&r.id)?.clone()));
        self.rows.iter().filter(|r| r.browse_id.is_none()).filter_map(link).collect()
    }
}

// ── values ───────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SongMeta {
    pub title: String,
    pub artist: String,
    pub cover: String,
}

/// A JSON string with the escapes the phone writes, so an unchanged value reads as unchanged.
fn quote(s: &str, max: usize) -> String {
    let mut out = String::from("\"");
    for c in s.chars().take(max) {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_owned()
}

pub fn encode_name(name: &str) -> String {
    format!("{{\"n\":{}}}", quote(name, 120))
}

pub fn decode_name(value: &str) -> Option<String> {
    let v: Value = serde_json::from_str(value).ok()?;
    Some(text(&v, "n")).filter(|n| !n.trim().is_empty())
}

pub fn encode_song(m: &SongMeta) -> String {
    let (t, a) = (quote(&m.title, 100), quote(&m.artist, 80));
    format!("{{\"t\":{t},\"a\":{a},\"c\":{}}}", quote(&m.cover, 150))
}

pub fn decode_song(value: &str) -> Option<SongMeta> {
    let v: Value = serde_json::from_str(value).ok()?;
    v["t"].as_str()?;
    Some(SongMeta { title: text(&v, "t"), artist: text(&v, "a"), cover: text(&v, "c") })
}

/// An artist followed, or no longer followed: what another device needs to show one it never met.
/// `at` is when it was tapped, so that no two taps are the same: the account can undo one behind
/// this ledger's back, and the next one still has to travel.
pub fn encode_follow(name: &str, cover: &str, on: bool, at: i64) -> String {
    let (n, c, on) = (quote(name, 120), quote(cover, 150), i32::from(on));
    format!("{{\"n\":{n},\"c\":{c},\"on\":\"{on}\",\"at\":\"{at}\"}}")
}

/// When the follow was tapped, in ms.
pub fn follow_tapped_at(value: &str) -> Option<i64> {
    text(&serde_json::from_str(value).ok()?, "at").parse().ok()
}

/// Name, and whether they are followed.
pub fn decode_follow(value: &str) -> Option<(String, bool)> {
    let v: Value = serde_json::from_str(value).ok()?;
    let (name, on) = (text(&v, "n"), text(&v, "on"));
    match on.as_str() {
        ON if !name.trim().is_empty() => Some((name, true)),
        OFF => Some((name, false)),
        _ => None,
    }
}

/// An album's title and cover.
pub fn decode_album(value: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(value).ok()?;
    Some((text(&v, "t"), text(&v, "c")))
}

/// An album's description, in the phone's own words.
pub fn encode_album(title: &str, cover: &str, playlist: &str, songs: usize) -> String {
    let (t, c, p) = (quote(title, 100), quote(cover, 150), quote(playlist, 60));
    format!("{{\"t\":{t},\"c\":{c},\"p\":{p},\"y\":\"\",\"n\":\"{songs}\",\"d\":\"0\"}}")
}

const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// The order of a playlist's songs: one fractional position each, base-36 text that never ends in
/// `0`, so there is always room before it. Two devices with the same order and no positions yet
/// make exactly the same ones, which is why this arithmetic is Android's to the letter.
pub mod order {
    use super::{syncable, HashMap, HashSet, DIGITS};

    const BASE: usize = 36;
    const HEAD: usize = 3;
    const SLOTS: usize = BASE * BASE * BASE;
    const START: usize = 10 * BASE * BASE + 1;

    pub fn valid(p: &str) -> bool {
        !p.is_empty()
            && p.len() <= 200
            && !p.ends_with('0')
            && p.bytes().all(|c| DIGITS.contains(&c))
    }

    fn digit(c: u8) -> usize {
        DIGITS.iter().position(|d| *d == c).unwrap_or(0)
    }

    /// Strictly between `a` (empty = before everything) and `b` (`None` = after everything).
    fn between(a: &[u8], b: Option<&[u8]>) -> Vec<u8> {
        if let Some(b) = b {
            let n = (0..b.len()).take_while(|&i| *a.get(i).unwrap_or(&b'0') == b[i]).count();
            if n == b.len() {
                // Out of order, which `increasing` rules out. After `a` is still a valid answer.
                return between(a, None);
            }
            if n > 0 {
                let rest = between(a.get(n..).unwrap_or(&[]), Some(&b[n..]));
                return [&b[..n], &rest].concat();
            }
        }
        let da = a.first().map_or(0, |c| digit(*c));
        let db = b.map_or(BASE, |b| digit(b[0]));
        if db > da + 1 {
            return vec![DIGITS[(da + db).div_ceil(2)]];
        }
        match b {
            Some(b) if b.len() > 1 => vec![b[0]],
            _ => [&[DIGITS[da]], &between(a.get(1..).unwrap_or(&[]), None)[..]].concat(),
        }
    }

    fn head(p: &[u8]) -> usize {
        (0..HEAD).fold(0, |v, i| v * BASE + p.get(i).map_or(0, |c| digit(*c)))
    }

    fn encode(mut v: usize) -> Vec<u8> {
        let mut out = vec![b'0'; HEAD];
        for slot in out.iter_mut().rev() {
            *slot = DIGITS[v % BASE];
            v /= BASE;
        }
        out
    }

    fn after(a: &[u8]) -> Vec<u8> {
        let mut next = head(a) + 1;
        if next % BASE == 0 {
            next += 1;
        }
        if next < SLOTS {
            encode(next)
        } else {
            between(a, None)
        }
    }

    fn before(b: &[u8]) -> Vec<u8> {
        let mut prev = head(b) as i64 - 1;
        if prev % BASE as i64 == 0 {
            prev -= 1;
        }
        if prev > 0 {
            encode(prev as usize)
        } else {
            between(&[], Some(b))
        }
    }

    fn spread(lo: &[u8], hi: &[u8], n: usize) -> Vec<Vec<u8>> {
        if n == 0 {
            return Vec::new();
        }
        let mid = between(lo, Some(hi));
        let left = (n - 1) / 2;
        let mut out = spread(lo, &mid, left);
        let right = spread(&mid, hi, n - 1 - left);
        out.push(mid);
        out.extend(right);
        out
    }

    /// The positions of `songs` in their order here. The longest run of known positions already in
    /// order stays, so a move changes the moved song alone.
    pub fn assign(songs: &[String], known: &HashMap<String, String>) -> Vec<String> {
        let given: Vec<Option<&[u8]>> =
            songs.iter().map(|s| known.get(s).filter(|p| valid(p)).map(|p| p.as_bytes())).collect();
        let keep = increasing(&given);
        let mut out: Vec<Vec<u8>> = Vec::with_capacity(songs.len());
        let mut i = 0;
        while i < songs.len() {
            if let (true, Some(p)) = (keep[i], given[i]) {
                out.push(p.to_vec());
                i += 1;
                continue;
            }
            let end = (i..songs.len()).find(|&j| keep[j]).unwrap_or(songs.len());
            let upper = given.get(end).copied().flatten();
            let run = end - i;
            let chain = |first: Vec<u8>, step: fn(&[u8]) -> Vec<u8>| {
                std::iter::successors(Some(first), move |p| Some(step(p))).take(run)
            };
            let made: Vec<Vec<u8>> = match (out.last(), upper) {
                (Some(low), Some(up)) => spread(low, up, run),
                (Some(low), None) => chain(after(low), after).collect(),
                (None, Some(up)) => {
                    let mut m: Vec<_> = chain(before(up), before).collect();
                    m.reverse();
                    m
                }
                (None, None) => chain(encode(START), after).collect(),
            };
            out.extend(made);
            i = end;
        }
        out.into_iter().map(|p| String::from_utf8(p).unwrap_or_default()).collect()
    }

    /// The `po:` facts of a list.
    pub fn facts(
        list: &str,
        songs: &[String],
        known: &HashMap<String, String>,
    ) -> Vec<(String, String)> {
        let mut seen = HashSet::new();
        let ids: Vec<String> =
            songs.iter().filter(|s| syncable(s) && seen.insert(*s)).cloned().collect();
        let positions = assign(&ids, known);
        ids.iter().map(|id| format!("po:{list}:{id}")).zip(positions).collect()
    }

    /// `current` sorted by its positions. A song with none stays right after the one it follows.
    pub fn sorted(current: &[String], positions: &HashMap<String, String>) -> Vec<String> {
        let place = |id: &String| positions.get(id).filter(|p| valid(p));
        let mut ordered: Vec<&String> = current.iter().filter(|id| place(id).is_some()).collect();
        ordered.sort_by(|a, b| place(a).cmp(&place(b)).then_with(|| a.cmp(b)));
        let mut following: HashMap<Option<&String>, Vec<String>> = HashMap::new();
        let mut anchor = None;
        for id in current {
            if place(id).is_some() {
                anchor = Some(id);
            } else {
                following.entry(anchor).or_default().push(id.clone());
            }
        }
        let mut out = following.remove(&None).unwrap_or_default();
        for id in ordered {
            out.push(id.clone());
            out.extend(following.remove(&Some(id)).unwrap_or_default());
        }
        out
    }

    /// Which entries form the longest strictly increasing run.
    fn increasing(given: &[Option<&[u8]>]) -> Vec<bool> {
        let mut tails: Vec<usize> = Vec::new();
        let mut prev = vec![None; given.len()];
        for (i, v) in given.iter().enumerate() {
            let Some(v) = v else { continue };
            let at = tails.partition_point(|&t| given[t].is_some_and(|x| x < *v));
            prev[i] = at.checked_sub(1).map(|p| tails[p]);
            if at == tails.len() {
                tails.push(i);
            } else {
                tails[at] = i;
            }
        }
        let mut keep = vec![false; given.len()];
        let mut at = tails.last().copied();
        while let Some(i) = at {
            keep[i] = true;
            at = prev[i];
        }
        keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(s: &str) -> Vec<String> {
        s.chars().map(String::from).collect()
    }

    fn ledger(regs: &[(&str, i64, &str)]) -> Ledger {
        regs.iter().map(|(k, t, v)| (k.to_string(), Reg::new(*k, *t, *v))).collect()
    }

    #[test]
    fn the_newest_change_wins_and_a_tie_is_the_same_everywhere() {
        let known = Reg::new("lk:a", 10, "1");
        assert!(accepts(None, &known));
        assert!(accepts(Some(&known), &Reg::new("lk:a", 11, "0")));
        assert!(!accepts(Some(&known), &Reg::new("lk:a", 9, "0")));
        assert!(!accepts(Some(&known), &Reg::new("lk:a", 10, "0")));
        let twice = vec![Reg::new("lk:b", 5, "1"), Reg::new("lk:b", 7, "0")];
        assert_eq!(accepted_from(&Ledger::new(), twice), [Reg::new("lk:b", 7, "0")]);
    }

    #[test]
    fn a_difference_becomes_a_change_and_a_missing_item_a_removal() {
        let known = ledger(&[("lk:a", 10, "1"), ("lk:b", 90, "1"), ("sg:a", 1, "{}")]);
        let current = Facts::from([("lk:a".into(), ON.into()), ("lk:c".into(), ON.into())]);
        let mut ops = local_ops(&current, &known, 50);
        ops.sort_by(|a, b| a.key.cmp(&b.key));
        let flat: Vec<_> = ops.iter().map(|o| (&*o.key, o.ts, &*o.value)).collect();
        assert_eq!(flat, [("lk:b", 91, "0"), ("lk:c", 50, "1")]);
    }

    #[test]
    fn what_is_parked_or_held_is_not_sent_back() {
        let mut known = ledger(&[("pn:l:P:x", 10, "{}"), ("lk:a", 10, "0")]);
        known.values_mut().for_each(|r| r.parked = true);
        let current = Facts::from([("lk:a".into(), ON.into())]);
        assert!(local_ops(&current, &known, 50).is_empty());
    }

    #[test]
    fn a_move_changes_one_position_and_the_order_reads_back() {
        let songs = ids("abcde");
        let first = order::assign(&songs, &HashMap::new());
        assert_eq!(first[..3], ["a01", "a02", "a03"]);
        let known: HashMap<_, _> = songs.iter().cloned().zip(first).collect();
        let moved = ids("aebcd");
        let next = order::assign(&moved, &known);
        let changed: Vec<_> =
            moved.iter().zip(&next).filter(|(s, p)| known[*s] != **p).map(|(s, _)| s).collect();
        assert_eq!(changed, ["e"]);
        assert!(next.windows(2).all(|w| w[0] < w[1]) && next.iter().all(|p| order::valid(p)));
        let positions: HashMap<_, _> = moved.iter().cloned().zip(next).collect();
        assert_eq!(order::sorted(&ids("edcba"), &positions), moved);
        assert_eq!(order::sorted(&ids("abxcde"), &positions), ids("aebxcd"));
    }

    #[test]
    fn there_is_always_room_between_two_songs() {
        let mut songs = ids("ab");
        let mut known: HashMap<String, String> = HashMap::new();
        for i in 0..300 {
            let p = order::assign(&songs, &known);
            assert!(p.windows(2).all(|w| w[0] < w[1]) && p.iter().all(|p| order::valid(p)));
            known = songs.iter().cloned().zip(p).collect();
            songs.insert(if i % 3 == 0 { 0 } else { 1 }, format!("n{i}"));
        }
    }

    #[test]
    fn a_list_linked_to_youtube_keeps_its_key() {
        let id = "LPabcdefgh";
        let known = ledger(&[("pl:LPabcdefgh", 1, "{\"n\":\"x\"}")]);
        let row = Row { id: id.into(), browse_id: Some("PLyt".into()) };
        let now = PlaylistIds::of(&known, []);
        assert_eq!(now.key_of(&row), id);
        assert_eq!(now.link_fact(&row), Some(("pb:LPabcdefgh".into(), "PLyt".into())));
        // Removed under its other name: the list lives on.
        let gone = [Reg::new("pb:LPabcdefgh", 2, "PLyt"), Reg::new("pl:PLyt", 3, "0")];
        let after = PlaylistIds::of(&known, &gone);
        assert!(after.renamed("PLyt"));
        assert!(Targets::new(vec![row.clone()], &now, &after).for_removal("PLyt").is_empty());
        // Removed under its own: gone.
        let gone = [Reg::new("pl:LPabcdefgh", 2, "0")];
        let after = PlaylistIds::of(&known, &gone);
        assert_eq!(Targets::new(vec![row], &now, &after).for_removal(id), [id]);
    }

    #[test]
    fn values_survive_the_trip() {
        let name = "Mi \"lista\"\\ \n nueva 🎧";
        assert_eq!(decode_name(&encode_name(name)).as_deref(), Some(name));
        let m = SongMeta { title: "T\"".into(), artist: "A".into(), cover: "https://x/y".into() };
        assert_eq!(decode_song(&encode_song(&m)), Some(m));
        assert_eq!(parse("hv:abc:123"), Some(Key::Listen { song: "abc".into(), second: 123 }));
        assert_eq!(parse("dk:nope:x"), None);
    }
}
