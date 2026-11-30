//! Live Star Citizen 4.10.x Game.log parser with crash, mission & salvage memory hygiene (100% read-only).

mod patterns;
mod state;
mod watcher;
#[cfg(test)]
mod tests;

pub use patterns::{
    RE_ENTITLEMENTS, RE_NAV_PILOT_SEAT, RE_QT_SELECT, RE_TS, RE_VEHICLE_CTRL,
    format_location_name, format_ship_name, parse_local_time,
};
pub use state::{GameEvent, ShipState};
pub use watcher::GameLogWatcher;

use patterns::*;

pub struct GameLogParser {
    pub state: ShipState,
    last_corpse_ts: String,
    salvage_notified_at: u32,
    last_ts: Option<String>,
    pending_respawn: bool,
    respawn_origin: String,
    pub parsed_lines: u64,
    pub matched_events: u64,
}

impl Default for GameLogParser {
    fn default() -> Self {
        Self::new()
    }
}

impl GameLogParser {
    pub fn new() -> Self {
        Self {
            state: ShipState::default(),
            last_corpse_ts: String::new(),
            salvage_notified_at: 0,
            last_ts: None,
            pending_respawn: false,
            respawn_origin: String::new(),
            parsed_lines: 0,
            matched_events: 0,
        }
    }

    pub fn reset_salvage(&mut self) {
        self.state.salvage_lost_count = 0;
        self.state.salvage_lost_units = 0;
        self.salvage_notified_at = 0;
    }

    /// Clears all volatile session telemetry (position, ship, seat, QT, missions, salvage, stale events).
    /// Preserves persistent identity fields (player, branch, build, asop_entitlements, fleet_summary).
    pub fn clear_volatile_state(&mut self, crashed: bool) {
        self.state.current_ship = "Zu Fuß / Unbekannt".to_string();
        self.state.in_pilot_seat = false;
        self.state.location = "Unbekannt".to_string();
        self.state.jurisdiction = "Unbekannt".to_string();
        self.state.quantum_target = None;
        self.state.quantum_in_transit = false;
        self.state.armistice_zone = None;
        self.state.monitored_space = None;
        self.state.active_contracts.clear();
        self.state.active_objectives.clear();
        self.state.completed_objectives.clear();
        self.reset_salvage();
        self.state.session_crashed = crashed;
        self.state.recent_events.clear();
        self.pending_respawn = false;
        self.respawn_origin.clear();
    }

    pub fn reset_for_new_session(&mut self) {
        let player = self.state.player.clone();
        let fleet_summary = self.state.fleet_summary.clone();
        let entitlements = self.state.asop_entitlements;
        self.state = ShipState {
            player,
            fleet_summary,
            asop_entitlements: entitlements,
            ..ShipState::default()
        };
        self.last_corpse_ts.clear();
        self.salvage_notified_at = 0;
        self.last_ts = None;
        self.pending_respawn = false;
        self.respawn_origin.clear();
    }

