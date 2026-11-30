//! Single-binary CLI entrypoint for `core-sc`:
//! - Default (no subcommand): ensures headless daemon is running, then launches native egui GUI
//! - `core-sc daemon`: runs the headless daemon directly
//! - `core-sc gui`: connects the GUI to a running daemon
//! - `core-sc ctl <action>`: one-shot IPC control commands for hotkeys / scripts
//! - `core-sc --replay <Game.log>`: offline Star Citizen log replay & telemetry inspection
//! - `core-sc --bench-tts`: embedded Kyutai Pocket TTS latency/RTF/level benchmark

mod audio;
mod brain;
mod config;
mod controls;
mod daemon;
mod fleet;
mod gui;
mod input;
mod ipc;
mod log_parser;
mod pronunciation;
mod tts;
mod uex;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use config::{AppConfig, resolve_base_dir};
use ipc::{ClientCommand, DaemonEvent};
use log_parser::GameLogParser;
use pronunciation::PronunciationDict;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};
use tts::PocketEngine;

#[derive(Parser, Debug)]
#[command(
    name = "core-sc",
    version,
    about = "CORE-SC — Cockpit Runtime & Event-engine for Star Citizen (Daemon + native egui Cockpit + UEX Corp API 2.0 + TTS)"
)]
struct Cli {
    /// Override IPC socket path (Unix domain socket)
    #[arg(long, global = true, value_name = "PATH")]
    socket: Option<PathBuf>,

    /// Offline replay of a Star Citizen Game.log file (prints all detected events + final telemetry)
    #[arg(long, value_name = "LOGFILE")]
    replay: Option<PathBuf>,

    /// Benchmark embedded Kyutai Pocket TTS (TTFA, total time, RTF, audio RMS & peak)
    #[arg(long)]
    bench_tts: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Start the headless background daemon
    Daemon,
    /// Launch the native egui Cockpit GUI (connects to an active daemon)
    Gui,
    /// Send a one-shot control command to the running daemon
    Ctl {
        #[command(subcommand)]
        action: CtlAction,
    },
}

