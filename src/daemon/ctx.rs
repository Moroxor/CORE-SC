//! Shared daemon runtime state (`DaemonCtx`) and core state/audio/control helpers.

use super::hub::{ClientHub, DebugLogStore};
use crate::audio::{MicRecorder, PersistentAudioOutput};
use crate::brain::{
    BrainDebugSnapshot, CoraBrain, ShipCommandCall, ToolCallOutcome, ToolCallRequest,
    ToolExecutionResult, ToolSpec, format_local_tool_confirmation, parse_ship_commands_args,
    summarize_ship_results,
};
use crate::config::AppConfig;
use crate::controls::{ControlManager, FallbackMatch, check_dangerous_text};
use crate::fleet::FleetTracker;
use crate::ipc::{ChatEntry, DaemonEvent, DebugSnapshot, TtsStatus};
use crate::log_parser::{GameLogParser, GameLogWatcher};
use crate::pronunciation::PronunciationDict;
use crate::tts::TtsSynthMetrics;
use crate::uex::{
    UexManager, UexQueryResult, build_uex_tool_spec, dispatch_uex_tool, is_uex_tool_name,
};
use serde_json::json;
use chrono::Local;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

const MAX_CHAT_ENTRIES: usize = 150;

#[derive(Debug, Clone, Default)]
pub(super) struct TtsDebugState {
    pub(super) last_original: String,
    pub(super) last_normalized: String,
    pub(super) last_metrics: Option<TtsSynthMetrics>,
}

pub(super) enum TtsJob {
    Preload {
        language: String,
        voice: String,
        quantize: bool,
        threads: usize,
    },
    Speak {
        generation: u64,
        original_text: String,
        normalized_text: String,
        cloud_text: String,
        use_google_cloud: bool,
        google_api_key: String,
        google_voice: String,
        google_speaking_rate: f32,
        google_monthly_char_cap: u64,
        voice: String,
        language: String,
        quantize: bool,
        threads: usize,
        volume: f32,
    },
    PreloadVoice {
        voice: String,
    },
    Reload {
        language: String,
        voice: String,
        quantize: bool,
        threads: usize,
    },
    Shutdown,
}

pub(super) struct DaemonCtx {
    pub(super) base_dir: PathBuf,
    pub(super) socket_override: Option<PathBuf>,
    pub(super) socket_path: PathBuf,
    pub(super) started_at: String,
    pub(super) daemon_pid: u32,

    pub(super) config: Mutex<AppConfig>,
    pub(super) parser: Arc<Mutex<GameLogParser>>,
    pub(super) watcher: Mutex<Option<GameLogWatcher>>,
    pub(super) fleet: Mutex<FleetTracker>,
    pub(super) brain: Mutex<CoraBrain>,
    pub(super) brain_debug: Mutex<BrainDebugSnapshot>,
    pub(super) pron: Mutex<PronunciationDict>,
    pub(super) controls: Mutex<ControlManager>,
    pub(super) uex: Mutex<UexManager>,
    pub(super) last_uex_result: Mutex<Option<UexQueryResult>>,

    pub(super) chat: Mutex<VecDeque<ChatEntry>>,
    pub(super) audio_out: Mutex<Option<Arc<PersistentAudioOutput>>>,
    pub(super) tts_status: Mutex<TtsStatus>,
    pub(super) tts_debug: Mutex<TtsDebugState>,
    pub(super) tts_tx: mpsc::Sender<TtsJob>,
    pub(super) stop_audio: Arc<AtomicBool>,
    pub(super) tts_generation: AtomicU64,

    pub(super) mic: Mutex<Option<MicRecorder>>,
    pub(super) mic_recording: AtomicBool,

    pub(super) hub: Arc<ClientHub>,
    pub(super) debug_logs: Arc<DebugLogStore>,
    pub(super) shutdown: Arc<AtomicBool>,
}

