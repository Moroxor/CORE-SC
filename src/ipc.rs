//! Local Unix-domain-socket IPC contract (NDJSON) between `core-sc daemon`, `core-sc gui`, and `core-sc ctl`.
//! On non-Unix targets (Windows), falls back to a loopback TCP listener so the exact same NDJSON protocol works cross-platform.

use crate::brain::BrainDebugSnapshot;
use crate::config::SafeConfig;
use crate::controls::{ControlAuditEntry, ControlsSnapshot};
use crate::fleet::FleetSnapshot;
use crate::log_parser::{GameEvent, ShipState};
use crate::pronunciation::PronRule;
use crate::tts::TtsSynthMetrics;
use crate::uex::{UexQueryResult, UexStatusSnapshot};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatEntry {
    pub timestamp: String,
    pub sender: String, // "pilot" | "copilot" | "event" | "system" | "error"
    pub label: String,
    pub text: String,
    pub meta: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TtsStatus {
    pub enabled: bool,
    /// "pocket" | "google_cloud"
    #[serde(default)]
    pub active_backend: String,
    pub state: String, // "idle" | "loading" | "ready" | "speaking" | "error"
    pub detail: String,
    pub language: String,
    pub voice: String,
    #[serde(default)]
    pub google_voice: String,
    #[serde(default)]
    pub google_chars_used: u64,
    #[serde(default)]
    pub google_char_cap: u64,
    pub quantize: bool,
    pub threads: usize,
    pub volume: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebugLogEntry {
    pub ts: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DebugSnapshot {
    pub daemon_pid: u32,
    pub started_at: String,
    pub socket_path: String,
    pub connected_clients: usize,
    pub ipc_rx_count: u64,
    pub ipc_tx_count: u64,
    pub parsed_lines: u64,
    pub matched_events: u64,
    pub brain: BrainDebugSnapshot,
    pub last_tts_original: String,
    pub last_tts_normalized: String,
    pub last_tts_metrics: Option<TtsSynthMetrics>,
}

/// Editable configuration fields sent from the Settings tab to the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigPatch {
    pub pilot_name: String,
    pub game_log: String,
    pub copilot_name: String,
    pub sarcasm_level: u8,
    pub proactive_enabled: bool,
    pub proactive_cooldown_secs: u64,
    pub salvage_alerts_enabled: bool,
    pub response_length: String,
    pub system_prompt: String,
    pub custom_instructions: String,
    pub llm_provider: String,
    /// Only overwrites stored Gemini API key when `Some(non_empty)`.
    pub new_api_key: Option<String>,
    pub gemini_models: Vec<String>,
    pub openai_base_url: String,
    pub openai_model: String,
    pub openai_stt_model: String,
    /// Only overwrites stored OpenAI/Groq API key when `Some(non_empty)`.
    pub new_openai_api_key: Option<String>,
    pub tts_enabled: bool,
    pub tts_backend: String,
    /// Only overwrites stored Google Cloud TTS API key when `Some(non_empty)`.
    pub new_google_tts_api_key: Option<String>,
    pub tts_google_voice: String,
    pub tts_google_speaking_rate: f32,
    pub tts_google_monthly_char_cap: u64,
    pub tts_language: String,
    pub tts_voice: String,
    pub tts_threads: usize,
    pub tts_quantize: bool,
    pub tts_volume: f32,
    pub radio_beep: bool,
    pub controls_enabled: bool,
    pub controls_backend: String,
    pub controls_dry_run: bool,
    pub controls_require_pilot_seat: bool,
    pub controls_block_dangerous: bool,
    pub controls_test_delay_ms: u64,
    #[serde(default = "default_true_ipc")]
    pub uex_enabled: bool,
    #[serde(default)]
    pub uex_base_url: String,
    /// Only overwrites stored UEX Bearer token when `Some(non_empty)`.
    #[serde(default)]
    pub new_uex_api_key: Option<String>,
    #[serde(default = "default_uex_price_ttl")]
    pub uex_price_cache_ttl_mins: u64,
    #[serde(default = "default_uex_catalog_ttl")]
    pub uex_catalog_cache_ttl_hours: u64,
    #[serde(default)]
    pub uex_default_star_system: String,
    #[serde(default)]
    pub uex_include_illegal: bool,
    #[serde(default)]
    pub uex_avoid_outposts: bool,
    #[serde(default)]
    pub uex_default_budget_auec: u64,
}

fn default_true_ipc() -> bool {
    true
}
fn default_uex_price_ttl() -> u64 {
    30
}
fn default_uex_catalog_ttl() -> u64 {
    24
}

/// Commands sent from a client (GUI or `core-sc ctl`) to the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ClientCommand {
    RequestSnapshot,
    SendText {
        text: String,
    },
    PttStart,
    PttStop,
    PttToggle,
    SpeakTest {
        text: String,
    },
    StopAudio,
    ClearHistory,
    ResetSalvage,
    SetProactive {
        enabled: bool,
    },
    SetSalvageAlerts {
        enabled: bool,
    },
    SetResponseLength {
        length: String,
    },
    SetTtsEnabled {
        enabled: bool,
    },
    SetTtsVoice {
        voice: String,
    },
    SetTtsModel {
        language: String,
    },
    SetTtsQuantize {
        enabled: bool,
    },
    SetTtsVolume {
        volume: f32,
    },
    FleetScan,
    FleetAdd {
        ship: String,
    },
    FleetIgnore {
        ship: String,
    },
    PronTest {
        text: String,
        speak: bool,
    },
    PronAdd {
        pattern: String,
        replacement: String,
        is_regex: bool,
        case_sensitive: bool,
    },
    PronDelete {
        pattern: String,
    },
    UpdateConfig {
        patch: ConfigPatch,
    },
    SetControlsEnabled {
        enabled: bool,
    },
    SetControlsDryRun {
        enabled: bool,
    },
    SetControlsRequirePilotSeat {
        enabled: bool,
    },
    SetControlsBlockDangerous {
        enabled: bool,
    },
    SetControlsBackend {
        backend: String,
    },
    ControlTrigger {
        action_id: String,
        #[serde(default)]
        repeat: Option<u32>,
        #[serde(default)]
        delay_ms: u64,
    },
    ControlUpsertAction {
        id: String,
        name: String,
        category: String,
        description: String,
        keys: String,
        phrases: Vec<String>,
        enabled: bool,
        dangerous: bool,
    },
    ControlSetActionEnabled {
        action_id: String,
        enabled: bool,
    },
    ControlDeleteAction {
        action_id: String,
    },
    ControlResetAction {
        action_id: String,
    },
    ControlClearAudit,
    SetUexEnabled {
        enabled: bool,
    },
    UexRefresh {
        #[serde(default)]
        force: bool,
    },
    UexClearCache,
    UexFindRoutes {
        #[serde(default)]
        ship_name: Option<String>,
        #[serde(default)]
        cargo_scu: Option<f64>,
        #[serde(default)]
        budget_auec: Option<u64>,
        #[serde(default)]
        origin: Option<String>,
        #[serde(default)]
        destination: Option<String>,
        #[serde(default)]
        star_system: Option<String>,
        #[serde(default)]
        commodity: Option<String>,
        #[serde(default)]
        include_illegal: Option<bool>,
        #[serde(default)]
        avoid_outposts: Option<bool>,
        #[serde(default)]
        sort_by: String,
        #[serde(default)]
        limit: usize,
    },
    UexSearchPrices {
        category: String,
        query: String,
        #[serde(default)]
        star_system: Option<String>,
        #[serde(default)]
        location: Option<String>,
        #[serde(default)]
        mode: String,
        #[serde(default)]
        include_illegal: bool,
        #[serde(default)]
        limit: usize,
    },
    InjectLogLine {
        line: String,
    },
    TriggerScenario {
        /// "contract_accepted" | "salvage_burst" | "contract_complete" | "respawn" | "crash" | "session_reset"
        scenario: String,
    },
    ClearDebugLogs,
    ShutdownDaemon,
}

/// Events pushed from the daemon to all subscribed clients (NDJSON, one JSON object per line).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum DaemonEvent {
    FullSnapshot {
        state: ShipState,
        fleet: FleetSnapshot,
        config: SafeConfig,
        tts: TtsStatus,
        chat: Vec<ChatEntry>,
        user_pron_rules: Vec<PronRule>,
        builtin_pron_rules: Vec<PronRule>,
        controls: ControlsSnapshot,
        #[serde(default)]
        uex: UexStatusSnapshot,
        #[serde(default)]
        last_uex_result: Option<UexQueryResult>,
        debug: DebugSnapshot,
        debug_logs: Vec<DebugLogEntry>,
        mic_recording: bool,
    },
    StateUpdated {
        state: ShipState,
    },
    FleetUpdated {
        fleet: FleetSnapshot,
    },
    ConfigUpdated {
        config: SafeConfig,
    },
    GameEventEmitted {
        game_event: GameEvent,
    },
    ChatEntryAdded {
        entry: ChatEntry,
    },
    ChatCleared,
    TtsStatusChanged {
        tts: TtsStatus,
    },
    /// Sent ONLY while Push-to-Talk recording is active (~15 Hz) plus one final `recording=false` event on stop.
    MicLevel {
        recording: bool,
        rms: f32,
    },
    PronRulesUpdated {
        user_rules: Vec<PronRule>,
    },
    PronTestResult {
        original: String,
        normalized: String,
    },
    ControlsUpdated {
        controls: ControlsSnapshot,
    },
    ControlAuditAdded {
        entry: ControlAuditEntry,
    },
    UexStatusUpdated {
        uex: UexStatusSnapshot,
    },
    UexQueryResult {
        result: UexQueryResult,
    },
    DebugLogAdded {
        entry: DebugLogEntry,
    },
    DebugLogsCleared,
    DebugMetricsUpdated {
        debug: DebugSnapshot,
    },
    CommandAck {
        ok: bool,
        message: String,
    },
    DaemonShuttingDown,
}

