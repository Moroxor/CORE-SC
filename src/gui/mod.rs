//! Strictly dumb, strictly event-driven (0-FPS idle) native `eframe`/`egui` Cockpit GUI client.
//!
//! Architectural guarantees:
//! - Zero AI logic, zero TTS loading, zero `Game.log` access, zero `cpal` audio inside this module.
//! - Communicates exclusively with `core-sc daemon` over `crate::ipc::IpcStream` (NDJSON).
//! - ZERO `ctx.request_repaint()` / `ctx.request_repaint_after(...)` calls inside `eframe::App::update()`.
//! - ZERO `ui.spinner()` widgets and ZERO ticking uptime clocks.
//! - Background socket reader thread blocks on `BufReader::read_line` (0% CPU) and wakes `egui`
//!   ONLY when a real `DaemonEvent` or connection-state change arrives.

mod cockpit;
mod controls_tab;
mod debug_tab;
mod fleet_events;
mod ipc_client;
mod pronunciation_tab;
mod settings;
mod settings_form;
mod theme;
mod top_bar;
mod trade_tab;

use crate::config::{AppConfig, SafeConfig};
use crate::controls::ControlsSnapshot;
use crate::fleet::FleetSnapshot;
use crate::ipc::{
    ChatEntry, ClientCommand, DaemonEvent, DebugLogEntry, DebugSnapshot, IpcStream, TtsStatus,
};
use crate::log_parser::ShipState;
use crate::pronunciation::PronRule;
use crate::uex::{UexQueryPayload, UexQueryResult, UexStatusSnapshot};
use eframe::egui::{self, Margin, Stroke};
use ipc_client::{IpcUpdate, spawn_ipc_connection};
use settings::SettingsSection;
use settings_form::SettingsForm;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use theme::*;
use trade_tab::{TradeSubTab, TradeUiState};

// ---------------------------------------------------------------------------
// Public Entrypoint
// ---------------------------------------------------------------------------

