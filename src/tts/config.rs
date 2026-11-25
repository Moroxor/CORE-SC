//! Embedded YAML model configs for Kyutai Pocket TTS v4.0.1 (MIT, adapted from kyutai-labs/pocket-tts).

use anyhow::{Context, Result, bail};
pub use ptts::flow_lm::FlowType;
use serde::Deserialize;
use std::collections::BTreeMap;

pub const EMBEDDED_CONFIGS: &[(&str, &str)] = &[
    ("german_24l", include_str!("../../assets/tts_configs/german_24l.yaml")),
    ("german", include_str!("../../assets/tts_configs/german.yaml")),
    ("english", include_str!("../../assets/tts_configs/english.yaml")),
    ("french_24l", include_str!("../../assets/tts_configs/french_24l.yaml")),
    ("french", include_str!("../../assets/tts_configs/french.yaml")),
    ("spanish_24l", include_str!("../../assets/tts_configs/spanish_24l.yaml")),
    ("spanish", include_str!("../../assets/tts_configs/spanish.yaml")),
    ("italian_24l", include_str!("../../assets/tts_configs/italian_24l.yaml")),
    ("italian", include_str!("../../assets/tts_configs/italian.yaml")),
    ("portuguese_24l", include_str!("../../assets/tts_configs/portuguese_24l.yaml")),
    ("portuguese", include_str!("../../assets/tts_configs/portuguese.yaml")),
    ("dutch_24l", include_str!("../../assets/tts_configs/dutch_24l.yaml")),
    ("dutch", include_str!("../../assets/tts_configs/dutch.yaml")),
];

