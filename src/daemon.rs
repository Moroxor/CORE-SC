//! Headless Cora-SC daemon: owns Game.log watching, Fleet tracking, Pronunciation dictionary,
//! Gemini brain, Push-to-Talk microphone capture, persistent cpal audio output, embedded Kyutai
//! Pocket TTS streaming, tracing log capture, and multi-client local NDJSON IPC.

use crate::audio::{MicRecorder, PersistentAudioOutput};
use crate::brain::{
    BrainDebugSnapshot, CoraBrain, ShipCommandCall, ToolExecutionResult, ToolSpec,
    format_local_tool_confirmation,
};
use crate::config::AppConfig;
use crate::controls::{ControlManager, FallbackMatch, check_dangerous_text};
use crate::fleet::FleetTracker;
use crate::ipc::{
    ChatEntry, ClientCommand, ConfigPatch, DaemonEvent, DebugLogEntry, DebugSnapshot, IpcListener,
    IpcStream, TtsStatus,
};
use crate::log_parser::{GameEvent, GameLogParser, GameLogWatcher};
use crate::pronunciation::PronunciationDict;
use crate::tts::google_cloud::{GoogleCloudTtsClient, MonthlyUsageTracker, short_voice_label};
use crate::tts::{PocketEngine, TtsSynthMetrics};
use anyhow::{Context, Result};
use chrono::{Local, Utc};
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

const MAX_CHAT_ENTRIES: usize = 150;
const MAX_DEBUG_LOGS: usize = 500;

thread_local! {
    static IN_TRACE_LAYER: Cell<bool> = const { Cell::new(false) };
}

struct TraceReentrancyGuard;

impl Drop for TraceReentrancyGuard {
    fn drop(&mut self) {
        IN_TRACE_LAYER.with(|flag| flag.set(false));
    }
}

struct ClientHub {
    next_id: AtomicU64,
    clients: Mutex<Vec<(u64, mpsc::Sender<DaemonEvent>)>>,
    ipc_rx_count: AtomicU64,
    ipc_tx_count: AtomicU64,
}

impl ClientHub {
    fn new() -> Self {
        Self {
            next_id: AtomicU64::new(0),
            clients: Mutex::new(Vec::new()),
            ipc_rx_count: AtomicU64::new(0),
            ipc_tx_count: AtomicU64::new(0),
        }
    }

    fn next_client_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn add_client(&self, id: u64, tx: mpsc::Sender<DaemonEvent>) {
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        guard.push((id, tx));
    }

    fn remove_client(&self, id: u64) -> bool {
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        let before = guard.len();
        guard.retain(|(cid, _)| *cid != id);
        guard.len() < before
    }

    fn client_count(&self) -> usize {
        self.clients.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Sends an event to a single client channel. NEVER emits `tracing::*`.
    fn send_to(&self, tx: &mpsc::Sender<DaemonEvent>, event: DaemonEvent) -> bool {
        if tx.send(event).is_ok() {
            self.ipc_tx_count.fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// Broadcasts an event to all connected clients, silently pruning dead channels.
    /// Strictly NEVER calls `tracing::*` to guarantee zero tracing-layer recursion.
    fn broadcast(&self, event: DaemonEvent) {
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        let mut sent = 0u64;
        guard.retain(|(_, tx)| {
            if tx.send(event.clone()).is_ok() {
                sent += 1;
                true
            } else {
                false
            }
        });
        if sent > 0 {
            self.ipc_tx_count.fetch_add(sent, Ordering::Relaxed);
        }
    }
}

struct DebugLogStore {
    entries: Mutex<VecDeque<DebugLogEntry>>,
    hub: Arc<ClientHub>,
}

impl DebugLogStore {
    fn new(hub: Arc<ClientHub>) -> Self {
        Self {
            entries: Mutex::new(VecDeque::with_capacity(MAX_DEBUG_LOGS)),
            hub,
        }
    }

    fn push(&self, entry: DebugLogEntry) {
        {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            while guard.len() >= MAX_DEBUG_LOGS {
                guard.pop_front();
            }
            guard.push_back(entry.clone());
        }
        self.hub.broadcast(DaemonEvent::DebugLogAdded { entry });
    }

    fn snapshot(&self) -> Vec<DebugLogEntry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.hub.broadcast(DaemonEvent::DebugLogsCleared);
    }
}

struct FieldVisitor {
    message: String,
    fields: Vec<String>,
}

impl FieldVisitor {
    fn new() -> Self {
        Self {
            message: String::new(),
            fields: Vec::new(),
        }
    }

    fn finish(self) -> String {
        if self.message.is_empty() {
            self.fields.join(", ")
        } else if self.fields.is_empty() {
            self.message
        } else {
            format!("{} ({})", self.message, self.fields.join(", "))
        }
    }
}

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.fields.push(format!("{}={value:?}", field.name()));
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.fields.push(format!("{}={value}", field.name()));
        }
    }
}

struct DaemonTracingLayer {
    store: Arc<DebugLogStore>,
}

impl<S: tracing::Subscriber> Layer<S> for DaemonTracingLayer {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let level = *event.metadata().level();
        if !matches!(
            level,
            Level::ERROR | Level::WARN | Level::INFO | Level::DEBUG
        ) {
            return;
        }

        let already_inside = IN_TRACE_LAYER.with(|flag| {
            if flag.get() {
                true
            } else {
                flag.set(true);
                false
            }
        });
        if already_inside {
            return;
        }
        let _guard = TraceReentrancyGuard;

        let mut visitor = FieldVisitor::new();
        event.record(&mut visitor);
        let entry = DebugLogEntry {
            ts: Local::now().format("%H:%M:%S%.3f").to_string(),
            level: level.as_str().to_string(),
            target: event.metadata().target().to_string(),
            message: visitor.finish(),
        };
        self.store.push(entry);
    }
}

#[derive(Debug, Clone, Default)]
struct TtsDebugState {
    last_original: String,
    last_normalized: String,
    last_metrics: Option<TtsSynthMetrics>,
}

enum TtsJob {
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

struct DaemonCtx {
    base_dir: PathBuf,
    socket_override: Option<PathBuf>,
    socket_path: PathBuf,
    started_at: String,
    daemon_pid: u32,

    config: Mutex<AppConfig>,
    parser: Arc<Mutex<GameLogParser>>,
    watcher: Mutex<Option<GameLogWatcher>>,
    fleet: Mutex<FleetTracker>,
    brain: Mutex<CoraBrain>,
    brain_debug: Mutex<BrainDebugSnapshot>,
    pron: Mutex<PronunciationDict>,
    controls: Mutex<ControlManager>,

    chat: Mutex<VecDeque<ChatEntry>>,
    audio_out: Mutex<Option<Arc<PersistentAudioOutput>>>,
    tts_status: Mutex<TtsStatus>,
    tts_debug: Mutex<TtsDebugState>,
    tts_tx: mpsc::Sender<TtsJob>,
    stop_audio: Arc<AtomicBool>,
    tts_generation: AtomicU64,

    mic: Mutex<Option<MicRecorder>>,
    mic_recording: AtomicBool,

