//! Live Star Citizen 4.10.x Game.log parser with crash, mission & salvage memory hygiene (100% read-only).

use chrono::{DateTime, Local};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;

static MANUFACTURER_MAP: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("AEGS", "Aegis"),
        ("ANVL", "Anvil"),
        ("ARGO", "Argo"),
        ("BANU", "Banu"),
        ("CNOU", "Consolidated Outland"),
        ("CRUS", "Crusader"),
        ("DRAK", "Drake"),
        ("ESPR", "Esperia"),
        ("GAMA", "Gatac"),
        ("GATC", "Gatac"),
        ("GRIN", "Greycat"),
        ("KRIG", "Kruger"),
        ("MIRA", "Mirai"),
        ("MISC", "MISC"),
        ("ORIG", "Origin"),
        ("RSI", "RSI"),
        ("TUMB", "Tumbril"),
        ("VNCL", "Vanduul"),
        ("XIAN", "Aopoa"),
    ])
});

static KNOWN_LOCATIONS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("stanton1_lorville", "Lorville (Hurston)"),
        ("stanton2_orison", "Orison (Crusader)"),
        ("orison_loc", "Orison (Crusader)"),
        ("cru_leo", "Seraphim Station (Crusader)"),
        ("stanton3_area18", "Area18 (ArcCorp)"),
        ("stanton4_newbabbage", "New Babbage (microTech)"),
        ("newbabbage", "New Babbage (microTech)"),
        ("ooc_stanton_1_hurston", "Hurston"),
        ("ooc_stanton_2_crusader", "Crusader"),
        ("ooc_stanton_3_arccorp", "ArcCorp"),
        ("ooc_stanton_4_microtech", "microTech"),
        ("nyx_levski", "Levski (Nyx)"),
        ("rr_jp_nyxcastra", "Nyx–Castra Jump Point Station"),
        ("rs_ext_nyx-castra_jp1", "Nyx–Castra Jump Point"),
        ("jp_stantonmagnus", "Stanton–Magnus Jump Point"),
    ])
});

pub static RE_TS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^<(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d+Z)>").unwrap());
static RE_BRANCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Branch:\s+(\S+)").unwrap());
static RE_BUILD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[CIG\]\s+build_version\[(\d+)\]").unwrap());
static RE_PLAYER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Player\[([A-Za-z0-9_\-]+)\]|user \[([A-Za-z0-9_\-]+)\]").unwrap());
static RE_LOCATION_INV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<RequestLocationInventory>.*?Player\[([^\]]+)\].*?Location\[([^\]]+)\]").unwrap()
});
pub static RE_VEHICLE_CTRL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Vehicle Control Flow>.*?CVehicleMovementBase::(SetDriver|ClearDriver):.*?'([^']+)'")
        .unwrap()
});
pub static RE_NAV_PILOT_SEAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\[ItemNavigation\].*?\|\s*([A-Za-z0-9_]+)\[\d+\]\|CSCItemNavigation::GetStarmapRouteSegmentData\|",
    )
    .unwrap()
});
static RE_SHIP_CHANNEL_JOIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"<SHUDEvent_OnNotification> Added notification "You have joined channel '([^':\r\n]+?)\s*:\s*([^'\r\n]+)'"#,
    )
    .unwrap()
});
static RE_SHIP_CHANNEL_LEAVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"<SHUDEvent_OnNotification> Added notification "You have left (?:the )?channel '([^':\r\n]+?)\s*:\s*([^'\r\n]+)'"#,
    )
    .unwrap()
});
pub static RE_QT_SELECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Player Selected Quantum Target - Local>.*?\|\s*([A-Za-z0-9_]+)\[\d+\]\|.*?selected point\s+(\S+)\s+as their destination").unwrap()
});
static RE_QT_ARRIVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Quantum Drive Arrived - Arrived at Final Destination>.*?\|\s*([A-Za-z0-9_]+)\[\d+\]\|")
        .unwrap()
});
static RE_HUD_NOTIF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<SHUDEvent_OnNotification> Added notification "([^"\r\n]+)"#).unwrap());
static RE_SALVAGE_NOTARGET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<SetSalvageRepairAmmoCount_NoTarget>.*?user \[([^\]]+)\].*?add \[(\d+)\] ammo")
        .unwrap()
});
static RE_VEHICLE_DESTROYED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Vehicle Destroyed> Vehicle '([^']+)' \[\d+\] class '([^']+)'.*?destroyed: reason \[([^\]]+)\].*?killer '([^']*)'").unwrap()
});
static RE_ACTOR_DEATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Actor Death> CActor::Kill: '([^']+)' \[\d+\] in zone '([^']*)'.*?killed by '([^']+)'")
        .unwrap()
});
static RE_CORPSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"CSCActorCorpseUtils::PopulateItemPortForItemRecoveryEntitlement").unwrap()
});
static RE_CRASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Cloud Imperium Games public crash handler taking over").unwrap());
static RE_QUIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<SystemQuit>.*?reason=([^,]+),\s*exitCode=(-?\d+)").unwrap());
pub static RE_ENTITLEMENTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<VehicleListQuery>.*?Retrieved\s+(\d+)\s+entitlements\s+out\s+of\s+(\d+)\s+vehicules")
        .unwrap()
});
static RE_ENTITY_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_\d{6,}$").unwrap());
static RE_ENTITY_TAGS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)_(PU|AI|CRIM|Tutorial)+$").unwrap());
static RE_LOC_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(ooc_|rs_ext_|rr_)").unwrap());
static RE_LOC_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)_loc$").unwrap());

