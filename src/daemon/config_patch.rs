//! Configuration mutation and full settings patch application.

use super::ctx::DaemonCtx;
use super::restart_log_watcher_for_path;
use super::ctx::TtsJob;
use crate::config::AppConfig;
use crate::ipc::{ConfigPatch, DaemonEvent};
use crate::tts::google_cloud::short_voice_label;
use anyhow::Result;
use std::sync::Arc;

pub(super) fn update_and_save_config<F>(ctx: &DaemonCtx, mutate: F) -> Result<crate::config::SafeConfig>
where
    F: FnOnce(&mut AppConfig),
{
    let mut cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
    mutate(&mut cfg);
    cfg.save_to_dir(&ctx.base_dir)?;
    Ok(cfg.to_safe(ctx.socket_override.as_deref()))
}

pub(super) fn apply_config_patch(ctx: &Arc<DaemonCtx>, patch: ConfigPatch) -> (bool, String) {
    let (old_log, old_tts, new_log, new_tts, safe_res) = {
        let mut cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
        let old_log = cfg.resolved_game_log();
        let old_tts = cfg.tts.clone();

        let pilot = patch.pilot_name.trim();
        if !pilot.is_empty() {
            cfg.pilot.name = pilot.to_string();
        }
        cfg.pilot.game_log = patch.game_log.trim().to_string();

        let bot = patch.copilot_name.trim();
        if !bot.is_empty() {
            cfg.copilot.name = bot.to_string();
        }
        cfg.copilot.sarcasm_level = patch.sarcasm_level.clamp(1, 10);
        cfg.copilot.proactive_enabled = patch.proactive_enabled;
        cfg.copilot.proactive_cooldown_secs = patch.proactive_cooldown_secs;
        cfg.copilot.salvage_alerts_enabled = patch.salvage_alerts_enabled;
        cfg.copilot.response_length =
            crate::config::normalize_response_length(&patch.response_length);
        cfg.copilot.system_prompt = patch.system_prompt;
        cfg.copilot.custom_instructions = patch.custom_instructions;

        let prov = patch.llm_provider.trim().to_lowercase();
        if matches!(prov.as_str(), "auto" | "openai" | "gemini") {
            cfg.llm.provider = prov;
        }
        if let Some(ref key) = patch.new_api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                cfg.gemini.api_key = trimmed.to_string();
            }
        }
        let cleaned_models: Vec<String> = patch
            .gemini_models
            .into_iter()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .collect();
        if !cleaned_models.is_empty() {
            cfg.gemini.models = cleaned_models;
        }
        cfg.openai.base_url = patch.openai_base_url.trim().to_string();
        cfg.openai.model = patch.openai_model.trim().to_string();
        cfg.openai.stt_model = patch.openai_stt_model.trim().to_string();
        if let Some(ref key) = patch.new_openai_api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                cfg.openai.api_key = trimmed.to_string();
            }
        }

        cfg.tts.enabled = patch.tts_enabled;
        cfg.tts.backend = crate::config::normalize_tts_backend(&patch.tts_backend);
        if let Some(ref key) = patch.new_google_tts_api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                cfg.tts.google_api_key = trimmed.to_string();
            }
        }
        if !patch.tts_google_voice.trim().is_empty() {
            cfg.tts.google_voice = patch.tts_google_voice.trim().to_string();
        }
        cfg.tts.google_speaking_rate = patch.tts_google_speaking_rate.clamp(0.5, 2.0);
        cfg.tts.google_monthly_char_cap = patch.tts_google_monthly_char_cap;
        if !patch.tts_language.trim().is_empty() {
            cfg.tts.language = patch.tts_language.trim().to_string();
        }
        if !patch.tts_voice.trim().is_empty() {
            cfg.tts.voice = patch.tts_voice.trim().to_string();
        }
        cfg.tts.threads = patch.tts_threads.clamp(1, 16);
        cfg.tts.quantize = patch.tts_quantize;
        cfg.tts.volume = patch.tts_volume.clamp(0.0, 2.0);
        cfg.tts.radio_beep = patch.radio_beep;

        cfg.controls.enabled = patch.controls_enabled;
        cfg.controls.backend = crate::input::normalize_backend_pref(&patch.controls_backend);
        cfg.controls.dry_run = patch.controls_dry_run;
        cfg.controls.require_pilot_seat = patch.controls_require_pilot_seat;
        cfg.controls.block_dangerous = patch.controls_block_dangerous;
        cfg.controls.test_delay_ms = patch.controls_test_delay_ms.clamp(0, 10_000);

        cfg.uex.enabled = patch.uex_enabled;
        let clean_uex_url = patch.uex_base_url.trim().trim_end_matches('/');
        if clean_uex_url.is_empty() {
            cfg.uex.base_url = crate::config::default_uex_base_url();
        } else {
            cfg.uex.base_url = clean_uex_url.to_string();
        }
        if let Some(ref key) = patch.new_uex_api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                cfg.uex.api_key = trimmed.to_string();
            }
        }
        cfg.uex.price_cache_ttl_mins = patch.uex_price_cache_ttl_mins.clamp(5, 1440);
        cfg.uex.catalog_cache_ttl_hours = patch.uex_catalog_cache_ttl_hours.clamp(1, 168);
        cfg.uex.default_star_system = patch.uex_default_star_system.trim().to_string();
        cfg.uex.include_illegal = patch.uex_include_illegal;
        cfg.uex.avoid_outposts = patch.uex_avoid_outposts;
        cfg.uex.default_budget_auec = patch.uex_default_budget_auec;

        let new_log = cfg.resolved_game_log();
        let new_tts = cfg.tts.clone();
        let safe_res = cfg
            .save_to_dir(&ctx.base_dir)
            .map(|_| cfg.to_safe(ctx.socket_override.as_deref()));
        (old_log, old_tts, new_log, new_tts, safe_res)
    };

    if let Some(out) = ctx.get_audio_out() {
        out.set_volume(new_tts.volume);
    }

    let safe = match safe_res {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(target: "daemon", "Konfiguration konnte nicht gespeichert werden: {e:#}");
            return (false, format!("Speicherfehler: {e}"));
        }
    };

    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe.clone() });
    ctx.controls
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_backend_pref(&safe.controls.backend);
    ctx.broadcast_controls();
    ctx.broadcast_uex_status();

    if new_log != old_log {
        restart_log_watcher_for_path(ctx, new_log);
    }

    if !new_tts.enabled {
        ctx.stop_tts_playback();
        ctx.update_tts_status(|st| {
            st.enabled = false;
            st.state = "idle".into();
            st.detail = "Deaktiviert".into();
            st.language = new_tts.language.clone();
            st.voice = new_tts.voice.clone();
            st.google_voice = new_tts.google_voice.clone();
            st.google_char_cap = new_tts.google_monthly_char_cap;
            st.quantize = new_tts.quantize;
            st.threads = new_tts.threads;
            st.volume = new_tts.volume;
        });
    } else if new_tts.should_use_google_cloud() {
        ctx.update_tts_status(|st| {
            st.enabled = true;
            st.active_backend = "google_cloud".into();
            st.state = "ready".into();
            st.detail = format!(
                "Bereit (Google Cloud · {})",
                short_voice_label(&new_tts.google_voice)
            );
            st.language = new_tts.language.clone();
            st.voice = new_tts.voice.clone();
            st.google_voice = new_tts.google_voice.clone();
            st.google_char_cap = new_tts.google_monthly_char_cap;
            st.quantize = new_tts.quantize;
            st.threads = new_tts.threads;
            st.volume = new_tts.volume;
        });
    } else if !old_tts.enabled
        || old_tts.should_use_google_cloud()
        || new_tts.language != old_tts.language
        || new_tts.quantize != old_tts.quantize
        || new_tts.threads != old_tts.threads
    {
        ctx.update_tts_status(|st| {
            st.enabled = true;
            st.active_backend = "pocket".into();
            st.language = new_tts.language.clone();
            st.voice = new_tts.voice.clone();
            st.google_voice = new_tts.google_voice.clone();
            st.google_char_cap = new_tts.google_monthly_char_cap;
            st.quantize = new_tts.quantize;
            st.threads = new_tts.threads;
            st.volume = new_tts.volume;
        });
        let _ = ctx.tts_tx.send(TtsJob::Reload {
            language: new_tts.language,
            voice: new_tts.voice,
            quantize: new_tts.quantize,
            threads: new_tts.threads,
        });
    } else if new_tts.voice != old_tts.voice {
        ctx.update_tts_status(|st| {
            st.enabled = true;
            st.active_backend = "pocket".into();
            st.voice = new_tts.voice.clone();
            st.google_voice = new_tts.google_voice.clone();
            st.google_char_cap = new_tts.google_monthly_char_cap;
            st.volume = new_tts.volume;
        });
        let _ = ctx.tts_tx.send(TtsJob::PreloadVoice {
            voice: new_tts.voice,
        });
    } else {
        ctx.update_tts_status(|st| {
            st.enabled = true;
            st.active_backend = "pocket".into();
            st.google_voice = new_tts.google_voice.clone();
            st.google_char_cap = new_tts.google_monthly_char_cap;
            st.volume = new_tts.volume;
        });
    }

    tracing::info!(target: "daemon", "Konfiguration aktualisiert & gespeichert");
    (true, "Konfiguration gespeichert.".into())
}