pub fn run_gui(socket_path: PathBuf) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CORE-SC — Cockpit Runtime & Event-engine for Star Citizen")
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([920.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "CORE-SC",
        options,
        Box::new(move |cc| {
            apply_shadow_monarch_theme(&cc.egui_ctx);
            let app = CockpitApp::new(socket_path, cc.egui_ctx.clone());
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe GUI-Fehler: {e}"))?;

    Ok(())
}


// ---------------------------------------------------------------------------
// Tabs, Filters, Forms & IPC Channel Messages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Cockpit,
    Trade,
    Controls,
    Fleet,
    Events,
    Pronunciation,
    Debug,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LogLevelFilter {
    All,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevelFilter {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }

    pub(super) fn matches(self, level: &str) -> bool {
        let up = level.trim().to_uppercase();
        match self {
            Self::All => true,
            Self::Debug => matches!(up.as_str(), "DEBUG" | "TRACE"),
            Self::Info => up == "INFO",
            Self::Warn => up == "WARN" || up == "WARNING",
            Self::Error => up == "ERROR",
        }
    }
}


// ---------------------------------------------------------------------------
// Main Application State
// ---------------------------------------------------------------------------

pub(super) struct CockpitApp {
    socket_path: PathBuf,
    egui_ctx: egui::Context,
    ipc_tx: Sender<IpcUpdate>,
    ipc_rx: Receiver<IpcUpdate>,
    writer: Option<IpcStream>,
    active_conn_id: u64,
    connected: bool,
    connecting: bool,
    has_snapshot: bool,
    disconnect_reason: Option<String>,
    last_ack: Option<(bool, String)>,

    // Proof of 0-FPS idle rendering
    rendered_frames: u64,

    // Active UI tab & dedicated Settings menu state
    active_tab: Tab,
    settings_open: bool,
    settings_section: SettingsSection,

    // Mirrored read-only state from Daemon
    state: ShipState,
    fleet: FleetSnapshot,
    config: SafeConfig,
    tts: TtsStatus,
    chat: VecDeque<ChatEntry>,
    user_pron_rules: Vec<PronRule>,
    builtin_pron_rules: Vec<PronRule>,
    controls: ControlsSnapshot,
    uex: UexStatusSnapshot,
    last_uex_result: Option<UexQueryResult>,
    debug: DebugSnapshot,
    debug_logs: VecDeque<DebugLogEntry>,
    paused_debug_logs: VecDeque<DebugLogEntry>,
    mic_recording: bool,
    mic_rms: f32,

    // Tab 1: Cockpit inputs
    chat_input: String,

    // Tab 2: Controls (Steuerung) inputs
    ctrl_filter: String,
    ctrl_category_filter: String,
    ctrl_edit_id: String,
    ctrl_edit_name: String,
    ctrl_edit_category: String,
    ctrl_edit_description: String,
    ctrl_edit_keys: String,
    ctrl_edit_phrases: String,
    ctrl_edit_enabled: bool,
    ctrl_edit_dangerous: bool,

    // Tab 3: Fleet inputs
    fleet_add_input: String,

    // Tab 4: Pronunciation inputs & results
    pron_test_input: String,
    pron_test_original: String,
    pron_test_normalized: String,
    pron_new_pattern: String,
    pron_new_replacement: String,
    pron_new_is_regex: bool,
    pron_new_case_sensitive: bool,
    pron_builtin_filter: String,

    // Tab: Settings draft & Trade/UEX inputs
    settings_form: SettingsForm,
    settings_dirty: bool,
    trade_ui: TradeUiState,

    // Tab 6: Debug controls
    debug_inject_line: String,
    debug_log_level: LogLevelFilter,
    debug_log_filter: String,
    debug_logs_paused: bool,
}

impl CockpitApp {
    fn new(socket_path: PathBuf, egui_ctx: egui::Context) -> Self {
        let (ipc_tx, ipc_rx) = mpsc::channel();
        let default_safe = AppConfig::default().to_safe(Some(&socket_path));
        let settings_form = SettingsForm::from_safe(&default_safe);

        let mut app = Self {
            socket_path,
            egui_ctx,
            ipc_tx,
            ipc_rx,
            writer: None,
            active_conn_id: 0,
            connected: false,
            connecting: false,
            has_snapshot: false,
            disconnect_reason: None,
            last_ack: None,
            rendered_frames: 0,
            active_tab: Tab::Cockpit,
            settings_open: false,
            settings_section: SettingsSection::General,
            state: ShipState::default(),
            fleet: FleetSnapshot::default(),
            config: default_safe,
            tts: TtsStatus::default(),
            chat: VecDeque::with_capacity(64),
            user_pron_rules: Vec::new(),
            builtin_pron_rules: Vec::new(),
            controls: ControlsSnapshot::default(),
            uex: UexStatusSnapshot::default(),
            last_uex_result: None,
            debug: DebugSnapshot::default(),
            debug_logs: VecDeque::with_capacity(256),
            paused_debug_logs: VecDeque::new(),
            mic_recording: false,
            mic_rms: 0.0,
            chat_input: String::new(),
            ctrl_filter: String::new(),
            ctrl_category_filter: String::new(),
            ctrl_edit_id: String::new(),
            ctrl_edit_name: String::new(),
            ctrl_edit_category: "Benutzer".to_string(),
            ctrl_edit_description: String::new(),
            ctrl_edit_keys: String::new(),
            ctrl_edit_phrases: String::new(),
            ctrl_edit_enabled: true,
            ctrl_edit_dangerous: false,
            fleet_add_input: String::new(),
            pron_test_input: DEFAULT_PRON_SAMPLE.to_string(),
            pron_test_original: String::new(),
            pron_test_normalized: String::new(),
            pron_new_pattern: String::new(),
            pron_new_replacement: String::new(),
            pron_new_is_regex: false,
            pron_new_case_sensitive: false,
            pron_builtin_filter: String::new(),
            settings_form,
            settings_dirty: false,
            trade_ui: TradeUiState::default(),
            debug_inject_line: String::new(),
            debug_log_level: LogLevelFilter::All,
            debug_log_filter: String::new(),
            debug_logs_paused: false,
        };

        app.trigger_connect(false);
        app
    }

    fn trigger_connect(&mut self, start_daemon: bool) {
        if self.connecting {
            return;
        }
        self.active_conn_id = self.active_conn_id.saturating_add(1);
        self.connecting = true;
        self.connected = false;
        self.writer = None;
        self.disconnect_reason = None;
        spawn_ipc_connection(
            self.active_conn_id,
            self.socket_path.clone(),
            self.ipc_tx.clone(),
            self.egui_ctx.clone(),
            start_daemon,
        );
    }

    fn send_cmd(&mut self, cmd: ClientCommand) {
        if let Some(writer) = self.writer.as_mut() {
            if let Err(err) = writer.write_json_line(&cmd) {
                self.connected = false;
                self.connecting = false;
                self.writer = None;
                self.disconnect_reason = Some(format!("IPC-Senden fehlgeschlagen: {err}"));
                self.last_ack = Some((false, format!("Verbindung unterbrochen: {err}")));
            }
        } else {
            self.last_ack = Some((
                false,
                "Nicht mit dem Daemon verbunden. Bitte zuerst verbinden.".into(),
            ));
        }
    }

    fn drain_ipc_updates(&mut self) {
        while let Ok(msg) = self.ipc_rx.try_recv() {
            match msg {
                IpcUpdate::Connected { conn_id, writer } => {
                    if conn_id != self.active_conn_id {
                        continue;
                    }
                    self.writer = Some(writer);
                    self.connected = true;
                    self.connecting = false;
                    self.disconnect_reason = None;
                }
                IpcUpdate::Disconnected { conn_id, reason } => {
                    if conn_id != self.active_conn_id {
                        continue;
                    }
                    self.writer = None;
                    self.connected = false;
                    self.connecting = false;
                    self.mic_recording = false;
                    self.mic_rms = 0.0;
                    self.disconnect_reason = Some(reason);
                }
                IpcUpdate::Event { conn_id, event } => {
                    if conn_id != self.active_conn_id {
                        continue;
                    }
                    self.apply_daemon_event(event);
                }
            }
        }
    }

    fn apply_daemon_event(&mut self, event: DaemonEvent) {
        match event {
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
            } => {
                self.state = state;
                self.fleet = fleet;
                self.config = config;
                if !self.has_snapshot || !self.settings_dirty {
                    self.settings_form = SettingsForm::from_safe(&self.config);
                    self.settings_dirty = false;
                }
                if !self.has_snapshot {
                    self.trade_ui.include_illegal = self.config.uex.include_illegal;
                    self.trade_ui.avoid_outposts = self.config.uex.avoid_outposts;
                    if !self.config.uex.default_star_system.is_empty() {
                        self.trade_ui.route_system = self.config.uex.default_star_system.clone();
                        self.trade_ui.price_system = self.config.uex.default_star_system.clone();
                    }
                    if self.config.uex.default_budget_auec > 0 {
                        self.trade_ui.budget_text = self.config.uex.default_budget_auec.to_string();
                    }
                }
                self.has_snapshot = true;
                self.tts = tts;

                self.chat.clear();
                for entry in chat {
                    self.push_chat(entry);
                }

                self.user_pron_rules = user_pron_rules;
                self.builtin_pron_rules = builtin_pron_rules;
                self.controls = controls;
                self.uex = uex;
                self.last_uex_result = last_uex_result;
                self.debug = debug;

                self.debug_logs.clear();
                self.paused_debug_logs.clear();
                for log_entry in debug_logs {
                    self.push_debug_log(log_entry);
                }

                self.mic_recording = mic_recording;
                if !mic_recording {
                    self.mic_rms = 0.0;
                }
            }
            DaemonEvent::StateUpdated { state } => {
                self.state = state;
            }
            DaemonEvent::FleetUpdated { fleet } => {
                self.fleet = fleet;
            }
            DaemonEvent::ConfigUpdated { config } => {
                self.config = config;
                if !self.settings_dirty {
                    self.settings_form = SettingsForm::from_safe(&self.config);
                }
            }
            DaemonEvent::GameEventEmitted { game_event } => {
                let duplicate = self.state.recent_events.back().is_some_and(|last| {
                    last.timestamp == game_event.timestamp
                        && last.kind == game_event.kind
                        && last.summary == game_event.summary
                });
                if !duplicate {
                    if self.state.recent_events.len() >= 20 {
                        self.state.recent_events.pop_front();
                    }
                    self.state.recent_events.push_back(game_event);
                }
            }
            DaemonEvent::ChatEntryAdded { entry } => {
                self.push_chat(entry);
            }
            DaemonEvent::ChatCleared => {
                self.chat.clear();
            }
            DaemonEvent::TtsStatusChanged { tts } => {
                self.tts = tts;
            }
            DaemonEvent::MicLevel { recording, rms } => {
                self.mic_recording = recording;
                self.mic_rms = if recording { rms } else { 0.0 };
            }
            DaemonEvent::PronRulesUpdated { user_rules } => {
                self.user_pron_rules = user_rules;
            }
            DaemonEvent::PronTestResult {
                original,
                normalized,
            } => {
                self.pron_test_original = original;
                self.pron_test_normalized = normalized;
            }
            DaemonEvent::ControlsUpdated { controls } => {
                self.controls = controls;
            }
            DaemonEvent::UexStatusUpdated { uex } => {
                self.uex = uex;
            }
            DaemonEvent::UexQueryResult { result } => {
                match result.payload {
                    UexQueryPayload::Routes { .. } => self.trade_ui.sub_tab = TradeSubTab::Routes,
                    _ => self.trade_ui.sub_tab = TradeSubTab::Prices,
                }
                self.last_uex_result = Some(result);
            }
            DaemonEvent::ControlAuditAdded { entry } => {
                let dup = self.controls.audit_log.last().is_some_and(|last| {
                    last.ts == entry.ts
                        && last.action_id == entry.action_id
                        && last.detail == entry.detail
                });
                if !dup {
                    if self.controls.audit_log.len() >= 120 {
                        self.controls.audit_log.remove(0);
                    }
                    self.controls.audit_log.push(entry);
                }
            }
            DaemonEvent::DebugLogAdded { entry } => {
                if self.debug_logs_paused {
                    if self.paused_debug_logs.len() >= MAX_PAUSED_LOGS {
                        self.paused_debug_logs.pop_front();
                    }
                    self.paused_debug_logs.push_back(entry);
                } else {
                    self.push_debug_log(entry);
                }
            }
            DaemonEvent::DebugLogsCleared => {
                self.debug_logs.clear();
                self.paused_debug_logs.clear();
            }
            DaemonEvent::DebugMetricsUpdated { debug } => {
                self.debug = debug;
            }
            DaemonEvent::CommandAck { ok, message } => {
                self.last_ack = Some((ok, message));
            }
            DaemonEvent::DaemonShuttingDown => {
                self.connected = false;
                self.connecting = false;
                self.writer = None;
                self.mic_recording = false;
                self.mic_rms = 0.0;
                self.disconnect_reason = Some("Daemon wurde beendet.".into());
            }
        }
    }

    fn push_chat(&mut self, entry: ChatEntry) {
        if self.chat.len() >= MAX_CHAT_ENTRIES {
            self.chat.pop_front();
        }
        self.chat.push_back(entry);
    }

    fn push_debug_log(&mut self, entry: DebugLogEntry) {
        if self.debug_logs.len() >= MAX_DEBUG_LOGS {
            self.debug_logs.pop_front();
        }
        self.debug_logs.push_back(entry);
    }

    fn copilot_title(&self) -> &str {
        let name = self.config.copilot.name.trim();
        if name.is_empty() { "CORE-SC" } else { name }
    }
}

// ---------------------------------------------------------------------------
// eframe::App Implementation (STRICT 0-FPS IDLE — ZERO request_repaint!)
// ---------------------------------------------------------------------------

impl eframe::App for CockpitApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.rendered_frames = self.rendered_frames.saturating_add(1);
        self.drain_ipc_updates();

        // 1. Top Panel: Status bar, quick controls, tab selector, disconnect/ack banners
        egui::TopBottomPanel::top("core_top_panel")
            .frame(
                egui::Frame::default()
                    .fill(BG_CARD)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                self.render_top_panel(ui);
            });

        // Close dedicated Settings menu on Escape
        if self.settings_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.settings_open = false;
        }

        // 2. Cockpit-only SidePanel (telemetry) & bottom input bar
        if !self.settings_open && self.active_tab == Tab::Cockpit {
            egui::SidePanel::left("cockpit_telemetry_panel")
                .default_width(310.0)
                .min_width(265.0)
                .max_width(430.0)
                .resizable(true)
                .frame(
                    egui::Frame::default()
                        .fill(BG_DEEP)
                        .inner_margin(Margin::same(12)),
                )
                .show(ctx, |ui| {
                    self.render_telemetry_sidebar(ui);
                });

            egui::TopBottomPanel::bottom("cockpit_input_bar")
                .frame(
                    egui::Frame::default()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .inner_margin(Margin::symmetric(14, 10)),
                )
                .show(ctx, |ui| {
                    self.render_chat_input_bar(ui);
                });
        }

        // 3. Central Panel: dedicated Settings menu OR active main tab
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(BG_DEEP)
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                if self.settings_open {
                    self.render_settings_menu(ui);
                } else {
                    match self.active_tab {
                        Tab::Cockpit => self.render_cockpit_chat(ui),
                        Tab::Trade => self.render_trade_tab(ui),
                        Tab::Controls => self.render_controls_tab(ui),
                        Tab::Fleet => self.render_fleet_tab(ui),
                        Tab::Events => self.render_events_tab(ui),
                        Tab::Pronunciation => self.render_pronunciation_tab(ui),
                        Tab::Debug => self.render_debug_tab(ui, ctx),
                    }
                }
            });
    }
}
