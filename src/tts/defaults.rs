//! Embedded Kyutai Pocket TTS v4.0.1 defaults & voice catalog (MIT, adapted from kyutai-labs/pocket-tts).

pub const DEFAULT_LANGUAGE: &str = "german_24l";
pub const DEFAULT_SAMPLER_DECODE_STEPS: usize = 1;
pub const DEFAULT_EOS_THRESHOLD: f32 = -4.0;
pub const MAX_TOKEN_PER_CHUNK: usize = 50;

pub const PREDEFINED_VOICES: &[&str] = &[
    "anna",
    "cosette",
    "estelle",
    "alba",
    "vera",
    "fantine",
    "eponine",
    "azelma",
    "mary",
    "jane",
    "eve",
    "caro_davy",
    "lola",
    "juergen",
    "marius",
    "javert",
    "jean",
    "charles",
    "paul",
    "george",
    "michael",
    "bill_boerst",
    "peter_yearsley",
    "stuart_bell",
    "giovanni",
    "rafael",
    "daan",
];

pub fn is_predefined_voice(name: &str) -> bool {
    PREDEFINED_VOICES.contains(&name)
}

/// Precomputed voice embedding safetensors on HuggingFace (exact v4.0.1 revision matching local HF cache).
pub fn get_predefined_voice(language: &str, name: &str) -> String {
    format!(
        "hf://kyutai/pocket-tts-without-voice-cloning/languages/{language}/embeddings/{name}.safetensors@a7056f505a4a8ca72d8b5fb1440071d6f1a35739"
    )
}