#[cfg(unix)]
pub use unix_transport::{IpcListener, IpcStream, is_daemon_running};

#[cfg(not(unix))]
pub use tcp_transport::{IpcListener, IpcStream, is_daemon_running};

#[cfg(unix)]
mod unix_transport {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    pub struct IpcListener {
        inner: UnixListener,
        path: std::path::PathBuf,
    }

    pub struct IpcStream(UnixStream);

    impl IpcListener {
        pub fn bind(socket_path: &Path) -> Result<Self> {
            if let Some(parent) = socket_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if socket_path.exists() {
                if UnixStream::connect(socket_path).is_ok() {
                    anyhow::bail!(
                        "Ein CORE-SC-Daemon läuft bereits auf {}",
                        socket_path.display()
                    );
                }
                let _ = std::fs::remove_file(socket_path);
            }
            let listener = UnixListener::bind(socket_path)
                .with_context(|| format!("Unix-Socket konnte nicht gebunden werden: {}", socket_path.display()))?;
            let _ = std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600));
            listener.set_nonblocking(true)?;
            Ok(Self {
                inner: listener,
                path: socket_path.to_path_buf(),
            })
        }

        pub fn try_accept(&self) -> Result<Option<IpcStream>> {
            match self.inner.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    Ok(Some(IpcStream(stream)))
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
    }

    impl Drop for IpcListener {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    impl IpcStream {
        pub fn connect(socket_path: &Path) -> Result<Self> {
            let stream = UnixStream::connect(socket_path)
                .with_context(|| format!("Verbindung zu {} fehlgeschlagen", socket_path.display()))?;
            Ok(Self(stream))
        }

        pub fn try_clone(&self) -> Result<Self> {
            Ok(Self(self.0.try_clone()?))
        }

        pub fn set_read_timeout(&self, dur: Option<Duration>) -> Result<()> {
            self.0.set_read_timeout(dur)?;
            Ok(())
        }

        pub fn write_json_line<T: Serialize>(&mut self, msg: &T) -> Result<()> {
            let mut line = serde_json::to_string(msg)?;
            line.push('\n');
            self.0.write_all(line.as_bytes())?;
            self.0.flush()?;
            Ok(())
        }

        pub fn into_line_reader(self) -> BufReader<UnixStream> {
            BufReader::new(self.0)
        }
    }

    pub fn is_daemon_running(socket_path: &Path) -> bool {
        socket_path.exists() && UnixStream::connect(socket_path).is_ok()
    }
}

