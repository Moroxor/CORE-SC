//! Strictly dumb, strictly event-driven (0-FPS idle) native `eframe`/`egui` Cockpit GUI client.
//!
//! Architectural guarantees:
//! - Zero AI logic, zero TTS loading, zero `Game.log` access, zero `cpal` audio inside this module.
//! - Communicates exclusively with `cora-sc daemon` over `crate::ipc::IpcStream` (NDJSON).
//! - ZERO `ctx.request_repaint()` / `ctx.request_repaint_after(...)` calls inside `eframe::App::update()`.
//! - ZERO `ui.spinner()` widgets and ZERO ticking uptime clocks.
//! - Background socket reader thread blocks on `BufReader::read_line` (0% CPU) and wakes `egui`
//!   ONLY when a real `DaemonEvent` or connection-state change arrives.

use crate::config::{AppConfig, SafeConfig};
use crate::controls::{ControlAuditEntry, ControlsSnapshot, ShipAction};
use crate::fleet::FleetSnapshot;
use crate::ipc::{
    ChatEntry, ClientCommand, ConfigPatch, DaemonEvent, DebugLogEntry, DebugSnapshot, IpcStream,
    TtsStatus, is_daemon_running,
};
use crate::log_parser::ShipState;
use crate::pronunciation::PronRule;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use std::collections::VecDeque;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Shadow-Monarch Cockpit Color Palette
// ---------------------------------------------------------------------------

const BG_DEEP: Color32 = Color32::from_rgb(0x0B, 0x0B, 0x14);
const BG_CARD: Color32 = Color32::from_rgb(0x13, 0x13, 0x22);
const BG_ELEVATED: Color32 = Color32::from_rgb(0x1B, 0x1B, 0x30);
const BG_HOVER: Color32 = Color32::from_rgb(0x25, 0x25, 0x44);
const BG_WELL: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x1B);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x2B, 0x28, 0x48);

const ACCENT_VIOLET: Color32 = Color32::from_rgb(0x7C, 0x4D, 0xFF);
const ACCENT_INDIGO: Color32 = Color32::from_rgb(0x5E, 0x35, 0xB1);
const ACCENT_CYAN: Color32 = Color32::from_rgb(0x26, 0xC6, 0xDA);
const COLOR_EMERALD: Color32 = Color32::from_rgb(0x4C, 0xAF, 0x50);
const COLOR_AMBER: Color32 = Color32::from_rgb(0xFF, 0xB3, 0x00);
const COLOR_RED: Color32 = Color32::from_rgb(0xEF, 0x53, 0x50);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xEA, 0xEA, 0xF5);
const TEXT_MUTED: Color32 = Color32::from_rgb(0x9A, 0x9A, 0xB8);
const TEXT_DEBUG: Color32 = Color32::from_rgb(0xA7, 0x8B, 0xFA);

const DEFAULT_PRON_SAMPLE: &str = "Deine Drake Vulture hat 14 SCU RMC bei CRU-L4 wegen Salvage-Desync verloren – 42k aUEC futsch, dann CTD in 4.10.0.";
const MAX_CHAT_ENTRIES: usize = 500;
const MAX_DEBUG_LOGS: usize = 1000;
const MAX_PAUSED_LOGS: usize = 500;

// ---------------------------------------------------------------------------
// Public Entrypoint
// ---------------------------------------------------------------------------

pub fn run_gui(socket_path: PathBuf) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cora-SC — Star Citizen Cockpit Co-Pilot")
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([920.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Cora-SC",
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
// Theme Configuration
// ---------------------------------------------------------------------------

fn apply_shadow_monarch_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();

    visuals.panel_fill = BG_DEEP;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_WELL;
    visuals.faint_bg_color = BG_ELEVATED;
    visuals.code_bg_color = BG_WELL;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.selection.bg_fill = ACCENT_INDIGO;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.hyperlink_color = ACCENT_CYAN;
    visuals.warn_fg_color = COLOR_AMBER;
    visuals.error_fg_color = COLOR_RED;

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_VIOLET);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = ACCENT_INDIGO;
    visuals.widgets.active.weak_bg_fill = ACCENT_INDIGO;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_VIOLET);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.widgets.open.bg_fill = BG_HOVER;
    visuals.widgets.open.weak_bg_fill = BG_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT_VIOLET);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = Margin::same(12);
    style.spacing.indent = 16.0;
    style.interaction.tooltip_delay = 0.35;

    ctx.set_style(style);
}

// ---------------------------------------------------------------------------
// UI Helper Primitives
// ---------------------------------------------------------------------------

fn card_frame() -> egui::Frame {
    egui::Frame::default()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
}

fn tinted_card(fill: Color32, border: Color32) -> egui::Frame {
    egui::Frame::default()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
}

fn color_alpha(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

fn pill_badge(ui: &mut egui::Ui, text: &str, accent: Color32) -> egui::Response {
    let inner = egui::Frame::default()
        .fill(color_alpha(accent, 34))
        .stroke(Stroke::new(1.0_f32, color_alpha(accent, 140)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(accent));
        });
    inner.response
}

fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(14.0).strong().color(ACCENT_CYAN));
    ui.add_space(2.0);
}

fn kv_line(ui: &mut egui::Ui, label: &str, value: &str, value_color: Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(label).size(12.0).color(TEXT_MUTED));
        ui.label(RichText::new(value).size(12.5).strong().color(value_color));
    });
}

fn accent_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(ACCENT_INDIGO)
        .stroke(Stroke::new(1.0_f32, ACCENT_VIOLET))
        .corner_radius(CornerRadius::same(6))
}

fn danger_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(Color32::from_rgb(0x8E, 0x24, 0x24))
        .stroke(Stroke::new(1.0_f32, COLOR_RED))
        .corner_radius(CornerRadius::same(6))
}

fn subtle_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(TEXT_PRIMARY))
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(6))
}

// ---------------------------------------------------------------------------
// Tabs, Filters, Forms & IPC Channel Messages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Cockpit,
    Controls,
    Fleet,
    Events,
    Pronunciation,
    Settings,
    Debug,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogLevelFilter {
    All,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevelFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }

    fn matches(self, level: &str) -> bool {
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

#[derive(Debug, Clone)]
struct SettingsForm {
    pilot_name: String,
    game_log: String,
    copilot_name: String,
    sarcasm_level: u8,
    proactive_enabled: bool,
    proactive_cooldown_secs: u64,
    salvage_alerts_enabled: bool,
    response_length: String,
    system_prompt: String,
    custom_instructions: String,
    llm_provider: String,
    new_api_key: String,
    gemini_models_csv: String,
    openai_base_url: String,
    openai_model: String,
    openai_stt_model: String,
    new_openai_api_key: String,
    tts_enabled: bool,
    tts_backend: String,
    new_google_tts_api_key: String,
    tts_google_voice: String,
    tts_google_speaking_rate: f32,
    tts_google_monthly_char_cap: u64,
    tts_language: String,
    tts_voice: String,
    tts_threads: usize,
    tts_quantize: bool,
    tts_volume: f32,
    radio_beep: bool,
    controls_enabled: bool,
    controls_backend: String,
    controls_dry_run: bool,
    controls_require_pilot_seat: bool,
    controls_block_dangerous: bool,
    controls_test_delay_ms: u64,
}

impl SettingsForm {
    fn from_safe(cfg: &SafeConfig) -> Self {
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
        }
    }

    fn into_patch(&self) -> ConfigPatch {
        let models: Vec<String> = self
            .gemini_models_csv
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let trimmed_key = self.new_api_key.trim();
        let trimmed_openai_key = self.new_openai_api_key.trim();
        let trimmed_google_tts_key = self.new_google_tts_api_key.trim();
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
        }
    }
}

enum IpcUpdate {
    Connected { conn_id: u64, writer: IpcStream },
    Event { conn_id: u64, event: DaemonEvent },
    Disconnected { conn_id: u64, reason: String },
}

// ---------------------------------------------------------------------------
// Event-Driven Background Socket Reader (0% CPU idle, reactive wakeup)
// ---------------------------------------------------------------------------

fn spawn_daemon_process(socket_path: &Path) -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("Binary-Pfad nicht ermittelbar: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    #[cfg(unix)]
    if socket_path != crate::config::default_socket_path() {
        cmd.arg("--socket").arg(socket_path);
    }
    #[cfg(not(unix))]
    let _ = socket_path;
    cmd.arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Daemon konnte nicht gestartet werden: {e}"))
}

fn spawn_ipc_connection(
    conn_id: u64,
    socket_path: PathBuf,
    tx: Sender<IpcUpdate>,
    ctx: egui::Context,
    start_daemon: bool,
) {
    let _ = thread::Builder::new()
        .name(format!("cora-gui-ipc-{conn_id}"))
        .spawn(move || {
            if start_daemon && !is_daemon_running(&socket_path) {
                if let Err(err) = spawn_daemon_process(&socket_path) {
                    let _ = tx.send(IpcUpdate::Disconnected {
                        conn_id,
                        reason: err,
                    });
                    ctx.request_repaint();
                    return;
                }
            }

            let stream = if start_daemon {
                let mut connected = None;
                let mut last_err = String::new();
                for _ in 0..25 {
                    match IpcStream::connect(&socket_path) {
                        Ok(s) => {
                            connected = Some(s);
                            break;
                        }
                        Err(e) => {
                            last_err = e.to_string();
                            thread::sleep(Duration::from_millis(160));
                        }
                    }
                }
                match connected {
                    Some(s) => s,
                    None => {
                        let _ = tx.send(IpcUpdate::Disconnected {
                            conn_id,
                            reason: format!(
                                "Daemon gestartet, aber Socket nicht erreichbar: {last_err}"
                            ),
                        });
                        ctx.request_repaint();
                        return;
                    }
                }
            } else {
                match IpcStream::connect(&socket_path) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tx.send(IpcUpdate::Disconnected {
                            conn_id,
                            reason: format!(
                                "Kein laufender Daemon auf {} ({e})",
                                socket_path.display()
                            ),
                        });
                        ctx.request_repaint();
                        return;
                    }
                }
            };

            let writer = match stream.try_clone() {
                Ok(w) => w,
                Err(e) => {
                    let _ = tx.send(IpcUpdate::Disconnected {
                        conn_id,
                        reason: format!("Socket-Clone fehlgeschlagen: {e}"),
                    });
                    ctx.request_repaint();
                    return;
                }
            };

            if tx.send(IpcUpdate::Connected { conn_id, writer }).is_err() {
                return;
            }
            ctx.request_repaint();

            // Blocking read_line loop: sleeps in the kernel at 0% CPU until the daemon pushes a line.
            let mut reader = stream.into_line_reader();
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = tx.send(IpcUpdate::Disconnected {
                            conn_id,
                            reason: "Daemon hat die Verbindung getrennt.".into(),
                        });
                        ctx.request_repaint();
                        break;
                    }
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<DaemonEvent>(trimmed) {
                            Ok(event) => {
                                let shutting_down =
                                    matches!(event, DaemonEvent::DaemonShuttingDown);
                                if tx.send(IpcUpdate::Event { conn_id, event }).is_err() {
                                    break;
                                }
                                ctx.request_repaint();
                                if shutting_down {
                                    break;
                                }
                            }
                            Err(err) => {
                                tracing::warn!("Ungültige IPC-Nachricht ignoriert: {err}");
                            }
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(IpcUpdate::Disconnected {
                            conn_id,
                            reason: format!("Socket-Verbindung verloren: {err}"),
                        });
                        ctx.request_repaint();
                        break;
                    }
                }
            }
        });
}

// ---------------------------------------------------------------------------
// Main Application State
// ---------------------------------------------------------------------------

struct CockpitApp {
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

    // Active UI tab
    active_tab: Tab,

    // Mirrored read-only state from Daemon
    state: ShipState,
    fleet: FleetSnapshot,
    config: SafeConfig,
    tts: TtsStatus,
    chat: VecDeque<ChatEntry>,
    user_pron_rules: Vec<PronRule>,
    builtin_pron_rules: Vec<PronRule>,
    controls: ControlsSnapshot,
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

    // Tab 5: Settings draft
    settings_form: SettingsForm,
    settings_dirty: bool,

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
            state: ShipState::default(),
            fleet: FleetSnapshot::default(),
            config: default_safe,
            tts: TtsStatus::default(),
            chat: VecDeque::with_capacity(64),
            user_pron_rules: Vec::new(),
            builtin_pron_rules: Vec::new(),
            controls: ControlsSnapshot::default(),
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
                self.has_snapshot = true;
                self.tts = tts;

                self.chat.clear();
                for entry in chat {
                    self.push_chat(entry);
                }