pub fn format_ship_name(raw_name: &str) -> String {
    let cleaned = RE_ENTITY_SUFFIX.replace(raw_name.trim(), "");
    let cleaned = RE_ENTITY_TAGS.replace(&cleaned, "");
    let parts: Vec<&str> = cleaned.split('_').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return raw_name.trim().to_string();
    }
    if let Some(mfg) = MANUFACTURER_MAP.get(parts[0].to_uppercase().as_str())
        && parts.len() > 1
    {
        return format!("{mfg} {}", parts[1..].join(" "));
    }
    parts.join(" ")
}

pub fn format_location_name(raw_loc: &str) -> String {
    let key = raw_loc.trim().to_lowercase();
    if let Some(known) = KNOWN_LOCATIONS.get(key.as_str()) {
        return (*known).to_string();
    }
    let cleaned = RE_LOC_PREFIX.replace(raw_loc.trim(), "");
    let cleaned = RE_LOC_SUFFIX.replace(&cleaned, "");
    let replaced = cleaned.replace(['_', '-'], " ");
    replaced
        .split_whitespace()
        .map(|w| {
            if w.chars().all(|c| c.is_lowercase() || !c.is_alphabetic()) {
                let mut ch = w.chars();
                match ch.next() {
                    Some(first) => format!("{}{}", first.to_uppercase(), ch.as_str()),
                    None => String::new(),
                }
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_local_time(line: &str, fallback: Option<&str>) -> String {
    if let Some(caps) = RE_TS.captures(line)
        && let Ok(dt) = DateTime::parse_from_rfc3339(&caps[1])
    {
        return dt.with_timezone(&Local).format("%H:%M:%S").to_string();
    }
    fallback
        .map(str::to_string)
        .unwrap_or_else(|| Local::now().format("%H:%M:%S").to_string())
}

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

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let low = text.to_lowercase();
    if low.starts_with(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}

#[cfg(unix)]
fn file_inode(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.ino()
}

#[cfg(not(unix))]
fn file_inode(meta: &std::fs::Metadata) -> u64 {
    meta.len()
}

pub struct GameLogWatcher {
    log_path: PathBuf,
    parser: Arc<Mutex<GameLogParser>>,
    stop_flag: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl GameLogWatcher {
    pub fn new(log_path: PathBuf, parser: Arc<Mutex<GameLogParser>>) -> Self {
        Self {
            log_path,
            parser,
            stop_flag: Arc::new(AtomicBool::new(false)),
            handle: None,
        }
    }

    /// Reads the existing Game.log once to hydrate initial state without firing live proactive alerts.
    pub fn hydrate(&self) -> (Option<u64>, u64) {
        let Ok(meta) = std::fs::metadata(&self.log_path) else {
            return (None, 0);
        };
        let inode = file_inode(&meta);
        let Ok(file) = File::open(&self.log_path) else {
            return (Some(inode), 0);
        };
        let mut reader = BufReader::new(file);
        let mut buf = String::new();
        let mut guard = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        guard.reset_for_new_session();
        while let Ok(n) = reader.read_line(&mut buf) {
            if n == 0 {
                break;
            }
            guard.parse_line(&buf);
            buf.clear();
        }
        let offset = reader.stream_position().unwrap_or(meta.len());
        (Some(inode), offset)
    }

    pub fn start<F>(&mut self, initial_inode: Option<u64>, initial_offset: u64, on_event: F)
    where
        F: Fn(GameEvent, ShipState) + Send + 'static,
    {
        let log_path = self.log_path.clone();
        let parser = self.parser.clone();
        let stop = self.stop_flag.clone();

        self.handle = Some(thread::spawn(move || {
            let mut inode = initial_inode;
            let mut offset = initial_offset;
            while !stop.load(Ordering::Relaxed) {
                if let Ok(meta) = std::fs::metadata(&log_path) {
                    let cur_ino = file_inode(&meta);
                    let cur_size = meta.len();

                    // Detect SC restart (new file inode or truncated Game.log)
                    if inode.is_some_and(|prev| prev != cur_ino) || cur_size < offset {
                        let snapshot = {
                            let mut p = parser.lock().unwrap_or_else(|e| e.into_inner());
                            p.reset_for_new_session();
                            p.state.clone()
                        };
                        offset = 0;
                        inode = Some(cur_ino);
                        let restart_evt = GameEvent {
                            kind: "session_start".into(),
                            summary: "Neue Star-Citizen-Session erkannt (Game.log neu gestartet).".into(),
                            timestamp: Local::now().format("%H:%M:%S").to_string(),
                            proactive: false,
                            priority: 1,
                        };
                        on_event(restart_evt, snapshot);
                    }
                    if inode.is_none() {
                        inode = Some(cur_ino);
                    }

                    if cur_size > offset
                        && let Ok(mut file) = File::open(&log_path)
                        && file.seek(SeekFrom::Start(offset)).is_ok()
                    {
                        let mut reader = BufReader::new(file);
                        let mut line = String::new();
                        let mut emitted = Vec::new();
                        let snapshot = {
                            let mut p = parser.lock().unwrap_or_else(|e| e.into_inner());
                            while let Ok(n) = reader.read_line(&mut line) {
                                if n == 0 {
                                    break;
                                }
                                if let Some(ev) = p.parse_line(&line) {
                                    emitted.push(ev);
                                }
                                line.clear();
                            }
                            offset = reader.stream_position().unwrap_or(cur_size);
                            p.state.clone()
                        };
                        for ev in emitted {
                            on_event(ev, snapshot.clone());
                        }
                    }
                }
                thread::sleep(Duration::from_millis(350));
            }
        }));
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn salvage_resets_after_contract_complete_and_crash_cleans_all_volatile_state() {
        let mut p = GameLogParser::new();
        p.parse_line(r#"<2026-11-25T01:30:00.000Z> [Notice] <RequestLocationInventory> Player[Moroxor] Location[nyx_levski]"#);
        p.parse_line(r#"<2026-11-25T01:30:05.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::SetDriver: 'DRAK_Vulture_952949575237'"#);
        p.parse_line(r#"<2026-11-25T01:31:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Contract Accepted: Claim #13151: Aegis Gladius Salvage Rights: ""#);
        p.parse_line(r#"<2026-11-25T01:31:02.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "New Objective: Salvage the Aegis Gladius at CRU-L4 Shallow Fields Station.: ""#);

        for _ in 0..4 {
            p.parse_line(r#"<2026-11-25T01:33:09.935Z> [Notice] <SetSalvageRepairAmmoCount_NoTarget> user [Moroxor] add [50] ammo"#);
        }
        assert_eq!(p.state.salvage_lost_count, 4);
        assert_eq!(p.state.salvage_lost_units, 200);
        assert_eq!(p.state.active_contracts.len(), 1);

        // Contract complete MUST reset salvage & drop contract/objectives!
        let ev = p.parse_line(r#"<2026-11-25T01:35:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Contract Complete: Claim #13151: Aegis Gladius Salvage Rights: ""#);
        assert_eq!(ev.unwrap().kind, "contract_complete");
        assert_eq!(p.state.salvage_lost_count, 0);
        assert_eq!(p.state.salvage_lost_units, 0);
        assert!(p.state.active_contracts.is_empty());
        assert!(p.state.active_objectives.is_empty());

        // Start a second mission, lose salvage, then CRASH!
        p.parse_line(r#"<2026-11-25T01:36:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Contract Accepted: Claim #66672: Origin 890 Jump Salvage Rights: ""#);
        p.parse_line(r#"<2026-11-25T01:37:00.000Z> [Notice] <SetSalvageRepairAmmoCount_NoTarget> user [Moroxor] add [80] ammo"#);
        assert_eq!(p.state.salvage_lost_count, 1);

        let crash_ev = p.parse_line("Cloud Imperium Games public crash handler taking over...");
        assert_eq!(crash_ev.unwrap().kind, "game_crash");
        assert!(p.state.session_crashed);
        assert_eq!(p.state.location, "Unbekannt");
        assert_eq!(p.state.current_ship, "Zu Fuß / Unbekannt");
        assert!(!p.state.in_pilot_seat);
        assert!(p.state.active_contracts.is_empty());
        assert!(p.state.active_objectives.is_empty());
        assert_eq!(p.state.salvage_lost_count, 0);
        assert_eq!(p.state.salvage_lost_units, 0);
        assert_eq!(p.state.recent_events.len(), 1);
    }

    #[test]
    fn exited_monitored_space_and_objective_withdrawn() {
        let mut p = GameLogParser::new();
        p.parse_line(r#"<2026-11-25T01:00:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Entered Monitored Space: ""#);
        assert_eq!(p.state.monitored_space, Some(true));
        p.parse_line(r#"<2026-11-25T01:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Exited Monitored Space: ""#);
        assert_eq!(p.state.monitored_space, Some(false));

        p.parse_line(r#"<2026-11-25T01:02:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "New Objective: Return to HDSF-Colfax: ""#);
        assert_eq!(p.state.active_objectives.len(), 1);
        p.parse_line(r#"<2026-11-25T01:03:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Objective Withdrawn: Return to HDSF-Colfax: ""#);
        assert!(p.state.active_objectives.is_empty());
    }

    #[test]
    fn sc_4_10_pilot_seat_and_ship_channel_lifecycle() {
        let mut p = GameLogParser::new();

        // 1. Boarding ship (multiline notification) updates ship name without claiming pilot seat yet
        let ev_board = p.parse_line(
            r#"<2026-11-26T21:51:52.643Z> [Notice] <SHUDEvent_OnNotification> Added notification "You have joined channel 'Gatac Hyun : Moroxor'."#,
        );
        assert_eq!(ev_board.unwrap().kind, "ship_board");
        assert_eq!(p.state.current_ship, "Gatac Hyun");
        assert!(!p.state.in_pilot_seat);

        // 2. Sitting in pilot seat triggers GetStarmapRouteSegmentData -> in_pilot_seat = true
        let ev_seat = p.parse_line(
            r#"<2026-11-26T21:52:18.485Z> [Notice] <Failed to get starmap route data!> [ItemNavigation][CL][1084] | NOT AUTH | GAMA_Hyun_952949575156[952949575156]|CSCItemNavigation::GetStarmapRouteSegmentData|No Route loaded! [Team_CGP4][QuantumTravel]"#,
        );
        assert_eq!(ev_seat.unwrap().kind, "ship_enter");
        assert_eq!(p.state.current_ship, "Gatac Hyun");
        assert!(p.state.in_pilot_seat);

        // Repeated nav ticks while seated produce ZERO duplicate events
        assert!(
            p.parse_line(
                r#"<2026-11-26T21:52:45.000Z> [Notice] <Failed to get starmap route data!> [ItemNavigation][CL][1084] | NOT AUTH | GAMA_Hyun_952949575156[952949575156]|CSCItemNavigation::GetStarmapRouteSegmentData|No Route loaded! [Team_CGP4][QuantumTravel]"#,
            )
            .is_none()
        );

        // 3. Standing up from pilot seat triggers ClearDriver -> in_pilot_seat = false (still aboard ship)
        let ev_exit = p.parse_line(
            r#"<2026-11-26T21:53:01.859Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [204771963540] releasing control token for 'GAMA_Hyun_952949575156' [952949575156] [Team_CGP4][Vehicle]"#,
        );
        assert_eq!(ev_exit.unwrap().kind, "ship_exit");
        assert!(!p.state.in_pilot_seat);
        assert_eq!(p.state.current_ship, "Gatac Hyun");

        // 4. Leaving ship completely triggers channel leave -> Zu Fuß / Unbekannt
        let ev_leave = p.parse_line(
            r#"<2026-11-26T21:54:29.222Z> [Notice] <SHUDEvent_OnNotification> Added notification "You have left the channel 'Gatac Hyun : Moroxor'."#,
        );
        assert_eq!(ev_leave.unwrap().kind, "ship_leave");
        assert!(!p.state.in_pilot_seat);
        assert_eq!(p.state.current_ship, "Zu Fuß / Unbekannt");
    }
}