#[derive(Subcommand, Debug)]
enum CtlAction {
    /// Print daemon, ship telemetry, fleet, TTS & brain status
    Status,
    /// Toggle Push-to-Talk microphone recording
    PttToggle,
    /// Start Push-to-Talk microphone recording
    PttStart,
    /// Stop Push-to-Talk microphone recording and send audio to the active LLM backend
    PttStop,
    /// Speak arbitrary text via the daemon's active TTS backend
    Say {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Immediately abort active TTS audio playback
    StopAudio,
    /// Reset the Salvage Anti-Cheat loss counter
    ResetSalvage,
    /// Enable or disable proactive Salvage-Desync voice alerts (`on` | `off`)
    SalvageAlerts {
        #[arg(value_parser = ["on", "off"])]
        mode: String,
    },
    /// Execute a ship control action or macro directly via the daemon (e.g. `landing_gear`)
    Action {
        action_id: String,
        /// Optional repeat override (1-10)
        #[arg(long)]
        repeat: Option<u32>,
        /// Optional delay in milliseconds before pressing keys
        #[arg(long, default_value_t = 0)]
        delay_ms: u64,
    },
    /// List all available ship control actions and current input backend status
    Actions,
    /// Enable or disable ship input controls (`on` | `off` | `dry-run` | `live`)
    Controls {
        #[arg(value_parser = ["on", "off", "dry-run", "live"])]
        mode: String,
    },
    /// Query or manage UEX Corp market data, trade routes & local 30-min cache
    Uex {
        #[command(subcommand)]
        action: UexCtlAction,
    },
    /// Cleanly shut down the running daemon
    Shutdown,
}

#[derive(Subcommand, Debug)]
enum UexCtlAction {
    /// Show UEX cache status and entry counts
    Status,
    /// Force-refresh core UEX datasets from API 2.0
    Refresh,
    /// Clear local UEX disk & memory cache
    ClearCache,
    /// Look up prices (commodity, raw ore, ship, item, refinery, or fuel)
    Price {
        /// Search term (e.g. "RMC", "Gold", "Quantanium", "Corsair", "XL-1")
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        /// Category: commodity | raw | ship/vehicle_buy | vehicle_rent | vehicle_info | item | refinery | fuel
        #[arg(long, default_value = "commodity")]
        category: String,
        /// Optional star system filter (e.g. Stanton, Pyro, Nyx)
        #[arg(long)]
        system: Option<String>,
        /// Sort mode for commodities: best_sell | best_buy | all
        #[arg(long, default_value = "best_sell")]
        mode: String,
        /// Max number of rows to display
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// Find top profitable trade routes (defaults to active ship from Game.log)
    Routes {
        /// Optional ship name override (e.g. "Drake Ironclad Assault")
        #[arg(long)]
        ship: Option<String>,
        /// Optional SCU cargo capacity override
        #[arg(long)]
        scu: Option<f64>,
        /// Optional budget cap in aUEC
        #[arg(long)]
        budget: Option<u64>,
        /// Optional origin location/terminal filter
        #[arg(long)]
        from: Option<String>,
        /// Optional destination location/terminal filter
        #[arg(long)]
        to: Option<String>,
        /// Optional star system filter
        #[arg(long)]
        system: Option<String>,
        /// Optional commodity filter
        #[arg(long)]
        commodity: Option<String>,
        /// Include illegal commodities / drugs
        #[arg(long)]
        illegal: bool,
        /// Avoid ground outposts (cities & stations only)
        #[arg(long)]
        no_outposts: bool,
        /// Max number of routes to display
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let base_dir = resolve_base_dir();

    if let Some(logfile) = cli.replay {
        return run_replay(&logfile);
    }

    if cli.bench_tts {
        return run_bench_tts(&base_dir);
    }

    let cfg = AppConfig::load_from_dir(&base_dir).unwrap_or_default();
    let socket_path = cfg.resolved_socket_path(cli.socket.as_deref());

    match cli.command {
        Some(Commands::Daemon) => daemon::run_daemon(base_dir, cli.socket),
        Some(Commands::Gui) => gui::run_gui(socket_path),
        Some(Commands::Ctl { action }) => run_ctl(&socket_path, action),
        None => {
            ensure_daemon_started(&socket_path)?;
            gui::run_gui(socket_path)
        }
    }
}

fn ensure_daemon_started(socket_path: &Path) -> Result<()> {
    if ipc::is_daemon_running(socket_path) {
        return Ok(());
    }

    let exe = std::env::current_exe().context("Konnte eigenen Binary-Pfad nicht ermitteln")?;
    Command::new(&exe)
        .arg("daemon")
        .arg("--socket")
        .arg(socket_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Konnte Daemon-Prozess '{}' nicht starten", exe.display()))?;

    for _ in 0..80 {
        if ipc::is_daemon_running(socket_path) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }

    bail!(
        "CORE-SC Daemon war nach 4 Sekunden nicht auf {} erreichbar. Starte `core-sc daemon` direkt im Terminal zur Diagnose.",
        socket_path.display()
    );
}

fn run_ctl(socket_path: &Path, action: CtlAction) -> Result<()> {
    if let CtlAction::Uex { action: uex_act } = action {
        return run_uex_ctl(socket_path, uex_act);
    }
    let list_actions_mode = matches!(action, CtlAction::Actions);
    let cmd = match action {
        CtlAction::Status | CtlAction::Actions => ClientCommand::RequestSnapshot,
        CtlAction::PttToggle => ClientCommand::PttToggle,
        CtlAction::PttStart => ClientCommand::PttStart,
        CtlAction::PttStop => ClientCommand::PttStop,
        CtlAction::Say { text } => ClientCommand::SpeakTest {
            text: text.join(" "),
        },
        CtlAction::StopAudio => ClientCommand::StopAudio,
        CtlAction::ResetSalvage => ClientCommand::ResetSalvage,
        CtlAction::SalvageAlerts { mode } => ClientCommand::SetSalvageAlerts {
            enabled: mode == "on",
        },
        CtlAction::Action {
            action_id,
            repeat,
            delay_ms,
        } => ClientCommand::ControlTrigger {
            action_id,
            repeat,
            delay_ms,
        },
        CtlAction::Controls { mode } => match mode.as_str() {
            "on" => ClientCommand::SetControlsEnabled { enabled: true },
            "off" => ClientCommand::SetControlsEnabled { enabled: false },
            "dry-run" => ClientCommand::SetControlsDryRun { enabled: true },
            _ => ClientCommand::SetControlsDryRun { enabled: false },
        },
        CtlAction::Uex { .. } => unreachable!(),
        CtlAction::Shutdown => ClientCommand::ShutdownDaemon,
    };

    let resp = ipc::send_one_shot(socket_path, &cmd).with_context(|| {
        format!(
            "Keine Verbindung zum CORE-SC Daemon auf {}. Läuft `core-sc daemon`?",
            socket_path.display()
        )
    })?;

    match resp {
        DaemonEvent::FullSnapshot {
            state,
            fleet,
            config,
            tts,
            controls,
            uex,
            debug,
            mic_recording,
            ..
        } => {
            if list_actions_mode {
                println!("=== CORE-SC Schiffssteuerung & Aktionen ===");
                println!(
                    "Status:   {} | Backend: {} (Pref: {}) | Dry-Run: {} | Pilotensitz-Guard: {} | Gefahr-Sperre: {}",
                    if config.controls.enabled { "AKTIV" } else { "AUS" },
                    controls.backend_status.active_backend,
                    config.controls.backend,
                    if config.controls.dry_run { "AN" } else { "aus" },
                    if config.controls.require_pilot_seat { "AN" } else { "aus" },
                    if config.controls.block_dangerous { "AN" } else { "AUS" },
                );
                println!("Detail:   {}", controls.backend_status.detail);
                println!();
                for a in &controls.actions {
                    println!(
                        "  [{}] {:<22} {:<26} {:<18} {}",
                        if a.enabled { "x" } else { " " },
                        a.id,
                        a.name,
                        format!("[{}]", a.keys),
                        a.category
                    );
                }
                return Ok(());
            }
            println!("=== CORE-SC Daemon Status ===");
            println!(
                "Daemon:   PID {} (seit {}) | Clients: {} | IPC RX/TX: {}/{}",
                debug.daemon_pid,
                debug.started_at,
                debug.connected_clients,
                debug.ipc_rx_count,
                debug.ipc_tx_count
            );
            println!("Socket:   {}", debug.socket_path);
            println!(
                "Game.log: {} ({} Zeilen, {} Events)",
                config.resolved_game_log, debug.parsed_lines, debug.matched_events
            );
            println!(
                "Co-Pilot: {} (Sarkasmus {}/10, Länge: {}, Proaktiv: {}, Salvage-Ansage: {}, Provider: {}, OpenAI/Groq: {}, Gemini: {})",
                config.copilot.name,
                config.copilot.sarcasm_level,
                config.copilot.response_length,
                if config.copilot.proactive_enabled {
                    "an"
                } else {
                    "aus"
                },
                if config.copilot.salvage_alerts_enabled {
                    "an"
                } else {
                    "aus"
                },
                config.llm_provider,
                if config.has_openai_api_key {
                    "bereit"
                } else {
                    "kein Key"
                },
                if config.has_api_key { "bereit" } else { "kein Key" }
            );
            println!(
                "Steuerung:{} | Backend: {} ({}) | Dry-Run: {} | Pilotensitz: {} | Gefahr-Sperre: {} | {} Aktionen",
                if config.controls.enabled { "aktiv" } else { "aus" },
                controls.backend_status.active_backend,
                controls.backend_status.detail,
                if config.controls.dry_run { "an" } else { "aus" },
                if config.controls.require_pilot_seat { "an" } else { "aus" },
                if config.controls.block_dangerous { "an" } else { "aus" },
                controls.actions.len()
            );
            println!(
                "UEX Corp: {} | Auth: {} | Cache-TTL: {} min / {} h | Sync: {} ({} Waren, {} Terminals, {} Schiffe, {} Preise)",
                if uex.enabled { "aktiv" } else { "aus" },
                if uex.has_api_key { "Bearer-Token" } else { "Public GET" },
                uex.price_cache_ttl_mins,
                uex.catalog_cache_ttl_hours,
                uex.last_price_sync,
                uex.commodities_count,
                uex.terminals_count,
                uex.vehicles_count,
                uex.commodity_prices_count,
            );
            println!(
                "TTS:      {} [{}] (Backend: {} · Cloud: {} [{}/{} Zeichen] · Lokal: {} · {} · {} · {}T · {:.0}%) — {}",
                if tts.enabled { "aktiv" } else { "aus" },
                tts.state,
                if tts.active_backend.is_empty() {
                    config.tts.backend.as_str()
                } else {
                    tts.active_backend.as_str()
                },
                crate::tts::google_cloud::short_voice_label(&config.tts.google_voice),
                tts.google_chars_used,
                tts.google_char_cap,
                tts.language,
                tts.voice,
                if tts.quantize { "INT8" } else { "FP32" },
                tts.threads,
                tts.volume * 100.0,
                tts.detail
            );
            if let Some(m) = debug.last_tts_metrics {
                println!(
                    "TTS-Last: TTFA {} ms | Total {} ms | Audio {} ms | RTF {:.2}x",
                    m.ttfa_ms, m.total_ms, m.audio_ms, m.rtf
                );
            }
            if !debug.brain.last_model.is_empty() {
                println!(
                    "Gemini:   {} ({} ms, {} Verlauf-Turns)",
                    debug.brain.last_model, debug.brain.last_latency_ms, debug.brain.history_turns
                );
            }
            println!(
                "Mikrofon: {} | Flotte: {} Schiffe (ASOP: {})",
                if mic_recording {
                    "AUFNAHME (PTT)"
                } else {
                    "bereit"
                },
                fleet.entries.len(),
                fleet
                    .asop_entitlements
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".to_string())
            );
            println!();
            println!("{}", state.to_prompt_context());
        }
        DaemonEvent::CommandAck { ok, message } => {
            if ok {
                println!("OK: {message}");
            } else {
                bail!("FEHLER: {message}");
            }
        }
        DaemonEvent::DaemonShuttingDown => {
            println!("OK: Daemon fährt sauber herunter.");
        }
        other => {
            println!("Antwort: {other:?}");
        }
    }

    Ok(())
}

fn run_uex_ctl(socket_path: &Path, action: UexCtlAction) -> Result<()> {
    let (cmd, timeout_secs, wait_result) = match action {
        UexCtlAction::Status => (ClientCommand::RequestSnapshot, 5, false),
        UexCtlAction::Refresh => (ClientCommand::UexRefresh { force: true }, 90, false),
        UexCtlAction::ClearCache => (ClientCommand::UexClearCache, 5, false),
        UexCtlAction::Price {
            query,
            category,
            system,
            mode,
            limit,
        } => (
            ClientCommand::UexSearchPrices {
                category,
                query: query.join(" "),
                star_system: system,
                location: None,
                mode,
                include_illegal: true,
                limit,
            },
            60,
            true,
        ),
        UexCtlAction::Routes {
            ship,
            scu,
            budget,
            from,
            to,
            system,
            commodity,
            illegal,
            no_outposts,
            limit,
        } => (
            ClientCommand::UexFindRoutes {
                ship_name: ship,
                cargo_scu: scu,
                budget_auec: budget,
                origin: from,
                destination: to,
                star_system: system,
                commodity,
                include_illegal: illegal.then_some(true),
                avoid_outposts: no_outposts.then_some(true),
                sort_by: "profit".into(),
                limit,
            },
            60,
            true,
        ),
    };

    let resp = ipc::send_one_shot_with_timeout(
        socket_path,
        &cmd,
        Duration::from_secs(timeout_secs),
        wait_result,
    )
    .with_context(|| {
        format!(
            "Keine Verbindung zum CORE-SC Daemon auf {}. Läuft `core-sc daemon`?",
            socket_path.display()
        )
    })?;

    match resp {
        DaemonEvent::FullSnapshot { uex, .. } => {
            println!("=== UEX Corp API 2.0 Status ===");
            println!(
                "Aktiv:       {} ({})",
                if uex.enabled { "ja" } else { "nein" },
                uex.base_url
            );
            println!(
                "Auth:        {}",
                if uex.has_api_key {
                    "Bearer-Token gesetzt"
                } else {
                    "Public GET (kein Key)"
                }
            );
            println!(
                "Cache-TTL:   {} min (Preise) / {} h (Kataloge)",
                uex.price_cache_ttl_mins, uex.catalog_cache_ttl_hours
            );
            println!(
                "Letzter Sync:{} {}",
                uex.last_price_sync,
                uex.price_cache_age_mins
                    .map(|m| format!("(vor {m} min)"))
                    .unwrap_or_default()
            );
            println!(
                "Bestand:     {} Waren · {} Terminals · {} Schiffe · {} Preise · {} Raw · {} Items · {} Raffinerien · {} Fuel",
                uex.commodities_count,
                uex.terminals_count,
                uex.vehicles_count,
                uex.commodity_prices_count,
                uex.raw_prices_count,
                uex.item_prices_count,
                uex.refinery_yields_count,
                uex.fuel_prices_count
            );
            if let Some(err) = uex.last_error {
                println!("Fehler:      {err}");
            }
        }
        DaemonEvent::UexQueryResult { result } => {
            println!("=== {} ({}) ===", result.title, result.timestamp);
            println!("{}", result.summary);
            for w in &result.warnings {
                println!("WARN: {w}");
            }
            println!();
            match result.payload {
                uex::UexQueryPayload::Routes { rows, .. } => {
                    for (i, r) in rows.iter().enumerate() {
                        println!(
                            "  {:>2}. {:<24} {} → {} | Kauf {:.0} / Verkauf {:.0} | {:.0} SCU | Profit {:.0} aUEC ({:.1}% ROI)",
                            i + 1,
                            r.commodity,
                            r.origin_terminal,
                            r.destination_terminal,
                            r.buy_price,
                            r.sell_price,
                            r.haul_scu,
                            r.total_profit,
                            r.roi_pct
                        );
                    }
                }
                uex::UexQueryPayload::CommodityPrices { rows, .. } => {
                    for r in rows {
                        println!(
                            "  {:<24} {:<30} Kauf: {:>8.0} | Verkauf: {:>8.0} | Stock/Demand: {:.0}/{:.0} SCU ({})",
                            r.commodity,
                            r.terminal,
                            r.price_buy,
                            r.price_sell,
                            r.stock_scu,
                            r.demand_scu,
                            r.star_system
                        );
                    }
                }
                uex::UexQueryPayload::VehiclePrices { rows, .. } => {
                    for r in rows {
                        println!(
                            "  {:<28} {:>5.0} SCU | {:>10.0} aUEC | {} ({})",
                            r.vehicle, r.scu, r.price_auec, r.terminal, r.location
                        );
                    }
                }
                uex::UexQueryPayload::ItemPrices { rows, .. } => {
                    for r in rows {
                        println!(
                            "  {:<32} Kauf: {:>9.0} aUEC | {} ({})",
                            r.item, r.price_buy, r.terminal, r.location
                        );
                    }
                }
                uex::UexQueryPayload::Refinery { yields, methods, .. } => {
                    for r in yields {
                        println!(
                            "  {:<18} {:+5.1}% | {} ({})",
                            r.commodity, r.bonus_pct, r.station, r.star_system
                        );
                    }
                    if !methods.is_empty() {
                        println!("\nMethoden (Yield/Cost/Speed):");
                        for m in methods {
                            println!(
                                "  {:<22} {}/3 · {}/3 · {}/3",
                                m.name, m.yield_rating, m.cost_rating, m.speed_rating
                            );
                        }
                    }
                }
                uex::UexQueryPayload::FuelPrices { rows, .. } => {
                    for r in rows {
                        println!(
                            "  {:<18} {:>8.1} aUEC | {} ({})",
                            r.fuel_type, r.price_buy, r.terminal, r.location
                        );
                    }
                }
            }
        }
        DaemonEvent::CommandAck { ok, message } => {
            if ok {
                println!("OK: {message}");
            } else {
                bail!("FEHLER: {message}");
            }
        }
        other => println!("Antwort: {other:?}"),
    }
    Ok(())
}

fn run_replay(logfile: &Path) -> Result<()> {
    let file = File::open(logfile)
        .with_context(|| format!("Logdatei konnte nicht geöffnet werden: {}", logfile.display()))?;
    let reader = BufReader::new(file);
    let mut parser = GameLogParser::new();

    println!("=== CORE-SC Log Replay: {} ===", logfile.display());
    for line in reader.lines() {
        let line = line?;
        if let Some(ev) = parser.parse_line(&line) {
            println!(
                "[{}] {:<18} (prio={}, proaktiv={:<5}) {}",
                ev.timestamp, ev.kind, ev.priority, ev.proactive, ev.summary
            );
        }
    }

    println!();
    println!(
        "Zusammenfassung: {} Zeilen geparst, {} Events erkannt.",
        parser.parsed_lines, parser.matched_events
    );
    println!();
    println!("{}", parser.state.to_prompt_context());
    Ok(())
}

fn run_bench_tts(base_dir: &Path) -> Result<()> {
    let cfg = AppConfig::load_from_dir(base_dir)?;
    let pron = PronunciationDict::new(base_dir.join("pronunciation.toml"));

    println!("=== CORE-SC Pocket TTS Benchmark ===");
    println!(
        "Konfiguration: Modell='{}', Stimme='{}', Modus={}, Threads={}",
        cfg.tts.language,
        cfg.tts.voice,
        if cfg.tts.quantize { "INT8" } else { "FP32" },
        cfg.tts.threads
    );

    let t_load = Instant::now();
    let mut engine = PocketEngine::load(&cfg.tts.language, cfg.tts.quantize, cfg.tts.threads)?;
    let load_ms = t_load.elapsed().as_millis();
    println!("Modell geladen in {load_ms} ms (Sample-Rate: {} Hz)", engine.sample_rate());

    let t_warm = Instant::now();
    engine.warmup(&cfg.tts.voice)?;
    let warm_ms = t_warm.elapsed().as_millis();
    println!("Warmup ('{}') in {warm_ms} ms", cfg.tts.voice);

    let original = "Deine Drake Vulture hat 14 SCU RMC bei CRU-L4 wegen Salvage-Desync verloren – 42k aUEC futsch, und jetzt ruft die Armistice Zone in 4.10.0.";
    let normalized = pron.normalize_for_tts(original);
    println!();
    println!("Original:     {original}");
    println!("Normalisiert: {normalized}");

    let stop = AtomicBool::new(false);
    let mut all_samples: Vec<f32> = Vec::new();
    let mut on_chunk = |pcm: &[f32]| -> Result<()> {
        all_samples.extend_from_slice(pcm);
        Ok(())
    };

    let metrics = engine.stream_text(&cfg.tts.voice, &normalized, &stop, &mut on_chunk)?;

    let (rms, peak) = if all_samples.is_empty() {
        (0.0f32, 0.0f32)
    } else {
        let mut sum_sq = 0.0f64;
        let mut peak = 0.0f32;
        for &s in &all_samples {
            sum_sq += (s as f64) * (s as f64);
            let a = s.abs();
            if a > peak {
                peak = a;
            }
        }
        ((sum_sq / all_samples.len() as f64).sqrt() as f32, peak)
    };

    let rt_mult = if metrics.rtf > 0.0 {
        1.0 / metrics.rtf
    } else {
        0.0
    };

    println!();
    println!("=== Ergebnisse ===");
    println!("TTFA:       {} ms", metrics.ttfa_ms);
    println!("Total:      {} ms", metrics.total_ms);
    println!("Audio:      {} ms ({} Samples @ {} Hz)", metrics.audio_ms, all_samples.len(), metrics.sample_rate);
    println!("RTF:        {:.3} ({:.2}x Echtzeit)", metrics.rtf, rt_mult);
    println!("Chunks:     {}", metrics.chunks);
    println!("Pegel:      RMS = {:.4} | Peak = {:.4}", rms, peak);

    Ok(())
}
