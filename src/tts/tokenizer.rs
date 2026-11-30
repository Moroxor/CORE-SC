//! Pure-Rust HuggingFace `tokenizers` JSON loader for Kyutai Pocket TTS v4 (no CMake/SentencePiece).

use anyhow::{Context, Result, bail};
use std::sync::Arc;

pub struct Tokenizer {
    inner: tokenizers::Tokenizer,
}

impl Tokenizer {
    pub fn load(n_bins: usize, tokenizer_path: &str, kind: &str) -> Result<Self> {
        let is_json = kind == "tokenizers"
            || kind == "json"
            || tokenizer_path.split('@').next().unwrap_or("").ends_with(".json");
        if !is_json {
            bail!(
                "Tokenizer '{kind}' ({tokenizer_path}) benötigt SentencePiece; CORE-SC nutzt reine Rust JSON-Tokenizer."
            );
        }
        let local_path = super::download::download_if_necessary(tokenizer_path)?;
        let tokenizer = tokenizers::Tokenizer::from_file(&local_path)
            .map_err(|e| anyhow::anyhow!("{e}"))
            .with_context(|| format!("cannot load {}", local_path.display()))?;
        let vocab_size = tokenizer.get_vocab_size(true);
        if vocab_size != n_bins {
            bail!("tokenizer has vocab size={vocab_size} but n_bins={n_bins} was specified");
        }
        Ok(Self { inner: tokenizer })
    }

    pub fn encode(&self, text: &str) -> Result<Vec<u32>> {
        Ok(self
            .inner
            .encode(text, true)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .get_ids()
            .to_vec())
    }

    pub fn decode(&self, ids: &[u32]) -> Result<String> {
        self.inner
            .decode(ids, true)
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

pub struct SharedTokenizer(pub Arc<Tokenizer>);

impl ptts::Tokenizer for SharedTokenizer {
    fn encode(&self, text: &str) -> xn::Result<Vec<u32>> {
        self.0
            .encode(text)
            .map_err(|e| xn::Error::msg(format!("{e:#}")))
    }

    fn decode(&self, tokens: &[u32]) -> xn::Result<String> {
        self.0
            .decode(tokens)
            .map_err(|e| xn::Error::msg(format!("{e:#}")))
    }
}