impl DaemonCtx {
    pub(super) fn get_audio_out(&self) -> Option<Arc<PersistentAudioOutput>> {
        self.audio_out
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(super) fn ensure_audio_out(&self) -> Option<Arc<PersistentAudioOutput>> {
        let mut guard = self.audio_out.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.as_ref() {
            return Some(existing.clone());
        }
        let vol = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tts
            .volume;
        match PersistentAudioOutput::open(vol) {
            Ok(out) => {
                let rate = out.host_rate();
                let arc = Arc::new(out);
                *guard = Some(arc.clone());
                drop(guard);
                tracing::info!(
                    target: "audio",
                    "Persistenter Audio-Ausgang geöffnet ({rate} Hz, Lautstärke {:.0}%)",
                    vol * 100.0
                );
                Some(arc)
            }
            Err(e) => {
                drop(guard);
                tracing::warn!(target: "audio", "Kein Audio-Ausgabegerät verfügbar: {e:#}");
                None
            }
        }
    }

    pub(super) fn build_debug_snapshot_with_clients(&self, connected_clients: usize) -> DebugSnapshot {
        let (parsed_lines, matched_events) = {
            let p = self.parser.lock().unwrap_or_else(|e| e.into_inner());
            (p.parsed_lines, p.matched_events)
        };
        let brain = self
            .brain_debug
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let tts_dbg = self
            .tts_debug
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        DebugSnapshot {
            daemon_pid: self.daemon_pid,
            started_at: self.started_at.clone(),
            socket_path: self.socket_path.display().to_string(),
            connected_clients,
            ipc_rx_count: self.hub.ipc_rx_count.load(Ordering::Relaxed),
            ipc_tx_count: self.hub.ipc_tx_count.load(Ordering::Relaxed),
            parsed_lines,
            matched_events,
            brain,
            last_tts_original: tts_dbg.last_original,
            last_tts_normalized: tts_dbg.last_normalized,
            last_tts_metrics: tts_dbg.last_metrics,
        }
    }

    pub(super) fn build_debug_snapshot(&self) -> DebugSnapshot {
        self.build_debug_snapshot_with_clients(self.hub.client_count())
    }

    pub(super) fn broadcast_debug_metrics(&self) {
        let debug = self.build_debug_snapshot();
        self.hub
            .broadcast(DaemonEvent::DebugMetricsUpdated { debug });
    }

    pub(super) fn build_full_snapshot(&self, connected_clients_override: Option<usize>) -> DaemonEvent {
        let state = self
            .parser
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .clone();
        let fleet = self
            .fleet
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot();
        let config = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .to_safe(self.socket_override.as_deref());
        let tts = self
            .tts_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let chat: Vec<ChatEntry> = self
            .chat
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect();
        let (user_pron_rules, builtin_pron_rules) = {
            let p = self.pron.lock().unwrap_or_else(|e| e.into_inner());
            (p.user_rules.clone(), p.builtin_rules.clone())
        };
        let controls = {
            let dry = config.controls.dry_run;
            self.controls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .snapshot(dry)
        };
        let uex = {
            let raw_uex_cfg = self
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .uex
                .clone();
            self.uex
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .status_snapshot(&raw_uex_cfg)
        };
        let last_uex_result = self
            .last_uex_result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let clients = connected_clients_override.unwrap_or_else(|| self.hub.client_count());
        let debug = self.build_debug_snapshot_with_clients(clients);
        let debug_logs = self.debug_logs.snapshot();
        let mic_recording = self.mic_recording.load(Ordering::SeqCst);

        DaemonEvent::FullSnapshot {
            state,
            fleet,
            config,
            tts,
            chat,
            user_pron_rules,
            builtin_pron_rules,
            controls,
            uex,
            last_uex_result,
            debug,
            debug_logs,
            mic_recording,
        }
    }

    pub(super) fn broadcast_controls(&self) {
        let dry = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .controls
            .dry_run;
        let snap = self
            .controls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot(dry);
        self.hub
            .broadcast(DaemonEvent::ControlsUpdated { controls: snap });
    }

    pub(super) fn broadcast_uex_status(&self) {
        let uex_cfg = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .uex
            .clone();
        let snap = self
            .uex
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status_snapshot(&uex_cfg);
        self.hub
            .broadcast(DaemonEvent::UexStatusUpdated { uex: snap });
    }

    pub(super) fn publish_uex_result(&self, result: UexQueryResult) {
        *self
            .last_uex_result
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(result.clone());
        self.broadcast_uex_status();
        self.hub.broadcast(DaemonEvent::UexQueryResult { result });
    }

    pub(super) fn build_tool_spec(&self, cfg: &AppConfig) -> Option<ToolSpec> {
        let mut specs = Vec::new();
        if cfg.controls.enabled {
            let catalog_prompt = self
                .controls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .build_tool_catalog_prompt(&cfg.controls);
            specs.push(ToolSpec {
                catalog_prompt,
                openai_tools: ControlManager::build_openai_tools_json(),
                gemini_tools_text: ControlManager::build_gemini_tools_json(false),
                gemini_tools_audio: ControlManager::build_gemini_tools_json(true),
            });
        }
        if cfg.uex.enabled {
            specs.push(build_uex_tool_spec(&cfg.uex));
        }
        ToolSpec::merge(specs)
    }

    pub(super) fn execute_llm_tool(
        &self,
        cfg: &AppConfig,
        state: &crate::log_parser::ShipState,
        req: &ToolCallRequest,
        source: &str,
    ) -> ToolCallOutcome {
        if is_uex_tool_name(&req.name) {
            let (outcome, maybe_qr) = {
                let mut uex = self.uex.lock().unwrap_or_else(|e| e.into_inner());
                dispatch_uex_tool(&mut uex, &cfg.uex, state, req)
            };
            if let Some(qr) = maybe_qr {
                self.publish_uex_result(qr);
            } else {
                self.broadcast_uex_status();
            }
            return outcome;
        }

        let (cmds, _) = parse_ship_commands_args(&req.args);
        if cmds.is_empty() {
            let err_res = vec![ToolExecutionResult {
                action_id: req.name.clone(),
                action_name: req.name.clone(),
                ok: false,
                outcome: "error".into(),
                message: "Keine gültigen Aktions-IDs im Tool-Aufruf übergeben.".into(),
            }];
            return ToolCallOutcome {
                tool_name: req.name.clone(),
                summary_tag: format!("{} [error]", req.name),
                ok: false,
                response_payload: json!(err_res),
                fallback_speech: "Kein gültiger Steuerbefehl erkannt.".into(),
            };
        }

        let results = self.execute_ship_commands(cfg, state, &cmds, source);
        let all_ok = results.iter().all(|r| r.ok);
        ToolCallOutcome {
            tool_name: req.name.clone(),
            summary_tag: summarize_ship_results(&results),
            ok: all_ok,
            response_payload: json!(results),
            fallback_speech: format_local_tool_confirmation(&results),
        }
    }

    pub(super) fn execute_ship_commands(
        &self,
        cfg: &AppConfig,
        state: &crate::log_parser::ShipState,
        cmds: &[ShipCommandCall],
        source: &str,
    ) -> Vec<ToolExecutionResult> {
        let mut results = Vec::with_capacity(cmds.len());
        let mut audits = Vec::with_capacity(cmds.len());
        {
            let mut ctrl = self.controls.lock().unwrap_or_else(|e| e.into_inner());
            for cmd in cmds {
                let res = ctrl.execute_action(
                    &cfg.controls,
                    state,
                    &cmd.action_id,
                    cmd.repeat,
                    source,
                );
                audits.push((res.outcome.clone(), res.keys_summary.clone(), res.message.clone(), res.audit.clone()));
                results.push(ToolExecutionResult {
                    action_id: res.action_id,
                    action_name: res.action_name,
                    ok: res.ok,
                    outcome: res.outcome,
                    message: res.message,
                });
            }
        }

        for (outcome, keys_summary, message, audit) in audits {
            self.hub
                .broadcast(DaemonEvent::ControlAuditAdded { entry: audit });
            let label = match outcome.as_str() {
                "executed" => "Steuerung",
                "dry_run" => "Dry-Run",
                "blocked" => "Gesperrt",
                _ => "Steuerung-Fehler",
            };
            let sender = if outcome == "error" {
                "error"
            } else {
                "action"
            };
            self.push_chat(
                sender,
                label,
                message,
                format!("{source} · [{keys_summary}]"),
            );
        }
        self.broadcast_controls();
        results
    }

    pub(super) fn note_dangerous_attempt_if_unlogged(
        &self,
        cfg: &AppConfig,
        pilot_text: &str,
        source: &str,
        already_executed_tools: &[String],
    ) {
        if !cfg.controls.block_dangerous || !already_executed_tools.is_empty() {
            return;
        }
        if let Some(reason) = check_dangerous_text(pilot_text) {
            let audit = {
                let mut ctrl = self.controls.lock().unwrap_or_else(|e| e.into_inner());
                ctrl.record_blocked_dangerous(pilot_text.trim(), source, reason)
            };
            self.hub.broadcast(DaemonEvent::ControlAuditAdded {
                entry: audit.clone(),
            });
            self.push_chat(
                "action",
                "Gesperrt",
                audit.detail,
                format!("{source} · Sicherheits-Sperre"),
            );
            self.broadcast_controls();
        }
    }

    /// Invoked ONLY when the LLM fails/is unreachable so pilot voice/text commands
    /// still reach the ship via local phrase matching + local Pocket TTS confirmation.
    pub(super) fn try_local_control_fallback(
        &self,
        cfg: &AppConfig,
        state: &crate::log_parser::ShipState,
        pilot_text: &str,
    ) -> bool {
        if !cfg.controls.enabled {
            return false;
        }
        let matched = {
            let ctrl = self.controls.lock().unwrap_or_else(|e| e.into_inner());
            ctrl.match_local_fallback(pilot_text, cfg.controls.block_dangerous)
        };

        match matched {
            FallbackMatch::None => false,
            FallbackMatch::DangerousBlocked { requested, reason } => {
                let audit = {
                    let mut ctrl = self.controls.lock().unwrap_or_else(|e| e.into_inner());
                    ctrl.record_blocked_dangerous(&requested, "fallback", &reason)
                };
                self.hub.broadcast(DaemonEvent::ControlAuditAdded {
                    entry: audit.clone(),
                });
                self.push_chat(
                    "action",
                    "Gesperrt",
                    audit.detail.clone(),
                    "fallback · Sicherheits-Sperre".to_string(),
                );
                let speech = format!(
                    "Sicherheits-Sperre aktiv: {reason} wurde blockiert und protokolliert."
                );
                self.push_chat(
                    "copilot",
                    &cfg.copilot.name,
                    speech.clone(),
                    "Offline-Fallback · Gesperrt".to_string(),
                );
                if cfg.tts.enabled {
                    self.enqueue_speak(speech);
                }
                self.broadcast_controls();
                true
            }
            FallbackMatch::Matched(pairs) => {
                let cmds: Vec<ShipCommandCall> = pairs
                    .into_iter()
                    .map(|(action_id, repeat)| ShipCommandCall { action_id, repeat })
                    .collect();
                let results = self.execute_ship_commands(cfg, state, &cmds, "fallback");
                let summary = format!(
                    "KI gerade nicht erreichbar — Direktsteuerung: {}",
                    format_local_tool_confirmation(&results)
                );
                self.push_chat(
                    "copilot",
                    &cfg.copilot.name,
                    summary.clone(),
                    "Offline-Fallback · Direktsteuerung".to_string(),
                );
                if cfg.tts.enabled {
                    self.enqueue_speak(summary);
                }
                true
            }
        }
    }

    pub(super) fn push_chat_at(
        &self,
        timestamp: String,
        sender: &str,
        label: &str,
        text: String,
        meta: String,
    ) {
        let entry = ChatEntry {
            timestamp,
            sender: sender.to_string(),
            label: label.to_string(),
            text,
            meta,
        };
        {
            let mut guard = self.chat.lock().unwrap_or_else(|e| e.into_inner());
            while guard.len() >= MAX_CHAT_ENTRIES {
                guard.pop_front();
            }
            guard.push_back(entry.clone());
        }
        self.hub.broadcast(DaemonEvent::ChatEntryAdded { entry });
    }

    pub(super) fn push_chat(&self, sender: &str, label: &str, text: String, meta: String) {
        let ts = Local::now().format("%H:%M:%S").to_string();
        self.push_chat_at(ts, sender, label, text, meta);
    }

    pub(super) fn stop_tts_playback(&self) {
        self.tts_generation.fetch_add(1, Ordering::SeqCst);
        self.stop_audio.store(true, Ordering::SeqCst);
        if let Some(out) = self.get_audio_out() {
            out.clear();
        }
    }

    pub(super) fn enqueue_speak(&self, original_text: String) {
        let trimmed = original_text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let (normalized_text, cloud_text) = {
            let pron = self.pron.lock().unwrap_or_else(|e| e.into_inner());
            (
                pron.normalize_for_tts(&trimmed),
                pron.normalize_for_cloud_tts(&trimmed),
            )
        };
        if normalized_text.trim().is_empty() && cloud_text.trim().is_empty() {
            return;
        }
        let tts_cfg = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tts
            .clone();
        let use_google_cloud = tts_cfg.should_use_google_cloud();
        let generation = self.tts_generation.load(Ordering::SeqCst);
        let _ = self.tts_tx.send(TtsJob::Speak {
            generation,
            original_text: trimmed,
            normalized_text,
            cloud_text,
            use_google_cloud,
            google_api_key: tts_cfg.google_api_key,
            google_voice: tts_cfg.google_voice,
            google_speaking_rate: tts_cfg.google_speaking_rate,
            google_monthly_char_cap: tts_cfg.google_monthly_char_cap,
            voice: tts_cfg.voice,
            language: tts_cfg.language,
            quantize: tts_cfg.quantize,
            threads: tts_cfg.threads,
            volume: tts_cfg.volume,
        });
    }

    pub(super) fn update_tts_status<F>(&self, mutate: F)
    where
        F: FnOnce(&mut TtsStatus),
    {
        let snap = {
            let mut guard = self.tts_status.lock().unwrap_or_else(|e| e.into_inner());
            mutate(&mut guard);
            guard.clone()
        };
        self.hub
            .broadcast(DaemonEvent::TtsStatusChanged { tts: snap });
    }

    pub(super) fn sync_fleet_summary_into_parser(
        &self,
    ) -> (crate::fleet::FleetSnapshot, crate::log_parser::ShipState) {
        let (fleet_snap, prompt_line, ent) = {
            let fleet = self.fleet.lock().unwrap_or_else(|e| e.into_inner());
            (
                fleet.snapshot(),
                fleet.to_prompt_line(),
                fleet.data.asop_entitlements,
            )
        };
        let state = {
            let mut parser = self.parser.lock().unwrap_or_else(|e| e.into_inner());
            parser.state.fleet_summary = prompt_line;
            if let Some(cnt) = ent {
                parser.state.asop_entitlements = Some(cnt);
            }
            parser.state.clone()
        };
        (fleet_snap, state)
    }
}
