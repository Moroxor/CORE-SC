//! Live `Game.log` event processing, fleet sync, and debug scenario injection.

use super::ctx::DaemonCtx;
use super::prompts::{handle_proactive_event, note_brain_session_reset};
use crate::ipc::DaemonEvent;
use crate::log_parser::GameEvent;
use chrono::{Local, Utc};
use std::sync::Arc;
use std::thread;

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

pub(super) fn trigger_scenario(ctx: &Arc<DaemonCtx>, scenario: &str) -> (bool, String) {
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

pub(super) fn handle_parsed_line(ctx: &Arc<DaemonCtx>, line: &str, allow_proactive: bool) {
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

pub(super) fn process_game_event(ctx: &Arc<DaemonCtx>, ev: GameEvent, allow_proactive: bool) {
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