pub fn available_languages() -> Vec<&'static str> {
    EMBEDDED_CONFIGS.iter().map(|(name, _)| *name).collect()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowConfig {
    pub dim: usize,
    pub depth: usize,
    #[serde(rename = "type", default)]
    pub kind: FlowType,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowLMTransformerConfig {
    pub hidden_scale: usize,
    pub max_period: f64,
    pub d_model: usize,
    pub num_heads: usize,
    pub num_layers: usize,
    #[serde(default)]
    pub attn_dim: Option<usize>,
    #[serde(default)]
    pub num_kv_heads: Option<usize>,
    #[serde(default)]
    pub dim_feedforward: Option<usize>,
}

impl FlowLMTransformerConfig {
    pub fn num_kv_heads(&self) -> usize {
        self.num_kv_heads.unwrap_or(self.num_heads)
    }

    pub fn head_dim(&self) -> usize {
        self.attn_dim.unwrap_or(self.d_model) / self.num_heads
    }

    pub fn dim_feedforward(&self) -> usize {
        self.dim_feedforward
            .unwrap_or(self.d_model * self.hidden_scale)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookupTable {
    pub dim: usize,
    pub n_bins: usize,
    pub tokenizer: String,
    pub tokenizer_path: String,
    #[serde(default)]
    pub rank: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowLMConfig {
    #[allow(dead_code)]
    pub dtype: String,
    pub flow: FlowConfig,
    pub transformer: FlowLMTransformerConfig,
    pub lookup_table: LookupTable,
    #[allow(dead_code)]
    #[serde(default)]
    pub weights_path: Option<String>,
    #[serde(default)]
    pub insert_bos_before_voice: bool,
    #[serde(default)]
    pub z_dim: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SEANetConfig {
    pub dimension: usize,
    pub channels: usize,
    pub n_filters: usize,
    pub n_residual_layers: usize,
    pub ratios: Vec<usize>,
    pub kernel_size: usize,
    pub residual_kernel_size: usize,
    pub last_kernel_size: usize,
    pub dilation_base: usize,
    pub pad_mode: String,
    pub compress: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MimiTransformerConfig {
    pub d_model: usize,
    #[allow(dead_code)]
    pub input_dimension: usize,
    #[allow(dead_code)]
    pub output_dimensions: Vec<usize>,
    pub num_heads: usize,
    pub num_layers: usize,
    pub layer_scale: f64,
    pub context: usize,
    #[serde(default = "default_max_period")]
    pub max_period: f64,
    pub dim_feedforward: usize,
}

fn default_max_period() -> f64 {
    10000.0
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuantizerConfig {
    pub dimension: usize,
    pub output_dimension: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MimiConfig {
    #[allow(dead_code)]
    pub dtype: String,
    pub sample_rate: usize,
    pub channels: usize,
    pub frame_rate: f64,
    pub seanet: SEANetConfig,
    pub transformer: MimiTransformerConfig,
    pub quantizer: QuantizerConfig,
    #[allow(dead_code)]
    #[serde(default)]
    pub weights_path: Option<String>,
    #[serde(default)]
    pub inner_dim: Option<usize>,
    #[serde(default)]
    pub outer_dim: Option<usize>,
    #[serde(default)]
    pub decoder_seanet: Option<SEANetConfig>,
    #[serde(default)]
    pub decoder_transformer: Option<MimiTransformerConfig>,
}

impl MimiConfig {
    pub fn decoder_seanet(&self) -> &SEANetConfig {
        self.decoder_seanet.as_ref().unwrap_or(&self.seanet)
    }

    pub fn decoder_transformer(&self) -> &MimiTransformerConfig {
        self.decoder_transformer
            .as_ref()
            .unwrap_or(&self.transformer)
    }

    fn has_own_decoder(&self) -> bool {
        self.decoder_seanet.is_some() || self.decoder_transformer.is_some()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub flow_lm: FlowLMConfig,
    pub mimi: MimiConfig,
    #[allow(dead_code)]
    #[serde(default)]
    pub weights_path: Option<String>,
    #[serde(default)]
    pub weights_path_without_voice_cloning: Option<String>,
    #[serde(default)]
    pub pad_with_spaces_for_short_inputs: bool,
    #[serde(default)]
    pub remove_semicolons: bool,
    #[serde(default = "default_true")]
    pub append_terminal_punctuation: bool,
    #[serde(default = "default_true")]
    pub capitalize_first_letter: bool,
    #[serde(default)]
    pub replace_characters: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub model_recommended_frames_after_eos: Option<usize>,
    #[serde(default = "default_temperature")]
    pub default_temperature: f32,
    #[serde(default = "default_eos_threshold")]
    pub default_eos_threshold: f32,
}

fn default_true() -> bool {
    true
}

fn default_temperature() -> f32 {
    0.3
}

fn default_eos_threshold() -> f32 {
    super::defaults::DEFAULT_EOS_THRESHOLD
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Language(String),
}

impl Config {
    pub fn parse(yaml: &str) -> Result<Self> {
        let config: Self = serde_yaml::from_str(yaml)?;
        config.validate()?;
        Ok(config)
    }

    pub fn load_language(language: &str) -> Result<(Self, Origin)> {
        let lang = if language.trim().is_empty() {
            super::defaults::DEFAULT_LANGUAGE
        } else {
            language.trim()
        };
        let Some((_, yaml)) = EMBEDDED_CONFIGS.iter().find(|(name, _)| *name == lang) else {
            bail!(
                "Unbekanntes Pocket-TTS-Modell '{lang}'. Verfügbar: {:?}",
                available_languages()
            );
        };
        let config = Self::parse(yaml).with_context(|| format!("invalid embedded config {lang}"))?;
        Ok((config, Origin::Language(lang.to_string())))
    }

    pub fn flow_type(&self) -> FlowType {
        self.flow_lm.flow.kind
    }

    fn validate(&self) -> Result<()> {
        let mimi = &self.mimi;
        let decoder_dimension = mimi.decoder_seanet().dimension;
        if mimi
            .outer_dim
            .is_some_and(|outer_dim| outer_dim != decoder_dimension)
        {
            bail!("mimi.outer_dim different from the decoder's seanet dimension is not supported");
        }
        for (name, seanet) in [
            ("seanet", &mimi.seanet),
            ("decoder_seanet", mimi.decoder_seanet()),
        ] {
            if seanet.pad_mode != "constant" {
                bail!("mimi.{name}.pad_mode {:?} is not supported", seanet.pad_mode);
            }
            if seanet.channels != 1 {
                bail!("only mono Mimi models are supported");
            }
        }
        if mimi.channels != 1 {
            bail!("only mono Mimi models are supported");
        }
        Ok(())
    }

    fn mimi_to_ptts(
        &self,
        seanet: &SEANetConfig,
        transformer: &MimiTransformerConfig,
    ) -> serde_json::Value {
        let mimi = &self.mimi;
        serde_json::json!({
            "channels": mimi.channels,
            "sample_rate": mimi.sample_rate,
            "frame_rate": mimi.frame_rate,
            "dimension": seanet.dimension,
            "quantizer_dimension": mimi.quantizer.dimension,
            "quantizer_output_dimension": mimi.quantizer.output_dimension,
            "n_filters": seanet.n_filters,
            "n_residual_layers": seanet.n_residual_layers,
            "ratios": seanet.ratios,
            "kernel_size": seanet.kernel_size,
            "last_kernel_size": seanet.last_kernel_size,
            "residual_kernel_size": seanet.residual_kernel_size,
            "dilation_base": seanet.dilation_base,
            "compress": seanet.compress,
            "transformer_d_model": transformer.d_model,
            "transformer_num_heads": transformer.num_heads,
            "transformer_num_layers": transformer.num_layers,
            "transformer_layer_scale": transformer.layer_scale,
            "transformer_context": transformer.context.saturating_sub(1),
            "transformer_max_period": transformer.max_period,
            "transformer_dim_feedforward": transformer.dim_feedforward,
            "downsample_channel_wise": false,
            "inner_dim": mimi.inner_dim,
        })
    }

    pub fn to_ptts(
        &self,
        sampler_decode_steps: usize,
        eos_threshold: f32,
    ) -> Result<ptts::tts_model::TTSConfig> {
        let flow_lm = &self.flow_lm;
        let mimi = &self.mimi;
        let mut config = serde_json::json!({
            "flow_lm": {
                "d_model": flow_lm.transformer.d_model,
                "num_heads": flow_lm.transformer.num_heads,
                "num_layers": flow_lm.transformer.num_layers,
                "dim_feedforward": flow_lm.transformer.dim_feedforward(),
                "max_period": flow_lm.transformer.max_period,
                "n_bins": flow_lm.lookup_table.n_bins,
                "lut_dim": flow_lm.lookup_table.dim,
                "flow_dim": flow_lm.flow.dim,
                "flow_depth": flow_lm.flow.depth,
                "ldim": mimi.quantizer.dimension,
                "flow_type": flow_lm.flow.kind,
                "z_dim": flow_lm.z_dim,
                "attn_dim": flow_lm.transformer.attn_dim,
                "num_kv_heads": flow_lm.transformer.num_kv_heads,
                "lut_rank": flow_lm.lookup_table.rank,
            },
            "mimi": self.mimi_to_ptts(mimi.decoder_seanet(), mimi.decoder_transformer()),
            "lsd_decode_steps": sampler_decode_steps,
            "eos_threshold": eos_threshold,
            "model_id": null,
        });
        if mimi.has_own_decoder() {
            config["speaker_mimi"] = serde_json::json!({
                "prefix": "mimi",
                "mimi": self.mimi_to_ptts(&mimi.seanet, &mimi.transformer),
            });
        }
        if flow_lm.insert_bos_before_voice {
            config["prefix_sinks"] = serde_json::json!({ "speaker_wavs": {} });
            config["cfg_null_audio_empty"] = serde_json::json!(true);
        }
        Ok(serde_json::from_value(config)?)
    }
}
