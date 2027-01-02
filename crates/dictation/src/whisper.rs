//! Whisper: an encoder that listens to the whole of it, and a decoder that writes it down a piece of
//! a word at a time.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use anyhow::Context;
use karaoke::runtime::RuntimeReady;
use ort::memory::Allocator;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor};
use serde::Deserialize;

use crate::model::{DECODER, ENCODER, RULES, VOCABULARY};
use crate::sound::{spectrogram, BANDS, FRAMES};

const END: i64 = 50257;
const START: i64 = 50258;
const TRANSCRIBE: i64 = 50359;
/// Comes before the words the recording is likely to hold.
const PREVIOUS: i64 = 50361;
const NOBODY: usize = 50362;
const NO_TIMES: i64 = 50363;
/// About twice what fits in 28 s of fast speech.
const LONGEST: usize = 160;
/// Of the 224 it takes.
const HINT: usize = 180;

/// The values Whisper itself uses to tell a silence it made words out of.
const NOBODY_LIKELY: f32 = 0.6;
const UNSURE: f32 = -1.0;

#[derive(Deserialize)]
struct Rules {
    suppress_tokens: Vec<usize>,
    begin_suppress_tokens: Vec<usize>,
    lang_to_id: HashMap<String, i64>,
}

pub struct Whisper {
    encoder: Session,
    decoder: Session,
    rules: Rules,
    /// The bytes of each piece.
    pieces: Vec<Vec<u8>>,
    ids: HashMap<Vec<u8>, i64>,
    /// The decoder's memory: input name, heads and width of each.
    memory: Vec<(String, i64, i64)>,
}

/// GPT-2 writes each byte as a printable character: itself if it is one, or the next past 255.
fn byte_of() -> HashMap<char, u8> {
    let mut next = 256;
    (0..=255u8)
        .map(|b| {
            let shown = matches!(b, b'!'..=b'~' | 0xA1..=0xAC | 0xAE..=0xFF);
            let c = if shown {
                u32::from(b)
            } else {
                next += 1;
                next - 1
            };
            (char::from_u32(c).expect("below the surrogates"), b)
        })
        .collect()
}

fn open(path: &Path, threads: usize) -> anyhow::Result<Session> {
    let err = |e: String| anyhow::anyhow!(karaoke::sanitize_error(&e));
    Session::builder()
        .map_err(|e| err(e.to_string()))?
        .with_intra_threads(threads)
        .map_err(|e| err(e.to_string()))?
        .commit_from_file(path)
        .map_err(|e| err(e.to_string()))
}

