//! IPC `ClientCommand` dispatcher for GUI and `cora-sc ctl` clients.

use super::config_patch::{apply_config_patch, update_and_save_config};
use super::ctx::{DaemonCtx, TtsJob};
use super::events::{handle_parsed_line, trigger_scenario};
use super::ipc_session::send_ack;
use super::prompts::{clear_brain_history, handle_text_prompt, start_ptt, stop_ptt};
use super::uex_commands::{
    handle_set_uex_enabled, handle_uex_clear_cache, handle_uex_find_routes, handle_uex_refresh,
    handle_uex_search_prices,
};
use crate::brain::ShipCommandCall;
use crate::ipc::{ClientCommand, DaemonEvent};
use crate::tts::google_cloud::short_voice_label;
use crate::uex::{PriceSearchParams, RouteSearchParams};
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

pub(super) fn handle_client_command(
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
        ClientCommand::SetUexEnabled { enabled } => {
            handle_set_uex_enabled(ctx, client_tx, enabled);
        }
        ClientCommand::UexRefresh { force } => {
            handle_uex_refresh(ctx, client_tx, force);
        }
        ClientCommand::UexClearCache => {
            handle_uex_clear_cache(ctx, client_tx);
        }
        ClientCommand::UexFindRoutes {
            ship_name,
            cargo_scu,
            budget_auec,
            origin,
            destination,
            star_system,
            commodity,
            include_illegal,
            avoid_outposts,
            sort_by,
            limit,
        } => {
            handle_uex_find_routes(
                ctx,
                client_tx,
                RouteSearchParams {
                    ship_name,
                    cargo_scu,
                    budget_auec,
                    origin,
                    destination,
                    star_system,
                    commodity,
                    include_illegal,
                    avoid_outposts,
                    sort_by,
                    limit: if limit == 0 { 15 } else { limit },
                },
            );
        }
        ClientCommand::UexSearchPrices {
            category,
            query,
            star_system,
            location,
            mode,
            include_illegal,
            limit,
        } => {
            handle_uex_search_prices(
                ctx,
                client_tx,
                PriceSearchParams {
                    category,
                    query,
                    star_system,
                    location,
                    mode,
                    include_illegal,
                    limit: if limit == 0 { 25 } else { limit },
                },
            );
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