#[cfg(not(unix))]
mod tcp_transport {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    const WINDOWS_LOCAL_ADDR: &str = "127.0.0.1:47831";

    pub struct IpcListener(TcpListener);
    pub struct IpcStream(TcpStream);

    impl IpcListener {
        pub fn bind(_socket_path: &Path) -> Result<Self> {
            let listener = TcpListener::bind(WINDOWS_LOCAL_ADDR)
                .with_context(|| format!("Lokaler IPC-Port {WINDOWS_LOCAL_ADDR} bereits belegt"))?;
            listener.set_nonblocking(true)?;
            Ok(Self(listener))
        }

        pub fn try_accept(&self) -> Result<Option<IpcStream>> {
            match self.0.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    Ok(Some(IpcStream(stream)))
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
    }

    impl IpcStream {
        pub fn connect(_socket_path: &Path) -> Result<Self> {
            let stream = TcpStream::connect(WINDOWS_LOCAL_ADDR)
                .with_context(|| format!("Verbindung zu {WINDOWS_LOCAL_ADDR} fehlgeschlagen"))?;
            Ok(Self(stream))
        }

        pub fn try_clone(&self) -> Result<Self> {
            Ok(Self(self.0.try_clone()?))
        }

        pub fn set_read_timeout(&self, dur: Option<Duration>) -> Result<()> {
            self.0.set_read_timeout(dur)?;
            Ok(())
        }

