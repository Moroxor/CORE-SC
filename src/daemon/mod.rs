//! Headless CORE-SC daemon: owns Game.log watching, Fleet tracking, Pronunciation dictionary,
//! Co-Pilot brain, Push-to-Talk microphone capture, persistent cpal audio output, Google Cloud /
//! embedded Kyutai Pocket TTS streaming, tracing log capture, and multi-client local NDJSON IPC.

mod commands;
mod config_patch;
mod ctx;
mod events;
mod hub;
mod ipc_session;
mod prompts;
mod tts_worker;
mod uex_commands;

use crate::brain::{BrainDebugSnapshot, CoreBrain};
use crate::config::AppConfig;
use crate::controls::ControlManager;
use crate::fleet::FleetTracker;
use crate::ipc::{DaemonEvent, IpcListener, TtsStatus};
use crate::log_parser::{GameLogParser, GameLogWatcher};
use crate::pronunciation::PronunciationDict;
use crate::tts::google_cloud::{MonthlyUsageTracker, short_voice_label};
use crate::uex::UexManager;
use anyhow::{Context, Result};
use chrono::Local;
use ctx::{DaemonCtx, TtsDebugState, TtsJob};
use events::process_game_event;
use hub::{ClientHub, DaemonTracingLayer, DebugLogStore};
use ipc_session::spawn_client_session;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tts_worker::spawn_tts_worker;

const MAX_CHAT_ENTRIES: usize = 150;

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
            "info,core_sc=debug,daemon=debug,ipc=debug,tts=debug,audio=debug,brain=debug,fleet=debug,log_parser=debug,pronunciation=debug,controls=debug,uex=debug",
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
        "CORE-SC Daemon gestartet (PID {daemon_pid}) auf {} (Basis: {})",
        socket_path.display(),
        base_dir.display()
    );

    // 2. Fast in-memory state setup (no heavy I/O or model loading on the main thread).
    let log_path = cfg.resolved_game_log();
    let fleet = FleetTracker::new(base_dir.join("fleet.json"));
    let pron = PronunciationDict::new(base_dir.join("pronunciation.toml"));
    let controls = ControlManager::new(base_dir.join("controls.toml"), &cfg.controls.backend);
    let uex = UexManager::new(base_dir.join("uex_cache"));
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
        brain: Mutex::new(CoreBrain::new()),
        brain_debug: Mutex::new(BrainDebugSnapshot::default()),
        pron: Mutex::new(pron),
        controls: Mutex::new(controls),
        uex: Mutex::new(uex),
        last_uex_result: Mutex::new(None),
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
            "CORE-SC Daemon bereit (PID {daemon_pid}). Überwache {}",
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
        .name("core-startup".into())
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