                self.user_pron_rules = user_pron_rules;
                self.builtin_pron_rules = builtin_pron_rules;
                self.controls = controls;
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
        if name.is_empty() { "Cora-SC" } else { name }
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
        egui::TopBottomPanel::top("cora_top_panel")
            .frame(
                egui::Frame::default()
                    .fill(BG_CARD)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                self.render_top_panel(ui);
            });

        // 2. Cockpit-only SidePanel (telemetry) & bottom input bar
        if self.active_tab == Tab::Cockpit {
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

        // 3. Central Panel: active tab content
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(BG_DEEP)
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| match self.active_tab {
                Tab::Cockpit => self.render_cockpit_chat(ui),
                Tab::Controls => self.render_controls_tab(ui),
                Tab::Fleet => self.render_fleet_tab(ui),
                Tab::Events => self.render_events_tab(ui),
                Tab::Pronunciation => self.render_pronunciation_tab(ui),
                Tab::Settings => self.render_settings_tab(ui),
                Tab::Debug => self.render_debug_tab(ui, ctx),
            });
    }
}

// ---------------------------------------------------------------------------
// Top Panel (Status, Telemetry Strip, Quick Controls, Tab Bar)
// ---------------------------------------------------------------------------

impl CockpitApp {
    fn render_top_panel(&mut self, ui: &mut egui::Ui) {
        // Row 1a: Identity, Connection Pill & Right-Aligned Quick Controls
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(self.copilot_title())
                    .size(18.0)
                    .strong()
                    .color(ACCENT_VIOLET),
            );
            ui.label(RichText::new("COCKPIT").size(10.5).strong().color(TEXT_MUTED));
            ui.add_space(6.0);

            // Connection pill
            if self.connected {
                let text = if self.debug.daemon_pid > 0 {
                    format!("● Verbunden (PID {})", self.debug.daemon_pid)
                } else {
                    "● Verbunden".to_string()
                };
                pill_badge(ui, &text, COLOR_EMERALD);
            } else if self.connecting {
                pill_badge(ui, "● Verbinde…", COLOR_AMBER);
            } else {
                pill_badge(ui, "● Getrennt", COLOR_RED);
            }

            // Quick controls pushed cleanly to the right
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(self.connected, danger_button("⏹ Stopp"))
                    .on_hover_text("Laufende Sprachausgabe sofort abbrechen")
                    .clicked()
                {
                    self.send_cmd(ClientCommand::StopAudio);
                }

                let mut tts_on = self.config.tts.enabled;
                if ui
                    .add_enabled(self.connected, egui::Checkbox::new(&mut tts_on, "TTS"))
                    .changed()
                {
                    self.config.tts.enabled = tts_on;
                    self.settings_form.tts_enabled = tts_on;
                    self.send_cmd(ClientCommand::SetTtsEnabled { enabled: tts_on });
                }

                let mut proactive_on = self.config.copilot.proactive_enabled;
                if ui
                    .add_enabled(
                        self.connected,
                        egui::Checkbox::new(&mut proactive_on, "Proaktiv"),
                    )
                    .changed()
                {
                    self.config.copilot.proactive_enabled = proactive_on;
                    self.settings_form.proactive_enabled = proactive_on;
                    self.send_cmd(ClientCommand::SetProactive {
                        enabled: proactive_on,
                    });
                }

                let mut controls_on = self.config.controls.enabled;
                if ui
                    .add_enabled(
                        self.connected,
                        egui::Checkbox::new(&mut controls_on, "Steuerung"),
                    )
                    .on_hover_text("Schiffssteuerung per Sprachbefehl & LLM Tool-Calling ein-/ausschalten")
                    .changed()
                {
                    self.config.controls.enabled = controls_on;
                    self.settings_form.controls_enabled = controls_on;
                    self.send_cmd(ClientCommand::SetControlsEnabled {
                        enabled: controls_on,
                    });
                }
            });
        });

        ui.add_space(4.0);

        // Row 1b: Live Ship, Seat, Location, TTS & Controls Status Pills
        ui.horizontal_wrapped(|ui| {
            pill_badge(ui, &self.state.current_ship, ACCENT_CYAN);
            if self.state.in_pilot_seat {
                pill_badge(ui, "Pilotensitz", COLOR_EMERALD);
            } else {
                pill_badge(ui, "Nicht am Steuer", TEXT_MUTED);
            }
            pill_badge(ui, &format!("Ort: {}", self.state.location), TEXT_PRIMARY);

            // TTS status pill (static text/badge — NEVER ui.spinner()!)
            let (tts_label, tts_color) = self.format_tts_badge();
            let tts_resp = pill_badge(ui, &tts_label, tts_color);
            if !self.tts.detail.trim().is_empty() {
                tts_resp.on_hover_text(&self.tts.detail);
            }

            // Controls status pill
            let (ctrl_label, ctrl_color) = self.format_controls_badge();
            let ctrl_resp = pill_badge(ui, &ctrl_label, ctrl_color);
            if !self.controls.backend_status.detail.trim().is_empty() {
                ctrl_resp.on_hover_text(&self.controls.backend_status.detail);
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);

        // Row 2: 7 Tabs
        ui.horizontal_wrapped(|ui| {
            let tabs = [
                (Tab::Cockpit, "Cockpit".to_string()),
                (
                    Tab::Controls,
                    if self.controls.actions.is_empty() {
                        "Steuerung".to_string()
                    } else {
                        format!("Steuerung ({})", self.controls.actions.len())
                    },
                ),
                (
                    Tab::Fleet,
                    if self.fleet.entries.is_empty() {
                        "Flotte".to_string()
                    } else {
                        format!("Flotte ({})", self.fleet.entries.len())
                    },
                ),
                (
                    Tab::Events,
                    if self.state.recent_events.is_empty() {
                        "Events".to_string()
                    } else {
                        format!("Events ({})", self.state.recent_events.len())
                    },
                ),
                (Tab::Pronunciation, "Aussprache".to_string()),
                (
                    Tab::Settings,
                    if self.settings_dirty {
                        "Einstellungen *".to_string()
                    } else {
                        "Einstellungen".to_string()
                    },
                ),
                (Tab::Debug, "Debug".to_string()),
            ];

            for (tab, label) in tabs {
                let selected = self.active_tab == tab;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(13.0)
                        .strong()
                        .color(if selected {
                            Color32::WHITE
                        } else {
                            TEXT_MUTED
                        }),
                )
                .fill(if selected {
                    ACCENT_INDIGO
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(if selected {
                    Stroke::new(1.0_f32, ACCENT_VIOLET)
                } else {
                    Stroke::new(1.0_f32, Color32::TRANSPARENT)
                })
                .corner_radius(CornerRadius::same(6));

                if ui.add(btn).clicked() {
                    self.active_tab = tab;
                }
            }
        });

        // Disconnected banner (manual reconnect only — zero polling!)
        if !self.connected {
            ui.add_space(8.0);
            tinted_card(color_alpha(COLOR_RED, 28), COLOR_RED).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let msg = if self.connecting {
                        "Verbindung zum Cora-SC-Daemon wird hergestellt…".to_string()
                    } else {
                        self.disconnect_reason.clone().unwrap_or_else(|| {
                            format!(
                                "Getrennt vom Daemon ({}).",
                                self.socket_path.display()
                            )
                        })
                    };
                    ui.label(RichText::new("⚠").strong().color(COLOR_RED));
                    ui.label(RichText::new(msg).color(TEXT_PRIMARY));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.connecting,
                                accent_button("Daemon starten & verbinden"),
                            )
                            .clicked()
                        {
                            self.trigger_connect(true);
                        }
                        if ui
                            .add_enabled(!self.connecting, subtle_button("Neu verbinden"))
                            .clicked()
                        {
                            self.trigger_connect(false);
                        }
                    });
                });
            });
        }

        // Last CommandAck toast banner (manual dismiss — zero timers!)
        if let Some((ok, msg)) = self.last_ack.clone() {
            ui.add_space(6.0);
            let accent = if ok { COLOR_EMERALD } else { COLOR_RED };
            tinted_card(color_alpha(accent, 22), color_alpha(accent, 140)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if ok { "✓" } else { "✕" })
                            .strong()
                            .color(accent),
                    );
                    ui.label(RichText::new(msg).size(12.5).color(TEXT_PRIMARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("✕").clicked() {
                            self.last_ack = None;
                        }
                    });
                });
            });
        }
    }

    fn format_tts_badge(&self) -> (String, Color32) {
        if !self.tts.enabled && !self.config.tts.enabled {
            return ("TTS: Aus".to_string(), TEXT_MUTED);
        }
        let is_cloud = self.tts.active_backend == "google_cloud"
            || (self.tts.active_backend.is_empty()
                && self.config.has_google_tts_api_key
                && self.config.tts.backend != "pocket");
        if is_cloud {
            let v_raw = if self.tts.google_voice.is_empty() {
                self.config.tts.google_voice.as_str()
            } else {
                self.tts.google_voice.as_str()
            };
            let short = crate::tts::google_cloud::short_voice_label(v_raw);
            return match self.tts.state.as_str() {
                "speaking" => (format!("● Spricht · Cloud/{short}"), ACCENT_VIOLET),
                "error" => ("TTS: Fehler".to_string(), COLOR_RED),
                _ => (format!("Bereit · Cloud/{short}"), COLOR_EMERALD),
            };
        }
        let lang = if self.tts.language.is_empty() {
            self.config.tts.language.as_str()
        } else {
            self.tts.language.as_str()
        };
        let voice = if self.tts.voice.is_empty() {
            self.config.tts.voice.as_str()
        } else {
            self.tts.voice.as_str()
        };
        let quant = if self.tts.quantize { "INT8" } else { "FP32" };

        match self.tts.state.as_str() {
            "loading" => (format!("TTS: Lädt… ({lang}/{voice})"), COLOR_AMBER),
            "speaking" => (format!("● Spricht · {voice}"), ACCENT_VIOLET),
            "error" => ("TTS: Fehler".to_string(), COLOR_RED),
            "ready" => (format!("Bereit · {lang}/{voice} · {quant}"), COLOR_EMERALD),
            _ => {
                if !self.tts.enabled {
                    ("TTS: Aus".to_string(), TEXT_MUTED)
                } else {
                    (format!("TTS: Standby · {lang}/{voice} · {quant}"), TEXT_MUTED)
                }
            }
        }
    }

    fn format_controls_badge(&self) -> (String, Color32) {
        if !self.config.controls.enabled {
            return ("Steuerung: Aus".to_string(), TEXT_MUTED);
        }
        if self.config.controls.dry_run || self.controls.backend_status.active_backend == "dry_run" {
            return ("Steuerung: Dry-Run".to_string(), COLOR_AMBER);
        }
        match self.controls.backend_status.active_backend.as_str() {
            "uinput" => ("Steuerung: uinput".to_string(), COLOR_EMERALD),
            "ydotool" => ("Steuerung: ydotool".to_string(), ACCENT_CYAN),
            _ => ("Steuerung: Kein Backend".to_string(), COLOR_RED),
        }
    }
}

// ---------------------------------------------------------------------------
// Tab 1: Cockpit (Live Telemetry Sidebar + Funk & Chat + Bottom Input Bar)
// ---------------------------------------------------------------------------

impl CockpitApp {
    fn render_telemetry_sidebar(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("telemetry_sidebar_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                card_frame().show(ui, |ui| {
                    section_title(ui, "Live Telemetrie");
                    ui.separator();
                    ui.add_space(4.0);

                    // Pilot & Build
                    kv_line(ui, "Pilot:", &self.state.player, TEXT_PRIMARY);
                    kv_line(
                        ui,
                        "Build:",
                        &format!("{} ({})", self.state.branch, self.state.build),
                        TEXT_MUTED,
                    );

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Ship & Pilot Seat
                    kv_line(ui, "Schiff:", &self.state.current_ship, ACCENT_CYAN);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Status:").size(12.0).color(TEXT_MUTED));
                        if self.state.in_pilot_seat {
                            pill_badge(ui, "Im Pilotensitz", COLOR_EMERALD);
                        } else {
                            pill_badge(ui, "Nicht am Steuer", TEXT_MUTED);
                        }
                    });

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Location & Jurisdiction
                    kv_line(ui, "Position:", &self.state.location, TEXT_PRIMARY);
                    kv_line(ui, "Jurisdiction:", &self.state.jurisdiction, TEXT_MUTED);

                    ui.add_space(4.0);
                    // Sector Badges
                    ui.horizontal_wrapped(|ui| {
                        match self.state.armistice_zone {
                            Some(true) => {
                                pill_badge(ui, "Armistice Zone", COLOR_EMERALD);
                            }
                            Some(false) => {
                                pill_badge(ui, "Waffen scharf", COLOR_RED);
                            }
                            None => {
                                pill_badge(ui, "Zone unbekannt", TEXT_MUTED);
                            }
                        }
                        match self.state.monitored_space {
                            Some(true) => {
                                pill_badge(ui, "Monitored", ACCENT_CYAN);
                            }
                            Some(false) => {
                                pill_badge(ui, "Unmonitored", COLOR_AMBER);
                            }
                            None => {
                                pill_badge(ui, "Überwachung ?", TEXT_MUTED);
                            }
                        }
                    });