    hub: Arc<ClientHub>,
    debug_logs: Arc<DebugLogStore>,
    shutdown: Arc<AtomicBool>,
}

impl DaemonCtx {
    fn get_audio_out(&self) -> Option<Arc<PersistentAudioOutput>> {
        self.audio_out
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn ensure_audio_out(&self) -> Option<Arc<PersistentAudioOutput>> {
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

    fn build_debug_snapshot_with_clients(&self, connected_clients: usize) -> DebugSnapshot {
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

    fn build_debug_snapshot(&self) -> DebugSnapshot {
        self.build_debug_snapshot_with_clients(self.hub.client_count())
    }

    fn broadcast_debug_metrics(&self) {
        let debug = self.build_debug_snapshot();
        self.hub
            .broadcast(DaemonEvent::DebugMetricsUpdated { debug });
    }

    fn build_full_snapshot(&self, connected_clients_override: Option<usize>) -> DaemonEvent {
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
            debug,
            debug_logs,
            mic_recording,
        }
    }

    fn broadcast_controls(&self) {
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

    fn build_tool_spec(&self, cfg: &AppConfig) -> Option<ToolSpec> {
        if !cfg.controls.enabled {
            return None;
        }
        let catalog_prompt = self
            .controls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .build_tool_catalog_prompt(&cfg.controls);
        Some(ToolSpec {
            catalog_prompt,
            openai_tools: ControlManager::build_openai_tools_json(),
            gemini_tools_text: ControlManager::build_gemini_tools_json(false),
            gemini_tools_audio: ControlManager::build_gemini_tools_json(true),
        })
    }

    fn execute_ship_commands(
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

    fn note_dangerous_attempt_if_unlogged(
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
    fn try_local_control_fallback(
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

    fn push_chat_at(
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

    fn push_chat(&self, sender: &str, label: &str, text: String, meta: String) {
        let ts = Local::now().format("%H:%M:%S").to_string();
        self.push_chat_at(ts, sender, label, text, meta);
    }

    fn stop_tts_playback(&self) {
        self.tts_generation.fetch_add(1, Ordering::SeqCst);
        self.stop_audio.store(true, Ordering::SeqCst);
        if let Some(out) = self.get_audio_out() {
            out.clear();
        }
    }

    fn enqueue_speak(&self, original_text: String) {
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

    fn update_tts_status<F>(&self, mutate: F)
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

    fn sync_fleet_summary_into_parser(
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

/// Main headless daemon loop.
/// Binds the local IPC endpoint FIRST (strictly before TTS preload, audio init, fleet log scan,
/// and Game.log hydration) so GUI / `ctl` clients can connect in <50 ms.
pub fn run_daemon(base_dir: PathBuf, socket_override: Option<PathBuf>) -> Result<()> {
    let started_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let daemon_pid = std::process::id();

    let hub = Arc::new(ClientHub::new());
    let debug_logs = Arc::new(DebugLogStore::new(hub.clone()));

    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(
            "info,cora_sc=debug,daemon=debug,ipc=debug,tts=debug,audio=debug,brain=debug,fleet=debug,log_parser=debug,pronunciation=debug,controls=debug",
        )
    });
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(true);
    let capture_layer = DaemonTracingLayer {
        store: debug_logs.clone(),
    };
    let _ = tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt_layer)
        .with(capture_layer)
        .try_init();

    // 1. Load config & IMMEDIATELY bind IPC socket before any heavy initialization!
    let cfg = AppConfig::load_from_dir(&base_dir).with_context(|| {
        format!(
            "Konfiguration in {} konnte nicht geladen werden",
            base_dir.display()
        )
    })?;
    let socket_path = cfg.resolved_socket_path(socket_override.as_deref());
    let listener = IpcListener::bind(&socket_path)?;

    tracing::info!(
        target: "daemon",
        "Cora-SC Daemon gestartet (PID {daemon_pid}) auf {} (Basis: {})",
        socket_path.display(),
        base_dir.display()
    );

    // 2. Fast in-memory state setup (no heavy I/O or model loading on the main thread).
    let log_path = cfg.resolved_game_log();
    let fleet = FleetTracker::new(base_dir.join("fleet.json"));
    let pron = PronunciationDict::new(base_dir.join("pronunciation.toml"));
    let controls = ControlManager::new(base_dir.join("controls.toml"), &cfg.controls.backend);
    let mut initial_parser = GameLogParser::new();
    initial_parser.state.fleet_summary = fleet.to_prompt_line();
    initial_parser.state.asop_entitlements = fleet.data.asop_entitlements;
    let parser = Arc::new(Mutex::new(initial_parser));

    let initial_google_chars =
        MonthlyUsageTracker::new(base_dir.join("tts_usage.json")).chars_used();
    let use_google_start = cfg.tts.should_use_google_cloud();
    let initial_tts_status = TtsStatus {
        enabled: cfg.tts.enabled,
        active_backend: if use_google_start {
            "google_cloud".into()
        } else {
            "pocket".into()
        },
        state: if !cfg.tts.enabled {
            "idle".into()
        } else if use_google_start {
            "ready".into()
        } else {
            "loading".into()
        },
        detail: if !cfg.tts.enabled {
            "Deaktiviert".into()
        } else if use_google_start {
            format!(
                "Bereit (Google Cloud · {})",
                short_voice_label(&cfg.tts.google_voice)
            )
        } else {
            format!("Lade Pocket TTS ({})…", cfg.tts.language)
        },
        language: cfg.tts.language.clone(),
        voice: cfg.tts.voice.clone(),
        google_voice: cfg.tts.google_voice.clone(),
        google_chars_used: initial_google_chars,
        google_char_cap: cfg.tts.google_monthly_char_cap,
        quantize: cfg.tts.quantize,
        threads: cfg.tts.threads,
        volume: cfg.tts.volume,
    };

    let (tts_tx, tts_rx) = mpsc::channel::<TtsJob>();

    let ctx = Arc::new(DaemonCtx {
        base_dir,
        socket_override,
        socket_path: socket_path.clone(),
        started_at,
        daemon_pid,
        config: Mutex::new(cfg.clone()),
        parser,
        watcher: Mutex::new(None),
        fleet: Mutex::new(fleet),
        brain: Mutex::new(CoraBrain::new()),
        brain_debug: Mutex::new(BrainDebugSnapshot::default()),
        pron: Mutex::new(pron),
        controls: Mutex::new(controls),
        chat: Mutex::new(VecDeque::with_capacity(MAX_CHAT_ENTRIES)),
        audio_out: Mutex::new(None),
        tts_status: Mutex::new(initial_tts_status),
        tts_debug: Mutex::new(TtsDebugState::default()),
        tts_tx,
        stop_audio: Arc::new(AtomicBool::new(false)),
        tts_generation: AtomicU64::new(0),
        mic: Mutex::new(None),
        mic_recording: AtomicBool::new(false),
        hub,
        debug_logs,
        shutdown: Arc::new(AtomicBool::new(false)),
    });

    ctx.push_chat(
        "system",
        "Daemon",
        format!(
            "Cora-SC Daemon bereit (PID {daemon_pid}). Überwache {}",
            log_path.display()
        ),
        String::new(),
    );

    // 3. Spawn background workers strictly AFTER the Unix socket is bound and ready.
    let tts_handle = spawn_tts_worker(ctx.clone(), tts_rx);
    if cfg.tts.enabled && !use_google_start {
        let _ = ctx.tts_tx.send(TtsJob::Preload {
            language: cfg.tts.language.clone(),
            voice: cfg.tts.voice.clone(),
            quantize: cfg.tts.quantize,
            threads: cfg.tts.threads,
        });
    }

    let ctx_init = ctx.clone();
    let init_log_path = log_path.clone();
    let init_handle = thread::Builder::new()
        .name("cora-startup".into())
        .spawn(move || {
            // Open persistent audio output once for the entire daemon lifetime.
            let _ = ctx_init.ensure_audio_out();
            if ctx_init.shutdown.load(Ordering::Relaxed) {
                return;
            }

            // Scan Game.log + logbackups for fleet discovery.
            let fleet_count = {
                let mut f = ctx_init.fleet.lock().unwrap_or_else(|e| e.into_inner());
                f.scan_logs(&init_log_path)
            };
            tracing::info!(
                target: "fleet",
                "Flotten-Scan beim Start abgeschlossen: {fleet_count} Schiffe bekannt"
            );
            if ctx_init.shutdown.load(Ordering::Relaxed) {
                return;
            }

            // Hydrate current Game.log without firing live proactive alerts, then start live watcher.
            let watcher = GameLogWatcher::new(init_log_path.clone(), ctx_init.parser.clone());
            let (initial_inode, initial_offset) = watcher.hydrate();
            {
                let ents_from_log = ctx_init
                    .parser
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .state
                    .asop_entitlements;
                if let Some(cnt) = ents_from_log {
                    ctx_init
                        .fleet
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .record_entitlements(cnt);
                }
            }
            let (fleet_snap, state) = ctx_init.sync_fleet_summary_into_parser();
            {
                let p = ctx_init.parser.lock().unwrap_or_else(|e| e.into_inner());
                tracing::info!(
                    target: "log_parser",
                    "Game.log hydriert ({} Zeilen, {} Events, Pilot={}, Schiff={}, Ort={})",
                    p.parsed_lines,
                    p.matched_events,
                    p.state.player,
                    p.state.current_ship,
                    p.state.location
                );
            }
            ctx_init
                .hub
                .broadcast(DaemonEvent::FleetUpdated { fleet: fleet_snap });
            ctx_init.hub.broadcast(DaemonEvent::StateUpdated { state });
            ctx_init.broadcast_debug_metrics();

            if !ctx_init.shutdown.load(Ordering::Relaxed) {
                start_log_watcher(&ctx_init, watcher, initial_inode, initial_offset);
            }
        })
        .context("Konnte Startup-Thread nicht starten")?;

    // 4. Non-blocking IPC accept loop (~25ms cadence so `ctl shutdown` exits cleanly and removes socket).
    while !ctx.shutdown.load(Ordering::Relaxed) {
        match listener.try_accept() {
            Ok(Some(stream)) => {
                spawn_client_session(ctx.clone(), stream);
            }
            Ok(None) => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                tracing::warn!(target: "ipc", "IPC-Accept-Fehler: {e:#}");
                thread::sleep(Duration::from_millis(50));
            }
        }
    }

    // 5. Graceful teardown: stop watcher, mic, TTS worker, persistent audio output, and drop IpcListener.
    tracing::info!(target: "daemon", "Daemon-Hauptschleife beendet – räume Ressourcen auf…");
    let _ = init_handle.join();
    if let Some(mut watcher) = ctx.watcher.lock().unwrap_or_else(|e| e.into_inner()).take() {
        watcher.stop();
    }
    if let Some(rec) = ctx.mic.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = rec.stop();
    }
    ctx.stop_tts_playback();
    let _ = ctx.tts_tx.send(TtsJob::Shutdown);
    thread::sleep(Duration::from_millis(50));
    let _ = tts_handle.join();
    // Explicitly destroy any persistent uinput device & close audio stream before process exit.
    ctx.controls
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .close_backend();
    let _ = ctx
        .audio_out
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    drop(listener);
    Ok(())
}

fn start_log_watcher(
    ctx: &Arc<DaemonCtx>,
    mut watcher: GameLogWatcher,
    initial_inode: Option<u64>,
    initial_offset: u64,
) {
    let ctx_ev = ctx.clone();
    watcher.start(initial_inode, initial_offset, move |ev, _snapshot| {
        process_game_event(&ctx_ev, ev, true);
    });
    let mut guard = ctx.watcher.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut old) = guard.take() {
        old.stop();
    }
    *guard = Some(watcher);
}

fn restart_log_watcher_for_path(ctx: &Arc<DaemonCtx>, new_log_path: PathBuf) {
    tracing::info!(
        target: "log_parser",
        "Wechsle Game.log-Überwachung auf {}",
        new_log_path.display()
    );
    {
        let mut guard = ctx.watcher.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut old) = guard.take() {
            old.stop();
        }
    }
    let watcher = GameLogWatcher::new(new_log_path.clone(), ctx.parser.clone());
    let (inode, offset) = watcher.hydrate();
    {
        let mut fleet = ctx.fleet.lock().unwrap_or_else(|e| e.into_inner());
        fleet.scan_logs(&new_log_path);
    }
    let (fleet_snap, state) = ctx.sync_fleet_summary_into_parser();
    ctx.hub
        .broadcast(DaemonEvent::FleetUpdated { fleet: fleet_snap });
    ctx.hub.broadcast(DaemonEvent::StateUpdated { state });
    ctx.broadcast_debug_metrics();
    start_log_watcher(ctx, watcher, inode, offset);
}

fn spawn_client_session(ctx: Arc<DaemonCtx>, stream: IpcStream) {
    let client_id = ctx.hub.next_client_id();
    let write_stream = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[cora-ipc] Client-Stream konnte nicht geklont werden: {e:#}");
            return;
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));

    let (ev_tx, ev_rx) = mpsc::channel::<DaemonEvent>();

    // Guarantee FullSnapshot is always the very first line delivered to the client
    // (queued before registering in hub.clients so no concurrent broadcast can arrive ahead of it).
    let expected_clients = ctx.hub.client_count() + 1;
    let initial_snapshot = ctx.build_full_snapshot(Some(expected_clients));
    ctx.hub.send_to(&ev_tx, initial_snapshot);
    ctx.hub.add_client(client_id, ev_tx.clone());

    tracing::info!(
        target: "ipc",
        "IPC-Client #{client_id} verbunden (aktiv: {})",
        ctx.hub.client_count()
    );
    ctx.broadcast_debug_metrics();

    // Dedicated writer thread: strictly NEVER calls `tracing::*` on write errors or broken pipes.
    let ctx_w = ctx.clone();
    thread::spawn(move || {
        let mut ws = write_stream;
        while let Ok(ev) = ev_rx.recv() {
            let is_shutdown = matches!(ev, DaemonEvent::DaemonShuttingDown);
            if ws.write_json_line(&ev).is_err() {
                break;
            }
            if is_shutdown {
                break;
            }
        }
        if ctx_w.hub.remove_client(client_id) {
            ctx_w.broadcast_debug_metrics();
        }
    });

    // Dedicated reader thread
    let ctx_r = ctx;
    thread::spawn(move || {
        let mut reader = stream.into_line_reader();
        let mut line = String::new();
        while !ctx_r.shutdown.load(Ordering::Relaxed) {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    ctx_r.hub.ipc_rx_count.fetch_add(1, Ordering::Relaxed);
                    match serde_json::from_str::<ClientCommand>(trimmed) {
                        Ok(cmd) => handle_client_command(&ctx_r, client_id, &ev_tx, cmd),
                        Err(e) => {
                            tracing::warn!(
                                target: "ipc",
                                "Ungültiges Kommando von Client #{client_id}: {e}"
                            );
                            ctx_r.hub.send_to(
                                &ev_tx,
                                DaemonEvent::CommandAck {
                                    ok: false,
                                    message: format!("Ungültiges Kommando: {e}"),
                                },
                            );
                        }
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    continue;
                }
                Err(_) => break,
            }
        }
        if ctx_r.hub.remove_client(client_id) {
            tracing::info!(
                target: "ipc",
                "IPC-Client #{client_id} getrennt (aktiv: {})",
                ctx_r.hub.client_count()
            );
            ctx_r.broadcast_debug_metrics();
        }
    });
}

fn send_ack(
    ctx: &DaemonCtx,
    client_tx: &mpsc::Sender<DaemonEvent>,
    ok: bool,
    message: impl Into<String>,
) {
    ctx.hub.send_to(
        client_tx,
        DaemonEvent::CommandAck {
            ok,
            message: message.into(),
        },
    );
}

fn handle_client_command(
    ctx: &Arc<DaemonCtx>,
    client_id: u64,
    client_tx: &mpsc::Sender<DaemonEvent>,
    cmd: ClientCommand,
) {
    tracing::debug!(target: "ipc", "Client #{client_id} -> {cmd:?}");
    match cmd {
        ClientCommand::RequestSnapshot => {
            let snap = ctx.build_full_snapshot(None);
            ctx.hub.send_to(client_tx, snap);
        }
        ClientCommand::SendText { text } => {
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                send_ack(ctx, client_tx, false, "Leere Nachricht.");
                return;
            }
            let pilot_label = {
                let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
                if cfg.pilot.name.trim().is_empty() {
                    "Pilot".to_string()
                } else {
                    cfg.pilot.name.trim().to_string()
                }
            };
            ctx.push_chat("pilot", &pilot_label, trimmed.clone(), "Text".to_string());
            let ctx_bg = ctx.clone();
            thread::spawn(move || handle_text_prompt(ctx_bg, trimmed));
            send_ack(ctx, client_tx, true, "Nachricht an Co-Pilot gesendet.");
        }
        ClientCommand::PttStart => {
            let (ok, msg) = start_ptt(ctx);
            send_ack(ctx, client_tx, ok, msg);
        }
        ClientCommand::PttStop => {
            let (ok, msg) = stop_ptt(ctx);
            send_ack(ctx, client_tx, ok, msg);
        }
        ClientCommand::PttToggle => {
            let (ok, msg) = if ctx.mic_recording.load(Ordering::SeqCst) {
                stop_ptt(ctx)
            } else {
                start_ptt(ctx)
            };
            send_ack(ctx, client_tx, ok, msg);
        }
        ClientCommand::SpeakTest { text } => {
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                send_ack(ctx, client_tx, false, "Kein Text angegeben.");
                return;
            }
            ctx.enqueue_speak(trimmed);
            send_ack(ctx, client_tx, true, "Sprachausgabe eingereiht.");
        }
        ClientCommand::StopAudio => {
            ctx.stop_tts_playback();
            tracing::info!(target: "tts", "Audio-Wiedergabe gestoppt");
            send_ack(ctx, client_tx, true, "Audio gestoppt.");
        }
        ClientCommand::ClearHistory => {
            ctx.chat.lock().unwrap_or_else(|e| e.into_inner()).clear();
            ctx.hub.broadcast(DaemonEvent::ChatCleared);
            clear_brain_history(ctx);
            tracing::info!(target: "brain", "Chat- & KI-Verlauf geleert");
            send_ack(ctx, client_tx, true, "Verlauf geleert.");
        }
        ClientCommand::ResetSalvage => {
            let state = {
                let mut parser = ctx.parser.lock().unwrap_or_else(|e| e.into_inner());
                parser.reset_salvage();
                parser.state.clone()
            };
            ctx.hub.broadcast(DaemonEvent::StateUpdated { state });
            ctx.push_chat(
                "system",
                "Telemetrie",
                "Salvage-AntiCheat-Zähler manuell zurückgesetzt.".to_string(),
                String::new(),
            );
            ctx.broadcast_debug_metrics();
            send_ack(ctx, client_tx, true, "Salvage-Zähler zurückgesetzt.");
        }
        ClientCommand::SetProactive { enabled } => {
            let res = update_and_save_config(ctx, |cfg| {
                cfg.copilot.proactive_enabled = enabled;
            });
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            "Proaktive Kommentare aktiviert."
                        } else {
                            "Proaktive Kommentare pausiert."
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetSalvageAlerts { enabled } => {
            let res = update_and_save_config(ctx, |cfg| {
                cfg.copilot.salvage_alerts_enabled = enabled;
            });
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            "Salvage-Desync-Ansagen aktiviert."
                        } else {
                            "Salvage-Desync-Ansagen stummgeschaltet."
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetResponseLength { length } => {
            let clean = crate::config::normalize_response_length(&length);
            let res = update_and_save_config(ctx, |cfg| {
                cfg.copilot.response_length = clean.clone();
            });
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    let label = match clean.as_str() {
                        "short" => "Kurz (1–2 Sätze)",
                        "detailed" => "Ausführlich (4–8 Sätze)",
                        _ => "Normal (2–5 Sätze)",
                    };
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        format!("Antwortlänge auf '{label}' gesetzt."),
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetTtsEnabled { enabled } => {
            let tts_snapshot_cfg;
            let res = {
                let mut cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
                cfg.tts.enabled = enabled;
                tts_snapshot_cfg = cfg.tts.clone();
                cfg.save_to_dir(&ctx.base_dir)
                    .map(|_| cfg.to_safe(ctx.socket_override.as_deref()))
            };
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    if enabled {
                        if tts_snapshot_cfg.should_use_google_cloud() {
                            ctx.update_tts_status(|st| {
                                st.enabled = true;
                                st.active_backend = "google_cloud".into();
                                st.state = "ready".into();
                                st.google_voice = tts_snapshot_cfg.google_voice.clone();
                                st.google_char_cap = tts_snapshot_cfg.google_monthly_char_cap;
                                st.detail = format!(
                                    "Bereit (Google Cloud · {})",
                                    short_voice_label(&tts_snapshot_cfg.google_voice)
                                );
                            });
                        } else {
                            ctx.update_tts_status(|st| {
                                st.enabled = true;
                                st.active_backend = "pocket".into();
                                if st.state == "idle" {
                                    st.state = "loading".into();
                                    st.detail =
                                        format!("Lade Pocket TTS ({})…", tts_snapshot_cfg.language);
                                }
                            });
                            let _ = ctx.tts_tx.send(TtsJob::Preload {
                                language: tts_snapshot_cfg.language,
                                voice: tts_snapshot_cfg.voice,
                                quantize: tts_snapshot_cfg.quantize,
                                threads: tts_snapshot_cfg.threads,
                            });
                        }
                    } else {
                        ctx.stop_tts_playback();
                        ctx.update_tts_status(|st| {
                            st.enabled = false;
                            st.state = "idle".into();
                            st.detail = "Deaktiviert".into();
                        });
                    }
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            "TTS aktiviert."
                        } else {
                            "TTS deaktiviert."
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetTtsVoice { voice } => {
            let clean = voice.trim().to_string();
            if clean.is_empty() {
                send_ack(ctx, client_tx, false, "Stimme darf nicht leer sein.");
                return;
            }
            let tts_enabled;
            let res = {
                let mut cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
                cfg.tts.voice = clean.clone();
                tts_enabled = cfg.tts.enabled;
                cfg.save_to_dir(&ctx.base_dir)
                    .map(|_| cfg.to_safe(ctx.socket_override.as_deref()))
            };
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.update_tts_status(|st| {
                        st.voice = clean.clone();
                    });
                    if tts_enabled {
                        let _ = ctx.tts_tx.send(TtsJob::PreloadVoice {
                            voice: clean.clone(),
                        });
                    }
                    send_ack(ctx, client_tx, true, format!("Stimme auf '{clean}' gesetzt."));
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetTtsModel { language } => {
            let clean = language.trim().to_string();
            if clean.is_empty() {
                send_ack(ctx, client_tx, false, "Modell darf nicht leer sein.");
                return;
            }
            let tts_cfg;
            let res = {
                let mut cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
                cfg.tts.language = clean.clone();
                tts_cfg = cfg.tts.clone();
                cfg.save_to_dir(&ctx.base_dir)
                    .map(|_| cfg.to_safe(ctx.socket_override.as_deref()))
            };
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.update_tts_status(|st| {
                        st.language = clean.clone();
                    });
                    if tts_cfg.enabled {
                        let _ = ctx.tts_tx.send(TtsJob::Reload {
                            language: tts_cfg.language,
                            voice: tts_cfg.voice,
                            quantize: tts_cfg.quantize,
                            threads: tts_cfg.threads,
                        });
                    }
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        format!("TTS-Modell auf '{clean}' umgestellt."),
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetTtsQuantize { enabled } => {
            let tts_cfg;
            let res = {
                let mut cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
                cfg.tts.quantize = enabled;
                tts_cfg = cfg.tts.clone();
                cfg.save_to_dir(&ctx.base_dir)
                    .map(|_| cfg.to_safe(ctx.socket_override.as_deref()))
            };
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.update_tts_status(|st| {
                        st.quantize = enabled;
                    });
                    if tts_cfg.enabled {
                        let _ = ctx.tts_tx.send(TtsJob::Reload {
                            language: tts_cfg.language,
                            voice: tts_cfg.voice,
                            quantize: tts_cfg.quantize,
                            threads: tts_cfg.threads,
                        });
                    }
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            "TTS INT8-Quantisierung aktiviert."
                        } else {
                            "TTS FP32-Modus aktiviert."
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetTtsVolume { volume } => {
            let clamped = volume.clamp(0.0, 2.0);
            if let Some(out) = ctx.get_audio_out() {
                out.set_volume(clamped);
            }
            let res = update_and_save_config(ctx, |cfg| {
                cfg.tts.volume = clamped;
            });
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.update_tts_status(|st| {
                        st.volume = clamped;
                    });
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        format!("Lautstärke auf {:.0}% gesetzt.", clamped * 100.0),
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::FleetScan => {
            let log_path = ctx
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .resolved_game_log();
            let count = {
                let mut fleet = ctx.fleet.lock().unwrap_or_else(|e| e.into_inner());
                fleet.scan_logs(&log_path)
            };
            let (fleet_snap, state) = ctx.sync_fleet_summary_into_parser();
            ctx.hub
                .broadcast(DaemonEvent::FleetUpdated { fleet: fleet_snap });
            ctx.hub.broadcast(DaemonEvent::StateUpdated { state });
            tracing::info!(target: "fleet", "Flotten-Scan abgeschlossen: {count} Schiffe");
            send_ack(
                ctx,
                client_tx,
                true,
                format!("Flotten-Scan abgeschlossen: {count} Schiffe bekannt."),
            );
        }
        ClientCommand::FleetAdd { ship } => {
            let clean = ship.trim().to_string();
            if clean.is_empty() {
                send_ack(ctx, client_tx, false, "Schiffsname darf nicht leer sein.");
                return;
            }
            {
                let mut fleet = ctx.fleet.lock().unwrap_or_else(|e| e.into_inner());
                fleet.add_manual_ship(&clean);
            }
            let (fleet_snap, state) = ctx.sync_fleet_summary_into_parser();
            ctx.hub
                .broadcast(DaemonEvent::FleetUpdated { fleet: fleet_snap });
            ctx.hub.broadcast(DaemonEvent::StateUpdated { state });
            tracing::info!(target: "fleet", "Schiff manuell hinzugefügt: {clean}");
            send_ack(
                ctx,
                client_tx,
                true,
                format!("Schiff '{clean}' hinzugefügt."),
            );
        }
        ClientCommand::FleetIgnore { ship } => {
            let clean = ship.trim().to_string();
            if clean.is_empty() {
                send_ack(ctx, client_tx, false, "Schiffsname darf nicht leer sein.");
                return;
            }
            {
                let mut fleet = ctx.fleet.lock().unwrap_or_else(|e| e.into_inner());
                fleet.ignore_ship(&clean);
            }
            let (fleet_snap, state) = ctx.sync_fleet_summary_into_parser();
            ctx.hub
                .broadcast(DaemonEvent::FleetUpdated { fleet: fleet_snap });
            ctx.hub.broadcast(DaemonEvent::StateUpdated { state });
            tracing::info!(target: "fleet", "Schiff ignoriert: {clean}");
            send_ack(
                ctx,
                client_tx,
                true,
                format!("Schiff '{clean}' ausgeblendet."),
            );
        }
        ClientCommand::PronTest { text, speak } => {
            let normalized = {
                let pron = ctx.pron.lock().unwrap_or_else(|e| e.into_inner());
                pron.normalize_for_tts(&text)
            };
            {
                let mut dbg = ctx.tts_debug.lock().unwrap_or_else(|e| e.into_inner());
                dbg.last_original = text.clone();
                dbg.last_normalized = normalized.clone();
            }
            ctx.hub.broadcast(DaemonEvent::PronTestResult {
                original: text.clone(),
                normalized: normalized.clone(),
            });
            ctx.broadcast_debug_metrics();
            if speak && !normalized.trim().is_empty() {
                let cloud_text = {
                    let pron = ctx.pron.lock().unwrap_or_else(|e| e.into_inner());
                    pron.normalize_for_cloud_tts(&text)
                };
                let tts_cfg = ctx
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .tts
                    .clone();
                let use_google_cloud = tts_cfg.should_use_google_cloud();
                let generation = ctx.tts_generation.load(Ordering::SeqCst);
                let _ = ctx.tts_tx.send(TtsJob::Speak {
                    generation,
                    original_text: text,
                    normalized_text: normalized.clone(),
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
            send_ack(ctx, client_tx, true, format!("Vorschau: {normalized}"));
        }
        ClientCommand::PronAdd {
            pattern,
            replacement,
            is_regex,
            case_sensitive,
        } => {
            let res = {
                let mut pron = ctx.pron.lock().unwrap_or_else(|e| e.into_inner());
                pron.add_user_rule(pattern, replacement, is_regex, case_sensitive)
                    .map(|_| pron.user_rules.clone())
            };
            match res {
                Ok(user_rules) => {
                    ctx.hub
                        .broadcast(DaemonEvent::PronRulesUpdated { user_rules });
                    send_ack(ctx, client_tx, true, "Aussprache-Regel gespeichert.");
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("{e}")),
            }
        }
        ClientCommand::PronDelete { pattern } => {
            let res = {
                let mut pron = ctx.pron.lock().unwrap_or_else(|e| e.into_inner());
                pron.delete_user_rule(&pattern)
                    .map(|_| pron.user_rules.clone())
            };
            match res {
                Ok(user_rules) => {
                    ctx.hub
                        .broadcast(DaemonEvent::PronRulesUpdated { user_rules });
                    send_ack(ctx, client_tx, true, "Aussprache-Regel gelöscht.");
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("{e}")),
            }
        }
        ClientCommand::UpdateConfig { patch } => {
            let (ok, msg) = apply_config_patch(ctx, patch);
            send_ack(ctx, client_tx, ok, msg);
        }
        ClientCommand::SetControlsEnabled { enabled } => {
            let res = update_and_save_config(ctx, |cfg| {
                cfg.controls.enabled = enabled;
            });
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.broadcast_controls();
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            "Schiffssteuerung aktiviert."
                        } else {
                            "Schiffssteuerung deaktiviert."
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetControlsDryRun { enabled } => {
            let res = update_and_save_config(ctx, |cfg| {
                cfg.controls.dry_run = enabled;
            });
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.broadcast_controls();
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            "Dry-Run-Modus aktiviert (nur Simulation)."
                        } else {
                            "Dry-Run-Modus deaktiviert (Live-Eingaben aktiv)."
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetControlsRequirePilotSeat { enabled } => {
            let res = update_and_save_config(ctx, |cfg| {
                cfg.controls.require_pilot_seat = enabled;
            });
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.broadcast_controls();
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            "Pilotensitz-Guard aktiviert."
                        } else {
                            "Pilotensitz-Guard deaktiviert."
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetControlsBlockDangerous { enabled } => {
            let res = update_and_save_config(ctx, |cfg| {
                cfg.controls.block_dangerous = enabled;
            });
            match res {
                Ok(safe) => {
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.broadcast_controls();
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            "Sperre für gefährliche Befehle aktiviert."
                        } else {
                            "WARNUNG: Sperre für gefährliche Befehle deaktiviert."
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::SetControlsBackend { backend } => {
            let clean = crate::input::normalize_backend_pref(&backend);
            let res = update_and_save_config(ctx, |cfg| {
                cfg.controls.backend = clean.clone();
            });
            match res {
                Ok(safe) => {
                    ctx.controls
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .set_backend_pref(&clean);
                    ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
                    ctx.broadcast_controls();
                    send_ack(ctx, client_tx, true, format!("Input-Backend auf '{clean}' gesetzt."));
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
            }
        }
        ClientCommand::ControlTrigger {
            action_id,
            repeat,
            delay_ms,
        } => {
            let clamped_delay = delay_ms.clamp(0, 10_000);
            if clamped_delay > 0 {
                let ctx_bg = ctx.clone();
                let id_clone = action_id.clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(clamped_delay));
                    let cfg = ctx_bg.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let state = ctx_bg
                        .parser
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .state
                        .clone();
                    let _ = ctx_bg.execute_ship_commands(
                        &cfg,
                        &state,
                        &[ShipCommandCall {
                            action_id: id_clone,
                            repeat,
                        }],
                        "gui",
                    );
                });
                send_ack(
                    ctx,
                    client_tx,
                    true,
                    format!("Aktion '{action_id}' wird in {clamped_delay} ms ausgelöst…"),
                );
            } else {
                let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let state = ctx
                    .parser
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .state
                    .clone();
                let results = ctx.execute_ship_commands(
                    &cfg,
                    &state,
                    &[ShipCommandCall { action_id, repeat }],
                    "ctl",
                );
                if let Some(first) = results.first() {
                    send_ack(ctx, client_tx, first.ok, first.message.clone());
                } else {
                    send_ack(ctx, client_tx, false, "Keine Aktion ausgeführt.");
                }
            }
        }
        ClientCommand::ControlUpsertAction {
            id,
            name,
            category,
            description,
            keys,
            phrases,
            enabled,
            dangerous,
        } => {
            let res = {
                let mut ctrl = ctx.controls.lock().unwrap_or_else(|e| e.into_inner());
                ctrl.upsert_action(
                    id,
                    name,
                    category,
                    description,
                    keys,
                    phrases,
                    enabled,
                    dangerous,
                )
            };
            match res {
                Ok(action) => {
                    ctx.broadcast_controls();
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        format!("Aktion '{}' ({}) gespeichert.", action.name, action.keys),
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("{e}")),
            }
        }
        ClientCommand::ControlSetActionEnabled { action_id, enabled } => {
            let res = {
                let mut ctrl = ctx.controls.lock().unwrap_or_else(|e| e.into_inner());
                ctrl.set_action_enabled(&action_id, enabled)
            };
            match res {
                Ok(()) => {
                    ctx.broadcast_controls();
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        if enabled {
                            format!("Aktion '{action_id}' aktiviert.")
                        } else {
                            format!("Aktion '{action_id}' deaktiviert.")
                        },
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("{e}")),
            }
        }
        ClientCommand::ControlDeleteAction { action_id } => {
            let res = {
                let mut ctrl = ctx.controls.lock().unwrap_or_else(|e| e.into_inner());
                ctrl.delete_action(&action_id)
            };
            match res {
                Ok(()) => {
                    ctx.broadcast_controls();
                    send_ack(ctx, client_tx, true, format!("Aktion '{action_id}' gelöscht."));
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("{e}")),
            }
        }
        ClientCommand::ControlResetAction { action_id } => {
            let res = {
                let mut ctrl = ctx.controls.lock().unwrap_or_else(|e| e.into_inner());
                ctrl.reset_action(&action_id)
            };
            match res {
                Ok(()) => {
                    ctx.broadcast_controls();
                    send_ack(
                        ctx,
                        client_tx,
                        true,
                        format!("Aktion '{action_id}' auf Standard zurückgesetzt."),
                    );
                }
                Err(e) => send_ack(ctx, client_tx, false, format!("{e}")),
            }
        }
        ClientCommand::ControlClearAudit => {
            ctx.controls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear_audit();
            ctx.broadcast_controls();
            send_ack(ctx, client_tx, true, "Steuerungs-Protokoll geleert.");
        }
        ClientCommand::InjectLogLine { line } => {
            tracing::debug!(target: "log_parser", "InjectLogLine: {line}");
            handle_parsed_line(ctx, &line, false);
            send_ack(ctx, client_tx, true, "Log-Zeile eingespeist.");
        }
        ClientCommand::TriggerScenario { scenario } => {
            let (ok, msg) = trigger_scenario(ctx, &scenario);
            send_ack(ctx, client_tx, ok, msg);
        }
        ClientCommand::ClearDebugLogs => {
            ctx.debug_logs.clear();
            send_ack(ctx, client_tx, true, "Debug-Logs geleert.");
        }
        ClientCommand::ShutdownDaemon => {
            tracing::info!(
                target: "daemon",
                "ShutdownDaemon von Client #{client_id} empfangen"
            );
            ctx.stop_tts_playback();
            ctx.hub.broadcast(DaemonEvent::DaemonShuttingDown);
            ctx.shutdown.store(true, Ordering::SeqCst);
        }
    }
}

fn update_and_save_config<F>(ctx: &DaemonCtx, mutate: F) -> Result<crate::config::SafeConfig>
where
    F: FnOnce(&mut AppConfig),
{
    let mut cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
    mutate(&mut cfg);
    cfg.save_to_dir(&ctx.base_dir)?;
    Ok(cfg.to_safe(ctx.socket_override.as_deref()))
}

fn apply_config_patch(ctx: &Arc<DaemonCtx>, patch: ConfigPatch) -> (bool, String) {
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

fn current_scenario_pilot(ctx: &DaemonCtx) -> String {
    let raw = ctx
        .parser
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .state
        .player
        .clone();
    let sanitized: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if sanitized.is_empty() {
        "Pilot".to_string()
    } else {
        sanitized
    }
}

fn trigger_scenario(ctx: &Arc<DaemonCtx>, scenario: &str) -> (bool, String) {
    let ts = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    let pilot = current_scenario_pilot(ctx);
    tracing::info!(target: "daemon", "Szenario ausgelöst: {scenario}");

    match scenario {
        "contract_accepted" => {
            let line1 = format!(
                r#"<{ts}> [Notice] <SHUDEvent_OnNotification> Added notification "Contract Accepted: Claim #42001: Aegis Gladius Salvage Rights: ""#
            );
            let line2 = format!(
                r#"<{ts}> [Notice] <SHUDEvent_OnNotification> Added notification "New Objective: Salvage the Aegis Gladius at CRU-L4 Shallow Fields Station.: ""#
            );
            handle_parsed_line(ctx, &line1, false);
            handle_parsed_line(ctx, &line2, false);
            (true, "Szenario 'contract_accepted' ausgelöst.".into())
        }
        "salvage_burst" => {
            let line = format!(
                "<{ts}> [Notice] <SetSalvageRepairAmmoCount_NoTarget> user [{pilot}] add [50] ammo"
            );
            for _ in 0..3 {
                handle_parsed_line(ctx, &line, false);
            }
            (
                true,
                "Szenario 'salvage_burst' (3x 50 Einheiten) ausgelöst.".into(),
            )
        }
        "contract_complete" => {
            let line = format!(
                r#"<{ts}> [Notice] <SHUDEvent_OnNotification> Added notification "Contract Complete: Claim #42001: Aegis Gladius Salvage Rights: ""#
            );
            handle_parsed_line(ctx, &line, false);
            (true, "Szenario 'contract_complete' ausgelöst.".into())
        }
        "respawn" => {
            let line1 = format!(
                r#"<{ts}> [Notice] <SHUDEvent_OnNotification> Added notification "Standby, Local Emergency Services Are En Route: ""#
            );
            let line2 = format!(
                "<{ts}> [Notice] <RequestLocationInventory> Player[{pilot}] Location[stanton2_orison]"
            );
            handle_parsed_line(ctx, &line1, false);
            handle_parsed_line(ctx, &line2, false);
            (true, "Szenario 'respawn' ausgelöst.".into())
        }
        "crash" => {
            let line = format!("<{ts}> Cloud Imperium Games public crash handler taking over...");
            handle_parsed_line(ctx, &line, false);
            (true, "Szenario 'crash' ausgelöst.".into())
        }
        "session_reset" => {
            let state = {
                let mut parser = ctx.parser.lock().unwrap_or_else(|e| e.into_inner());
                parser.reset_for_new_session();
                let fleet_line = ctx
                    .fleet
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .to_prompt_line();
                parser.state.fleet_summary = fleet_line;
                parser.state.clone()
            };
            note_brain_session_reset(ctx, "Manueller Session-Reset im Debug-Cockpit.");
            ctx.hub.broadcast(DaemonEvent::StateUpdated { state });
            ctx.push_chat(
                "event",
                "Session",
                "Session-Reset durchgeführt: flüchtige Telemetrie & KI-Kontext bereinigt."
                    .to_string(),
                "session_reset".to_string(),
            );
            ctx.broadcast_debug_metrics();
            (true, "Szenario 'session_reset' ausgelöst.".into())
        }
        other => (false, format!("Unbekanntes Szenario: '{other}'")),
    }
}

fn handle_parsed_line(ctx: &Arc<DaemonCtx>, line: &str, allow_proactive: bool) {
    let (ev, ents) = {
        let mut parser = ctx.parser.lock().unwrap_or_else(|e| e.into_inner());
        let ev = parser.parse_line(line);
        (ev, parser.state.asop_entitlements)
    };

    if let Some(cnt) = ents {
        let changed = {
            let mut fleet = ctx.fleet.lock().unwrap_or_else(|e| e.into_inner());
            let prev = fleet.data.asop_entitlements;
            fleet.record_entitlements(cnt);
            prev != fleet.data.asop_entitlements
        };
        if changed {
            let (fleet_snap, state) = ctx.sync_fleet_summary_into_parser();
            ctx.hub
                .broadcast(DaemonEvent::FleetUpdated { fleet: fleet_snap });
            ctx.hub.broadcast(DaemonEvent::StateUpdated { state });
        }
    }

    if let Some(event) = ev {
        process_game_event(ctx, event, allow_proactive);
    } else {
        let state = ctx
            .parser
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .clone();
        ctx.hub.broadcast(DaemonEvent::StateUpdated { state });
        ctx.broadcast_debug_metrics();
    }
}

fn event_display_label(kind: &str) -> &'static str {
    match kind {
        "game_crash" => "Crash",
        "game_quit" => "Spielende",
        "session_start" => "Session",
        "ship_enter" | "ship_exit" | "ship_board" | "ship_leave" => "Schiff",
        "quantum_target" | "quantum_arrived" => "Quantum",
        "location_change" => "Standort",
        "emergency_respawn" | "respawn_location" => "Respawn",
        "contract_accepted" | "contract_complete" | "contract_failed" => "Auftrag",
        "mission_new" | "mission_complete" | "mission_withdrawn" => "Mission",
        "salvage_stolen" => "Salvage",
        "vehicle_destroyed" | "player_death" | "player_kill" | "corpse_recovery" => "Gefecht",
        "legal_warning" | "armistice_enter" | "armistice_leave" | "unmonitored_space" => "Sektor",
        _ => "Telemetrie",
    }
}

fn process_game_event(ctx: &Arc<DaemonCtx>, ev: GameEvent, allow_proactive: bool) {
    tracing::info!(
        target: "log_parser",
        "Event [{}] (Prio {}, proaktiv={}): {}",
        ev.kind,
        ev.priority,
        ev.proactive,
        ev.summary
    );

    let (cur_ship, ents) = {
        let p = ctx.parser.lock().unwrap_or_else(|e| e.into_inner());
        (p.state.current_ship.clone(), p.state.asop_entitlements)
    };
    let mut fleet_changed = false;
    {
        let mut fleet = ctx.fleet.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(
            ev.kind.as_str(),
            "ship_enter" | "ship_exit" | "ship_board" | "quantum_target"
        ) && !cur_ship.is_empty()
            && cur_ship != "Zu Fuß / Unbekannt"
        {
            fleet.record_live_ship(&cur_ship);
            fleet_changed = true;
        }
        if let Some(cnt) = ents
            && fleet.data.asop_entitlements != Some(cnt)
        {
            fleet.record_entitlements(cnt);
            fleet_changed = true;
        }
    }

    let state = if fleet_changed {
        let (fleet_snap, state) = ctx.sync_fleet_summary_into_parser();
        ctx.hub
            .broadcast(DaemonEvent::FleetUpdated { fleet: fleet_snap });
        state
    } else {
        ctx.parser
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .clone()
    };

    if ev.kind == "game_crash" {
        note_brain_session_reset(
            ctx,
            "Star Citizen ist abgestürzt (CIG Crash Handler erkannt).",
        );
    } else if ev.kind == "session_start" {
        note_brain_session_reset(
            ctx,
            "Neue Star-Citizen-Session gestartet (Game.log neu angelegt).",
        );
    }

    ctx.hub.broadcast(DaemonEvent::GameEventEmitted {
        game_event: ev.clone(),
    });
    ctx.hub
        .broadcast(DaemonEvent::StateUpdated { state: state.clone() });
    ctx.push_chat_at(
        if ev.timestamp.is_empty() {
            Local::now().format("%H:%M:%S").to_string()
        } else {
            ev.timestamp.clone()
        },
        "event",
        event_display_label(&ev.kind),
        ev.summary.clone(),
        ev.kind.clone(),
    );
    ctx.broadcast_debug_metrics();

    if allow_proactive && ev.proactive {
        let (proactive_enabled, salvage_alerts_enabled) = {
            let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner());
            (
                cfg.copilot.proactive_enabled,
                cfg.copilot.salvage_alerts_enabled,
            )
        };
        if ev.kind == "salvage_stolen" && !salvage_alerts_enabled {
            tracing::debug!(
                target: "log_parser",
                "Salvage-Desync-Ansage übersprungen (Salvage-Warnungen deaktiviert)"
            );
        } else if proactive_enabled {
            let ctx_bg = ctx.clone();
            thread::spawn(move || handle_proactive_event(ctx_bg, ev, state));
        }
    }
}

fn clear_brain_history(ctx: &Arc<DaemonCtx>) {
    if let Ok(mut brain) = ctx.brain.try_lock() {
        brain.clear_history();
        *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = brain.debug.clone();
        drop(brain);
        ctx.broadcast_debug_metrics();
    } else {
        let ctx_bg = ctx.clone();
        thread::spawn(move || {
            let mut brain = ctx_bg.brain.lock().unwrap_or_else(|e| e.into_inner());
            brain.clear_history();
            *ctx_bg.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = brain.debug.clone();
            drop(brain);
            ctx_bg.broadcast_debug_metrics();
        });
    }
}

fn note_brain_session_reset(ctx: &Arc<DaemonCtx>, reason: &str) {
    let reason_owned = reason.to_string();
    if let Ok(mut brain) = ctx.brain.try_lock() {
        brain.note_session_reset(&reason_owned);
        *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = brain.debug.clone();
    } else {
        let ctx_bg = ctx.clone();
        thread::spawn(move || {
            let mut brain = ctx_bg.brain.lock().unwrap_or_else(|e| e.into_inner());
            brain.note_session_reset(&reason_owned);
            *ctx_bg.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = brain.debug.clone();
            drop(brain);
            ctx_bg.broadcast_debug_metrics();
        });
    }
}

fn handle_text_prompt(ctx: Arc<DaemonCtx>, text: String) {
    let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let state = ctx
        .parser
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .state
        .clone();

    let tts_enabled = cfg.tts.enabled;
    let tool_spec = ctx.build_tool_spec(&cfg);
    let mut first_sentence_ms: Option<u64> = None;
    let t_req = std::time::Instant::now();

    let (reply, dbg) = {
        let mut brain = ctx.brain.lock().unwrap_or_else(|e| e.into_inner());
        let reply = brain.ask_text_stream_with_tools(
            &cfg,
            &text,
            &state,
            tool_spec.as_ref(),
            |sentence| {
                if first_sentence_ms.is_none() {
                    first_sentence_ms = Some(t_req.elapsed().as_millis() as u64);
                }
                if tts_enabled {
                    ctx.enqueue_speak(sentence);
                }
            },
            |cmds| ctx.execute_ship_commands(&cfg, &state, cmds, "llm"),
        );
        (reply, brain.debug.clone())
    };
    *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = dbg;

    if let Some(err) = reply.error {
        tracing::error!(target: "brain", "KI Text-Fehler: {err}");
        if !ctx.try_local_control_fallback(&cfg, &state, &text) {
            ctx.push_chat("error", &cfg.copilot.name, err, String::new());
        }
    } else {
        ctx.note_dangerous_attempt_if_unlogged(&cfg, &text, "llm", &reply.executed_tools);
        if !reply.speech.trim().is_empty() {
            let first_s = first_sentence_ms.unwrap_or(reply.latency_ms);
            tracing::info!(
                target: "brain",
                "LLM Stream ({}, TTFT {} ms, 1. Satz {} ms, Total {} ms, Tools: {:?}): {}",
                reply.model,
                reply.ttft_ms,
                first_s,
                reply.latency_ms,
                reply.executed_tools,
                reply.speech
            );
            let tool_suffix = if reply.executed_tools.is_empty() {
                String::new()
            } else {
                format!(" · Tools: {}", reply.executed_tools.len())
            };
            ctx.push_chat(
                "copilot",
                &cfg.copilot.name,
                reply.speech.clone(),
                format!(
                    "{} · TTFT {} ms · Total {} ms{tool_suffix}",
                    reply.model, reply.ttft_ms, reply.latency_ms
                ),
            );
        }
    }
    ctx.broadcast_debug_metrics();
}

fn handle_audio_prompt(ctx: Arc<DaemonCtx>, wav_bytes: Vec<u8>) {
    let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let state = ctx
        .parser
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .state
        .clone();

    let tts_enabled = cfg.tts.enabled;
    let tool_spec = ctx.build_tool_spec(&cfg);
    let mut first_sentence_ms: Option<u64> = None;
    let t_req = std::time::Instant::now();

    let (reply, dbg) = {
        let mut brain = ctx.brain.lock().unwrap_or_else(|e| e.into_inner());
        let reply = brain.ask_audio_stream_with_tools(
            &cfg,
            &wav_bytes,
            &state,
            tool_spec.as_ref(),
            |sentence| {
                if first_sentence_ms.is_none() {
                    first_sentence_ms = Some(t_req.elapsed().as_millis() as u64);
                }
                if tts_enabled {
                    ctx.enqueue_speak(sentence);
                }
            },
            |cmds| ctx.execute_ship_commands(&cfg, &state, cmds, "llm"),
        );
        (reply, brain.debug.clone())
    };
    *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = dbg;

    let pilot_label = if cfg.pilot.name.trim().is_empty() {
        "Pilot"
    } else {
        cfg.pilot.name.trim()
    };

    if let Some(err) = reply.error {
        tracing::error!(target: "brain", "KI Audio-Fehler: {err}");
        let tr = reply.transcript.trim().to_string();
        if !tr.is_empty() {
            ctx.push_chat("pilot", pilot_label, tr.clone(), "PTT".to_string());
            if ctx.try_local_control_fallback(&cfg, &state, &tr) {
                ctx.broadcast_debug_metrics();
                return;
            }
        }
        ctx.push_chat("error", &cfg.copilot.name, err, String::new());
    } else {
        let transcript = if reply.transcript.trim().is_empty() {
            "[Sprachnachricht]".to_string()
        } else {
            reply.transcript.trim().to_string()
        };
        ctx.push_chat("pilot", pilot_label, transcript.clone(), "PTT".to_string());
        ctx.note_dangerous_attempt_if_unlogged(&cfg, &transcript, "llm", &reply.executed_tools);

        if !reply.speech.trim().is_empty() {
            let first_s = first_sentence_ms.unwrap_or(reply.latency_ms);
            tracing::info!(
                target: "brain",
                "LLM PTT-Stream ({}, TTFT {} ms, 1. Satz {} ms, Total {} ms, Tools: {:?}): {}",
                reply.model,
                reply.ttft_ms,
                first_s,
                reply.latency_ms,
                reply.executed_tools,
                reply.speech
            );
            let tool_suffix = if reply.executed_tools.is_empty() {
                String::new()
            } else {
                format!(" · Tools: {}", reply.executed_tools.len())
            };
            ctx.push_chat(
                "copilot",
                &cfg.copilot.name,
                reply.speech.clone(),
                format!(
                    "{} · TTFT {} ms · Total {} ms{tool_suffix}",
                    reply.model, reply.ttft_ms, reply.latency_ms
                ),
            );
        }
    }
    ctx.broadcast_debug_metrics();
}

fn handle_proactive_event(
    ctx: Arc<DaemonCtx>,
    ev: GameEvent,
    state: crate::log_parser::ShipState,
) {
    let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !cfg.copilot.proactive_enabled
        || (ev.kind == "salvage_stolen" && !cfg.copilot.salvage_alerts_enabled)
    {
        return;
    }
    let tts_enabled = cfg.tts.enabled;
    let (maybe_reply, dbg) = {
        let mut brain = ctx.brain.lock().unwrap_or_else(|e| e.into_inner());
        let res = brain.react_to_event_stream(&cfg, &ev, &state, |sentence| {
            if tts_enabled {
                ctx.enqueue_speak(sentence);
            }
        });
        (res, brain.debug.clone())
    };
    *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = dbg;

    if let Some(reply) = maybe_reply {
        if let Some(err) = reply.error {
            tracing::warn!(target: "brain", "Proaktive Gemini-Reaktion fehlgeschlagen: {err}");
            ctx.push_chat("error", &cfg.copilot.name, err, "Proaktiv".to_string());
        } else if !reply.speech.trim().is_empty() {
            tracing::info!(
                target: "brain",
                "Proaktiver Kommentar ({}, TTFT {} ms, Total {} ms): {}",
                reply.model,
                reply.ttft_ms,
                reply.latency_ms,
                reply.speech
            );
            ctx.push_chat(
                "copilot",
                &cfg.copilot.name,
                reply.speech.clone(),
                format!(
                    "Proaktiv · {} · TTFT {} ms · Total {} ms",
                    reply.model, reply.ttft_ms, reply.latency_ms
                ),
            );
        }
    }
    ctx.broadcast_debug_metrics();
}

fn start_ptt(ctx: &Arc<DaemonCtx>) -> (bool, String) {
    if ctx.mic_recording.load(Ordering::SeqCst) {
        return (true, "Push-to-Talk läuft bereits.".into());
    }

    ctx.stop_tts_playback();

    let radio_beep = ctx
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tts
        .radio_beep;
    if radio_beep && let Some(out) = ctx.ensure_audio_out() {
        // Give the persistent audio callback one tick (~15 ms) to process `clear()` before queueing the chirp.
        thread::sleep(Duration::from_millis(15));
        out.play_beep(true);
    }

    let hub_cb = ctx.hub.clone();
    match MicRecorder::start(move |rms| {
        hub_cb.broadcast(DaemonEvent::MicLevel {
            recording: true,
            rms,
        });
    }) {
        Ok(rec) => {
            *ctx.mic.lock().unwrap_or_else(|e| e.into_inner()) = Some(rec);
            ctx.mic_recording.store(true, Ordering::SeqCst);
            ctx.hub.broadcast(DaemonEvent::MicLevel {
                recording: true,
                rms: 0.0,
            });
            tracing::info!(target: "audio", "Push-to-Talk gestartet");
            (true, "Push-to-Talk gestartet.".into())
        }
        Err(e) => {
            tracing::error!(target: "audio", "Push-to-Talk Start fehlgeschlagen: {e:#}");
            ctx.mic_recording.store(false, Ordering::SeqCst);
            ctx.hub.broadcast(DaemonEvent::MicLevel {
                recording: false,
                rms: 0.0,
            });
            ctx.push_chat(
                "error",
                "Mikrofon",
                format!("Mikrofon-Fehler: {e}"),
                String::new(),
            );
            (false, format!("Mikrofon-Fehler: {e}"))
        }
    }
}

fn stop_ptt(ctx: &Arc<DaemonCtx>) -> (bool, String) {
    let rec = ctx.mic.lock().unwrap_or_else(|e| e.into_inner()).take();
    ctx.mic_recording.store(false, Ordering::SeqCst);
    ctx.hub.broadcast(DaemonEvent::MicLevel {
        recording: false,
        rms: 0.0,
    });

    let Some(recorder) = rec else {
        return (true, "Keine aktive Push-to-Talk-Aufnahme.".into());
    };

    let radio_beep = ctx
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tts
        .radio_beep;
    if radio_beep && let Some(out) = ctx.ensure_audio_out() {
        out.play_beep(false);
    }

    match recorder.stop() {
        Ok(wav) if !wav.is_empty() => {
            tracing::info!(
                target: "audio",
                "Push-to-Talk gestoppt ({} Bytes WAV) – sende an Gemini",
                wav.len()
            );
            let ctx_bg = ctx.clone();
            thread::spawn(move || handle_audio_prompt(ctx_bg, wav));
            (true, "Push-to-Talk gestoppt, Anfrage läuft.".into())
        }
        Ok(_) => {
            tracing::debug!(target: "audio", "Push-to-Talk Aufnahme zu kurz (<0.1s), verworfen");
            (true, "Aufnahme zu kurz, verworfen.".into())
        }
        Err(e) => {
            tracing::error!(target: "audio", "Push-to-Talk Stopp fehlgeschlagen: {e:#}");
            (false, format!("Mikrofon-Stoppfehler: {e}"))
        }
    }
}

fn spawn_tts_worker(ctx: Arc<DaemonCtx>, rx: mpsc::Receiver<TtsJob>) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("cora-tts".into())
        .spawn(move || {
            let mut engine: Option<PocketEngine> = None;
            let google_client = GoogleCloudTtsClient::new();
            let mut google_usage = MonthlyUsageTracker::new(ctx.base_dir.join("tts_usage.json"));

            let ensure_engine = |engine: &mut Option<PocketEngine>,
                                 ctx: &DaemonCtx,
                                 language: &str,
                                 voice: &str,
                                 quantize: bool,
                                 threads: usize,
                                 force_reload: bool|
             -> Result<()> {
                let needs_load = force_reload
                    || match engine.as_ref() {
                        Some(e) => {
                            e.language != language
                                || e.quantize != quantize
                                || e.threads != threads
                        }
                        None => true,
                    };
                if !needs_load {
                    return Ok(());
                }

                let mode = if quantize { "INT8" } else { "FP32" };
                tracing::info!(
                    target: "tts",
                    "Lade Pocket TTS Modell '{language}' ({mode}, {threads} Threads, Stimme '{voice}')…"
                );
                ctx.update_tts_status(|st| {
                    st.state = "loading".into();
                    st.detail = format!("Lade {language} ({mode}, {threads}T)…");
                    st.language = language.to_string();
                    st.voice = voice.to_string();
                    st.quantize = quantize;
                    st.threads = threads;
                });

                // Drop existing model first to free RAM before loading the new model.
                *engine = None;

                match PocketEngine::load(language, quantize, threads) {
                    Ok(mut loaded) => {
                        if let Err(e) = loaded.warmup(voice) {
                            tracing::warn!(
                                target: "tts",
                                "Warmup für Stimme '{voice}' fehlgeschlagen: {e:#}"
                            );
                        }
                        let lang_actual = loaded.language.clone();
                        let threads_actual = loaded.threads;
                        *engine = Some(loaded);
                        tracing::info!(
                            target: "tts",
                            "Pocket TTS bereit ({lang_actual} · {voice} · {mode} · {threads_actual}T)"
                        );
                        ctx.update_tts_status(|st| {
                            st.state = "ready".into();
                            st.detail = format!("Bereit ({lang_actual} · {voice} · {mode})");
                            st.language = lang_actual;
                            st.voice = voice.to_string();
                            st.quantize = quantize;
                            st.threads = threads_actual;
                        });
                        Ok(())
                    }
                    Err(e) => {
                        tracing::error!(target: "tts", "Pocket TTS Ladefehler: {e:#}");
                        ctx.update_tts_status(|st| {
                            st.state = "error".into();
                            st.detail = format!("Ladefehler: {e}");
                        });
                        Err(e)
                    }
                }
            };

            let mut pending_job: Option<TtsJob> = None;
            loop {
                let job = match pending_job.take() {
                    Some(j) => j,
                    None => match rx.recv() {
                        Ok(j) => j,
                        Err(_) => break,
                    },
                };
                match job {
                    TtsJob::Shutdown => break,
                    TtsJob::Preload {
                        language,
                        voice,
                        quantize,
                        threads,
                    } => {
                        let _ = ensure_engine(
                            &mut engine,
                            &ctx,
                            &language,
                            &voice,
                            quantize,
                            threads,
                            false,
                        );
                    }
                    TtsJob::Reload {
                        language,
                        voice,
                        quantize,
                        threads,
                    } => {
                        let _ = ensure_engine(
                            &mut engine,
                            &ctx,
                            &language,
                            &voice,
                            quantize,
                            threads,
                            true,
                        );
                    }
                    TtsJob::PreloadVoice { voice } => {
                        if let Some(eng) = engine.as_mut() {
                            let lang = eng.language.clone();
                            let mode = if eng.quantize { "INT8" } else { "FP32" };
                            ctx.update_tts_status(|st| {
                                st.state = "loading".into();
                                st.detail = format!("Lade Stimme '{voice}'…");
                                st.voice = voice.clone();
                            });
                            match eng.preload_voice(&voice) {
                                Ok(()) => {
                                    tracing::info!(target: "tts", "Stimme '{voice}' geladen");
                                    ctx.update_tts_status(|st| {
                                        st.state = "ready".into();
                                        st.detail = format!("Bereit ({lang} · {voice} · {mode})");
                                        st.voice = voice.clone();
                                    });
                                }
                                Err(e) => {
                                    tracing::error!(
                                        target: "tts",
                                        "Stimme '{voice}' Ladefehler: {e:#}"
                                    );
                                    ctx.update_tts_status(|st| {
                                        st.state = "error".into();
                                        st.detail = format!("Stimmen-Fehler: {e}");
                                    });
                                }
                            }
                        } else {
                            let tts_cfg = ctx
                                .config
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .tts
                                .clone();
                            if tts_cfg.enabled {
                                let _ = ensure_engine(
                                    &mut engine,
                                    &ctx,
                                    &tts_cfg.language,
                                    &voice,
                                    tts_cfg.quantize,
                                    tts_cfg.threads,
                                    false,
                                );
                            }
                        }
                    }
                    TtsJob::Speak {
                        generation,
                        original_text,
                        normalized_text,
                        cloud_text,
                        use_google_cloud,
                        google_api_key,
                        google_voice,
                        google_speaking_rate,
                        google_monthly_char_cap,
                        voice,
                        language,
                        quantize,
                        threads,
                        volume,
                    } => {
                        if generation != ctx.tts_generation.load(Ordering::SeqCst) {
                            tracing::debug!(target: "tts", "Abgebrochener TTS-Job verworfen");
                            continue;
                        }
                        ctx.stop_audio.store(false, Ordering::SeqCst);
                        if generation != ctx.tts_generation.load(Ordering::SeqCst) {
                            ctx.stop_audio.store(true, Ordering::SeqCst);
                            continue;
                        }

                        let Some(audio_out) = ctx.ensure_audio_out() else {
                            ctx.update_tts_status(|st| {
                                st.state = "error".into();
                                st.detail = "Kein Audio-Ausgabegerät verfügbar".into();
                            });
                            continue;
                        };
                        audio_out.set_volume(volume);

                        // 1. Try Google Cloud TTS (Chirp 3: HD / Neural2 / WaveNet) when enabled & within monthly safety cap.
                        let mut cloud_handled = false;
                        if use_google_cloud
                            && !google_api_key.trim().is_empty()
                            && !cloud_text.trim().is_empty()
                        {
                            let char_cost = cloud_text.chars().count() as u64;
                            if google_usage.can_spend(char_cost, google_monthly_char_cap) {
                                let short_lbl = short_voice_label(&google_voice);
                                ctx.update_tts_status(|st| {
                                    st.active_backend = "google_cloud".into();
                                    st.state = "speaking".into();
                                    st.detail = format!("Spricht (Cloud · {short_lbl})…");
                                    st.google_voice = google_voice.clone();
                                    st.google_char_cap = google_monthly_char_cap;
                                    st.volume = volume;
                                });

                                tracing::debug!(
                                    target: "tts",
                                    "Google Cloud TTS ({google_voice}): \"{cloud_text}\""
                                );

                                match google_client.synthesize_pcm(
                                    &google_api_key,
                                    &google_voice,
                                    google_speaking_rate,
                                    &cloud_text,
                                ) {
                                    Ok((pcm, sample_rate, metrics)) => {
                                        google_usage.record_spend(char_cost);
                                        let used_now = google_usage.chars_used();
                                        if !ctx.stop_audio.load(Ordering::Relaxed) && !pcm.is_empty()
                                        {
                                            audio_out.push_mono(&pcm, sample_rate, &ctx.stop_audio);
                                        }

                                        let mut next_job_opt: Option<TtsJob> = None;
                                        loop {
                                            if ctx.stop_audio.load(Ordering::Relaxed) {
                                                audio_out.clear();
                                                break;
                                            }
                                            if let Ok(next_job) = rx.try_recv() {
                                                next_job_opt = Some(next_job);
                                                break;
                                            }
                                            if audio_out.buffered_samples() == 0 {
                                                break;
                                            }
                                            match rx.recv_timeout(Duration::from_millis(12)) {
                                                Ok(next_job) => {
                                                    next_job_opt = Some(next_job);
                                                    break;
                                                }
                                                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                                                Err(mpsc::RecvTimeoutError::Disconnected) => {
                                                    audio_out.wait_drained(&ctx.stop_audio);
                                                    break;
                                                }
                                            }
                                        }

                                        let has_followup =
                                            matches!(next_job_opt, Some(TtsJob::Speak { .. }));
                                        let aborted = ctx.stop_audio.load(Ordering::Relaxed);
                                        tracing::info!(
                                            target: "tts",
                                            "Google Cloud TTS {} ({short_lbl}): TTFA={}ms, Audio={}ms, RTF={:.2}x, Monat={}/{}",
                                            if aborted { "gestoppt" } else { "fertig" },
                                            metrics.ttfa_ms,
                                            metrics.audio_ms,
                                            metrics.rtf,
                                            used_now,
                                            google_monthly_char_cap
                                        );
                                        {
                                            let mut dbg = ctx
                                                .tts_debug
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner());
                                            dbg.last_original = original_text.clone();
                                            dbg.last_normalized = cloud_text.clone();
                                            dbg.last_metrics = Some(metrics);
                                        }
                                        ctx.update_tts_status(|st| {
                                            st.active_backend = "google_cloud".into();
                                            st.google_voice = google_voice.clone();
                                            st.google_chars_used = used_now;
                                            st.google_char_cap = google_monthly_char_cap;
                                            if !has_followup {
                                                st.state = "ready".into();
                                                st.detail =
                                                    format!("Bereit (Google Cloud · {short_lbl})");
                                            }
                                        });
                                        ctx.broadcast_debug_metrics();
                                        pending_job = next_job_opt;
                                        cloud_handled = true;
                                    }
                                    Err(e) => {
                                        tracing::warn!(
                                            target: "tts",
                                            "Google Cloud TTS fehlgeschlagen ({e:#}) – weiche automatisch auf lokales Pocket TTS aus"
                                        );
                                    }
                                }
                            } else {
                                let used_now = google_usage.chars_used();
                                tracing::warn!(
                                    target: "tts",
                                    "Google Cloud TTS Monats-Schutzlimit erreicht ({used_now}/{google_monthly_char_cap} Zeichen) – weiche auf lokales Pocket TTS aus"
                                );
                                ctx.update_tts_status(|st| {
                                    st.google_chars_used = used_now;
                                    st.google_char_cap = google_monthly_char_cap;
                                });
                            }
                        }

                        if cloud_handled {
                            continue;
                        }

                        // 2. Local Pocket TTS path (primary when configured or seamless fallback)
                        if ensure_engine(
                            &mut engine,
                            &ctx,
                            &language,
                            &voice,
                            quantize,
                            threads,
                            false,
                        )
                        .is_err()
                        {
                            continue;
                        }

                        let Some(eng) = engine.as_mut() else {
                            continue;
                        };

                        let lang_actual = eng.language.clone();
                        let mode = if eng.quantize { "INT8" } else { "FP32" };
                        let sample_rate = eng.sample_rate();

                        ctx.update_tts_status(|st| {
                            st.active_backend = "pocket".into();
                            st.state = "speaking".into();
                            st.detail = format!("Spricht ({voice})…");
                            st.language = lang_actual.clone();
                            st.voice = voice.clone();
                            st.quantize = quantize;
                            st.threads = threads;
                            st.volume = volume;
                        });

                        tracing::debug!(
                            target: "tts",
                            "Synthese ({voice}): \"{normalized_text}\""
                        );

                        let audio_cb = audio_out.clone();
                        let stop_ref = ctx.stop_audio.clone();
                        let mut on_chunk = |pcm: &[f32]| -> Result<()> {
                            if pcm.is_empty() || stop_ref.load(Ordering::Relaxed) {
                                return Ok(());
                            }
                            audio_cb.push_mono(pcm, sample_rate, &stop_ref);
                            Ok(())
                        };

                        let synth_res = eng.stream_text(
                            &voice,
                            &normalized_text,
                            &ctx.stop_audio,
                            &mut on_chunk,
                        );

                        // Seamless pipelining: wait for the persistent ringbuffer to drain ONLY while
                        // no follow-up sentence arrives. The moment Gemini streams sentence 2 into `rx`,
                        // wake up immediately and synthesize it right behind sentence 1 with zero gap!
                        let mut next_job_opt: Option<TtsJob> = None;
                        loop {
                            if ctx.stop_audio.load(Ordering::Relaxed) {
                                audio_out.clear();
                                break;
                            }
                            if let Ok(next_job) = rx.try_recv() {
                                next_job_opt = Some(next_job);
                                break;
                            }
                            if audio_out.buffered_samples() == 0 {
                                break;
                            }
                            match rx.recv_timeout(Duration::from_millis(12)) {
                                Ok(next_job) => {
                                    next_job_opt = Some(next_job);
                                    break;
                                }
                                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                                Err(mpsc::RecvTimeoutError::Disconnected) => {
                                    audio_out.wait_drained(&ctx.stop_audio);
                                    break;
                                }
                            }
                        }

                        let has_followup_speak = matches!(next_job_opt, Some(TtsJob::Speak { .. }));

                        match synth_res {
                            Ok(metrics) => {
                                let aborted = ctx.stop_audio.load(Ordering::Relaxed);
                                tracing::info!(
                                    target: "tts",
                                    "TTS {}: TTFA={}ms, Total={}ms, Audio={}ms, RTF={:.2}x, Chunks={}",
                                    if aborted { "gestoppt" } else { "fertig" },
                                    metrics.ttfa_ms,
                                    metrics.total_ms,
                                    metrics.audio_ms,
                                    metrics.rtf,
                                    metrics.chunks
                                );
                                {
                                    let mut dbg =
                                        ctx.tts_debug.lock().unwrap_or_else(|e| e.into_inner());
                                    dbg.last_original = original_text;
                                    dbg.last_normalized = normalized_text;
                                    dbg.last_metrics = Some(metrics);
                                }
                                if !has_followup_speak {
                                    ctx.update_tts_status(|st| {
                                        st.state = "ready".into();
                                        st.detail =
                                            format!("Bereit ({lang_actual} · {voice} · {mode})");
                                    });
                                }
                                ctx.broadcast_debug_metrics();
                            }
                            Err(e) => {
                                tracing::error!(target: "tts", "TTS-Synthesefehler: {e:#}");
                                {
                                    let mut dbg =
                                        ctx.tts_debug.lock().unwrap_or_else(|e| e.into_inner());
                                    dbg.last_original = original_text;
                                    dbg.last_normalized = normalized_text;
                                }
                                ctx.update_tts_status(|st| {
                                    st.state = "error".into();
                                    st.detail = format!("Fehler: {e}");
                                });
                                ctx.broadcast_debug_metrics();
                            }
                        }

                        if let Some(next_job) = next_job_opt {
                            pending_job = Some(next_job);
                        }
                    }
                }
            }
        })
        .expect("failed to spawn cora-tts thread")
}
