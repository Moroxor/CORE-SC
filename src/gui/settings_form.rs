//! Editable settings draft struct (`SettingsForm`) and conversion to/from IPC `SafeConfig`/`ConfigPatch`.

use crate::config::SafeConfig;
use crate::ipc::ConfigPatch;

#[derive(Debug, Clone)]
pub(super) struct SettingsForm {
    pub(super) pilot_name: String,
    pub(super) game_log: String,
    pub(super) copilot_name: String,
    pub(super) sarcasm_level: u8,
    pub(super) proactive_enabled: bool,
    pub(super) proactive_cooldown_secs: u64,
    pub(super) salvage_alerts_enabled: bool,
    pub(super) response_length: String,
    pub(super) system_prompt: String,
    pub(super) custom_instructions: String,
    pub(super) llm_provider: String,
    pub(super) new_api_key: String,
    pub(super) gemini_models_csv: String,
    pub(super) openai_base_url: String,
    pub(super) openai_model: String,
    pub(super) openai_stt_model: String,
    pub(super) new_openai_api_key: String,
    pub(super) tts_enabled: bool,
    pub(super) tts_backend: String,
    pub(super) new_google_tts_api_key: String,
    pub(super) tts_google_voice: String,
    pub(super) tts_google_speaking_rate: f32,
    pub(super) tts_google_monthly_char_cap: u64,
    pub(super) tts_language: String,
    pub(super) tts_voice: String,
    pub(super) tts_threads: usize,
    pub(super) tts_quantize: bool,
    pub(super) tts_volume: f32,
    pub(super) radio_beep: bool,
    pub(super) controls_enabled: bool,
    pub(super) controls_backend: String,
    pub(super) controls_dry_run: bool,
    pub(super) controls_require_pilot_seat: bool,
    pub(super) controls_block_dangerous: bool,
    pub(super) controls_test_delay_ms: u64,
    pub(super) uex_enabled: bool,
    pub(super) uex_base_url: String,
    pub(super) new_uex_api_key: String,
    pub(super) uex_price_cache_ttl_mins: u64,
    pub(super) uex_catalog_cache_ttl_hours: u64,
    pub(super) uex_default_star_system: String,
    pub(super) uex_include_illegal: bool,
    pub(super) uex_avoid_outposts: bool,
    pub(super) uex_default_budget_auec: u64,
}

impl SettingsForm {
    pub(super) fn from_safe(cfg: &SafeConfig) -> Self {
        Self {
            pilot_name: cfg.pilot.name.clone(),
            game_log: cfg.pilot.game_log.clone(),
            copilot_name: cfg.copilot.name.clone(),
            sarcasm_level: cfg.copilot.sarcasm_level.clamp(1, 10),
            proactive_enabled: cfg.copilot.proactive_enabled,
            proactive_cooldown_secs: cfg.copilot.proactive_cooldown_secs,
            salvage_alerts_enabled: cfg.copilot.salvage_alerts_enabled,
            response_length: cfg.copilot.response_length.clone(),
            system_prompt: cfg.copilot.system_prompt.clone(),
            custom_instructions: cfg.copilot.custom_instructions.clone(),
            llm_provider: cfg.llm_provider.clone(),
            new_api_key: String::new(),
            gemini_models_csv: cfg.gemini_models.join(", "),
            openai_base_url: cfg.openai_base_url.clone(),
            openai_model: cfg.openai_model.clone(),
            openai_stt_model: cfg.openai_stt_model.clone(),
            new_openai_api_key: String::new(),
            tts_enabled: cfg.tts.enabled,
            tts_backend: cfg.tts.backend.clone(),
            new_google_tts_api_key: String::new(),
            tts_google_voice: cfg.tts.google_voice.clone(),
            tts_google_speaking_rate: cfg.tts.google_speaking_rate.clamp(0.5, 2.0),
            tts_google_monthly_char_cap: cfg.tts.google_monthly_char_cap,
            tts_language: cfg.tts.language.clone(),
            tts_voice: cfg.tts.voice.clone(),
            tts_threads: cfg.tts.threads.clamp(1, 8),
            tts_quantize: cfg.tts.quantize,
            tts_volume: cfg.tts.volume.clamp(0.0, 2.0),
            radio_beep: cfg.tts.radio_beep,
            controls_enabled: cfg.controls.enabled,
            controls_backend: cfg.controls.backend.clone(),
            controls_dry_run: cfg.controls.dry_run,
            controls_require_pilot_seat: cfg.controls.require_pilot_seat,
            controls_block_dangerous: cfg.controls.block_dangerous,
            controls_test_delay_ms: cfg.controls.test_delay_ms.clamp(0, 10_000),
            uex_enabled: cfg.uex.enabled,
            uex_base_url: cfg.uex.base_url.clone(),
            new_uex_api_key: String::new(),
            uex_price_cache_ttl_mins: cfg.uex.price_cache_ttl_mins.clamp(5, 1440),
            uex_catalog_cache_ttl_hours: cfg.uex.catalog_cache_ttl_hours.clamp(1, 168),
            uex_default_star_system: cfg.uex.default_star_system.clone(),
            uex_include_illegal: cfg.uex.include_illegal,
            uex_avoid_outposts: cfg.uex.avoid_outposts,
            uex_default_budget_auec: cfg.uex.default_budget_auec,
        }
    }