                    ui.add_space(6.0);
                    // Quantum Target
                    let (qt_text, qt_color) = match (&self.state.quantum_target, self.state.quantum_in_transit) {
                        (Some(dest), true) => (format!("Unterwegs → {dest}"), ACCENT_VIOLET),
                        (Some(dest), false) => (dest.clone(), ACCENT_CYAN),
                        (None, _) => ("Keins".to_string(), TEXT_MUTED),
                    };
                    kv_line(ui, "Quantum-Ziel:", &qt_text, qt_color);

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Active Contracts
                    ui.label(RichText::new("Aktive Aufträge").size(12.0).strong().color(TEXT_MUTED));
                    if self.state.active_contracts.is_empty() {
                        ui.label(RichText::new("  Keine").size(12.0).color(TEXT_MUTED));
                    } else {
                        for contract in &self.state.active_contracts {
                            ui.label(
                                RichText::new(format!("• {contract}"))
                                    .size(12.0)
                                    .color(TEXT_PRIMARY),
                            );
                        }
                    }

                    ui.add_space(6.0);

                    // Active Objectives
                    ui.label(
                        RichText::new("Aktive Missionsziele")
                            .size(12.0)
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    if self.state.active_objectives.is_empty() {
                        ui.label(RichText::new("  Keine").size(12.0).color(TEXT_MUTED));
                    } else {
                        for obj in &self.state.active_objectives {
                            ui.label(
                                RichText::new(format!("• {obj}"))
                                    .size(12.0)
                                    .color(TEXT_PRIMARY),
                            );
                        }
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Salvage Check + inline Mute/Alert toggle & Reset button
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Salvage-Check")
                                .size(12.0)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(self.connected, egui::Button::new("Reset").small())
                                .on_hover_text("Salvage-Desync-Zähler zurücksetzen")
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::ResetSalvage);
                            }
                            let mut salvage_on = self.config.copilot.salvage_alerts_enabled;
                            if ui
                                .add_enabled(
                                    self.connected,
                                    egui::Checkbox::new(&mut salvage_on, "Ansage"),
                                )
                                .on_hover_text(
                                    "Proaktive Warn-Ansage bei vom Server verworfenem Salvage-Material ein-/ausschalten",
                                )
                                .changed()
                            {
                                self.config.copilot.salvage_alerts_enabled = salvage_on;
                                self.settings_form.salvage_alerts_enabled = salvage_on;
                                self.send_cmd(ClientCommand::SetSalvageAlerts {
                                    enabled: salvage_on,
                                });
                            }
                        });
                    });
                    if self.state.salvage_lost_count > 0 {
                        ui.label(
                            RichText::new(format!(
                                "{}× verworfen ({} Einheiten)",
                                self.state.salvage_lost_count, self.state.salvage_lost_units
                            ))
                            .size(12.5)
                            .strong()
                            .color(if self.state.salvage_lost_count >= 3 {
                                COLOR_RED
                            } else {
                                COLOR_AMBER
                            }),
                        );
                    } else {
                        ui.label(
                            RichText::new("Keine Auffälligkeiten")
                                .size(12.0)
                                .color(COLOR_EMERALD),
                        );
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Client Status
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Client-Status:").size(12.0).color(TEXT_MUTED));
                        if self.state.session_crashed {
                            pill_badge(ui, "CRASHED", COLOR_RED);
                        } else {
                            pill_badge(ui, "Online", COLOR_EMERALD);
                        }
                    });
                });
            });
    }

    fn render_cockpit_chat(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            section_title(ui, "Funk & Chat");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} Einträge", self.chat.len()))
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
            });
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical()
            .id_salt("cockpit_chat_scroll")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.chat.is_empty() {
                    card_frame().show(ui, |ui| {
                        ui.label(
                            RichText::new("Funkkanal bereit.")
                                .size(14.0)
                                .strong()
                                .color(ACCENT_CYAN),
                        );
                        ui.label(
                            RichText::new(
                                "Schreibe unten eine Nachricht oder drücke 'Funk starten' für Push-to-Talk. Live-Events aus Star Citizen erscheinen hier automatisch.",
                            )
                            .color(TEXT_MUTED),
                        );
                    });
                    return;
                }

                for entry in &self.chat {
                    render_chat_entry(ui, entry);
                    ui.add_space(6.0);
                }
            });
    }

    fn render_chat_input_bar(&mut self, ui: &mut egui::Ui) {
        let mut send_now = false;

        // Row 1: Text input + Send button
        ui.horizontal(|ui| {
            let input_width = (ui.available_width() - 96.0).max(160.0);
            let resp = ui.add_enabled(
                self.connected,
                egui::TextEdit::singleline(&mut self.chat_input)
                    .hint_text("Nachricht oder Frage an Co-Pilot senden… (Enter)")
                    .desired_width(input_width),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                send_now = true;
                resp.request_focus();
            }
            if ui
                .add_enabled(
                    self.connected && !self.chat_input.trim().is_empty(),
                    accent_button("Senden"),
                )
                .clicked()
            {
                send_now = true;
            }
        });

        if send_now {
            let text = self.chat_input.trim().to_string();
            if !text.is_empty() {
                self.chat_input.clear();
                self.send_cmd(ClientCommand::SendText { text });
            }
        }

        ui.add_space(6.0);

        // Row 2: Big Push-to-Talk Toggle, RMS Meter (when recording), Clear History
        ui.horizontal(|ui| {
            let ptt_btn = if self.mic_recording {
                egui::Button::new(
                    RichText::new("⏹ Aufnahme senden")
                        .size(13.5)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(COLOR_RED)
                .stroke(Stroke::new(1.5_f32, Color32::from_rgb(0xFF, 0x8A, 0x80)))
                .corner_radius(CornerRadius::same(8))
                .min_size(egui::vec2(175.0, 32.0))
            } else {
                egui::Button::new(
                    RichText::new("🎙 Funk starten")
                        .size(13.5)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(ACCENT_INDIGO)
                .stroke(Stroke::new(1.5_f32, ACCENT_VIOLET))
                .corner_radius(CornerRadius::same(8))
                .min_size(egui::vec2(175.0, 32.0))
            };

            if ui.add_enabled(self.connected, ptt_btn).clicked() {
                self.send_cmd(ClientCommand::PttToggle);
            }

            if self.mic_recording {
                ui.add_space(8.0);
                // Scale RMS (typically 0.01..0.25 for mic speech) into a readable 0.0..1.0 bar.
                // NEVER call .animate(true) on ProgressBar (that forces 60 FPS repaints!).
                let scaled = (self.mic_rms * 4.5).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(scaled)
                        .desired_width(190.0)
                        .text(format!("Aufnahme · {:.0}%", scaled * 100.0)),
                );
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(self.connected, subtle_button("Verlauf leeren"))
                    .clicked()
                {
                    self.send_cmd(ClientCommand::ClearHistory);
                }
            });
        });
    }
}

fn render_chat_entry(ui: &mut egui::Ui, entry: &ChatEntry) {
    let (tag_color, fill, border, tag_text) = match entry.sender.as_str() {
        "pilot" => (
            ACCENT_VIOLET,
            Color32::from_rgb(0x18, 0x15, 0x2D),
            color_alpha(ACCENT_VIOLET, 130),
            if entry.label.is_empty() {
                "Pilot"
            } else {
                entry.label.as_str()
            },
        ),
        "copilot" => (
            ACCENT_CYAN,
            Color32::from_rgb(0x12, 0x1A, 0x2B),
            color_alpha(ACCENT_CYAN, 130),
            if entry.label.is_empty() {
                "Co-Pilot"
            } else {
                entry.label.as_str()
            },
        ),
        "event" => (
            COLOR_AMBER,
            Color32::from_rgb(0x1D, 0x19, 0x15),
            color_alpha(COLOR_AMBER, 110),
            if entry.label.is_empty() {
                "Telemetrie"
            } else {
                entry.label.as_str()
            },
        ),
        "action" => {
            let accent = match entry.label.as_str() {
                "Gesperrt" => COLOR_RED,
                "Dry-Run" => COLOR_AMBER,
                _ => COLOR_EMERALD,
            };
            (
                accent,
                color_alpha(accent, 22),
                color_alpha(accent, 130),
                if entry.label.is_empty() {
                    "Steuerung"
                } else {
                    entry.label.as_str()
                },
            )
        }
        "error" => (
            COLOR_RED,
            Color32::from_rgb(0x26, 0x13, 0x18),
            color_alpha(COLOR_RED, 140),
            if entry.label.is_empty() {
                "Fehler"
            } else {
                entry.label.as_str()
            },
        ),
        _ => (
            TEXT_MUTED,
            BG_CARD,
            BORDER_SUBTLE,
            if entry.label.is_empty() {
                "System"
            } else {
                entry.label.as_str()
            },
        ),
    };

    tinted_card(fill, border).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            pill_badge(ui, tag_text, tag_color);
            if !entry.timestamp.is_empty() {
                ui.label(
                    RichText::new(&entry.timestamp)
                        .size(11.0)
                        .monospace()
                        .color(TEXT_MUTED),
                );
            }
            if !entry.meta.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(&entry.meta)
                            .size(11.0)
                            .monospace()
                            .color(TEXT_MUTED),
                    );
                });
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new(&entry.text).size(13.5).color(TEXT_PRIMARY));
    });
}

// ---------------------------------------------------------------------------
// Tab 2: Steuerung (Input-Backend, Sicherheits-Guards, Aktionen, Makros, Audit-Log)
// ---------------------------------------------------------------------------