        pub fn write_json_line<T: Serialize>(&mut self, msg: &T) -> Result<()> {
            let mut line = serde_json::to_string(msg)?;
            line.push('\n');
            self.0.write_all(line.as_bytes())?;
            self.0.flush()?;
            Ok(())
        }

        pub fn into_line_reader(self) -> BufReader<TcpStream> {
            BufReader::new(self.0)
        }
    }

    pub fn is_daemon_running(_socket_path: &Path) -> bool {
        TcpStream::connect(WINDOWS_LOCAL_ADDR).is_ok()
    }
}

/// Sends a single command and waits for either a `FullSnapshot` or `CommandAck` (used by `core-sc ctl`).
pub fn send_one_shot(socket_path: &Path, cmd: &ClientCommand) -> Result<DaemonEvent> {
    send_one_shot_with_timeout(socket_path, cmd, Duration::from_secs(5), false)
}

/// Sends a one-shot command with a custom timeout and optionally waits for a `UexQueryResult` event.
pub fn send_one_shot_with_timeout(
    socket_path: &Path,
    cmd: &ClientCommand,
    timeout: Duration,
    wait_for_uex_result: bool,
) -> Result<DaemonEvent> {
    let mut stream = IpcStream::connect(socket_path)?;
    stream.set_read_timeout(Some(timeout))?;
    let reader_stream = stream.try_clone()?;
    let mut reader = reader_stream.into_line_reader();

    // First line on connect is always FullSnapshot; if caller asked for RequestSnapshot, return it directly.
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        anyhow::bail!("Daemon hat die Verbindung unerwartet geschlossen.");
    }
    let first: DaemonEvent = serde_json::from_str(line.trim())?;
    if matches!(cmd, ClientCommand::RequestSnapshot) {
        return Ok(first);
    }

    stream.write_json_line(cmd)?;
    let deadline = std::time::Instant::now() + timeout;
    // Daemon broadcasts DebugLog lines on every tracing event; keep draining until the actual
    // CommandAck / UexQueryResult arrives or the deadline expires.
    for _ in 0..4096 {
        let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
            break;
        };
        let _ = stream.set_read_timeout(Some(remaining.max(Duration::from_millis(50))));
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        if let Ok(ev) = serde_json::from_str::<DaemonEvent>(line.trim()) {
            if wait_for_uex_result {
                match ev {
                    DaemonEvent::UexQueryResult { .. }
                    | DaemonEvent::DaemonShuttingDown => return Ok(ev),
                    DaemonEvent::CommandAck { ok: false, .. } => return Ok(ev),
                    _ => continue,
                }
            }
            if matches!(
                ev,
                DaemonEvent::CommandAck { .. } | DaemonEvent::DaemonShuttingDown
            ) {
                return Ok(ev);
            }
        }
    }
    Ok(DaemonEvent::CommandAck {
        ok: true,
        message: "Gesendet".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_socket_ndjson_roundtrip() {
        let sock = std::env::temp_dir().join(format!("core_ipc_test_{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let listener = IpcListener::bind(&sock).unwrap();
        assert!(is_daemon_running(&sock));
        // Drain the probe connection created by `is_daemon_running`
        for _ in 0..20 {
            if listener.try_accept().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let sock_clone = sock.clone();
        let client_handle = std::thread::spawn(move || {
            let mut client = IpcStream::connect(&sock_clone).unwrap();
            client
                .write_json_line(&ClientCommand::PronTest {
                    text: "SCU".into(),
                    speak: false,
                })
                .unwrap();
            let mut reader = client.into_line_reader();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            serde_json::from_str::<DaemonEvent>(line.trim()).unwrap()
        });

        // Wait for connection
        let mut server_stream = None;
        for _ in 0..50 {
            if let Some(s) = listener.try_accept().unwrap() {
                server_stream = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut srv = server_stream.expect("client should connect");
        let srv_reader = srv.try_clone().unwrap();
        let mut reader = srv_reader.into_line_reader();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let cmd: ClientCommand = serde_json::from_str(line.trim()).unwrap();
        assert!(matches!(cmd, ClientCommand::PronTest { ref text, speak: false } if text == "SCU"));

        srv.write_json_line(&DaemonEvent::PronTestResult {
            original: "SCU".into(),
            normalized: "Es-Zeh-Uh".into(),
        })
        .unwrap();

        let got = client_handle.join().unwrap();
        assert!(matches!(got, DaemonEvent::PronTestResult { ref normalized, .. } if normalized == "Es-Zeh-Uh"));
        drop(listener);
        let _ = std::fs::remove_file(&sock);
    }
}