    pub fn parse_line(&mut self, line: &str) -> Option<GameEvent> {
        self.parsed_lines += 1;
        if line.trim().is_empty() {
            return None;
        }

        let ts = parse_local_time(line, self.last_ts.as_deref());
        if RE_TS.is_match(line) {
            self.last_ts = Some(ts.clone());
        }

        if let Some(c) = RE_BRANCH.captures(line) {
            self.state.branch = c[1].to_string();
            return None;
        }
        if let Some(c) = RE_BUILD.captures(line) {
            self.state.build = c[1].to_string();
            return None;
        }
        if let Some(c) = RE_ENTITLEMENTS.captures(line) {
            if let Ok(ent) = c[1].parse::<u32>()
                && ent > 0
            {
                self.state.asop_entitlements = Some(ent);
            }
            return None;
        }
        if let Some(c) = RE_PLAYER.captures(line)
            && let Some(m) = c.get(1).or_else(|| c.get(2))
        {
            self.state.player = m.as_str().to_string();
        }

        // 1. CIG Crash Handler -> snapshot context for the crash event, then scrub volatile state!
        if RE_CRASH.is_match(line) {
            let prev_ship = self.state.current_ship.clone();
            let prev_loc = self.state.location.clone();
            let dropped = self.state.active_contracts.len().max(self.state.active_objectives.len());
            self.clear_volatile_state(true);
            let detail = match (prev_ship != "Zu Fuß / Unbekannt", prev_loc != "Unbekannt") {
                (true, true) => format!(" (zuletzt: {prev_ship} bei {prev_loc})"),
                (false, true) => format!(" (zuletzt bei {prev_loc})"),
                (true, false) => format!(" (zuletzt: {prev_ship})"),
                (false, false) => String::new(),
            };
            let drop_note = if dropped > 0 {
                format!(" Position, {dropped} Mission(en) & Salvage-Zähler bereinigt.")
            } else {
                " Position, Missionen & Salvage-Zähler bereinigt.".to_string()
            };
            return Some(self.record(GameEvent {
                kind: "game_crash".to_string(),
                summary: format!("Star Citizen ist abgestürzt{detail}.{drop_note}"),
                timestamp: ts,
                proactive: true,
                priority: 3,
            }));
        }

        // 2. Clean quit -> scrub volatile state too
        if let Some(c) = RE_QUIT.captures(line) {
            let reason = c[1].trim().to_string();
            let code = c[2].trim().to_string();
            self.clear_volatile_state(false);
            return Some(self.record(GameEvent {
                kind: "game_quit".to_string(),
                summary: format!("Spiel beendet ({reason}, Exit-Code {code}). Status bereinigt."),
                timestamp: ts,
                proactive: false,
                priority: 1,
            }));
        }

        // 3. Location via inventory request
        if let Some(c) = RE_LOCATION_INV.captures(line) {
            let loc = format_location_name(&c[2]);
            let prev_loc = self.state.location.clone();
            if self.pending_respawn {
                let origin = if self.respawn_origin.is_empty() {
                    prev_loc
                } else {
                    self.respawn_origin.clone()
                };
                self.pending_respawn = false;
                self.respawn_origin.clear();
                self.state.location = loc.clone();
                self.state.in_pilot_seat = false;
                self.state.current_ship = "Zu Fuß / Unbekannt".to_string();
                self.state.quantum_target = None;
                self.state.quantum_in_transit = false;
                self.reset_salvage();
                return Some(self.record(GameEvent {
                    kind: "respawn_location".to_string(),
                    summary: format!("Nach Notfall-Evakuierung (aus {origin}) aufgewacht in {loc}."),
                    timestamp: ts,
                    proactive: true,
                    priority: 3,
                }));
            }
            if loc != prev_loc {
                self.state.location = loc.clone();
                let is_real_move = prev_loc != "Unbekannt";
                return Some(self.record(GameEvent {
                    kind: "location_change".to_string(),
                    summary: if is_real_move {
                        format!("Standort gewechselt: {prev_loc} → {loc}.")
                    } else {
                        format!("Standort aktualisiert: {loc}.")
                    },
                    timestamp: ts,
                    proactive: is_real_move,
                    priority: if is_real_move { 2 } else { 1 },
                }));
            }
            return None;
        }

        // 4. Vehicle control (entering / leaving pilot seat)
        if let Some(c) = RE_VEHICLE_CTRL.captures(line) {
            let action = &c[1];
            let ship = format_ship_name(&c[2]);
            let prev_ship = self.state.current_ship.clone();
            self.state.current_ship = ship.clone();
            self.state.session_crashed = false;
            if action == "SetDriver" {
                self.state.in_pilot_seat = true;
                let changed = ship != prev_ship;
                return Some(self.record(GameEvent {
                    kind: "ship_enter".to_string(),
                    summary: format!("Pilotensitz übernommen: {ship}."),
                    timestamp: ts,
                    proactive: changed,
                    priority: if changed { 2 } else { 1 },
                }));
            } else {
                self.state.in_pilot_seat = false;
                self.state.quantum_in_transit = false;
                return Some(self.record(GameEvent {
                    kind: "ship_exit".to_string(),
                    summary: format!("Pilotensitz verlassen: {ship}."),
                    timestamp: ts,
                    proactive: false,
                    priority: 1,
                }));
            }
        }

        // 4b. SC 4.10+ pilot-seat takeover detection:
        // CIG 4.10 only logs `ClearDriver` on seat exit and omits `SetDriver` on seat enter,
        // but fires `CSCItemNavigation::GetStarmapRouteSegmentData` strictly for the local
        // player's active pilot-seat ship HUD! Deduplicate so repeated ticks cause zero spam.
        if let Some(c) = RE_NAV_PILOT_SEAT.captures(line) {
            let ship = format_ship_name(&c[1]);
            if !self.state.in_pilot_seat || self.state.current_ship != ship {
                let prev_ship = self.state.current_ship.clone();
                self.state.current_ship = ship.clone();
                self.state.in_pilot_seat = true;
                self.state.session_crashed = false;
                let changed = prev_ship != "Zu Fuß / Unbekannt" && prev_ship != ship;
                return Some(self.record(GameEvent {
                    kind: "ship_enter".to_string(),
                    summary: format!("Pilotensitz übernommen: {ship}."),
                    timestamp: ts,
                    proactive: changed,
                    priority: if changed { 2 } else { 1 },
                }));
            }
            return None;
        }

        // 4c. SC 4.10+ multiline ship comms channel join/leave (boarding / leaving ship interior)
        if let Some(c) = RE_SHIP_CHANNEL_JOIN.captures(line) {
            let ship = c[1].trim().to_string();
            if !ship.is_empty() && self.state.current_ship != ship {
                self.state.current_ship = ship.clone();
                self.state.session_crashed = false;
                return Some(self.record(GameEvent {
                    kind: "ship_board".to_string(),
                    summary: format!("Schiff betreten: {ship}."),
                    timestamp: ts,
                    proactive: false,
                    priority: 1,
                }));
            }
            return None;
        }
        if let Some(c) = RE_SHIP_CHANNEL_LEAVE.captures(line) {
            let ship = c[1].trim().to_string();
            let was_on_ship = self.state.in_pilot_seat
                || self.state.current_ship != "Zu Fuß / Unbekannt";
            self.state.in_pilot_seat = false;
            self.state.current_ship = "Zu Fuß / Unbekannt".to_string();
            self.state.quantum_in_transit = false;
            if was_on_ship {
                return Some(self.record(GameEvent {
                    kind: "ship_leave".to_string(),
                    summary: format!("Schiff verlassen: {ship}."),
                    timestamp: ts,
                    proactive: false,
                    priority: 1,
                }));
            }
            return None;
        }

        // 5. Quantum target selected
        if let Some(c) = RE_QT_SELECT.captures(line) {
            let ship = format_ship_name(&c[1]);
            let dest = format_location_name(&c[2]);
            let prev_dest = self.state.quantum_target.clone();
            self.state.current_ship = ship.clone();
            self.state.in_pilot_seat = true;
            self.state.quantum_target = Some(dest.clone());
            self.state.quantum_in_transit = true;
            let is_new = prev_dest.as_deref() != Some(dest.as_str());
            return Some(self.record(GameEvent {
                kind: "quantum_target".to_string(),
                summary: format!("Quantum-Route gesetzt ({ship}): Ziel {dest}."),
                timestamp: ts,
                proactive: is_new,
                priority: if is_new { 2 } else { 1 },
            }));
        }

        // 6. Quantum arrived
        if let Some(c) = RE_QT_ARRIVED.captures(line) {
            let ship = format_ship_name(&c[1]);
            self.state.current_ship = ship.clone();
            self.state.quantum_in_transit = false;
            let dest = self
                .state
                .quantum_target
                .clone()
                .unwrap_or_else(|| "Zielpunkt".to_string());
            if let Some(qt) = &self.state.quantum_target {
                self.state.location = qt.clone();
            }
            return Some(self.record(GameEvent {
                kind: "quantum_arrived".to_string(),
                summary: format!("Quantum-Sprung abgeschlossen ({ship}): Angekommen bei {dest}."),
                timestamp: ts,
                proactive: true,
                priority: 2,
            }));
        }

        // 7. HUD Notifications (Contracts, Objectives, Armistice, Monitored Space, Respawn, Legal)
        if let Some(c) = RE_HUD_NOTIF.captures(line) {
            let msg = c[1].trim().trim_end_matches(':').trim().to_string();
            let low = msg.to_lowercase();

            if low.contains("entering armistice zone") {
                if self.state.armistice_zone != Some(true) {
                    self.state.armistice_zone = Some(true);
                    return Some(self.record(GameEvent {
                        kind: "armistice_enter".into(),
                        summary: "Armistice Zone betreten.".into(),
                        timestamp: ts,
                        proactive: false,
                        priority: 1,
                    }));
                }
                return None;
            }
            if low.contains("leaving armistice zone") {
                if self.state.armistice_zone != Some(false) {
                    self.state.armistice_zone = Some(false);
                    return Some(self.record(GameEvent {
                        kind: "armistice_leave".into(),
                        summary: "Armistice Zone verlassen – Waffen scharf.".into(),
                        timestamp: ts,
                        proactive: false,
                        priority: 1,
                    }));
                }
                return None;
            }
            if low.contains("entered monitored space") {
                self.state.monitored_space = Some(true);
                return None;
            }
            if low.contains("exited monitored space")
                || low.contains("left monitored space")
                || low.contains("leaving monitored space")
            {
                if self.state.monitored_space != Some(false) {
                    self.state.monitored_space = Some(false);
                    return Some(self.record(GameEvent {
                        kind: "unmonitored_space".into(),
                        summary: "Unmonitored Space betreten.".into(),
                        timestamp: ts,
                        proactive: false,
                        priority: 1,
                    }));
                }
                return None;
            }
            if let Some(rest) = strip_prefix_ci(&msg, "contract accepted:") {
                let contract = rest.trim().to_string();
                if !contract.is_empty() && !self.state.active_contracts.contains(&contract) {
                    self.state.active_contracts.push(contract.clone());
                }
                // Fresh mission starts with a clean salvage counter
                self.reset_salvage();
                return Some(self.record(GameEvent {
                    kind: "contract_accepted".into(),
                    summary: format!("Auftrag angenommen: {contract}"),
                    timestamp: ts,
                    proactive: true,
                    priority: 2,
                }));
            }
            if let Some(rest) = strip_prefix_ci(&msg, "contract complete:") {
                let contract = rest.trim().to_string();
                self.remove_contract_and_related_objectives(&contract);
                self.reset_salvage();
                return Some(self.record(GameEvent {
                    kind: "contract_complete".into(),
                    summary: format!("Auftrag abgeschlossen: {contract} (Salvage-Zähler zurückgesetzt)."),
                    timestamp: ts,
                    proactive: true,
                    priority: 2,
                }));
            }
            if let Some(rest) = strip_prefix_ci(&msg, "contract failed:")
                .or_else(|| strip_prefix_ci(&msg, "contract abandoned:"))
            {
                let contract = rest.trim().to_string();
                self.remove_contract_and_related_objectives(&contract);
                self.reset_salvage();
                return Some(self.record(GameEvent {
                    kind: "contract_failed".into(),
                    summary: format!("Auftrag beendet/abgebrochen: {contract} (Salvage-Zähler zurückgesetzt)."),
                    timestamp: ts,
                    proactive: true,
                    priority: 2,
                }));
            }
            if let Some(rest) = strip_prefix_ci(&msg, "new objective:") {
                let obj = rest.trim().to_string();
                if !obj.is_empty() && !self.state.active_objectives.contains(&obj) {
                    self.state.active_objectives.push(obj.clone());
                }
                return Some(self.record(GameEvent {
                    kind: "mission_new".into(),
                    summary: format!("Neues Missionsziel: {obj}"),
                    timestamp: ts,
                    proactive: false,
                    priority: 1,
                }));
            }
            if let Some(rest) = strip_prefix_ci(&msg, "objective complete:") {
                let obj = rest.trim().to_string();
                let norm = obj.trim_end_matches('.').to_lowercase();
                self.state
                    .active_objectives
                    .retain(|o| o.trim_end_matches('.').to_lowercase() != norm);
                self.state.completed_objectives.push(obj.clone());
                if norm.contains("salvage") {
                    self.reset_salvage();
                }
                return Some(self.record(GameEvent {
                    kind: "mission_complete".into(),
                    summary: format!("Missionsziel abgeschlossen: {obj}"),
                    timestamp: ts,
                    proactive: true,
                    priority: 2,
                }));
            }
            if let Some(rest) = strip_prefix_ci(&msg, "objective withdrawn:")
                .or_else(|| strip_prefix_ci(&msg, "objective failed:"))
            {
                let obj = rest.trim().to_string();
                let norm = obj.trim_end_matches('.').to_lowercase();
                self.state
                    .active_objectives
                    .retain(|o| o.trim_end_matches('.').to_lowercase() != norm);
                if norm.contains("salvage") {
                    self.reset_salvage();
                }
                return Some(self.record(GameEvent {
                    kind: "mission_withdrawn".into(),
                    summary: format!("Missionsziel entfernt: {obj}"),
                    timestamp: ts,
                    proactive: false,
                    priority: 1,
                }));
            }
            if low.contains("emergency services") || low.contains("medical rescue") {
                self.pending_respawn = true;
                self.respawn_origin = self.state.location.clone();
                self.state.in_pilot_seat = false;
                self.state.quantum_in_transit = false;
                self.reset_salvage();
                return Some(self.record(GameEvent {
                    kind: "emergency_respawn".into(),
                    summary: format!(
                        "Notfall-Evakuierung / Backspace-Ausstieg in {} ausgelöst ({msg}).",
                        self.state.location
                    ),
                    timestamp: ts,
                    proactive: true,
                    priority: 3,
                }));
            }
            if low.contains("jurisdiction") && low.starts_with("entered ") {
                let jur = msg["Entered ".len()..]
                    .replace(" Jurisdiction", "")
                    .trim()
                    .to_string();
                if !jur.is_empty() && jur != self.state.jurisdiction {
                    self.state.jurisdiction = jur;
                }
                return None;
            }
            if low.contains("crimestat") || low.contains("trespassing") {
                return Some(self.record(GameEvent {
                    kind: "legal_warning".into(),
                    summary: format!("Warnung: {msg}"),
                    timestamp: ts,
                    proactive: true,
                    priority: 3,
                }));
            }
            return None;
        }

        // 8. Salvage Anti-Cheat drop detection
        if let Some(c) = RE_SALVAGE_NOTARGET.captures(line) {
            let units = c[2].parse::<u32>().unwrap_or(0);
            self.state.salvage_lost_count += 1;
            self.state.salvage_lost_units += units;
            let cnt = self.state.salvage_lost_count;
            let should_alert = cnt == 3 || (cnt > 3 && cnt - self.salvage_notified_at >= 8);
            if should_alert {
                self.salvage_notified_at = cnt;
                return Some(self.record(GameEvent {
                    kind: "salvage_stolen".into(),
                    summary: format!(
                        "Salvage-Desync: Server hat bereits {cnt}x Material verworfen (insgesamt {} Einheiten).",
                        self.state.salvage_lost_units
                    ),
                    timestamp: ts,
                    proactive: true,
                    priority: 2,
                }));
            }
            return None;
        }

        // 9. Vehicle destroyed
        if let Some(c) = RE_VEHICLE_DESTROYED.captures(line) {
            let ship = format_ship_name(&c[2]);
            let reason = c[3].to_string();
            let killer = if c[4].is_empty() {
                "Unbekannt".to_string()
            } else {
                c[4].to_string()
            };
            let involves_player = killer.to_lowercase().contains(&self.state.player.to_lowercase())
                || line.to_lowercase().contains(&self.state.player.to_lowercase());
            return Some(self.record(GameEvent {
                kind: "vehicle_destroyed".into(),
                summary: format!("Schiff zerstört: {ship} (Grund: {reason}, Verursacher: {killer})."),
                timestamp: ts,
                proactive: involves_player,
                priority: if involves_player { 3 } else { 1 },
            }));
        }

        // 10. Actor Death / Corpse
        if let Some(c) = RE_ACTOR_DEATH.captures(line) {
            let victim = &c[1];
            let zone = if c[2].is_empty() { "unbekannter Zone" } else { &c[2] };
            let killer = &c[3];
            if victim.eq_ignore_ascii_case(&self.state.player) {
                self.state.in_pilot_seat = false;
                self.state.current_ship = "Zu Fuß / Unbekannt".to_string();
                self.state.quantum_target = None;
                self.state.quantum_in_transit = false;
                self.reset_salvage();
                return Some(self.record(GameEvent {
                    kind: "player_death".into(),
                    summary: format!("Du wurdest ausgeschaltet (von {killer} in {zone})."),
                    timestamp: ts,
                    proactive: true,
                    priority: 3,
                }));
            }
            if killer.eq_ignore_ascii_case(&self.state.player) {
                return Some(self.record(GameEvent {
                    kind: "player_kill".into(),
                    summary: format!("Ziel ausgeschaltet: {victim}."),
                    timestamp: ts,
                    proactive: true,
                    priority: 2,
                }));
            }
            return None;
        }

        if RE_CORPSE.is_match(line) && ts != self.last_corpse_ts {
            self.last_corpse_ts = ts.clone();
            return Some(self.record(GameEvent {
                kind: "corpse_recovery".into(),
                summary: "Charakter-Tod / Item-Recovery registriert.".into(),
                timestamp: ts,
                proactive: true,
                priority: 3,
            }));
        }

        None
    }

    fn remove_contract_and_related_objectives(&mut self, contract: &str) {
        let norm_c = contract.trim_end_matches('.').to_lowercase();
        self.state
            .active_contracts
            .retain(|c| c.trim_end_matches('.').to_lowercase() != norm_c);

        // Extract claim ID like "#13151" or ship name from salvage contract to prune lingering sub-objectives
        let claim_token = norm_c
            .split_whitespace()
            .find(|tok| tok.starts_with('#'))
            .map(|tok| tok.trim_end_matches(':').to_string());
        if let Some(claim) = claim_token {
            self.state
                .active_objectives
                .retain(|o| !o.to_lowercase().contains(&claim));
        }
        // If no contracts remain active at all, clear lingering salvage objectives so stale tasks don't stick around
        if self.state.active_contracts.is_empty() {
            self.state.active_objectives.clear();
        }
    }

    fn record(&mut self, event: GameEvent) -> GameEvent {
        self.matched_events += 1;
        if self.state.recent_events.len() >= 20 {
            self.state.recent_events.pop_front();
        }
        self.state.recent_events.push_back(event.clone());
        event
    }
}