impl CockpitApp {
    fn render_controls_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("controls_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Status & Safety Control Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        section_title(ui, "Schiffssteuerung & Input-Backend");
                        ui.add_space(8.0);
                        let (badge_lbl, badge_col) = self.format_controls_badge();
                        pill_badge(ui, &badge_lbl, badge_col);
                        if self.controls.backend_status.uinput_available {
                            pill_badge(ui, "/dev/uinput: bereit", COLOR_EMERALD);
                        } else {
                            pill_badge(ui, "/dev/uinput: —", TEXT_MUTED);
                        }
                        if self.controls.backend_status.ydotool_available {
                            pill_badge(ui, "ydotool: bereit", ACCENT_CYAN);
                        } else {
                            pill_badge(ui, "ydotool: —", TEXT_MUTED);
                        }
                    });

                    if !self.controls.backend_status.detail.is_empty() {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(&self.controls.backend_status.detail)
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Instant safety & mode toggles
                    ui.horizontal_wrapped(|ui| {
                        let mut enabled = self.config.controls.enabled;
                        if ui
                            .add_enabled(
                                self.connected,
                                egui::Checkbox::new(&mut enabled, "Steuerung aktiv (Master)"),
                            )
                            .changed()
                        {
                            self.config.controls.enabled = enabled;
                            self.settings_form.controls_enabled = enabled;
                            self.send_cmd(ClientCommand::SetControlsEnabled { enabled });
                        }

                        ui.add_space(10.0);
                        let mut dry_run = self.config.controls.dry_run;
                        if ui
                            .add_enabled(
                                self.connected,
                                egui::Checkbox::new(&mut dry_run, "Dry-Run (nur simulieren)"),
                            )
                            .on_hover_text(
                                "Simuliert & protokolliert alle Tastendrücke ohne echte Eingaben ans Spiel zu senden",
                            )
                            .changed()
                        {
                            self.config.controls.dry_run = dry_run;
                            self.settings_form.controls_dry_run = dry_run;
                            self.send_cmd(ClientCommand::SetControlsDryRun { enabled: dry_run });
                        }

                        ui.add_space(10.0);
                        let mut pilot_seat = self.config.controls.require_pilot_seat;
                        if ui
                            .add_enabled(
                                self.connected,
                                egui::Checkbox::new(&mut pilot_seat, "Nur im Pilotensitz"),
                            )
                            .on_hover_text(
                                "Blockiert Sprach-/CLI-Befehle, solange Game.log keinen aktiven Pilotensitz meldet",
                            )
                            .changed()
                        {
                            self.config.controls.require_pilot_seat = pilot_seat;
                            self.settings_form.controls_require_pilot_seat = pilot_seat;
                            self.send_cmd(ClientCommand::SetControlsRequirePilotSeat {
                                enabled: pilot_seat,
                            });
                        }

                        ui.add_space(10.0);
                        let mut block_danger = self.config.controls.block_dangerous;
                        if ui
                            .add_enabled(
                                self.connected,
                                egui::Checkbox::new(
                                    &mut block_danger,
                                    "Gefährliche Befehle sperren & loggen",
                                ),
                            )
                            .on_hover_text(
                                "Blockiert & protokolliert Self-Destruct, Eject, Exit Seat sowie Backspace / Alt+Y",
                            )
                            .changed()
                        {
                            self.config.controls.block_dangerous = block_danger;
                            self.settings_form.controls_block_dangerous = block_danger;
                            self.send_cmd(ClientCommand::SetControlsBlockDangerous {
                                enabled: block_danger,
                            });
                        }
                    });

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Backend-Auswahl:").color(TEXT_MUTED));
                        let mut backend_sel = self.config.controls.backend.clone();
                        let cur_lbl = match backend_sel.as_str() {
                            "uinput" => "uinput (nativ Linux)",
                            "ydotool" => "ydotool (Daemon)",
                            "dry_run" => "Dry-Run (Simulation)",
                            _ => "Auto (uinput → ydotool)",
                        };
                        let mut changed_backend = false;
                        egui::ComboBox::from_id_salt("controls_tab_backend_combo")
                            .selected_text(cur_lbl)
                            .width(210.0)
                            .show_ui(ui, |ui| {
                                for (val, lbl) in [
                                    ("auto", "Auto (uinput → ydotool)"),
                                    ("uinput", "uinput (nativ Linux)"),
                                    ("ydotool", "ydotool (Daemon)"),
                                    ("dry_run", "Dry-Run (Simulation)"),
                                ] {
                                    if ui
                                        .selectable_value(&mut backend_sel, val.to_string(), lbl)
                                        .changed()
                                    {
                                        changed_backend = true;
                                    }
                                }
                            });
                        if changed_backend && self.connected {
                            self.config.controls.backend = backend_sel.clone();
                            self.settings_form.controls_backend = backend_sel.clone();
                            self.send_cmd(ClientCommand::SetControlsBackend {
                                backend: backend_sel,
                            });
                        }

                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(format!(
                                "Test-Verzögerung: {} ms (in Einstellungen anpassbar) · Primär: LLM Tool-Calling · Fallback: Lokaler Phrasen-Matcher",
                                self.config.controls.test_delay_ms
                            ))
                            .size(11.5)
                            .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(10.0);

                // 2. Action / Macro Editor Card (controls.toml)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Aktion / Makro erstellen oder anpassen (controls.toml)");
                    ui.label(
                        RichText::new(
                            "Syntax: N · LAlt+N · Hold:B:500 · F5*3 · Makro: LAlt+N; wait:250; N; wait:150; L (evdev-Scancodes; alle Standard-Tasten sind QWERTZ-identisch, Y/Z ggf. beachten).",
                        )
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);

                    egui::Grid::new("controls_editor_grid")
                        .num_columns(4)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("ID:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_id)
                                    .hint_text("z. B. cargo_doors oder landing_gear")
                                    .desired_width(210.0),
                            );
                            ui.label(RichText::new("Name:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_name)
                                    .hint_text("z. B. Frachtrampe öffnen")
                                    .desired_width(240.0),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Tasten / Makro:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_keys)
                                    .hint_text("z. B. LAlt+N; wait:250; N")
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(210.0),
                            );
                            ui.label(RichText::new("Kategorie:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_category)
                                    .hint_text("Benutzer / Flug & Landung / Makros")
                                    .desired_width(240.0),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Sprach-Phrasen:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_phrases)
                                    .hint_text("kommagetrennt, z. B. rampe auf, frachtraum öffnen")
                                    .desired_width(210.0),
                            );
                            ui.label(RichText::new("Beschreibung:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_description)
                                    .hint_text("Kurzinfo für das LLM & Cockpit")
                                    .desired_width(240.0),
                            );
                            ui.end_row();
                        });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.ctrl_edit_enabled, "Aktiv");
                        ui.checkbox(&mut self.ctrl_edit_dangerous, "Als gefährlich markieren");

                        let can_save = self.connected
                            && !self.ctrl_edit_id.trim().is_empty()
                            && !self.ctrl_edit_name.trim().is_empty()
                            && !self.ctrl_edit_keys.trim().is_empty();
                        if ui.add_enabled(can_save, accent_button("Speichern")).clicked() {
                            let phrases: Vec<String> = self
                                .ctrl_edit_phrases
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            self.send_cmd(ClientCommand::ControlUpsertAction {
                                id: self.ctrl_edit_id.trim().to_string(),
                                name: self.ctrl_edit_name.trim().to_string(),
                                category: self.ctrl_edit_category.trim().to_string(),
                                description: self.ctrl_edit_description.trim().to_string(),
                                keys: self.ctrl_edit_keys.trim().to_string(),
                                phrases,
                                enabled: self.ctrl_edit_enabled,
                                dangerous: self.ctrl_edit_dangerous,
                            });
                        }
                        if ui.add(subtle_button("Formular leeren")).clicked() {
                            self.ctrl_edit_id.clear();
                            self.ctrl_edit_name.clear();
                            self.ctrl_edit_category = "Benutzer".to_string();
                            self.ctrl_edit_description.clear();
                            self.ctrl_edit_keys.clear();
                            self.ctrl_edit_phrases.clear();
                            self.ctrl_edit_enabled = true;
                            self.ctrl_edit_dangerous = false;
                        }
                    });
                });

                ui.add_space(10.0);

                // 3. Action Catalog Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        section_title(ui, "Aktions-Katalog");
                        ui.add_space(6.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ctrl_filter)
                                .hint_text("ID, Name, Taste oder Phrase suchen…")
                                .desired_width(240.0),
                        );
                        if !self.ctrl_filter.is_empty() && ui.small_button("✕").clicked() {
                            self.ctrl_filter.clear();
                        }
                    });

                    ui.add_space(4.0);
                    let categories = [
                        "",
                        "Flug & Landung",
                        "Antrieb & Quantum",
                        "Systeme & Start",
                        "Energieverteilung",
                        "Schilde",
                        "Sensoren & Kampf",
                        "Makros",
                        "Benutzer",
                    ];
                    ui.horizontal_wrapped(|ui| {
                        for cat in categories {
                            let selected = self.ctrl_category_filter == cat;
                            let lbl = if cat.is_empty() { "Alle" } else { cat };
                            let btn = egui::Button::new(
                                RichText::new(lbl).size(11.5).color(if selected {
                                    Color32::WHITE
                                } else {
                                    TEXT_MUTED
                                }),
                            )
                            .fill(if selected { ACCENT_INDIGO } else { BG_ELEVATED })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected { ACCENT_VIOLET } else { BORDER_SUBTLE },
                            ))
                            .corner_radius(CornerRadius::same(5));
                            if ui.add(btn).clicked() {
                                self.ctrl_category_filter = cat.to_string();
                            }
                        }
                    });

                    ui.add_space(6.0);

                    let needle = self.ctrl_filter.trim().to_lowercase();
                    let cat_filter = self.ctrl_category_filter.clone();
                    let actions_snapshot: Vec<ShipAction> = self
                        .controls
                        .actions
                        .iter()
                        .filter(|a| {
                            if !cat_filter.is_empty() && a.category != cat_filter {
                                return false;
                            }
                            if needle.is_empty() {
                                return true;
                            }
                            a.id.to_lowercase().contains(&needle)
                                || a.name.to_lowercase().contains(&needle)
                                || a.keys.to_lowercase().contains(&needle)
                                || a.category.to_lowercase().contains(&needle)
                                || a.phrases
                                    .iter()
                                    .any(|p| p.to_lowercase().contains(&needle))
                        })
                        .cloned()
                        .collect();

                    let mut toggle_cmd: Option<(String, bool)> = None;
                    let mut trigger_cmd: Option<String> = None;
                    let mut edit_target: Option<ShipAction> = None;
                    let mut reset_cmd: Option<String> = None;
                    let mut delete_cmd: Option<String> = None;

                    egui::ScrollArea::vertical()
                        .id_salt("controls_catalog_scroll")
                        .max_height(330.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("controls_catalog_grid")
                                .striped(true)
                                .num_columns(6)
                                .spacing([12.0, 6.0])
                                .min_col_width(40.0)
                                .show(ui, |ui| {
                                    ui.label(RichText::new("An").strong().color(TEXT_MUTED));
                                    ui.label(RichText::new("Aktion").strong().color(TEXT_MUTED));
                                    ui.label(RichText::new("Kategorie").strong().color(TEXT_MUTED));
                                    ui.label(RichText::new("Keybind").strong().color(TEXT_MUTED));
                                    ui.label(
                                        RichText::new("Fallback-Phrasen")
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.label(RichText::new("Aktionen").strong().color(TEXT_MUTED));
                                    ui.end_row();

                                    for action in &actions_snapshot {
                                        let mut is_on = action.enabled;
                                        if ui
                                            .add_enabled(
                                                self.connected,
                                                egui::Checkbox::without_text(&mut is_on),
                                            )
                                            .changed()
                                        {
                                            toggle_cmd = Some((action.id.clone(), is_on));
                                        }

                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(&action.name)
                                                        .strong()
                                                        .color(if action.enabled {
                                                            TEXT_PRIMARY
                                                        } else {
                                                            TEXT_MUTED
                                                        }),
                                                );
                                                if action.overridden {
                                                    pill_badge(ui, "Angepasst", COLOR_AMBER);
                                                } else if !action.builtin {
                                                    pill_badge(ui, "Eigen", ACCENT_VIOLET);
                                                }
                                                if action.dangerous {
                                                    pill_badge(ui, "Gefährlich", COLOR_RED);
                                                }
                                            });
                                            ui.label(
                                                RichText::new(&action.id)
                                                    .size(11.0)
                                                    .monospace()
                                                    .color(TEXT_MUTED),
                                            );
                                        });

                                        pill_badge(ui, &action.category, ACCENT_VIOLET);
                                        pill_badge(ui, &action.keys, ACCENT_CYAN);

                                        let phrases_preview = if action.phrases.is_empty() {
                                            "—".to_string()
                                        } else {
                                            let joined = action.phrases.join(", ");
                                            if joined.chars().count() > 36 {
                                                let cut: String = joined.chars().take(35).collect();
                                                format!("{cut}…")
                                            } else {
                                                joined
                                            }
                                        };
                                        let p_lbl = ui.label(
                                            RichText::new(phrases_preview)
                                                .size(11.5)
                                                .color(TEXT_MUTED),
                                        );
                                        if !action.phrases.is_empty() {
                                            p_lbl.on_hover_text(action.phrases.join(", "));
                                        }

                                        ui.horizontal(|ui| {
                                            if ui
                                                .add_enabled(
                                                    self.connected,
                                                    egui::Button::new("Test").small(),
                                                )
                                                .on_hover_text(format!(
                                                    "Löst '{}' nach {} ms aus",
                                                    action.name,
                                                    self.config.controls.test_delay_ms
                                                ))
                                                .clicked()
                                            {
                                                trigger_cmd = Some(action.id.clone());
                                            }
                                            if ui.small_button("Bearbeiten").clicked() {
                                                edit_target = Some(action.clone());
                                            }
                                            if action.builtin && action.overridden {
                                                if ui
                                                    .add_enabled(
                                                        self.connected,
                                                        egui::Button::new("Reset").small(),
                                                    )
                                                    .clicked()
                                                {
                                                    reset_cmd = Some(action.id.clone());
                                                }
                                            } else if !action.builtin
                                                && ui
                                                    .add_enabled(
                                                        self.connected,
                                                        egui::Button::new("Löschen").small(),
                                                    )
                                                    .clicked()
                                            {
                                                delete_cmd = Some(action.id.clone());
                                            }
                                        });
                                        ui.end_row();
                                    }
                                });
                        });

                    if let Some((action_id, enabled)) = toggle_cmd {
                        self.send_cmd(ClientCommand::ControlSetActionEnabled { action_id, enabled });
                    }
                    if let Some(action_id) = trigger_cmd {
                        let delay = if self.config.controls.dry_run
                            || self.config.controls.backend == "dry_run"
                        {
                            0
                        } else {
                            self.config.controls.test_delay_ms
                        };
                        self.send_cmd(ClientCommand::ControlTrigger {
                            action_id,
                            repeat: None,
                            delay_ms: delay,
                        });
                    }
                    if let Some(a) = edit_target {
                        self.ctrl_edit_id = a.id;
                        self.ctrl_edit_name = a.name;
                        self.ctrl_edit_category = a.category;
                        self.ctrl_edit_description = a.description;
                        self.ctrl_edit_keys = a.keys;
                        self.ctrl_edit_phrases = a.phrases.join(", ");
                        self.ctrl_edit_enabled = a.enabled;
                        self.ctrl_edit_dangerous = a.dangerous;
                    }
                    if let Some(action_id) = reset_cmd {
                        self.send_cmd(ClientCommand::ControlResetAction { action_id });
                    }
                    if let Some(action_id) = delete_cmd {
                        self.send_cmd(ClientCommand::ControlDeleteAction { action_id });
                    }
                });

                ui.add_space(10.0);

                // 4. Control & Security Audit Log Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_title(ui, "Steuerungs- & Sicherheits-Protokoll (Audit-Log)");
                        ui.add_space(8.0);
                        pill_badge(
                            ui,
                            &format!("{} Einträge", self.controls.audit_log.len()),
                            TEXT_MUTED,
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    self.connected && !self.controls.audit_log.is_empty(),
                                    subtle_button("Protokoll leeren"),
                                )
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::ControlClearAudit);
                            }
                        });
                    });
                    ui.add_space(6.0);

                    if self.controls.audit_log.is_empty() {
                        ui.label(
                            RichText::new(
                                "Noch keine Steuerbefehle oder Sicherheits-Blockierungen protokolliert.",
                            )
                            .color(TEXT_MUTED),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("controls_audit_scroll")
                            .max_height(210.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Grid::new("controls_audit_grid")
                                    .striped(true)
                                    .num_columns(6)
                                    .spacing([12.0, 5.0])
                                    .min_col_width(55.0)
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("Zeit").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Quelle").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Status").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Aktion").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Tasten").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Detail").strong().color(TEXT_MUTED));
                                        ui.end_row();

                                        for entry in self.controls.audit_log.iter().rev() {
                                            render_audit_row(ui, entry);
                                        }
                                    });
                            });
                    }
                });
            });
    }
}

