//! Auto-discovered & persistent Star Citizen fleet tracker (compatible with existing fleet.json).

use crate::log_parser::{
    RE_ENTITLEMENTS, RE_QT_SELECT, RE_TS, RE_VEHICLE_CTRL, format_ship_name,
};
use chrono::Local;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static RE_NUMERIC_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_\d{6,}$").unwrap());
const DEFAULT_IGNORE_RAW: &[&str] = &["DRAK_Command_Module"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlownShipInfo {
    pub raw: String,
    pub events: u32,
    pub last_seen: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FleetData {
    pub asop_entitlements: Option<u32>,
    #[serde(default)]
    pub flown_ships: BTreeMap<String, FlownShipInfo>,
    #[serde(default)]
    pub manual_ships: Vec<String>,
    #[serde(default)]
    pub ignored_ships: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetEntry {
    pub name: String,
    pub source: String,
    pub events: Option<u32>,
    pub last_seen: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FleetSnapshot {
    pub asop_entitlements: Option<u32>,
    pub entries: Vec<FleetEntry>,
}

pub struct FleetTracker {
    store_path: PathBuf,
    pub data: FleetData,
}

impl FleetTracker {
    pub fn new(store_path: PathBuf) -> Self {
        let mut tracker = Self {
            store_path,
            data: FleetData::default(),
        };
        tracker.load();
        tracker
    }

    pub fn load(&mut self) {
        if let Ok(text) = std::fs::read_to_string(&self.store_path)
            && let Ok(parsed) = serde_json::from_str::<FleetData>(&text)
        {
            self.data = parsed;
        }
    }

    pub fn save(&self) {
        if let Ok(text) = serde_json::to_string_pretty(&self.data) {
            let _ = std::fs::write(&self.store_path, format!("{text}\n"));
        }
    }

    pub fn scan_logs(&mut self, live_log_path: &Path) -> usize {
        let mut files = Vec::new();
        if let Some(parent) = live_log_path.parent() {
            let backups = parent.join("logbackups");
            if let Ok(entries) = std::fs::read_dir(&backups) {
                let mut bfiles: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("Game") && n.ends_with(".log"))
                    })
                    .collect();
                bfiles.sort();
                files.extend(bfiles);
            }
        }
        if live_log_path.is_file() {
            files.push(live_log_path.to_path_buf());
        }

        let mut discovered: BTreeMap<String, FlownShipInfo> = BTreeMap::new();
        let mut latest_ent = self.data.asop_entitlements;

        for fp in files {
            let Ok(f) = File::open(&fp) else {
                continue;
            };
            let reader = BufReader::new(f);
            for line in reader.lines().map_while(Result::ok) {
                if !line.contains("Vehicle Control Flow")
                    && !line.contains("Player Selected Quantum Target - Local")
                    && !line.contains("VehicleListQuery")
                {
                    continue;
                }
                if let Some(c) = RE_ENTITLEMENTS.captures(&line) {
                    if let Ok(cnt) = c[1].parse::<u32>()
                        && cnt > 0
                    {
                        latest_ent = Some(cnt);
                    }
                    continue;
                }
                let raw_entity = RE_VEHICLE_CTRL
                    .captures(&line)
                    .map(|c| c[2].to_string())
                    .or_else(|| RE_QT_SELECT.captures(&line).map(|c| c[1].to_string()));
                let Some(raw) = raw_entity else {
                    continue;
                };
                let raw_class = RE_NUMERIC_SUFFIX.replace(raw.trim(), "").to_string();
                if DEFAULT_IGNORE_RAW.contains(&raw_class.as_str()) {
                    continue;
                }
                let up = raw_class.to_uppercase();
                if up.contains("_AI_")
                    || up.contains("_CRIM")
                    || up.contains("BEACON")
                    || up.contains("TUTORIAL")
                {
                    continue;
                }
                let name = format_ship_name(&raw);
                let ts_date = RE_TS
                    .captures(&line)
                    .map(|c| c[1][..10].to_string())
                    .unwrap_or_default();
                let entry = discovered.entry(name).or_insert_with(|| FlownShipInfo {
                    raw: raw_class.clone(),
                    events: 0,
                    last_seen: ts_date.clone(),
                });
                entry.events += 1;
                if ts_date > entry.last_seen {
                    entry.last_seen = ts_date;
                }
            }
        }

        for (name, info) in discovered {
            self.data
                .flown_ships
                .entry(name)
                .and_modify(|prev| {
                    prev.raw = info.raw.clone();
                    prev.events = prev.events.max(info.events);
                    if info.last_seen > prev.last_seen {
                        prev.last_seen = info.last_seen.clone();
                    }
                })
                .or_insert(info);
        }
        if let Some(ent) = latest_ent {
            self.data.asop_entitlements = Some(ent);
        }
        self.save();
        self.get_fleet_names().len()
    }

    pub fn record_live_ship(&mut self, ship_name: &str) {
        let clean = ship_name.trim();
        if clean.is_empty() || clean == "Zu Fuß / Unbekannt" {
            return;
        }
        let today = Local::now().format("%Y-%m-%d").to_string();
        let entry = self
            .data
            .flown_ships
            .entry(clean.to_string())
            .or_insert_with(|| FlownShipInfo {
                raw: clean.to_string(),
                events: 0,
                last_seen: today.clone(),
            });
        entry.events += 1;
        entry.last_seen = today;
        self.save();
    }

    pub fn record_entitlements(&mut self, count: u32) {
        if count > 0 && self.data.asop_entitlements != Some(count) {
            self.data.asop_entitlements = Some(count);
            self.save();
        }
    }

    pub fn add_manual_ship(&mut self, name: &str) {
        let clean = name.trim();
        if clean.is_empty() {
            return;
        }
        self.data
            .ignored_ships
            .retain(|s| !s.eq_ignore_ascii_case(clean));
        if !self
            .data
            .manual_ships
            .iter()
            .any(|s| s.eq_ignore_ascii_case(clean))
        {
            self.data.manual_ships.push(clean.to_string());
        }
        self.save();
    }

    pub fn ignore_ship(&mut self, name: &str) {
        let clean = name.trim();
        if clean.is_empty() {
            return;
        }
        let low = clean.to_lowercase();
        let all_names: Vec<String> = self
            .data
            .flown_ships
            .keys()
            .chain(self.data.manual_ships.iter())
            .cloned()
            .collect();
        let target = all_names
            .iter()
            .find(|n| n.to_lowercase() == low)
            .or_else(|| all_names.iter().find(|n| n.to_lowercase().contains(&low)))
            .cloned()
            .unwrap_or_else(|| clean.to_string());

        self.data
            .manual_ships
            .retain(|s| !s.eq_ignore_ascii_case(&target));
        if !self
            .data
            .ignored_ships
            .iter()
            .any(|s| s.eq_ignore_ascii_case(&target))
        {
            self.data.ignored_ships.push(target);
        }
        self.save();
    }

    pub fn get_fleet_names(&self) -> Vec<String> {
        let ignored: HashSet<String> = self
            .data
            .ignored_ships
            .iter()
            .map(|s| s.to_lowercase())
            .collect();
        let mut flown: Vec<(&String, &FlownShipInfo)> = self
            .data
            .flown_ships
            .iter()
            .filter(|(k, _)| !ignored.contains(&k.to_lowercase()))
            .collect();
        flown.sort_by(|a, b| b.1.events.cmp(&a.1.events).then_with(|| a.0.cmp(b.0)));

        let mut out: Vec<String> = flown.into_iter().map(|(k, _)| k.clone()).collect();
        let mut seen: HashSet<String> = out.iter().map(|s| s.to_lowercase()).collect();
        for m in &self.data.manual_ships {
            let low = m.to_lowercase();
            if !ignored.contains(&low) && seen.insert(low) {
                out.push(m.clone());
            }
        }
        out
    }

    pub fn snapshot(&self) -> FleetSnapshot {
        let entries = self
            .get_fleet_names()
            .into_iter()
            .map(|name| {
                if let Some(info) = self.data.flown_ships.get(&name) {
                    FleetEntry {
                        name,
                        source: "Game.log".into(),
                        events: Some(info.events),
                        last_seen: if info.last_seen.is_empty() {
                            "—".into()
                        } else {
                            info.last_seen.clone()
                        },
                    }
                } else {
                    FleetEntry {
                        name,
                        source: "Manuell".into(),
                        events: None,
                        last_seen: "—".into(),
                    }
                }
            })
            .collect();
        FleetSnapshot {
            asop_entitlements: self.data.asop_entitlements,
            entries,
        }
    }

    pub fn to_prompt_line(&self) -> String {
        let ships = self.get_fleet_names();
        let ent = self
            .data
            .asop_entitlements
            .map(|n| format!("{n} ASOP-Entitlements, "))
            .unwrap_or_default();
        if ships.is_empty() {
            format!("Bekannte Flotte: noch keine Schiffe aus Logs erkannt ({ent}über Flotten-Tab pflegbar)")
        } else {
            format!(
                "Bekannte Flotte ({ent}{} aus Logs/Hangar bekannte Schiffe – einzelne können Leih-/Freundes-Schiffe sein): {}",
                ships.len(),
                ships.join(", ")
            )
        }
    }
}
