//! High-level embedded Kyutai Pocket TTS engine with INT8/FP32 switching, voice caching & streaming metrics.

pub mod config;
pub mod defaults;
pub mod download;
pub mod google_cloud;
pub mod model;
pub mod rng;
pub mod text;
pub mod tokenizer;
pub mod weights;

use anyhow::Result;
use config::Config;
use model::{TtsModel, VoiceState};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TtsSynthMetrics {
    pub ttfa_ms: u64,
    pub total_ms: u64,
    pub audio_ms: u64,
    pub rtf: f32,
    pub chunks: usize,
    pub sample_rate: u32,
}

enum LoadedBackend {
    Int8 {
        model: TtsModel<xn::quantized::Q80F32>,
        voices: HashMap<String, VoiceState<xn::quantized::Q80F32>>,
    },
    F32 {
        model: TtsModel<xn::Unquantized<f32, xn::CpuDevice>>,
        voices: HashMap<String, VoiceState<xn::Unquantized<f32, xn::CpuDevice>>>,
    },
}

pub struct PocketEngine {
    pub language: String,
    pub quantize: bool,
    pub threads: usize,
    backend: LoadedBackend,
}

impl PocketEngine {
    pub fn load(language: &str, quantize: bool, threads: usize) -> Result<Self> {
        let eff_threads = threads.clamp(1, 16);
        xn::set_num_threads(eff_threads);
        let (cfg, origin) = Config::load_language(language)?;
        let lang_name = match &origin {
            config::Origin::Language(l) => l.clone(),
        };
        let backend = if quantize {
            LoadedBackend::Int8 {
                model: TtsModel::<xn::quantized::Q80F32>::load(cfg, origin)?,
                voices: HashMap::new(),
            }
        } else {
            LoadedBackend::F32 {
                model: TtsModel::<xn::Unquantized<f32, xn::CpuDevice>>::load(cfg, origin)?,
                voices: HashMap::new(),
            }
        };
        Ok(Self {
            language: lang_name,
            quantize,
            threads: eff_threads,
            backend,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        match &self.backend {
            LoadedBackend::Int8 { model, .. } => model.sample_rate() as u32,
            LoadedBackend::F32 { model, .. } => model.sample_rate() as u32,
        }
    }

    pub fn preload_voice(&mut self, voice: &str) -> Result<()> {
        let key = voice.trim().to_string();
        match &mut self.backend {
            LoadedBackend::Int8 { model, voices } => {
                if !voices.contains_key(&key) {
                    let st = model.get_voice_state(&key)?;
                    voices.insert(key, st);
                }
            }
            LoadedBackend::F32 { model, voices } => {
                if !voices.contains_key(&key) {
                    let st = model.get_voice_state(&key)?;
                    voices.insert(key, st);
                }
            }
        }
        Ok(())
    }

    /// Runs a 1-chunk silent warmup so CPU/AVX2 caches are hot before the first cockpit message.
    pub fn warmup(&mut self, voice: &str) -> Result<()> {
        self.preload_voice(voice)?;
        let stop = AtomicBool::new(false);
        let _ = self.stream_text(voice, "Ja.", &stop, &mut |_chunk| {
            stop.store(true, Ordering::Relaxed);
            Ok(())
        });
        Ok(())
    }

    pub fn stream_text(
        &mut self,
        voice: &str,
        text: &str,
        stop: &AtomicBool,
        on_chunk: &mut (dyn FnMut(&[f32]) -> Result<()> + Send),
    ) -> Result<TtsSynthMetrics> {
        self.preload_voice(voice)?;
        let key = voice.trim();
        let sample_rate = self.sample_rate();
        let t0 = Instant::now();
        let mut ttfa_ms: Option<u64> = None;
        let mut chunks = 0usize;
        let mut total_samples = 0usize;

        let mut wrapped = |pcm: &[f32]| -> Result<()> {
            if ttfa_ms.is_none() && !pcm.is_empty() {
                ttfa_ms = Some(t0.elapsed().as_millis() as u64);
            }
            chunks += 1;
            total_samples += pcm.len();
            on_chunk(pcm)
        };

        match &self.backend {
            LoadedBackend::Int8 { model, voices } => {
                let state = voices
                    .get(key)
                    .ok_or_else(|| anyhow::anyhow!("voice state missing for {key}"))?;
                model.generate_audio_stream(state, text, stop, &mut wrapped)?;
            }
            LoadedBackend::F32 { model, voices } => {
                let state = voices
                    .get(key)
                    .ok_or_else(|| anyhow::anyhow!("voice state missing for {key}"))?;
                model.generate_audio_stream(state, text, stop, &mut wrapped)?;
            }
        }

        let total_ms = t0.elapsed().as_millis().max(1) as u64;
        let audio_ms = (total_samples as u64 * 1000) / (sample_rate.max(1) as u64);
        let rtf = if audio_ms > 0 {
            total_ms as f32 / audio_ms as f32
        } else {
            0.0
        };

        Ok(TtsSynthMetrics {
            ttfa_ms: ttfa_ms.unwrap_or(total_ms),
            total_ms,
            audio_ms,
            rtf,
            chunks,
            sample_rate,
        })
    }
}
