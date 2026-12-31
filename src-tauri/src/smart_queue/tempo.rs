//! The tempo and the key of the songs already heard, and of the next few, which put the next ones in
//! a smoother order. Port of what the queue reads from Android's `DjTrackFactsStore.kt`.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use aura_reco::beats::Bass;
use aura_reco::match_order::Ends;
use aura_reco::session_moment::{artist_tempos, tempo_of};
use aura_reco::song_key::{key_of, Key};

use super::SmartQueue;
use crate::music_facts::now_ms;

pub(super) const STORE: &str = "song_tempo";
const KEYS: &str = "song_key";
const SONGS_KEPT: usize = 401;
const START_SECS: f64 = 30.0;
const END_SECS: f64 = 60.0;

/// The start or the end of a song, as it was heard. `None`: no steady beat there, or no notes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Edge {
    pub tempo: Option<f64>,
    pub key: Option<Key>,
}

/// How a song starts and how it ends. It is read apart from what is playing, which is not touched.
pub fn measure(url: &str, headers: &HashMap<String, String>) -> anyhow::Result<(Edge, Edge)> {
    let scratch = std::env::temp_dir().join(format!("aura-tempo-{}.pcm", std::process::id()));
    let never = AtomicBool::new(false);
    let edge = |secs, from_end| -> anyhow::Result<Edge> {
        let samples = player::decode_edge(url, &scratch, headers, &never, secs, from_end)?;
        let mut bass = Bass::new(player::EDGE_RATE);
        samples.iter().for_each(|s| bass.push(f64::from(*s) / 32_768.0));
        Ok(Edge { tempo: bass.tempo(), key: key_of(&samples, player::EDGE_RATE) })
    };
    Ok((edge(START_SECS, false)?, edge(END_SECS, true)?))
}

/// How the start and the end of a song were measured. Zero: no steady beat.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Measured {
    at: i64,
    start: f64,
    end: f64,
    artist: String,
}

impl Measured {
    pub(super) fn read(row: &str) -> Option<Self> {
        let mut parts = row.splitn(4, '\t');
        let mut number = || parts.next()?.parse::<f64>().ok();
        let (at, start, end) = (number()?, number()?, number()?);
        Some(Self { at: at as i64, start, end, artist: parts.next()?.to_owned() })
    }

    fn write(&self) -> String {
        format!("{}\t{:.2}\t{:.2}\t{}", self.at, self.start, self.end, self.artist)
    }

    fn tempo(&self) -> Option<f64> {
        tempo_of(self.start, self.end)
    }

    pub(super) fn slow(&self) -> bool {
        aura_reco::day_mix::is_slow(Some(self.start), Some(self.end))
    }
}

#[derive(Default)]
pub(super) struct Tempos {
    songs: HashMap<String, f64>,
    /// The usual one of each singer.
    pub by_artist: HashMap<String, f64>,
}

impl Tempos {
    pub(super) fn of(&self, id: &str) -> Option<f64> {
        self.songs.get(id).copied()
    }
}

impl SmartQueue {
    pub(super) fn tempos(&self) -> Tempos {
        let rows = self.db.reco(STORE);
        let known: Vec<(String, f64, String)> = rows
            .into_iter()
            .filter_map(|(id, row)| {
                let row = Measured::read(&row)?;
                Some((id, row.tempo()?, row.artist))
            })
            .collect();
        let by_artist = artist_tempos(known.iter().map(|(_, t, a)| (Some(a.as_str()), *t)));
        Tempos { by_artist, songs: known.into_iter().map(|(id, t, _)| (id, t)).collect() }
    }

    pub(super) fn tempo_of(&self, id: &str) -> Option<f64> {
        Measured::read(&self.db.reco_get(STORE, id)?)?.tempo()
    }

    /// Whether nobody has measured this song yet.
    pub fn wants_tempo(&self, id: &str) -> bool {
        self.db.reco_get(STORE, id).is_none()
    }

