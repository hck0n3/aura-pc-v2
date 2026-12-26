//! The files of the recognizer: OpenAI's Whisper "small", the smallest one that gets artists' names
//! right in Spanish ("base" hears "sodas teréo" for "Soda Stereo").

use std::path::Path;

pub const DIR: &str = "whisper-small";

/// Hugging Face answers from a different one per region. The bytes are checked against [`File::sha256`].
pub const HOSTS: &[&str] = &["huggingface.co", ".hf.co"];

pub struct File {
    pub name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

macro_rules! at {
    ($path:literal) => {
        concat!(
            "https://huggingface.co/onnx-community/whisper-small/resolve/",
            "36050c46d777d46dc4b5f43f6d90574fc38f8732/",
            $path
        )
    };
}

pub const ENCODER: File = File {
    name: "encoder.onnx",
    url: at!("onnx/encoder_model_int8.onnx"),
    size: 92_326_127,
    sha256: "2601c9eb2d345c5916d4576d36f663a7c96589740fb2273828c48c3fc2c7db75",
};
pub const DECODER: File = File {
    name: "decoder.onnx",
    url: at!("onnx/decoder_model_merged_int8.onnx"),
    size: 156_750_845,
    sha256: "ec07c3cbb64172c39791e26ee870a65ac22b458c36722bfe2776b3dbf741e0c9",
};
pub const VOCABULARY: File = File {
    name: "vocab.json",
    url: at!("vocab.json"),
    size: 1_036_584,
    sha256: "50d6a919f0a0601d56a04eb583c780d18553aa388254ba3158eb6a00f13e2c1a",
};
pub const RULES: File = File {
    name: "generation_config.json",
    url: at!("generation_config.json"),
    size: 3_893,
    sha256: "f538b28220c6a6d6f1af1458d4141cacb4ef4963df3de98a19490440c412ddf0",
};

pub const FILES: [&File; 4] = [&RULES, &VOCABULARY, &ENCODER, &DECODER];

impl File {
    /// A download is only moved to its place once it is whole and checked, so the size is enough.
    pub fn is_in(&self, dir: &Path) -> bool {
        std::fs::metadata(dir.join(self.name)).is_ok_and(|m| m.len() == self.size)
    }
}

/// The bytes still to download.
pub fn missing(dir: &Path) -> u64 {
    FILES.iter().filter(|f| !f.is_in(dir)).map(|f| f.size).sum()
}