impl Whisper {
    /// `RuntimeReady` proves ONNX Runtime was set up first.
    pub fn load(_: RuntimeReady, dir: &Path, threads: usize) -> anyhow::Result<Self> {
        let read = |name| std::fs::read(dir.join(name)).context(name);
        let rules: Rules = serde_json::from_slice(&read(RULES.name)?)?;
        let vocabulary: HashMap<String, usize> = serde_json::from_slice(&read(VOCABULARY.name)?)?;
        let bytes = byte_of();
        let mut pieces = vec![Vec::new(); END as usize];
        for (written, id) in vocabulary {
            if let Some(piece) = pieces.get_mut(id) {
                *piece = written.chars().filter_map(|c| bytes.get(&c).copied()).collect();
            }
        }
        let ids = pieces.iter().enumerate().map(|(id, p)| (p.clone(), id as i64)).collect();
        let decoder = open(&dir.join(DECODER.name), threads)?;
        let memory = decoder
            .inputs()
            .iter()
            .filter(|i| i.name().starts_with("past_key_values"))
            .map(|i| {
                let shape = i.dtype().tensor_shape().context("the decoder's memory")?;
                Ok((i.name().to_owned(), shape[1], shape[3]))
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self {
            encoder: open(&dir.join(ENCODER.name), threads)?,
            decoder,
            rules,
            pieces,
            ids,
            memory,
        })
    }

    /// What was said in up to 30 s at 16 kHz; empty when nobody spoke. `language` is a code like
    /// "es", and an unknown one is taken for English. `hint` holds words that are likely to come up.
    pub fn hear(&mut self, samples: &[f32], language: &str, hint: &str) -> anyhow::Result<String> {
        let mel = Tensor::from_array(([1, BANDS, FRAMES], spectrogram(samples)))?;
        let heard = self.encoder.run(ort::inputs!["input_features" => mel])?;
        let heard = { heard }.remove("last_hidden_state").context("the encoder's answer")?;

        let mut next = Vec::new();
        if !hint.is_empty() {
            next.push(PREVIOUS);
            next.extend(self.read(hint).into_iter().take(HINT));
        }
        let start = next.len();
        let language = self.rules.lang_to_id.get(&format!("<|{language}|>"));
        let language = language.or_else(|| self.rules.lang_to_id.get("<|en|>"));
        next.extend([START, *language.context("no languages")?, TRANSCRIBE, NO_TIMES]);

        let mut memory: Vec<(&str, DynValue)> = Vec::with_capacity(self.memory.len());
        for (name, heads, width) in &self.memory {
            let empty = Tensor::<f32>::new(&Allocator::default(), [1, *heads, 0, *width])?;
            memory.push((name, empty.into_dyn()));
        }
        let mut said = Vec::new();
        let mut sure = 0.0;
        let mut nobody = 0.0;
        for step in 0..LONGEST {
            let ids = Tensor::from_array(([1, next.len()], std::mem::take(&mut next)))?;
            let going_on = Tensor::from_array(([1], vec![step > 0]))?;
            let mut inputs: Vec<(Cow<str>, SessionInputValue)> = vec![
                ("input_ids".into(), ids.into()),
                ("encoder_hidden_states".into(), (&heard).into()),
                ("use_cache_branch".into(), going_on.into()),
            ];
            inputs.extend(memory.iter().map(|(name, v)| (Cow::from(*name), v.into())));
            let mut answer = self.decoder.run(inputs)?;
            let id = {
                let (shape, scores) = answer["logits"].try_extract_tensor::<f32>()?;
                let words = shape[2] as usize;
                if step == 0 {
                    nobody = likelihood(&scores[start * words..][..words], NOBODY).exp();
                }
                let mut scores = scores[scores.len() - words..].to_vec();
                let first: &[usize] =
                    if step == 0 { &self.rules.begin_suppress_tokens } else { &[] };
                for id in self.rules.suppress_tokens.iter().chain(first) {
                    scores[*id] = f32::MIN;
                }
                scores[START as usize..].fill(f32::MIN);
                let best = (0..words).max_by(|a, b| scores[*a].total_cmp(&scores[*b]));
                let best = best.context("no words")?;
                sure += likelihood(&scores, best);
                best
            };
            if id as i64 == END {
                break;
            }
            said.push(id);
            next.push(id as i64);
            for (name, value) in &mut memory {
                // What it keeps of the encoder is only written the first time.
                if step == 0 || name.contains("decoder") {
                    let new = name.replacen("past_key_values", "present", 1);
                    *value = answer.remove(new).context("the decoder's memory")?;
                }
            }
        }
        if said.is_empty() || (nobody > NOBODY_LIKELY && sure / (said.len() as f32 + 1.0) < UNSURE)
        {
            return Ok(String::new());
        }
        let bytes: Vec<u8> = said.iter().flat_map(|id| &self.pieces[*id]).copied().collect();
        Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
    }

    /// The text in pieces, the longest that fits each time.
    fn read(&self, text: &str) -> Vec<i64> {
        let text = format!(" {}", text.trim());
        let mut rest = text.as_bytes();
        let mut out = Vec::new();
        while !rest.is_empty() {
            let fits =
                (1..=rest.len().min(24)).rev().find_map(|n| Some((n, self.ids.get(&rest[..n])?)));
            let Some((n, id)) = fits else { break };
            out.push(*id);
            rest = &rest[n..];
        }
        out
    }
}

/// The logarithm of how likely `id` is.
fn likelihood(scores: &[f32], id: usize) -> f32 {
    let top = scores.iter().copied().fold(f32::MIN, f32::max);
    let sum: f32 = scores.iter().map(|s| (s - top).exp()).sum();
    scores[id] - top - sum.ln()
}

/// As it would be typed: the marks Whisper adds are not in what a phone's dictation gives, and a
/// comma would part "Marco, Antonio Solís".
pub fn plain(text: &str) -> String {
    let words = text.split_whitespace().map(|w| {
        w.trim_matches(|c: char| ".,;:¿?¡!…\"«»“”()[]".contains(c) || matches!(c, '-' | '–' | '—'))
    });
    words.filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_has_its_own_character() {
        let bytes = byte_of();
        assert_eq!(bytes.len(), 256);
        assert_eq!((bytes[&'Ġ'], bytes[&'a'], bytes[&'Ċ']), (b' ', b'a', b'\n'));
    }

    #[test]
    fn marks_go_and_words_stay() {
        assert_eq!(
            plain("Pon canciones de Marco, Antonio Solís y Los Bukis."),
            "Pon canciones de Marco Antonio Solís y Los Bukis"
        );
        assert_eq!(
            plain("¡Rock en español! - AC/DC, blink-182 & Guns N' Roses…"),
            "Rock en español AC/DC blink-182 & Guns N' Roses"
        );
        assert_eq!(plain(" ... "), "");
    }

    #[test]
    fn likelihoods_add_up_to_one() {
        let scores = [1.0, 2.0, 3.0];
        let sum: f32 = (0..3).map(|i| likelihood(&scores, i).exp()).sum();
        assert!((sum - 1.0).abs() < 1e-5);
    }
}