fn render_audit_row(ui: &mut egui::Ui, entry: &ControlAuditEntry) {
    let (status_lbl, status_col) = match entry.outcome.as_str() {
        "executed" => ("Ausgeführt", COLOR_EMERALD),
        "dry_run" => ("Dry-Run", COLOR_AMBER),
        "blocked" => ("Blockiert", COLOR_RED),
        _ => ("Fehler", COLOR_RED),
    };
    ui.label(RichText::new(&entry.ts).monospace().color(TEXT_MUTED));
    pill_badge(ui, &entry.source.to_uppercase(), ACCENT_VIOLET);
    pill_badge(ui, status_lbl, status_col);
    ui.label(RichText::new(&entry.action_name).strong().color(TEXT_PRIMARY));
    ui.label(
        RichText::new(&entry.keys_summary)
            .monospace()
            .color(ACCENT_CYAN),
    );
    ui.label(RichText::new(&entry.detail).size(12.0).color(TEXT_PRIMARY));
    ui.end_row();
}

// ---------------------------------------------------------------------------
// Tab 3: Flotte
// ---------------------------------------------------------------------------

impl CockpitApp {
    fn render_fleet_tab(&mut self, ui: &mut egui::Ui) {
        let entitlements = self
            .fleet
            .asop_entitlements
            .or(self.state.asop_entitlements);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                section_title(ui, "Hangar & Flotte");
                ui.add_space(8.0);
                let ent_text = entitlements
                    .map(|n| format!("ASOP-Entitlements: {n}"))
                    .unwrap_or_else(|| "ASOP-Entitlements: —".to_string());
                pill_badge(ui, &ent_text, ACCENT_CYAN);
                pill_badge(
                    ui,
                    &format!("Erkannte Schiffe: {}", self.fleet.entries.len()),
                    ACCENT_VIOLET,
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, accent_button("Logs neu scannen"))
                        .clicked()
                    {
                        self.send_cmd(ClientCommand::FleetScan);
                    }
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            // Add manual ship row
            let mut add_now = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Schiff hinzufügen:").color(TEXT_MUTED));
                let resp = ui.add_enabled(
                    self.connected,
                    egui::TextEdit::singleline(&mut self.fleet_add_input)
                        .hint_text("z. B. Drake Vulture, RSI Zeus Mk II CL")
                        .desired_width(280.0),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    add_now = true;
                }
                if ui
                    .add_enabled(
                        self.connected && !self.fleet_add_input.trim().is_empty(),
                        subtle_button("Hinzufügen"),
                    )
                    .clicked()
                {
                    add_now = true;
                }
            });
            if add_now {
                let ship = self.fleet_add_input.trim().to_string();
                if !ship.is_empty() {
                    self.fleet_add_input.clear();
                    self.send_cmd(ClientCommand::FleetAdd { ship });
                }
            }
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.fleet.entries.is_empty() {
                ui.label(
                    RichText::new(
                        "Noch keine Schiffe in der Flotte. Klicke oben auf 'Logs neu scannen' oder füge manuell ein Schiff hinzu.",
                    )
                    .color(TEXT_MUTED),
                );
                return;
            }

            let mut ship_to_ignore: Option<String> = None;

            egui::ScrollArea::vertical()
                .id_salt("fleet_table_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("fleet_table_grid")
                        .striped(true)
                        .num_columns(6)
                        .spacing([18.0, 8.0])
                        .min_col_width(50.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("#").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Schiff").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Quelle").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Events").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Zuletzt").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Aktion").strong().color(TEXT_MUTED));
                            ui.end_row();

                            for (idx, entry) in self.fleet.entries.iter().enumerate() {
                                ui.label(
                                    RichText::new(format!("{}", idx + 1))
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );
                                ui.label(RichText::new(&entry.name).strong().color(TEXT_PRIMARY));
                                let src_color = if entry.source == "Game.log" {
                                    ACCENT_CYAN
                                } else {
                                    ACCENT_VIOLET
                                };
                                pill_badge(ui, &entry.source, src_color);

                                let ev_str = entry
                                    .events
                                    .map(|n| n.to_string())
                                    .unwrap_or_else(|| "—".to_string());
                                ui.label(RichText::new(ev_str).monospace().color(TEXT_PRIMARY));
                                ui.label(
                                    RichText::new(&entry.last_seen)
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );

                                if ui
                                    .add_enabled(
                                        self.connected,
                                        egui::Button::new("Ausblenden").small(),
                                    )
                                    .clicked()
                                {
                                    ship_to_ignore = Some(entry.name.clone());
                                }
                                ui.end_row();
                            }
                        });
                });

            if let Some(ship) = ship_to_ignore {
                self.send_cmd(ClientCommand::FleetIgnore { ship });
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Tab 3: Events
// ---------------------------------------------------------------------------

impl CockpitApp {
    fn render_events_tab(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section_title(ui, "Live Game.log Events");
                ui.add_space(8.0);
                pill_badge(
                    ui,
                    &format!("Aktuelle Events: {}", self.state.recent_events.len()),
                    ACCENT_CYAN,
                );
                pill_badge(
                    ui,
                    &format!("Geparste Zeilen: {}", self.debug.parsed_lines),
                    TEXT_MUTED,
                );
                pill_badge(
                    ui,
                    &format!("Treffer gesamt: {}", self.debug.matched_events),
                    ACCENT_VIOLET,
                );
            });
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.state.recent_events.is_empty() {
                ui.label(
                    RichText::new(
                        "Noch keine Star-Citizen-Events in dieser Session empfangen. Im Tab 'Debug' kannst du jederzeit Test-Szenarien injizieren.",
                    )
                    .color(TEXT_MUTED),
                );
                return;
            }

            egui::ScrollArea::vertical()
                .id_salt("events_list_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("events_table_grid")
                        .striped(true)
                        .num_columns(5)
                        .spacing([14.0, 8.0])
                        .min_col_width(60.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Zeit").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Typ").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Prio").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Proaktiv").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Beschreibung").strong().color(TEXT_MUTED));
                            ui.end_row();

                            for ev in self.state.recent_events.iter().rev() {
                                let (prio_label, prio_color) = match ev.priority {
                                    3.. => ("HOCH", COLOR_RED),
                                    2 => ("MITTEL", COLOR_AMBER),
                                    _ => ("INFO", ACCENT_CYAN),
                                };
                                ui.label(
                                    RichText::new(&ev.timestamp)
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );
                                pill_badge(ui, &ev.kind, prio_color);
                                pill_badge(ui, prio_label, prio_color);
                                ui.label(
                                    RichText::new(if ev.proactive { "Ja" } else { "—" }).color(
                                        if ev.proactive {
                                            COLOR_EMERALD
                                        } else {
                                            TEXT_MUTED
                                        },
                                    ),
                                );
                                ui.label(RichText::new(&ev.summary).color(TEXT_PRIMARY));
                                ui.end_row();
                            }
                        });
                });
        });
    }
}

// ---------------------------------------------------------------------------
// Tab 4: Aussprache (Live Tester, User Rules, Built-in Rules)
// ---------------------------------------------------------------------------

impl CockpitApp {
    fn render_pronunciation_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("pronunciation_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Live Tester Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Aussprache-Live-Tester");
                    ui.label(
                        RichText::new(
                            "Prüft die phonetische Umwandlung vor Pocket TTS. Der Cockpit-Chat bleibt davon unberührt.",
                        )
                        .size(12.0)
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);

                    ui.add(
                        egui::TextEdit::multiline(&mut self.pron_test_input)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        let non_empty = !self.pron_test_input.trim().is_empty();
                        if ui
                            .add_enabled(
                                self.connected && non_empty,
                                subtle_button("Vorschau"),
                            )
                            .clicked()
                        {
                            self.send_cmd(ClientCommand::PronTest {
                                text: self.pron_test_input.clone(),
                                speak: false,
                            });
                        }
                        if ui
                            .add_enabled(
                                self.connected && non_empty,
                                accent_button("Mit Stimme testen"),
                            )
                            .clicked()
                        {
                            self.send_cmd(ClientCommand::PronTest {
                                text: self.pron_test_input.clone(),
                                speak: true,
                            });
                        }
                    });

                    if !self.pron_test_original.is_empty() || !self.pron_test_normalized.is_empty()
                    {
                        ui.add_space(8.0);
                        ui.columns(2, |cols| {
                            tinted_card(BG_WELL, BORDER_SUBTLE).show(&mut cols[0], |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new("Original (HUD)")
                                        .size(11.5)
                                        .strong()
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(&self.pron_test_original)
                                        .size(13.0)
                                        .color(TEXT_PRIMARY),
                                );
                            });
                            tinted_card(BG_WELL, color_alpha(ACCENT_CYAN, 130)).show(
                                &mut cols[1],
                                |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new("TTS-Ausgabe (Phonetik)")
                                            .size(11.5)
                                            .strong()
                                            .color(ACCENT_CYAN),
                                    );
                                    ui.add_space(3.0);
                                    ui.label(
                                        RichText::new(&self.pron_test_normalized)
                                            .size(13.0)
                                            .strong()
                                            .color(ACCENT_CYAN),
                                    );
                                },
                            );
                        });
                    }
                });

                ui.add_space(10.0);

                // 2. User Rules Card (pronunciation.toml)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Eigene Regeln (pronunciation.toml)");
                    ui.label(
                        RichText::new(
                            "Eigene Regeln haben Vorrang vor den eingebauten Standardregeln.",
                        )
                        .size(12.0)
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Muster:").color(TEXT_MUTED));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.pron_new_pattern)
                                .hint_text("z. B. BMM oder (?i)\\bPolaris\\b")
                                .desired_width(210.0),
                        );
                        ui.label(RichText::new("Aussprache:").color(TEXT_MUTED));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.pron_new_replacement)
                                .hint_text("z. B. Banu Handelsschiff")
                                .desired_width(210.0),
                        );
                        ui.checkbox(&mut self.pron_new_is_regex, "Regex");
                        ui.checkbox(&mut self.pron_new_case_sensitive, "Groß/Klein");

                        let can_add = self.connected
                            && !self.pron_new_pattern.trim().is_empty()
                            && !self.pron_new_replacement.trim().is_empty();
                        if ui.add_enabled(can_add, accent_button("Hinzufügen")).clicked() {
                            let pattern = self.pron_new_pattern.trim().to_string();
                            let replacement = self.pron_new_replacement.trim().to_string();
                            let is_regex = self.pron_new_is_regex;
                            let case_sensitive = self.pron_new_case_sensitive;
                            self.pron_new_pattern.clear();
                            self.pron_new_replacement.clear();
                            self.send_cmd(ClientCommand::PronAdd {
                                pattern,
                                replacement,
                                is_regex,
                                case_sensitive,
                            });
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    if self.user_pron_rules.is_empty() {
                        ui.label(
                            RichText::new("Noch keine eigenen Ausspracheregeln definiert.")
                                .color(TEXT_MUTED),
                        );
                    } else {
                        let mut to_delete: Option<String> = None;
                        egui::Grid::new("user_pron_rules_grid")
                            .striped(true)
                            .num_columns(4)
                            .spacing([16.0, 6.0])
                            .min_col_width(70.0)
                            .show(ui, |ui| {
                                ui.label(RichText::new("Muster").strong().color(TEXT_MUTED));
                                ui.label(RichText::new("Aussprache").strong().color(TEXT_MUTED));
                                ui.label(RichText::new("Flags").strong().color(TEXT_MUTED));
                                ui.label(RichText::new("Aktion").strong().color(TEXT_MUTED));
                                ui.end_row();

                                for rule in &self.user_pron_rules {
                                    ui.label(
                                        RichText::new(&rule.pattern)
                                            .monospace()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.label(
                                        RichText::new(&rule.replacement).color(ACCENT_CYAN),
                                    );
                                    let flags = match (rule.is_regex, rule.case_sensitive) {
                                        (true, true) => "Regex · Case",
                                        (true, false) => "Regex",
                                        (false, true) => "Case",
                                        (false, false) => "Wort",
                                    };
                                    pill_badge(ui, flags, ACCENT_VIOLET);
                                    if ui
                                        .add_enabled(
                                            self.connected,
                                            egui::Button::new("Löschen").small(),
                                        )
                                        .clicked()
                                    {
                                        to_delete = Some(rule.pattern.clone());
                                    }
                                    ui.end_row();
                                }
                            });
                        if let Some(pattern) = to_delete {
                            self.send_cmd(ClientCommand::PronDelete { pattern });
                        }
                    }
                });

                ui.add_space(10.0);

                // 3. Built-in Rules (Collapsible + Searchable)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "Eingebaute Regeln ({})",
                            self.builtin_pron_rules.len()
                        ))
                        .size(14.0)
                        .strong()
                        .color(ACCENT_CYAN),
                    )
                    .id_salt("builtin_pron_rules_collapse")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Filter:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.pron_builtin_filter)
                                    .hint_text("Kategorie, Muster oder Aussprache suchen…")
                                    .desired_width(300.0),
                            );
                            if !self.pron_builtin_filter.is_empty()
                                && ui.small_button("✕").clicked()
                            {
                                self.pron_builtin_filter.clear();
                            }
                        });
                        ui.add_space(6.0);

                        let needle = self.pron_builtin_filter.trim().to_lowercase();
                        let filtered: Vec<&PronRule> = self
                            .builtin_pron_rules
                            .iter()
                            .filter(|r| {
                                needle.is_empty()
                                    || r.category.to_lowercase().contains(&needle)
                                    || r.pattern.to_lowercase().contains(&needle)
                                    || r.replacement.to_lowercase().contains(&needle)
                            })
                            .collect();

                        ui.label(
                            RichText::new(format!("{} Regeln angezeigt", filtered.len()))
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(4.0);

                        egui::ScrollArea::vertical()
                            .id_salt("builtin_pron_rules_scroll")
                            .max_height(320.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Grid::new("builtin_pron_rules_grid")
                                    .striped(true)
                                    .num_columns(3)
                                    .spacing([16.0, 5.0])
                                    .min_col_width(80.0)
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new("Kategorie").strong().color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            RichText::new("Muster").strong().color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            RichText::new("Aussprache")
                                                .strong()
                                                .color(TEXT_MUTED),
                                        );
                                        ui.end_row();

                                        for rule in filtered {
                                            pill_badge(ui, &rule.category, ACCENT_VIOLET);
                                            ui.label(
                                                RichText::new(&rule.pattern)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.label(
                                                RichText::new(&rule.replacement)
                                                    .size(12.5)
                                                    .color(ACCENT_CYAN),
                                            );
                                            ui.end_row();
                                        }
                                    });
                            });
                    });
                });
            });
    }
}

