//! Live telemetry state structs (`GameEvent`, `ShipState`) and LLM prompt context formatter.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameEvent {
    pub kind: String,
    pub summary: String,
    pub timestamp: String,
    pub proactive: bool,
    pub priority: u8, // 1=low, 2=medium, 3=high
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShipState {
    pub player: String,
    pub branch: String,
    pub build: String,
    pub current_ship: String,
    pub in_pilot_seat: bool,
    pub location: String,
    pub jurisdiction: String,
    pub quantum_target: Option<String>,
    pub quantum_in_transit: bool,
    pub armistice_zone: Option<bool>,
    pub monitored_space: Option<bool>,
    pub active_contracts: Vec<String>,
    pub active_objectives: Vec<String>,
    pub completed_objectives: Vec<String>,
    pub salvage_lost_count: u32,
    pub salvage_lost_units: u32,
    pub asop_entitlements: Option<u32>,
    pub fleet_summary: String,
    pub session_crashed: bool,
    pub recent_events: VecDeque<GameEvent>,
}

impl Default for ShipState {
    fn default() -> Self {
        Self {
            player: "Pilot".to_string(),
            branch: "unbekannt".to_string(),
            build: "unbekannt".to_string(),
            current_ship: "Zu Fuß / Unbekannt".to_string(),
            in_pilot_seat: false,
            location: "Unbekannt".to_string(),
            jurisdiction: "Unbekannt".to_string(),
            quantum_target: None,
            quantum_in_transit: false,
            armistice_zone: None,
            monitored_space: None,
            active_contracts: Vec::new(),
            active_objectives: Vec::new(),
            completed_objectives: Vec::new(),
            salvage_lost_count: 0,
            salvage_lost_units: 0,
            asop_entitlements: None,
            fleet_summary: String::new(),
            session_crashed: false,
            recent_events: VecDeque::with_capacity(20),
        }
    }
}

impl ShipState {
    pub fn to_prompt_context(&self) -> String {
        self.to_prompt_context_with_salvage(true)
    }

    pub fn to_prompt_context_with_salvage(&self, include_salvage_warnings: bool) -> String {
        let mut zone_flags = Vec::new();
        match self.armistice_zone {
            Some(true) => zone_flags.push("Armistice Zone"),
            Some(false) => zone_flags.push("Offener Raum / Waffen scharf"),
            None => {}
        }
        match self.monitored_space {
            Some(true) => zone_flags.push("Monitored Space"),
            Some(false) => zone_flags.push("Unmonitored Space"),
            None => {}
        }
        let zone_str = if zone_flags.is_empty() {
            "unbekannt".to_string()
        } else {
            zone_flags.join(", ")
        };

        let seat_str = if self.in_pilot_seat {
            "im Pilotensitz"
        } else {
            "nicht am Steuer"
        };
        let qt_str = match (&self.quantum_target, self.quantum_in_transit) {
            (Some(t), true) => format!("Unterwegs nach {t}"),
            (Some(t), false) => t.clone(),
            (None, _) => "keins".to_string(),
        };
        let contracts_str = if self.active_contracts.is_empty() {
            "keine".to_string()
        } else {
            self.active_contracts
                .iter()
                .rev()
                .take(3)
                .rev()
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        };
        let obj_str = if self.active_objectives.is_empty() {
            "keine".to_string()
        } else {
            self.active_objectives
                .iter()
                .rev()
                .take(3)
                .rev()
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        };
        let salvage_str = if !include_salvage_warnings {
            "Warnungen stummgeschaltet (nicht ungefragt erwähnen)".to_string()
        } else if self.salvage_lost_count > 0 {
            format!(
                "{}x Material vom Server verworfen ({} Einheiten)",
                self.salvage_lost_count, self.salvage_lost_units
            )
        } else {
            "keine Auffälligkeiten".to_string()
        };
        let recent = if self.recent_events.is_empty() {
            "  - keine Events".to_string()
        } else {
            self.recent_events
                .iter()
                .rev()
                .take(8)
                .rev()
                .map(|e| format!("  - [{}] {}", e.timestamp, e.summary))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let fleet_line = if self.fleet_summary.is_empty() {
            String::new()
        } else {
            format!("{}\n", self.fleet_summary)
        };
        let client_str = if self.session_crashed {
            "ABGESTÜRZT (Crash Handler – Status bereinigt)"
        } else {
            "läuft"
        };

        format!(
            "=== LIVE SCHIFFS-TELEMETRIE (Star Citizen {} Build {}) ===\n\
             Pilot: {}\n\
             Schiff: {} ({})\n\
             {}\
             Position: {} (Jurisdiction: {})\n\
             Sektor-Status: {}\n\
             Quantum-Ziel: {}\n\
             Aktive Aufträge: {}\n\
             Aktive Missionsziele: {}\n\
             Salvage-AntiCheat-Warnungen: {}\n\
             Client-Status: {}\n\
             Letzte Events:\n{}",
            self.branch,
            self.build,
            self.player,
            self.current_ship,
            seat_str,
            fleet_line,
            self.location,
            self.jurisdiction,
            zone_str,
            qt_str,
            contracts_str,
            obj_str,
            salvage_str,
            client_str,
            recent
        )
    }
}