    pub(super) fn into_patch(&self) -> ConfigPatch {
        let models: Vec<String> = self
            .gemini_models_csv
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let trimmed_key = self.new_api_key.trim();
        let trimmed_openai_key = self.new_openai_api_key.trim();
        let trimmed_google_tts_key = self.new_google_tts_api_key.trim();
        let trimmed_uex_key = self.new_uex_api_key.trim();
        ConfigPatch {
            pilot_name: self.pilot_name.trim().to_string(),
            game_log: self.game_log.trim().to_string(),
            copilot_name: self.copilot_name.trim().to_string(),
            sarcasm_level: self.sarcasm_level.clamp(1, 10),
            proactive_enabled: self.proactive_enabled,
            proactive_cooldown_secs: self.proactive_cooldown_secs,
            salvage_alerts_enabled: self.salvage_alerts_enabled,
            response_length: self.response_length.clone(),
            system_prompt: self.system_prompt.clone(),
            custom_instructions: self.custom_instructions.clone(),
            llm_provider: self.llm_provider.clone(),
            new_api_key: if trimmed_key.is_empty() {
                None
            } else {
                Some(trimmed_key.to_string())
            },
            gemini_models: models,
            openai_base_url: self.openai_base_url.trim().to_string(),
            openai_model: self.openai_model.trim().to_string(),
            openai_stt_model: self.openai_stt_model.trim().to_string(),
            new_openai_api_key: if trimmed_openai_key.is_empty() {
                None
            } else {
                Some(trimmed_openai_key.to_string())
            },
            tts_enabled: self.tts_enabled,
            tts_backend: self.tts_backend.clone(),
            new_google_tts_api_key: if trimmed_google_tts_key.is_empty() {
                None
            } else {
                Some(trimmed_google_tts_key.to_string())
            },
            tts_google_voice: self.tts_google_voice.trim().to_string(),
            tts_google_speaking_rate: self.tts_google_speaking_rate.clamp(0.5, 2.0),
            tts_google_monthly_char_cap: self.tts_google_monthly_char_cap,
            tts_language: self.tts_language.clone(),
            tts_voice: self.tts_voice.clone(),
            tts_threads: self.tts_threads.clamp(1, 8),
            tts_quantize: self.tts_quantize,
            tts_volume: self.tts_volume.clamp(0.0, 2.0),
            radio_beep: self.radio_beep,
            controls_enabled: self.controls_enabled,
            controls_backend: self.controls_backend.clone(),
            controls_dry_run: self.controls_dry_run,
            controls_require_pilot_seat: self.controls_require_pilot_seat,
            controls_block_dangerous: self.controls_block_dangerous,
            controls_test_delay_ms: self.controls_test_delay_ms.clamp(0, 10_000),
            uex_enabled: self.uex_enabled,
            uex_base_url: self.uex_base_url.trim().to_string(),
            new_uex_api_key: if trimmed_uex_key.is_empty() {
                None
            } else {
                Some(trimmed_uex_key.to_string())
            },
            uex_price_cache_ttl_mins: self.uex_price_cache_ttl_mins.clamp(5, 1440),
            uex_catalog_cache_ttl_hours: self.uex_catalog_cache_ttl_hours.clamp(1, 168),
            uex_default_star_system: self.uex_default_star_system.trim().to_string(),
            uex_include_illegal: self.uex_include_illegal,
            uex_avoid_outposts: self.uex_avoid_outposts,
            uex_default_budget_auec: self.uex_default_budget_auec,
        }
    }
}