// ---------------------------------------------------------------------------
// Tab 5: Einstellungen
// ---------------------------------------------------------------------------

impl CockpitApp {
    fn render_settings_tab(&mut self, ui: &mut egui::Ui) {
        // Action Bar (Save / Reset)
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                section_title(ui, "Einstellungen");
                if self.settings_dirty {
                    pill_badge(ui, "Ungespeicherte Änderungen", COLOR_AMBER);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, accent_button("Speichern & Übernehmen"))
                        .clicked()
                    {
                        let patch = self.settings_form.into_patch();
                        self.settings_form.new_api_key.clear();
                        self.settings_form.new_openai_api_key.clear();
                        self.settings_form.new_google_tts_api_key.clear();
                        self.settings_dirty = false;
                        self.send_cmd(ClientCommand::UpdateConfig { patch });
                    }
                    if ui.add(subtle_button("Zurücksetzen")).clicked() {
                        self.settings_form = SettingsForm::from_safe(&self.config);
                        self.settings_dirty = false;
                    }
                });
            });
        });

        ui.add_space(10.0);

        egui::ScrollArea::vertical()
            .id_salt("settings_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Section 1: Pilot & Star Citizen
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Pilot & Star Citizen");
                    ui.add_space(4.0);

                    egui::Grid::new("settings_pilot_grid")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .min_col_width(180.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Pilot-Name").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.settings_form.pilot_name)
                                        .desired_width(340.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Game.log-Pfad").color(TEXT_MUTED));
                            ui.vertical(|ui| {
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(
                                            &mut self.settings_form.game_log,
                                        )
                                        .hint_text("Leer lassen für automatische Erkennung")
                                        .desired_width(520.0),
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                                ui.label(
                                    RichText::new(format!(
                                        "Aufgelöst: {}",
                                        self.config.resolved_game_log
                                    ))
                                    .size(11.5)
                                    .monospace()
                                    .color(TEXT_MUTED),
                                );
                            });
                            ui.end_row();
                        });
                });

                ui.add_space(10.0);

                // Section 2: Co-Pilot Persönlichkeit
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Co-Pilot & Verhalten");
                    ui.add_space(4.0);

                    egui::Grid::new("settings_copilot_grid")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .min_col_width(180.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Co-Pilot-Name").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(
                                        &mut self.settings_form.copilot_name,
                                    )
                                    .desired_width(340.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Sarkasmus-Level").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.settings_form.sarcasm_level,
                                        1..=10,
                                    )
                                    .text("/ 10"),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Proaktive Kommentare").color(TEXT_MUTED));
                            if ui
                                .checkbox(
                                    &mut self.settings_form.proactive_enabled,
                                    "Bei wichtigen Game.log-Events automatisch kommentieren",
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Salvage-Warn-Ansage").color(TEXT_MUTED));
                            if ui
                                .checkbox(
                                    &mut self.settings_form.salvage_alerts_enabled,
                                    "Warnung ansagen, wenn der Server Salvage-Material verwirft",
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Antwortlänge").color(TEXT_MUTED));
                            let len_lbl = match self.settings_form.response_length.as_str() {
                                "short" => "Kurz (1–2 Sätze · Gefecht)",
                                "detailed" => "Ausführlich (4–8 Sätze · Plaudermodus)",
                                _ => "Normal (2–5 Sätze · Ausgewogen)",
                            };
                            egui::ComboBox::from_id_salt("settings_response_length_combo")
                                .selected_text(len_lbl)
                                .width(280.0)
                                .show_ui(ui, |ui| {
                                    for (val, lbl) in [
                                        ("short", "Kurz (1–2 Sätze · Gefecht)"),
                                        ("normal", "Normal (2–5 Sätze · Ausgewogen)"),
                                        ("detailed", "Ausführlich (4–8 Sätze · Plaudermodus)"),
                                    ] {
                                        if ui
                                            .selectable_value(
                                                &mut self.settings_form.response_length,
                                                val.to_string(),
                                                lbl,
                                            )
                                            .changed()
                                        {
                                            self.settings_dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(RichText::new("Proaktiv-Cooldown").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::DragValue::new(
                                        &mut self.settings_form.proactive_cooldown_secs,
                                    )
                                    .range(0..=600)
                                    .suffix(" s"),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("System-Prompt (Persona)").color(TEXT_MUTED));
                            ui.vertical(|ui| {
                                if ui
                                    .add(
                                        egui::TextEdit::multiline(
                                            &mut self.settings_form.system_prompt,
                                        )
                                        .desired_rows(7)
                                        .desired_width(520.0)
                                        .hint_text(
                                            "Leer = eingebauter Standard-System-Prompt. Unterstützt Platzhalter: {pilot}, {bot}, {sarcasm}",
                                        ),
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .add(subtle_button("Standard-Vorlage laden"))
                                        .on_hover_text(
                                            "Lädt den eingebauten Standard-System-Prompt ins Textfeld zum Bearbeiten",
                                        )
                                        .clicked()
                                    {
                                        self.settings_form.system_prompt =
                                            crate::brain::DEFAULT_SYSTEM_PROMPT_TEMPLATE.to_string();
                                        self.settings_dirty = true;
                                    }
                                    if !self.settings_form.system_prompt.trim().is_empty()
                                        && ui
                                            .add(subtle_button("Auf Standard zurücksetzen"))
                                            .clicked()
                                    {
                                        self.settings_form.system_prompt.clear();
                                        self.settings_dirty = true;
                                    }
                                    if self.settings_form.system_prompt.trim().is_empty() {
                                        pill_badge(ui, "Standard aktiv", TEXT_MUTED);
                                    } else {
                                        pill_badge(ui, "Eigener System-Prompt", ACCENT_VIOLET);
                                    }
                                });
                                ui.label(
                                    RichText::new(
                                        "Antwortlänge, Tool-Calling (Schiffssteuerung) & Audio-Format bleiben automatisch geschützt angehängt.",
                                    )
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                                );
                            });
                            ui.end_row();

                            ui.label(RichText::new("Eigene Stil-Anweisung").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::multiline(
                                        &mut self.settings_form.custom_instructions,
                                    )
                                    .desired_rows(4)
                                    .desired_width(520.0)
                                    .hint_text("Optionale Zusatzregeln für Tonfall oder Fokus…"),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();
                        });
                });

                ui.add_space(10.0);

                // Section 3: KI-Backend (Multi-Provider: OpenAI/Groq & Gemini)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        section_title(ui, "KI-Backend (OpenAI / Groq & Gemini)");
                        ui.add_space(8.0);
                        if self.config.has_openai_api_key {
                            pill_badge(ui, "OpenAI/Groq: Bereit", COLOR_EMERALD);
                        } else {
                            pill_badge(ui, "OpenAI/Groq: Kein Key", TEXT_MUTED);
                        }
                        if self.config.has_api_key {
                            pill_badge(ui, "Gemini: Bereit", COLOR_EMERALD);
                        } else {
                            pill_badge(ui, "Gemini: Kein Key", COLOR_RED);
                        }
                    });
                    ui.add_space(6.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Schnell-Presets:").color(TEXT_MUTED));
                        if ui.add(subtle_button("Groq (Free · ~200 ms)")).clicked() {
                            self.settings_form.openai_base_url =
                                "https://api.groq.com/openai/v1".to_string();
                            self.settings_form.openai_model = "llama-3.3-70b-versatile".to_string();
                            self.settings_form.openai_stt_model =
                                "whisper-large-v3-turbo".to_string();
                            self.settings_form.llm_provider = "auto".to_string();
                            self.settings_dirty = true;
                        }
                        if ui.add(subtle_button("Ollama (Lokal)")).clicked() {
                            self.settings_form.openai_base_url =
                                "http://127.0.0.1:11434/v1".to_string();
                            self.settings_form.openai_model = "llama3.1:8b".to_string();
                            self.settings_form.openai_stt_model.clear();
                            self.settings_form.llm_provider = "openai".to_string();
                            self.settings_dirty = true;
                        }
                        if ui.add(subtle_button("OpenAI")).clicked() {
                            self.settings_form.openai_base_url =
                                "https://api.openai.com/v1".to_string();
                            self.settings_form.openai_model = "gpt-4o-mini".to_string();
                            self.settings_form.openai_stt_model = "whisper-1".to_string();
                            self.settings_form.llm_provider = "auto".to_string();
                            self.settings_dirty = true;
                        }
                    });

                    ui.add_space(6.0);

                    egui::Grid::new("settings_llm_grid")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .min_col_width(180.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Bevorzugter Provider").color(TEXT_MUTED));
                            let prov_label = match self.settings_form.llm_provider.as_str() {
                                "openai" => "OpenAI / Groq (Fallback: Gemini)",
                                "gemini" => "Gemini (Fallback: OpenAI / Groq)",
                                _ => "Auto (OpenAI/Groq → Gemini)",
                            };
                            egui::ComboBox::from_id_salt("settings_llm_provider_combo")
                                .selected_text(prov_label)
                                .width(320.0)
                                .show_ui(ui, |ui| {
                                    for (val, lbl) in [
                                        ("auto", "Auto (OpenAI/Groq → Gemini)"),
                                        ("openai", "OpenAI / Groq (Fallback: Gemini)"),
                                        ("gemini", "Gemini (Fallback: OpenAI / Groq)"),
                                    ] {
                                        if ui
                                            .selectable_value(
                                                &mut self.settings_form.llm_provider,
                                                val.to_string(),
                                                lbl,
                                            )
                                            .changed()
                                        {
                                            self.settings_dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(RichText::new("OpenAI / Groq API-Key").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(
                                        &mut self.settings_form.new_openai_api_key,
                                    )
                                    .password(true)
                                    .hint_text("gsk_… / sk-… (leer = unverändert, bei Ollama leer)")
                                    .desired_width(420.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("OpenAI / Groq Base URL").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(
                                        &mut self.settings_form.openai_base_url,
                                    )
                                    .desired_width(420.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("OpenAI / Groq Modell").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(
                                        &mut self.settings_form.openai_model,
                                    )
                                    .desired_width(340.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Whisper STT-Modell (PTT)").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(
                                        &mut self.settings_form.openai_stt_model,
                                    )
                                    .hint_text("whisper-large-v3-turbo (leer = Gemini-Audio-Fallback)")
                                    .desired_width(340.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Gemini API-Key").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.settings_form.new_api_key)
                                        .password(true)
                                        .hint_text("Neuen Gemini-Key setzen (leer = unverändert)")
                                        .desired_width(420.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(
                                RichText::new("Gemini-Modelle (kommagetrennt)").color(TEXT_MUTED),
                            );
                            if ui
                                .add(
                                    egui::TextEdit::singleline(
                                        &mut self.settings_form.gemini_models_csv,
                                    )
                                    .desired_width(520.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();
                        });
                });

                ui.add_space(10.0);

                // Section 4: Sprachausgabe (Google Cloud Chirp 3 HD & Pocket TTS)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        section_title(ui, "Sprachausgabe (Google Cloud Chirp 3 HD & Pocket TTS)");
                        ui.add_space(8.0);
                        if self.config.has_google_tts_api_key {
                            pill_badge(ui, "Google Cloud TTS: Bereit", COLOR_EMERALD);
                        } else {
                            pill_badge(ui, "Google Cloud TTS: Kein Key", TEXT_MUTED);
                        }
                        let cap = self.tts.google_char_cap.max(self.config.tts.google_monthly_char_cap);
                        let usage_txt = if cap > 0 {
                            let pct = (self.tts.google_chars_used as f64 / cap as f64) * 100.0;
                            format!(
                                "Monat: {} / {} Zeichen ({:.1}%)",
                                self.tts.google_chars_used, cap, pct
                            )
                        } else {
                            format!("Monat: {} Zeichen", self.tts.google_chars_used)
                        };
                        let usage_col = if cap > 0 && self.tts.google_chars_used >= cap {
                            COLOR_RED
                        } else if cap > 0 && self.tts.google_chars_used * 10 >= cap * 8 {
                            COLOR_AMBER
                        } else {
                            ACCENT_CYAN
                        };
                        pill_badge(ui, &usage_txt, usage_col);

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(self.connected, subtle_button("TTS-Test abspielen"))
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::SpeakTest {
                                    text: "Bordcomputer-Funkcheck! Fahrwerk und Schilde laufen bei fünfundachtzig Prozent — bereit zum Abflug."
                                        .to_string(),
                                });
                            }
                        });
                    });
                    ui.add_space(4.0);

                    egui::Grid::new("settings_tts_grid")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .min_col_width(180.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Sprachausgabe").color(TEXT_MUTED));
                            if ui
                                .checkbox(&mut self.settings_form.tts_enabled, "Sprachausgabe aktiv")
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("TTS-Backend").color(TEXT_MUTED));
                            let tb_lbl = match self.settings_form.tts_backend.as_str() {
                                "google_cloud" => "Google Cloud TTS (Fallback: Pocket TTS)",
                                "pocket" => "Pocket TTS (100% lokal auf CPU)",
                                _ => "Auto (Google Cloud → Pocket Fallback)",
                            };
                            egui::ComboBox::from_id_salt("settings_tts_backend_combo")
                                .selected_text(tb_lbl)
                                .width(320.0)
                                .show_ui(ui, |ui| {
                                    for (val, lbl) in [
                                        ("auto", "Auto (Google Cloud → Pocket Fallback)"),
                                        ("google_cloud", "Google Cloud TTS (Fallback: Pocket TTS)"),
                                        ("pocket", "Pocket TTS (100% lokal auf CPU)"),
                                    ] {
                                        if ui
                                            .selectable_value(
                                                &mut self.settings_form.tts_backend,
                                                val.to_string(),
                                                lbl,
                                            )
                                            .changed()
                                        {
                                            self.settings_dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(RichText::new("Google Cloud TTS Key").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(
                                        &mut self.settings_form.new_google_tts_api_key,
                                    )
                                    .password(true)
                                    .hint_text("Google Cloud API-Key (leer = unverändert; Cloud TTS API aktivieren)")
                                    .desired_width(420.0),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Google-Stimme").color(TEXT_MUTED));
                            let gvoice_lbl = crate::tts::google_cloud::display_voice_label(
                                &self.settings_form.tts_google_voice,
                            );
                            egui::ComboBox::from_id_salt("settings_tts_google_voice_combo")
                                .selected_text(gvoice_lbl)
                                .width(340.0)
                                .show_ui(ui, |ui| {
                                    for (id, lbl) in crate::tts::google_cloud::GOOGLE_CLOUD_VOICES {
                                        if ui
                                            .selectable_value(
                                                &mut self.settings_form.tts_google_voice,
                                                (*id).to_string(),
                                                *lbl,
                                            )
                                            .changed()
                                        {
                                            self.settings_dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(RichText::new("Cloud-Sprechtempo").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.settings_form.tts_google_speaking_rate,
                                        0.75..=1.40,
                                    )
                                    .step_by(0.05)
                                    .fixed_decimals(2)
                                    .text("×"),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Monats-Schutzlimit").color(TEXT_MUTED));
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add(
                                        egui::DragValue::new(
                                            &mut self.settings_form.tts_google_monthly_char_cap,
                                        )
                                        .range(0..=4_000_000)
                                        .speed(10_000)
                                        .suffix(" Zeichen"),
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                                ui.label(
                                    RichText::new(
                                        "(Free-Tier: 1 Mio. Chirp 3 HD / Neural2 · 4 Mio. WaveNet · bei Limit → Pocket Fallback)",
                                    )
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                                );
                            });
                            ui.end_row();

                            ui.label(RichText::new("Pocket Sprachmodell").color(TEXT_MUTED));
                            egui::ComboBox::from_id_salt("settings_tts_language_combo")
                                .selected_text(&self.settings_form.tts_language)
                                .width(240.0)
                                .show_ui(ui, |ui| {
                                    for lang in crate::tts::config::available_languages() {
                                        if ui
                                            .selectable_value(
                                                &mut self.settings_form.tts_language,
                                                lang.to_string(),
                                                lang,
                                            )
                                            .changed()
                                        {
                                            self.settings_dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(RichText::new("Stimme").color(TEXT_MUTED));
                            egui::ComboBox::from_id_salt("settings_tts_voice_combo")
                                .selected_text(&self.settings_form.tts_voice)
                                .width(240.0)
                                .show_ui(ui, |ui| {
                                    for voice in crate::tts::defaults::PREDEFINED_VOICES {
                                        if ui
                                            .selectable_value(
                                                &mut self.settings_form.tts_voice,
                                                (*voice).to_string(),
                                                *voice,
                                            )
                                            .changed()
                                        {
                                            self.settings_dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(RichText::new("Quantisierung").color(TEXT_MUTED));
                            if ui
                                .checkbox(
                                    &mut self.settings_form.tts_quantize,
                                    "INT8-Quantisierung (schneller & weniger RAM)",
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("CPU-Threads").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.settings_form.tts_threads, 1..=8)
                                        .text("Threads"),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Lautstärke").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.settings_form.tts_volume, 0.0..=2.0)
                                        .step_by(0.05)
                                        .fixed_decimals(2)
                                        .text("×"),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Funk-Piepton").color(TEXT_MUTED));
                            if ui
                                .checkbox(
                                    &mut self.settings_form.radio_beep,
                                    "Kurzen Funk-Bestätigungston vor Sprachausgabe spielen",
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();
                        });
                });

                ui.add_space(10.0);

                // Section 5: Schiffssteuerung & Input-Backend
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Schiffssteuerung & Input-Backend");
                    ui.add_space(4.0);

                    egui::Grid::new("settings_controls_grid")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .min_col_width(180.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Master-Schalter").color(TEXT_MUTED));
                            if ui
                                .checkbox(
                                    &mut self.settings_form.controls_enabled,
                                    "Schiffssteuerung per LLM Tool-Calling & Offline-Fallback aktivieren",
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Input-Backend").color(TEXT_MUTED));
                            let b_lbl = match self.settings_form.controls_backend.as_str() {
                                "uinput" => "uinput (nativ Linux)",
                                "ydotool" => "ydotool (Daemon-Fallback)",
                                "dry_run" => "Dry-Run (Simulation)",
                                _ => "Auto (uinput → ydotool)",
                            };
                            egui::ComboBox::from_id_salt("settings_controls_backend_combo")
                                .selected_text(b_lbl)
                                .width(260.0)
                                .show_ui(ui, |ui| {
                                    for (val, lbl) in [
                                        ("auto", "Auto (uinput → ydotool)"),
                                        ("uinput", "uinput (nativ Linux)"),
                                        ("ydotool", "ydotool (Daemon-Fallback)"),
                                        ("dry_run", "Dry-Run (Simulation)"),
                                    ] {
                                        if ui
                                            .selectable_value(
                                                &mut self.settings_form.controls_backend,
                                                val.to_string(),
                                                lbl,
                                            )
                                            .changed()
                                        {
                                            self.settings_dirty = true;
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label(RichText::new("Dry-Run-Modus").color(TEXT_MUTED));
                            if ui
                                .checkbox(
                                    &mut self.settings_form.controls_dry_run,
                                    "Tastendrücke nur simulieren & loggen (keine echten Eingaben)",
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Pilotensitz-Guard").color(TEXT_MUTED));
                            if ui
                                .checkbox(
                                    &mut self.settings_form.controls_require_pilot_seat,
                                    "Nur ausführen, wenn Game.log den Pilotensitz meldet",
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Gefährliche Befehle").color(TEXT_MUTED));
                            if ui
                                .checkbox(
                                    &mut self.settings_form.controls_block_dangerous,
                                    "Self-Destruct, Eject, Exit Seat, Backspace & Alt+Y sperren & loggen",
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("GUI Test-Verzögerung").color(TEXT_MUTED));
                            if ui
                                .add(
                                    egui::DragValue::new(
                                        &mut self.settings_form.controls_test_delay_ms,
                                    )
                                    .range(0..=10_000)
                                    .speed(100)
                                    .suffix(" ms"),
                                )
                                .changed()
                            {
                                self.settings_dirty = true;
                            }
                            ui.end_row();
                        });
                });
            });
    }
}

// ---------------------------------------------------------------------------
// Tab 6: Debug (Zero-Idle Proof, Event Injector, Pipeline Inspector, Logs)
// ---------------------------------------------------------------------------

impl CockpitApp {
    fn render_debug_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical()
            .id_salt("debug_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Status & Zero-Idle Proof Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_title(ui, "Daemon-Status & 0-FPS Zero-Idle-Beweis");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(self.connected, danger_button("Daemon beenden"))
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::ShutdownDaemon);
                            }
                            if ui
                                .add_enabled(
                                    self.connected,
                                    subtle_button("Snapshot aktualisieren"),
                                )
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::RequestSnapshot);
                            }
                        });
                    });
                    ui.add_space(6.0);

                    // Prominent GUI-Repaint-Zähler Box
                    tinted_card(
                        color_alpha(ACCENT_VIOLET, 26),
                        color_alpha(ACCENT_VIOLET, 160),
                    )
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("GUI-Repaint-Zähler:")
                                    .size(14.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(format!("{}", self.rendered_frames))
                                    .size(20.0)
                                    .strong()
                                    .monospace()
                                    .color(ACCENT_CYAN),
                            );
                            ui.label(
                                RichText::new(
                                    "(Maus stillhalten: Zähler friert komplett ein → 0 FPS / 0% Idle-Renderlast, Repaint nur bei IPC-Event)",
                                )
                                .size(12.0)
                                .color(TEXT_MUTED),
                            );
                        });
                    });

                    ui.add_space(8.0);

                    let sock_display = if self.debug.socket_path.is_empty() {
                        self.socket_path.display().to_string()
                    } else {
                        self.debug.socket_path.clone()
                    };
                    let started_display = if self.debug.started_at.is_empty() {
                        "—"
                    } else {
                        self.debug.started_at.as_str()
                    };

                    egui::Grid::new("debug_status_grid")
                        .num_columns(4)
                        .spacing([18.0, 6.0])
                        .min_col_width(120.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Socket-Pfad:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(sock_display)
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(RichText::new("Verbindung:").color(TEXT_MUTED));
                            if self.connected {
                                pill_badge(ui, "Verbunden", COLOR_EMERALD);
                            } else {
                                pill_badge(ui, "Getrennt", COLOR_RED);
                            }
                            ui.end_row();

                            ui.label(RichText::new("Daemon-PID:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(if self.debug.daemon_pid > 0 {
                                    self.debug.daemon_pid.to_string()
                                } else {
                                    "—".to_string()
                                })
                                .monospace()
                                .color(ACCENT_CYAN),
                            );
                            ui.label(RichText::new("Gestartet am (statisch):").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(started_display)
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Verbundene Clients:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(format!("{}", self.debug.connected_clients))
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(RichText::new("IPC RX / TX:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(format!(
                                    "{} RX / {} TX",
                                    self.debug.ipc_rx_count, self.debug.ipc_tx_count
                                ))
                                .monospace()
                                .color(ACCENT_CYAN),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Log-Zeilen geparst:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(format!("{}", self.debug.parsed_lines))
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(RichText::new("Events erkannt:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(format!("{}", self.debug.matched_events))
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.end_row();
                        });
                });

                ui.add_space(10.0);

                // 2. Event- & Logzeilen-Injektor Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Event- & Logzeilen-Injektor");
                    ui.add_space(4.0);

                    let mut inject_now = false;
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 135.0).max(200.0);
                        let resp = ui.add_enabled(
                            self.connected,
                            egui::TextEdit::singleline(&mut self.debug_inject_line)
                                .hint_text("Beliebige rohe Star-Citizen Game.log-Zeile eingeben…")
                                .font(egui::TextStyle::Monospace)
                                .desired_width(width),
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            inject_now = true;
                        }
                        if ui
                            .add_enabled(
                                self.connected && !self.debug_inject_line.trim().is_empty(),
                                accent_button("Zeile injizieren"),
                            )
                            .clicked()
                        {
                            inject_now = true;
                        }
                    });
                    if inject_now {
                        let line = self.debug_inject_line.trim().to_string();
                        if !line.is_empty() {
                            self.debug_inject_line.clear();
                            self.send_cmd(ClientCommand::InjectLogLine { line });
                        }
                    }

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("1-Klick-Szenarien:")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(4.0);

                    let scenarios = [
                        ("Contract Accepted", "contract_accepted"),
                        ("3× Salvage-Drop", "salvage_burst"),
                        ("Contract Complete → Salvage-Reset", "contract_complete"),
                        ("Backspace-Respawn", "respawn"),
                        ("CIG Game Crash → Full Reset", "crash"),
                        ("Session Reset", "session_reset"),
                    ];
                    let mut chosen: Option<&str> = None;
                    ui.horizontal_wrapped(|ui| {
                        for (label, id) in scenarios {
                            if ui
                                .add_enabled(self.connected, subtle_button(label))
                                .clicked()
                            {
                                chosen = Some(id);
                            }
                        }
                    });
                    if let Some(scenario) = chosen {
                        self.send_cmd(ClientCommand::TriggerScenario {
                            scenario: scenario.to_string(),
                        });
                    }
                });

                ui.add_space(10.0);

                // 3. Pipeline-Inspektor (3 CollapsingHeaders)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Pipeline-Inspektor");
                    ui.add_space(4.0);

                    // 3a. Letzter Gemini-Aufruf
                    egui::CollapsingHeader::new(
                        RichText::new("Letzter Gemini-Aufruf")
                            .strong()
                            .color(TEXT_PRIMARY),
                    )
                    .id_salt("debug_pipeline_gemini")
                    .default_open(false)
                    .show(ui, |ui| {
                        let brain = &self.debug.brain;
                        ui.horizontal_wrapped(|ui| {
                            pill_badge(
                                ui,
                                &format!(
                                    "Modell: {}",
                                    if brain.last_model.is_empty() {
                                        "—"
                                    } else {
                                        &brain.last_model
                                    }
                                ),
                                ACCENT_CYAN,
                            );
                            pill_badge(
                                ui,
                                &format!("Latenz: {} ms", brain.last_latency_ms),
                                ACCENT_VIOLET,
                            );
                            pill_badge(
                                ui,
                                &format!("History-Turns: {}", brain.history_turns),
                                TEXT_MUTED,
                            );
                            if !brain.last_tool_calls.is_empty() {
                                pill_badge(
                                    ui,
                                    &format!("Tools: {}", brain.last_tool_calls),
                                    COLOR_EMERALD,
                                );
                            }
                        });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Gesendeter Telemetrie-Prompt")
                                    .size(12.0)
                                    .strong()
                                    .color(TEXT_MUTED),
                            );
                            if ui.small_button("Kopieren").clicked() {
                                ctx.copy_text(brain.last_prompt_context.clone());
                            }
                        });
                        let mut prompt_ro: &str = if brain.last_prompt_context.is_empty() {
                            "(noch kein Aufruf)"
                        } else {
                            brain.last_prompt_context.as_str()
                        };
                        egui::ScrollArea::vertical()
                            .id_salt("debug_gemini_prompt_scroll")
                            .max_height(150.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut prompt_ro)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY),
                                );
                            });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Roh-JSON-Antwort")
                                    .size(12.0)
                                    .strong()
                                    .color(TEXT_MUTED),
                            );
                            if ui.small_button("Kopieren").clicked() {
                                ctx.copy_text(brain.last_raw_response.clone());
                            }
                        });
                        let mut raw_ro: &str = if brain.last_raw_response.is_empty() {
                            "(noch keine Antwort)"
                        } else {
                            brain.last_raw_response.as_str()
                        };
                        egui::ScrollArea::vertical()
                            .id_salt("debug_gemini_raw_scroll")
                            .max_height(120.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut raw_ro)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                    });

                    ui.separator();

                    // 3b. Letzte TTS-Synthese
                    egui::CollapsingHeader::new(
                        RichText::new("Letzte TTS-Synthese")
                            .strong()
                            .color(TEXT_PRIMARY),
                    )
                    .id_salt("debug_pipeline_tts")
                    .default_open(false)
                    .show(ui, |ui| {
                        kv_line(
                            ui,
                            "Originaltext:",
                            if self.debug.last_tts_original.is_empty() {
                                "—"
                            } else {
                                &self.debug.last_tts_original
                            },
                            TEXT_PRIMARY,
                        );
                        kv_line(
                            ui,
                            "Normalisierter TTS-Text:",
                            if self.debug.last_tts_normalized.is_empty() {
                                "—"
                            } else {
                                &self.debug.last_tts_normalized
                            },
                            ACCENT_CYAN,
                        );
                        ui.add_space(6.0);

                        if let Some(m) = &self.debug.last_tts_metrics {
                            let realtime_x = if m.rtf > 0.0 {
                                format!("{:.2}× Echtzeit", 1.0 / m.rtf)
                            } else {
                                "—".to_string()
                            };
                            ui.horizontal_wrapped(|ui| {
                                pill_badge(ui, &format!("TTFA: {} ms", m.ttfa_ms), ACCENT_CYAN);
                                pill_badge(
                                    ui,
                                    &format!("Gesamt: {} ms", m.total_ms),
                                    ACCENT_VIOLET,
                                );
                                pill_badge(
                                    ui,
                                    &format!("Audio: {} ms", m.audio_ms),
                                    COLOR_EMERALD,
                                );
                                pill_badge(
                                    ui,
                                    &format!("RTF: {:.2} ({realtime_x})", m.rtf),
                                    if m.rtf <= 1.0 {
                                        COLOR_EMERALD
                                    } else {
                                        COLOR_AMBER
                                    },
                                );
                                pill_badge(
                                    ui,
                                    &format!("Chunks: {} · {} Hz", m.chunks, m.sample_rate),
                                    TEXT_MUTED,
                                );
                            });
                        } else {
                            ui.label(
                                RichText::new("Noch keine TTS-Synthese-Metriken vorhanden.")
                                    .color(TEXT_MUTED),
                            );
                        }
                    });

                    ui.separator();

                    // 3c. Roher ShipState (JSON)
                    egui::CollapsingHeader::new(
                        RichText::new("Roher ShipState (JSON)")
                            .strong()
                            .color(TEXT_PRIMARY),
                    )
                    .id_salt("debug_pipeline_shipstate")
                    .default_open(false)
                    .show(ui, |ui| {
                        let json_pretty = serde_json::to_string_pretty(&self.state)
                            .unwrap_or_else(|e| format!("JSON-Fehler: {e}"));
                        if ui.small_button("JSON kopieren").clicked() {
                            ctx.copy_text(json_pretty.clone());
                        }
                        ui.add_space(4.0);
                        let mut ro: &str = &json_pretty;
                        egui::ScrollArea::vertical()
                            .id_salt("debug_shipstate_json_scroll")
                            .max_height(220.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut ro)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                    });
                });

                ui.add_space(10.0);

                // 4. Live-Daemon-Logstream Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_title(ui, "Live-Daemon-Logstream");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(self.connected, subtle_button("Leeren"))
                                .clicked()
                            {
                                self.debug_logs.clear();
                                self.paused_debug_logs.clear();
                                self.send_cmd(ClientCommand::ClearDebugLogs);
                            }

                            if ui.add(subtle_button("Kopieren")).clicked() {
                                let needle = self.debug_log_filter.trim().to_lowercase();
                                let dumped: String = self
                                    .debug_logs
                                    .iter()
                                    .filter(|e| {
                                        self.debug_log_level.matches(&e.level)
                                            && (needle.is_empty()
                                                || e.target.to_lowercase().contains(&needle)
                                                || e.message.to_lowercase().contains(&needle))
                                    })
                                    .map(|e| {
                                        format!(
                                            "{} [{}] {}: {}",
                                            e.ts, e.level, e.target, e.message
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                ctx.copy_text(dumped);
                                self.last_ack = Some((
                                    true,
                                    "Gefilterte Daemon-Logs in die Zwischenablage kopiert.".into(),
                                ));
                            }
                        });
                    });
                    ui.add_space(4.0);

                    // Controls bar (level pills + filter + pause)
                    ui.horizontal_wrapped(|ui| {
                        for lvl in [
                            LogLevelFilter::All,
                            LogLevelFilter::Debug,
                            LogLevelFilter::Info,
                            LogLevelFilter::Warn,
                            LogLevelFilter::Error,
                        ] {
                            let selected = self.debug_log_level == lvl;
                            let btn = egui::Button::new(
                                RichText::new(lvl.label()).size(11.5).strong().color(
                                    if selected {
                                        Color32::WHITE
                                    } else {
                                        TEXT_MUTED
                                    },
                                ),
                            )
                            .fill(if selected { ACCENT_INDIGO } else { BG_ELEVATED })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected {
                                    ACCENT_VIOLET
                                } else {
                                    BORDER_SUBTLE
                                },
                            ))
                            .corner_radius(CornerRadius::same(5));
                            if ui.add(btn).clicked() {
                                self.debug_log_level = lvl;
                            }
                        }

                        ui.add_space(6.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.debug_log_filter)
                                .hint_text("Modul oder Text filtern…")
                                .desired_width(220.0),
                        );

                        let pause_label = if self.debug_logs_paused
                            && !self.paused_debug_logs.is_empty()
                        {
                            format!("Pausiert (+{})", self.paused_debug_logs.len())
                        } else {
                            "Pausiert".to_string()
                        };
                        if ui
                            .checkbox(&mut self.debug_logs_paused, pause_label)
                            .changed()
                            && !self.debug_logs_paused
                        {
                            while let Some(buffered) = self.paused_debug_logs.pop_front() {
                                self.push_debug_log(buffered);
                            }
                        }
                    });

                    ui.add_space(6.0);

                    let needle = self.debug_log_filter.trim().to_lowercase();
                    tinted_card(BG_WELL, BORDER_SUBTLE).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .id_salt("debug_logstream_scroll")
                            .min_scrolled_height(220.0)
                            .max_height(340.0)
                            .stick_to_bottom(!self.debug_logs_paused)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let mut shown = 0usize;
                                for entry in &self.debug_logs {
                                    if !self.debug_log_level.matches(&entry.level) {
                                        continue;
                                    }
                                    if !needle.is_empty()
                                        && !entry.target.to_lowercase().contains(&needle)
                                        && !entry.message.to_lowercase().contains(&needle)
                                    {
                                        continue;
                                    }
                                    shown += 1;
                                    let lvl_color = match entry.level.trim().to_uppercase().as_str()
                                    {
                                        "ERROR" => COLOR_RED,
                                        "WARN" | "WARNING" => COLOR_AMBER,
                                        "INFO" => ACCENT_CYAN,
                                        "DEBUG" => TEXT_DEBUG,
                                        _ => TEXT_MUTED,
                                    };
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.label(
                                            RichText::new(&entry.ts)
                                                .size(11.5)
                                                .monospace()
                                                .color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            RichText::new(format!("[{:5}]", entry.level))
                                                .size(11.5)
                                                .monospace()
                                                .strong()
                                                .color(lvl_color),
                                        );
                                        ui.label(
                                            RichText::new(&entry.target)
                                                .size(11.5)
                                                .monospace()
                                                .color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            RichText::new(&entry.message)
                                                .size(12.0)
                                                .monospace()
                                                .color(TEXT_PRIMARY),
                                        );
                                    });
                                }
                                if shown == 0 {
                                    ui.label(
                                        RichText::new(
                                            "Keine Log-Einträge für den aktuellen Filter.",
                                        )
                                        .monospace()
                                        .color(TEXT_MUTED),
                                    );
                                }
                            });
                    });
                });
            });
    }
}