    /// Whether the song has to be heard again to know its key.
    pub fn wants_key(&self, id: &str) -> bool {
        self.edges_of(id).is_none()
    }

    /// A song that is playing: its tempo says how its singer usually sounds.
    pub fn measured(&self, id: &str, artist: &str, ends: (Edge, Edge)) {
        let row = Measured {
            at: now_ms(),
            start: ends.0.tempo.unwrap_or(0.0),
            end: ends.1.tempo.unwrap_or(0.0),
            artist: artist.replace(['\t', '\n'], " "),
        };
        self.db.reco_put(STORE, &[(id.to_owned(), row.write())]);
        self.forget_oldest(STORE, SONGS_KEPT);
        self.heard_ahead(id, ends);
    }

    /// A song that may never play: this only puts the next ones in order.
    pub fn heard_ahead(&self, id: &str, (start, end): (Edge, Edge)) {
        let edge = |e: Edge| format!("{}\t{:.2}", e.key.unwrap_or(0), e.tempo.unwrap_or(0.0));
        let row = format!("{}\t{}\t{}", now_ms(), edge(start), edge(end));
        self.db.reco_put(KEYS, &[(id.to_owned(), row)]);
        self.forget_oldest(KEYS, SONGS_KEPT);
    }

    /// How a song starts and ends, once it was heard.
    pub fn edges_of(&self, id: &str) -> Option<(Edge, Edge)> {
        let row = self.db.reco_get(KEYS, id)?;
        let mut parts = row.split('\t').skip(1);
        let mut edge = || {
            let key = parts.next()?.parse().ok()?;
            let tempo = parts.next()?.parse().ok()?;
            Some(Edge {
                key: Some(key).filter(|key| (1..=24).contains(key)),
                tempo: Some(tempo).filter(|tempo| *tempo > 0.0),
            })
        };
        Some((edge()?, edge()?))
    }

    pub(super) fn ends_of(&self, id: &str, artist: Option<String>) -> Ends {
        let (start, end) = self.edges_of(id).unwrap_or_default();
        Ends {
            start_key: start.key,
            end_key: end.key,
            start_bpm: start.tempo.unwrap_or(0.0),
            end_bpm: end.tempo.unwrap_or(0.0),
            artist,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wave file with a drum: the first 40 seconds at one tempo, the next 80 at another.
    fn drum(path: &std::path::Path) {
        const RATE: u32 = 44_100;
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav.extend(RATE.to_le_bytes());
        wav.extend((RATE * 2).to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend((RATE * 120 * 2).to_le_bytes());
        for i in 0..RATE * 120 {
            let at = f64::from(i) / f64::from(RATE);
            let beat = if at < 40.0 { 60.0 / 125.0 } else { 60.0 / 90.0 };
            let since = at % beat;
            let hit = (since * 60.0 * std::f64::consts::TAU).sin() * (-since * 18.0).exp();
            wav.extend(((hit * 20_000.0) as i16).to_le_bytes());
        }
        std::fs::write(path, wav).unwrap();
    }

    #[test]
    fn the_start_and_the_end_are_measured_apart() {
        let path = std::env::temp_dir().join(format!("aura-drum-{}.wav", std::process::id()));
        drum(&path);
        let measured = measure(path.to_str().unwrap(), &HashMap::new());
        let _ = std::fs::remove_file(&path);
        let (start, end) = measured.unwrap();
        let near = |got: Option<f64>, bpm: f64| got.is_some_and(|g| (g - bpm).abs() < 1.0);
        assert!(near(start.tempo, 125.0) && near(end.tempo, 90.0), "{start:?} {end:?}");
    }

    #[test]
    fn a_measured_song_is_read_back() {
        let row =
            Measured { at: 1_700_000_000_000, start: 96.5, end: 0.0, artist: "Grupo Uno".into() };
        assert_eq!(Measured::read(&row.write()), Some(row.clone()));
        assert_eq!(row.tempo(), Some(96.5));
        assert_eq!(Measured::read("nonsense"), None);
    }
}
