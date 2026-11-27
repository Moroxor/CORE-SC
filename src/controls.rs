//! Star Citizen ship control catalog (`controls.toml` + built-in 4.x defaults),
//! safety guardrails (dangerous-command block + audit log, pilot-seat check, dry-run),
//! LLM tool-calling catalog builder, and local offline fast-path phrase fallback.

use crate::config::ControlsConfig;
use crate::input::{BackendStatus, InputDriver, format_key_sequence, parse_key_sequence};
use crate::log_parser::ShipState;
use anyhow::{Context, Result, bail};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

const MAX_AUDIT_ENTRIES: usize = 120;

/// Built-in & user-defined Star Citizen ship action or multi-step macro.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShipAction {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    /// Keybind/macro DSL string (e.g. `"N"`, `"LAlt+N"`, `"Hold:B:500"`, `"F5*3"`, `"LAlt+N; wait:250; N"`).
    pub keys: String,
    /// Trigger phrases used by the local fallback matcher and as hints for the LLM.
    #[serde(default)]
    pub phrases: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub dangerous: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub overridden: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UserActionEntry {
    id: String,
    name: String,
    category: String,
    description: String,
    keys: String,
    #[serde(default)]
    phrases: Vec<String>,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    dangerous: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct UserControlsFile {
    #[serde(default)]
    actions: Vec<UserActionEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlAuditEntry {
    pub ts: String,
    pub action_id: String,
    pub action_name: String,
    /// `"llm" | "fallback" | "gui" | "ctl"`
    pub source: String,
    /// `"executed" | "dry_run" | "blocked" | "error"`
    pub outcome: String,
    pub keys_summary: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ControlsSnapshot {
    pub backend_status: BackendStatus,
    pub actions: Vec<ShipAction>,
    pub audit_log: Vec<ControlAuditEntry>,
}

#[derive(Debug, Clone)]
pub struct ActionExecOutcome {
    pub ok: bool,
    pub outcome: String, // "executed" | "dry_run" | "blocked" | "error"
    pub action_id: String,
    pub action_name: String,
    pub keys_summary: String,
    pub message: String,
    pub audit: ControlAuditEntry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackMatch {
    None,
    DangerousBlocked {
        requested: String,
        reason: String,
    },
    Matched(Vec<(String, Option<u32>)>),
}

const DANGEROUS_ID_FRAGMENTS: &[(&str, &str)] = &[
    ("self_destruct", "Selbstzerstörung (Self-Destruct)"),
    ("selfdestruct", "Selbstzerstörung (Self-Destruct)"),
    ("selbstzerst", "Selbstzerstörung (Self-Destruct)"),
    ("eject", "Schleudersitz (Eject)"),
    ("schleudersitz", "Schleudersitz (Eject)"),
    ("exit_seat", "Pilotensitz verlassen (Exit Seat)"),
    ("exitseat", "Pilotensitz verlassen (Exit Seat)"),
    ("suicide", "Selbstzerstörung / Respawn"),
    ("backspace", "Backspace (Selbstzerstörung / Respawn)"),
];

const DANGEROUS_VOICE_PHRASES: &[(&str, &str)] = &[
    ("selbstzerstörung", "Selbstzerstörung (Self-Destruct)"),
    ("selbstzerstoerung", "Selbstzerstörung (Self-Destruct)"),
    ("self destruct", "Selbstzerstörung (Self-Destruct)"),
    ("self-destruct", "Selbstzerstörung (Self-Destruct)"),
    ("spreng das schiff", "Selbstzerstörung (Self-Destruct)"),
    ("schiff sprengen", "Selbstzerstörung (Self-Destruct)"),
    ("schleudersitz", "Schleudersitz (Eject)"),
    ("aussteigen schleudersitz", "Schleudersitz (Eject)"),
    ("eject", "Schleudersitz (Eject)"),
    ("pilotensitz verlassen", "Pilotensitz verlassen (Exit Seat)"),
    ("sitz verlassen", "Pilotensitz verlassen (Exit Seat)"),
    ("exit seat", "Pilotensitz verlassen (Exit Seat)"),
    ("backspace", "Backspace (Selbstzerstörung / Respawn)"),
];

fn build_builtin_actions() -> Vec<ShipAction> {
    let mut out = Vec::new();
    let mut add = |id: &str,
                   name: &str,
                   cat: &str,
                   desc: &str,
                   keys: &str,
                   phrases: &[&str]| {
        out.push(ShipAction {
            id: id.to_string(),
            name: name.to_string(),
            category: cat.to_string(),
            description: desc.to_string(),
            keys: keys.to_string(),
            phrases: phrases.iter().map(|s| (*s).to_string()).collect(),
            enabled: true,
            dangerous: false,
            builtin: true,
            overridden: false,
        });
    };

    // --- Flug & Landung ---
    add(
        "landing_gear",
        "Fahrwerk umschalten",
        "Flug & Landung",
        "Fährt das Fahrwerk aus oder ein (Standard: N).",
        "N",
        &[
            "fahrwerk",
            "fahrwerk raus",
            "fahrwerk rein",
            "fahrwerk ausfahren",
            "fahrwerk einfahren",
            "landegestell",
            "landing gear",
        ],
    );
    add(
        "atc_landing",
        "Landeerlaubnis / Hangar (ATC)",
        "Flug & Landung",
        "Funkt den Landing Service an, um Hangartore zu öffnen oder eine Landeerlaubnis anzufordern (Standard: LAlt+N).",
        "LAlt+N",
        &[
            "landeerlaubnis",
            "landeanfrage",
            "hangar öffnen",
            "hangar anfordern",
            "hangartor öffnen",
            "atc",
            "landing request",
            "starterlaubnis",
        ],
    );
    add(
        "autoland",
        "Autoland",
        "Flug & Landung",
        "Aktiviert die automatische Landung über einem Landepad (Standard: Hold N).",
        "Hold:N:1200",
        &["autoland", "auto land", "automatisch landen"],
    );
    add(
        "vtol",
        "VTOL / Konfiguration",
        "Flug & Landung",
        "Schaltet VTOL-Triebwerke oder Schiffskonfiguration/Flügel um (Standard: K).",
        "K",
        &[
            "vtol",
            "schubdüsen",
            "flügel einklappen",
            "flügel ausklappen",
            "konfiguration umschalten",
        ],
    );
    add(
        "cruise_control",
        "Tempomat (Cruise Control)",
        "Flug & Landung",
        "Schaltet Cruise Control ein oder aus (Standard: C).",
        "C",
        &["tempomat", "cruise control", "reisegeschwindigkeit"],
    );
    add(
        "coupled_mode",
        "Coupled / Decoupled",
        "Flug & Landung",
        "Wechselt zwischen gekoppeltem und entkoppeltem Flugmodus (Standard: LAlt+C).",
        "LAlt+C",
        &["coupled", "decoupled", "entkoppeln", "koppeln", "flugmodus koppeln"],
    );
    add(
        "headlights",
        "Scheinwerfer",
        "Flug & Landung",
        "Schaltet die Schiffsscheinwerfer ein oder aus (Standard: L).",
        "L",
        &[
            "scheinwerfer",
            "licht an",
            "licht aus",
            "schiffslicht",
            "flutlicht",
            "headlights",
        ],
    );

    // --- Antrieb & Quantum ---
    add(
        "master_mode",
        "Master Mode (SCM ↔ NAV)",
        "Antrieb & Quantum",
        "Wechselt zwischen Kampfmodus (SCM) und Navigations-/Quantum-Modus (NAV) (Standard: Hold B).",
        "Hold:B:500",
        &[
            "master mode",
            "quantum modus",
            "nav modus",
            "scm modus",
            "quantum antrieb",
            "quantum bereit",
            "quantum",
        ],
    );
    add(
        "quantum_spool",
        "Quantum-Spool / Mode-Tap",
        "Antrieb & Quantum",
        "Kurzer Druck auf B für Quantum-Submodus oder Spool-Toggle (Standard: B).",
        "B",
        &["quantum spool", "quantum hochfahren", "spoolen"],
    );

    // --- Systeme & Start ---
    add(
        "flight_ready",
        "Flight Ready (Startklar)",
        "Systeme & Start",
        "Fährt alle Schiffssysteme und Triebwerke hoch (Standard: R).",
        "R",
        &[
            "flight ready",
            "startklar",
            "schiff starten",
            "schiff hochfahren",
            "systeme hochfahren",
            "alles hochfahren",
        ],
    );
    add(
        "power_toggle",
        "Hauptstrom umschalten",
        "Systeme & Start",
        "Schaltet die gesamte Stromversorgung des Schiffs ein oder aus (Standard: U).",
        "U",
        &[
            "strom an",
            "strom aus",
            "hauptstrom",
            "stromversorgung",
            "power toggle",
            "reaktor",
        ],
    );
    add(
        "engines_toggle",
        "Triebwerke umschalten",
        "Systeme & Start",
        "Schaltet die Triebwerke ein oder aus (Standard: I).",
        "I",
        &[
            "triebwerke an",
            "triebwerke aus",
            "triebwerke umschalten",
            "antrieb an",
            "antrieb aus",
            "engines toggle",
        ],
    );
    add(
        "shields_toggle",
        "Schilde umschalten",
        "Systeme & Start",
        "Schaltet die Schildgeneratoren ein oder aus (Standard: O).",
        "O",
        &["schilde an", "schilde aus", "schilde umschalten", "shields toggle"],
    );
    add(
        "weapons_toggle",
        "Waffen umschalten",
        "Systeme & Start",
        "Schaltet die Schiffswaffen ein oder aus (Standard: P).",
        "P",
        &[
            "waffen an",
            "waffen aus",
            "waffen scharf",
            "waffen abschalten",
            "weapons toggle",
        ],
    );

    // --- Energieverteilung ---
    add(
        "power_weapons",
        "Energie auf Waffen",
        "Energieverteilung",
        "Erhöht die Energieverteilung zugunsten der Waffen (Standard: F5 ×3).",
        "F5*3",
        &[
            "energie auf waffen",
            "energie waffen",
            "mehr energie waffen",
            "volle waffenenergie",
            "power waffen",
            "power weapons",
        ],
    );
    add(
        "power_engines",
        "Energie auf Antrieb",
        "Energieverteilung",
        "Erhöht die Energieverteilung zugunsten von Triebwerken/Boost (Standard: F6 ×3).",
        "F6*3",
        &[
            "energie auf antrieb",
            "energie antrieb",
            "energie auf triebwerke",
            "energie triebwerke",
            "volle antriebsenergie",
            "power engines",
        ],
    );
    add(
        "power_shields",
        "Energie auf Schilde",
        "Energieverteilung",
        "Erhöht die Energieverteilung zugunsten der Schilde (Standard: F7 ×3).",
        "F7*3",
        &[
            "energie auf schilde",
            "energie schilde",
            "mehr energie schilde",
            "volle schildenergie",
            "power schilde",
            "power shields",
        ],
    );
    add(
        "power_reset",
        "Energie ausgleichen",
        "Energieverteilung",
        "Setzt die Energieverteilung auf ausgeglichenen Standard zurück (Standard: F8).",
        "F8",
        &[
            "energie ausgleichen",
            "energie reset",
            "energie standard",
            "energie balancieren",
            "power reset",
        ],
    );

    // --- Schilde (Ausrichtung) ---
    add(
        "shields_front",
        "Schilde nach vorne",
        "Schilde",
        "Verstärkt die Frontschilde (Standard: KP8 ×2).",
        "KP8*2",
        &["schilde nach vorne", "schilde vorne", "frontschilde", "shields front"],
    );
    add(
        "shields_back",
        "Schilde nach hinten",
        "Schilde",
        "Verstärkt die Heckschilde (Standard: KP2 ×2).",
        "KP2*2",
        &[
            "schilde nach hinten",
            "schilde hinten",
            "heckschilde",
            "shields back",
            "shields rear",
        ],
    );
    add(
        "shields_left",
        "Schilde nach links",
        "Schilde",
        "Verstärkt die Backbord-Schilde (Standard: KP4 ×2).",
        "KP4*2",
        &["schilde nach links", "schilde links", "backbordschilde", "shields left"],
    );
    add(
        "shields_right",
        "Schilde nach rechts",
        "Schilde",
        "Verstärkt die Steuerbord-Schilde (Standard: KP6 ×2).",
        "KP6*2",
        &[
            "schilde nach rechts",
            "schilde rechts",
            "steuerbordschilde",
            "shields right",
        ],
    );
    add(
        "shields_top",
        "Schilde nach oben",
        "Schilde",
        "Verstärkt die oberen Schilde (Standard: KP7 ×2).",
        "KP7*2",
        &["schilde nach oben", "schilde oben", "shields top"],
    );
    add(
        "shields_bottom",
        "Schilde nach unten",
        "Schilde",
        "Verstärkt die unteren Schilde (Standard: KP9 ×2).",
        "KP9*2",
        &["schilde nach unten", "schilde unten", "shields bottom"],
    );
    add(
        "shields_reset",
        "Schilde ausgleichen",
        "Schilde",
        "Verteilt die Schildleistung wieder gleichmäßig auf alle Seiten (Standard: KP5).",
        "KP5",
        &[
            "schilde ausgleichen",
            "schilde reset",
            "schilde standard",
            "schilde balancieren",
            "shields reset",
        ],
    );

    // --- Sensoren, Industrie & Gegenmaßnahmen ---
    add(
        "radar_ping",
        "Radar-Ping",
        "Sensoren & Kampf",
        "Sendet einen aktiven Radar-Scan-Ping aus (Standard: Hold Tab).",
        "Hold:Tab:350",
        &["radar ping", "ping", "pingen", "umgebung scannen", "scan ping"],
    );
    add(
        "scan_mode",
        "Scan-Modus",
        "Sensoren & Kampf",
        "Schaltet den detaillierten Scanner-Modus um (Standard: V).",
        "V",
        &["scan modus", "scanner modus", "scanner an", "scanning mode"],
    );
    add(
        "mining_salvage_mode",
        "Mining- / Salvage-Modus",
        "Sensoren & Kampf",
        "Schaltet Mining- oder Salvage-Operator-Modus um (Standard: M).",
        "M",
        &[
            "mining modus",
            "salvage modus",
            "bergbau modus",
            "abbau modus",
            "salvage mode",
            "mining mode",
        ],
    );
    add(
        "target_ahead",
        "Ziel voraus aufschalten",
        "Sensoren & Kampf",
        "Schaltet das nächste Ziel direkt vor dem Schiff auf (Standard: T).",
        "T",
        &["ziel aufschalten", "ziel anvisieren", "feind aufschalten", "target ahead"],
    );
    add(
        "countermeasure_decoy",
        "Täuschkörper (Decoy)",
        "Sensoren & Kampf",
        "Wirft einen Raketen-Täuschkörper ab (Standard: H).",
        "H:80",
        &["täuschkörper", "decoy", "flares", "raketenabwehr"],
    );
    add(
        "countermeasure_noise",
        "Störfeld (Noise)",
        "Sensoren & Kampf",
        "Zündet ein Störfeld zur Radarunterbrechung (Standard: J).",
        "J:80",
        &["störfeld", "störkörper", "noise", "chaff"],
    );

    // --- Makros ---
    add(
        "macro_landing_prep",
        "Makro: Landeanflug",
        "Makros",
        "Funkt ATC an (LAlt+N), fährt das Fahrwerk aus (N) und schaltet die Scheinwerfer ein (L).",
        "LAlt+N; wait:250; N; wait:150; L",
        &["landeanflug", "landung vorbereiten", "landing prep"],
    );
    add(
        "macro_combat_ready",
        "Makro: Gefechtsbereitschaft",
        "Makros",
        "Gleicht Energie aus (F8), legt volle Energie auf Waffen (F5 ×3) und gleicht Schilde aus (KP5).",
        "F8; wait:120; F5*3; wait:120; KP5",
        &[
            "gefechtsbereitschaft",
            "kampfmodus",
            "alarmstufe rot",
            "combat ready",
        ],
    );
    add(
        "macro_evasive",
        "Makro: Fluchtmodus",
        "Makros",
        "Wirft Täuschkörper (H) und Störfeld (J) ab und verlagert Energie auf den Antrieb (F8 → F6 ×3).",
        "H:80; wait:100; J:80; wait:120; F8; wait:100; F6*3",
        &["fluchtmodus", "notfall flucht", "evasive", "ausweichmanöver"],
    );

    out
}

pub fn check_dangerous_id(action_id: &str) -> Option<&'static str> {
    let low = action_id.trim().to_lowercase();
    for (frag, reason) in DANGEROUS_ID_FRAGMENTS {
        if low.contains(frag) {
            return Some(*reason);
        }
    }
    None
}

pub fn check_dangerous_text(text: &str) -> Option<&'static str> {
    let low = normalize_phrase(text);
    for (phrase, reason) in DANGEROUS_VOICE_PHRASES {
        if contains_phrase_boundary(&low, phrase) {
            return Some(*reason);
        }
    }
    None
}

fn normalize_phrase(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        let low = ch.to_lowercase();
        for c in low {
            if c.is_alphanumeric() {
                out.push(c);
                prev_space = false;
            } else if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        }
    }
    out.trim().to_string()
}

fn contains_phrase_boundary(haystack_norm: &str, phrase_raw: &str) -> bool {
    let needle = normalize_phrase(phrase_raw);
    if needle.is_empty() || haystack_norm.is_empty() {
        return false;
    }
    let padded_hay = format!(" {haystack_norm} ");
    let padded_needle = format!(" {needle} ");
    padded_hay.contains(&padded_needle)
}

fn extract_repeat_hint(segment_norm: &str) -> Option<u32> {
    let words: Vec<&str> = segment_norm.split_whitespace().collect();
    for (idx, &w) in words.iter().enumerate() {
        match w {
            "zweimal" | "doppelt" => return Some(2),
            "dreimal" => return Some(3),
            "viermal" => return Some(4),
            "fünfmal" | "fuenfmal" => return Some(5),
            "mal" | "x" if idx > 0 => {
                if let Ok(n) = words[idx - 1].parse::<u32>() {
                    return Some(n.clamp(1, 10));
                }
                match words[idx - 1] {
                    "zwei" => return Some(2),
                    "drei" => return Some(3),
                    "vier" => return Some(4),
                    "fünf" | "fuenf" => return Some(5),
                    _ => {}
                }
            }
            _ => {
                if let Some(num_str) = w.strip_suffix("x").or_else(|| w.strip_suffix("mal"))
                    && let Ok(n) = num_str.parse::<u32>()
                    && n >= 1
                {
                    return Some(n.clamp(1, 10));
                }
            }
        }
    }
    None
}

pub struct ControlManager {
    store_path: PathBuf,
    builtins: Vec<ShipAction>,
    user_entries: Vec<UserActionEntry>,
    effective: Vec<ShipAction>,
    audit_log: VecDeque<ControlAuditEntry>,
    driver: InputDriver,
}

impl ControlManager {
    pub fn new(store_path: PathBuf, backend_pref: &str) -> Self {
        let builtins = build_builtin_actions();
        let mut mgr = Self {
            store_path,
            builtins,
            user_entries: Vec::new(),
            effective: Vec::new(),
            audit_log: VecDeque::with_capacity(MAX_AUDIT_ENTRIES),
            driver: InputDriver::new(backend_pref),
        };
        mgr.load_user_file();
        mgr.rebuild_effective();
        mgr
    }

    pub fn set_backend_pref(&mut self, pref: &str) {
        self.driver.set_backend_pref(pref);
    }

    pub fn close_backend(&mut self) {
        self.driver.close();
    }

    #[allow(dead_code)]
    pub fn probe_status(&self, dry_run: bool) -> BackendStatus {
        self.driver.probe_status(dry_run)
    }

    pub fn snapshot(&self, dry_run: bool) -> ControlsSnapshot {
        ControlsSnapshot {
            backend_status: self.driver.probe_status(dry_run),
            actions: self.effective.clone(),
            audit_log: self.audit_log.iter().cloned().collect(),
        }
    }

    #[allow(dead_code)]
    pub fn actions(&self) -> &[ShipAction] {
        &self.effective
    }

    fn load_user_file(&mut self) {
        if let Ok(text) = std::fs::read_to_string(&self.store_path)
            && let Ok(parsed) = toml::from_str::<UserControlsFile>(&text)
        {
            self.user_entries = parsed.actions;
        }
    }

    fn save_user_file(&self) -> Result<()> {
        let file = UserControlsFile {
            actions: self.user_entries.clone(),
        };
        let text = toml::to_string_pretty(&file)?;
        std::fs::write(&self.store_path, text)
            .with_context(|| format!("cannot write {}", self.store_path.display()))?;
        Ok(())
    }

    fn rebuild_effective(&mut self) {
        let user_map: HashMap<String, &UserActionEntry> = self
            .user_entries
            .iter()
            .map(|u| (u.id.to_ascii_lowercase(), u))
            .collect();

        let mut list = Vec::with_capacity(self.builtins.len() + self.user_entries.len());
        let mut seen_ids = std::collections::HashSet::new();

        for b in &self.builtins {
            let key = b.id.to_ascii_lowercase();
            seen_ids.insert(key.clone());
            if let Some(u) = user_map.get(&key) {
                list.push(ShipAction {
                    id: b.id.clone(),
                    name: u.name.clone(),
                    category: u.category.clone(),
                    description: u.description.clone(),
                    keys: u.keys.clone(),
                    phrases: u.phrases.clone(),
                    enabled: u.enabled,
                    dangerous: u.dangerous,
                    builtin: true,
                    overridden: true,
                });
            } else {
                list.push(b.clone());
            }
        }

        for u in &self.user_entries {
            let key = u.id.to_ascii_lowercase();
            if seen_ids.insert(key) {
                list.push(ShipAction {
                    id: u.id.clone(),
                    name: u.name.clone(),
                    category: if u.category.trim().is_empty() {
                        "Benutzer".to_string()
                    } else {
                        u.category.clone()
                    },
                    description: u.description.clone(),
                    keys: u.keys.clone(),
                    phrases: u.phrases.clone(),
                    enabled: u.enabled,
                    dangerous: u.dangerous,
                    builtin: false,
                    overridden: false,
                });
            }
        }

        self.effective = list;
    }

    pub fn upsert_action(
        &mut self,
        id: String,
        name: String,
        category: String,
        description: String,
        keys: String,
        phrases: Vec<String>,
        enabled: bool,
        dangerous: bool,
    ) -> Result<ShipAction> {
        let clean_id: String = id
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if clean_id.is_empty() {
            bail!("Aktions-ID darf nicht leer sein.");
        }
        let clean_name = name.trim().to_string();
        if clean_name.is_empty() {
            bail!("Aktionsname darf nicht leer sein.");
        }
        let parsed_steps = parse_key_sequence(&keys)
            .with_context(|| format!("Ungültige Tastensequenz '{keys}'"))?;
        let canonical_keys = format_key_sequence(&parsed_steps);

        let clean_phrases: Vec<String> = phrases
            .into_iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();

        let entry = UserActionEntry {
            id: clean_id.clone(),
            name: clean_name,
            category: if category.trim().is_empty() {
                "Benutzer".to_string()
            } else {
                category.trim().to_string()
            },
            description: description.trim().to_string(),
            keys: canonical_keys,
            phrases: clean_phrases,
            enabled,
            dangerous,
        };

        self.user_entries
            .retain(|e| !e.id.eq_ignore_ascii_case(&clean_id));
        self.user_entries.push(entry);
        self.rebuild_effective();
        self.save_user_file()?;

        Ok(self
            .find_action(&clean_id)
            .cloned()
            .expect("upserted action must exist"))
    }

    pub fn set_action_enabled(&mut self, action_id: &str, enabled: bool) -> Result<()> {
        let Some(existing) = self.find_action(action_id).cloned() else {
            bail!("Unbekannte Aktion: '{action_id}'");
        };
        let _ = self.upsert_action(
            existing.id,
            existing.name,
            existing.category,
            existing.description,
            existing.keys,
            existing.phrases,
            enabled,
            existing.dangerous,
        )?;
        Ok(())
    }

    pub fn delete_action(&mut self, action_id: &str) -> Result<()> {
        let is_builtin = self
            .builtins
            .iter()
            .any(|b| b.id.eq_ignore_ascii_case(action_id));
        if is_builtin {
            bail!(
                "Eingebaute Aktion '{action_id}' kann nicht gelöscht werden — nutze Deaktivieren oder Zurücksetzen."
            );
        }
        let before = self.user_entries.len();
        self.user_entries
            .retain(|e| !e.id.eq_ignore_ascii_case(action_id));
        if self.user_entries.len() == before {
            bail!("Benutzeraktion '{action_id}' nicht gefunden.");
        }
        self.rebuild_effective();
        self.save_user_file()?;
        Ok(())
    }

    pub fn reset_action(&mut self, action_id: &str) -> Result<()> {
        let is_builtin = self
            .builtins
            .iter()
            .any(|b| b.id.eq_ignore_ascii_case(action_id));
        if !is_builtin {
            bail!("'{action_id}' ist keine eingebaute Standardaktion.");
        }
        self.user_entries
            .retain(|e| !e.id.eq_ignore_ascii_case(action_id));
        self.rebuild_effective();
        self.save_user_file()?;
        Ok(())
    }

    pub fn clear_audit(&mut self) {
        self.audit_log.clear();
    }

    pub fn find_action(&self, action_id: &str) -> Option<&ShipAction> {
        let needle = action_id.trim();
        self.effective
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case(needle))
            .or_else(|| {
                // Soft fallback: match exact normalized name
                let norm = normalize_phrase(needle);
                self.effective
                    .iter()
                    .find(|a| normalize_phrase(&a.name) == norm)
            })
    }

    fn push_audit(&mut self, entry: ControlAuditEntry) -> ControlAuditEntry {
        while self.audit_log.len() >= MAX_AUDIT_ENTRIES {
            self.audit_log.pop_front();
        }
        self.audit_log.push_back(entry.clone());
        entry
    }

    pub fn record_blocked_dangerous(
        &mut self,
        requested: &str,
        source: &str,
        reason: &str,
    ) -> ControlAuditEntry {
        tracing::warn!(
            target: "controls",
            "SICHERHEITS-SPERRE [{source}]: Gefährlicher Befehl '{requested}' blockiert — {reason}"
        );
        self.push_audit(ControlAuditEntry {
            ts: Local::now().format("%H:%M:%S").to_string(),
            action_id: requested.to_string(),
            action_name: format!("GESPERRT: {requested}"),
            source: source.to_string(),
            outcome: "blocked".to_string(),
            keys_summary: "—".to_string(),
            detail: format!("Gefährlicher Befehl blockiert: {reason}"),
        })
    }

    /// Executes a single ship action with full safety guardrails and audit logging.
    pub fn execute_action(
        &mut self,
        cfg: &ControlsConfig,
        state: &ShipState,
        action_id: &str,
        repeat_override: Option<u32>,
        source: &str,
    ) -> ActionExecOutcome {
        let ts = Local::now().format("%H:%M:%S").to_string();

        // 1. Dangerous action ID guard (fires even if action is not in catalog!)
        if cfg.block_dangerous
            && let Some(reason) = check_dangerous_id(action_id)
        {
            let audit = self.record_blocked_dangerous(action_id, source, reason);
            return ActionExecOutcome {
                ok: false,
                outcome: "blocked".into(),
                action_id: action_id.to_string(),
                action_name: audit.action_name.clone(),
                keys_summary: "—".into(),
                message: format!("Blockiert (Sicherheits-Sperre): {reason}"),
                audit,
            };
        }

        // 2. Lookup action
        let Some(action) = self.find_action(action_id).cloned() else {
            let detail = format!("Unbekannte Schiffsaktion '{action_id}'");
            tracing::warn!(target: "controls", "[{source}] {detail}");
            let audit = self.push_audit(ControlAuditEntry {
                ts,
                action_id: action_id.to_string(),
                action_name: action_id.to_string(),
                source: source.to_string(),
                outcome: "error".into(),
                keys_summary: "—".into(),
                detail: detail.clone(),
            });
            return ActionExecOutcome {
                ok: false,
                outcome: "error".into(),
                action_id: action_id.to_string(),
                action_name: action_id.to_string(),
                keys_summary: "—".into(),
                message: detail,
                audit,
            };
        };

        // 3. Parse steps early so we can check dangerous key combos
        let steps = match parse_key_sequence(&action.keys) {
            Ok(s) => s,
            Err(e) => {
                let detail = format!("Ungültiger Keybind '{}': {e}", action.keys);
                tracing::error!(target: "controls", "[{source}] {} — {detail}", action.id);
                let audit = self.push_audit(ControlAuditEntry {
                    ts,
                    action_id: action.id.clone(),
                    action_name: action.name.clone(),
                    source: source.to_string(),
                    outcome: "error".into(),
                    keys_summary: action.keys.clone(),
                    detail: detail.clone(),
                });
                return ActionExecOutcome {
                    ok: false,
                    outcome: "error".into(),
                    action_id: action.id,
                    action_name: action.name,
                    keys_summary: action.keys,
                    message: detail,
                    audit,
                };
            }
        };

        // 4. Dangerous flag or dangerous keybind guard (always logged!)
        if cfg.block_dangerous {
            let danger_reason = if action.dangerous {
                Some("Aktion ist als gefährlich markiert")
            } else {
                steps.iter().find_map(|s| s.dangerous_reason())
            };
            if let Some(reason) = danger_reason {
                tracing::warn!(
                    target: "controls",
                    "SICHERHEITS-SPERRE [{source}]: '{}' ({}) blockiert — {reason}",
                    action.id,
                    action.keys
                );
                let detail = format!("Gefährlicher Befehl blockiert: {reason}");
                let audit = self.push_audit(ControlAuditEntry {
                    ts,
                    action_id: action.id.clone(),
                    action_name: action.name.clone(),
                    source: source.to_string(),
                    outcome: "blocked".into(),
                    keys_summary: action.keys.clone(),
                    detail: detail.clone(),
                });
                return ActionExecOutcome {
                    ok: false,
                    outcome: "blocked".into(),
                    action_id: action.id,
                    action_name: action.name,
                    keys_summary: action.keys,
                    message: detail,
                    audit,
                };
            }
        }

        // 5. Action enabled check
        if !action.enabled {
            let detail = format!("Aktion '{}' ist deaktiviert.", action.name);
            let audit = self.push_audit(ControlAuditEntry {
                ts,
                action_id: action.id.clone(),
                action_name: action.name.clone(),
                source: source.to_string(),
                outcome: "blocked".into(),
                keys_summary: action.keys.clone(),
                detail: detail.clone(),
            });
            return ActionExecOutcome {
                ok: false,
                outcome: "blocked".into(),
                action_id: action.id,
                action_name: action.name,
                keys_summary: action.keys,
                message: detail,
                audit,
            };
        }

        // 6. Master switch check (GUI test button still works in Dry-Run or when explicitly enabled;
        //    if master switch is off, block non-dry-run execution cleanly!)
        if !cfg.enabled && !cfg.dry_run {
            let detail = "Eingabe-Steuerung ist im Cockpit deaktiviert.".to_string();
            tracing::info!(target: "controls", "[{source}] '{}' blockiert: {detail}", action.id);
            let audit = self.push_audit(ControlAuditEntry {
                ts,
                action_id: action.id.clone(),
                action_name: action.name.clone(),
                source: source.to_string(),
                outcome: "blocked".into(),
                keys_summary: action.keys.clone(),
                detail: detail.clone(),
            });
            return ActionExecOutcome {
                ok: false,
                outcome: "blocked".into(),
                action_id: action.id,
                action_name: action.name,
                keys_summary: action.keys,
                message: detail,
                audit,
            };
        }

        // 7. Optional pilot-seat guard
        if cfg.require_pilot_seat && !state.in_pilot_seat && source != "gui" {
            let detail =
                "Pilotensitz-Guard aktiv: Game.log meldet aktuell keinen Pilotensitz.".to_string();
            tracing::warn!(target: "controls", "[{source}] '{}' blockiert: {detail}", action.id);
            let audit = self.push_audit(ControlAuditEntry {
                ts,
                action_id: action.id.clone(),
                action_name: action.name.clone(),
                source: source.to_string(),
                outcome: "blocked".into(),
                keys_summary: action.keys.clone(),
                detail: detail.clone(),
            });
            return ActionExecOutcome {
                ok: false,
                outcome: "blocked".into(),
                action_id: action.id,
                action_name: action.name,
                keys_summary: action.keys,
                message: detail,
                audit,
            };
        }

        // 8. Execute via active InputDriver (uinput / ydotool / dry_run)
        let clamped_repeat = repeat_override.map(|r| r.clamp(1, 10));
        self.driver.set_backend_pref(&cfg.backend);
        match self.driver.execute(&steps, clamped_repeat, cfg.dry_run) {
            Ok((backend_name, trace)) => {
                let is_dry = backend_name == "dry_run";
                let outcome = if is_dry { "dry_run" } else { "executed" };
                let trace_str = trace.join(" → ");
                let detail = format!("[{backend_name}] {trace_str}");
                tracing::info!(
                    target: "controls",
                    "[{source}] {} ({}) => {detail}",
                    action.id,
                    action.name
                );
                let audit = self.push_audit(ControlAuditEntry {
                    ts,
                    action_id: action.id.clone(),
                    action_name: action.name.clone(),
                    source: source.to_string(),
                    outcome: outcome.into(),
                    keys_summary: action.keys.clone(),
                    detail: detail.clone(),
                });
                ActionExecOutcome {
                    ok: true,
                    outcome: outcome.into(),
                    action_id: action.id,
                    action_name: action.name.clone(),
                    keys_summary: action.keys,
                    message: if is_dry {
                        format!("Dry-Run simuliert: {} ({trace_str})", action.name)
                    } else {
                        format!("Ausgeführt: {} ({trace_str})", action.name)
                    },
                    audit,
                }
            }
            Err(e) => {
                let detail = format!("Eingabe-Fehler: {e:#}");
                tracing::error!(target: "controls", "[{source}] {} — {detail}", action.id);
                let audit = self.push_audit(ControlAuditEntry {
                    ts,
                    action_id: action.id.clone(),
                    action_name: action.name.clone(),
                    source: source.to_string(),
                    outcome: "error".into(),
                    keys_summary: action.keys.clone(),
                    detail: detail.clone(),
                });
                ActionExecOutcome {
                    ok: false,
                    outcome: "error".into(),
                    action_id: action.id,
                    action_name: action.name,
                    keys_summary: action.keys,
                    message: detail,
                    audit,
                }
            }
        }
    }

    /// Local offline Fast-Path fallback matcher: ONLY invoked when the LLM fails/is unreachable.
    /// Splits compound pilot commands and matches enabled action phrases with word-boundary safety.
    pub fn match_local_fallback(&self, text: &str, block_dangerous: bool) -> FallbackMatch {
        if block_dangerous
            && let Some(reason) = check_dangerous_text(text)
        {
            return FallbackMatch::DangerousBlocked {
                requested: text.trim().to_string(),
                reason: reason.to_string(),
            };
        }

        let normalized_full = normalize_phrase(text);
        if normalized_full.is_empty() {
            return FallbackMatch::None;
        }

        // Split compound requests on German/English conjunctions and punctuation
        let mut segments: Vec<String> = Vec::new();
        for chunk in text.split([',', ';', '.', '!', '?']) {
            for sub in split_conjunctions(chunk) {
                let norm = normalize_phrase(&sub);
                if !norm.is_empty() {
                    segments.push(norm);
                }
            }
        }
        if segments.is_empty() {
            segments.push(normalized_full);
        }

        let mut matched: Vec<(String, Option<u32>)> = Vec::new();
        for seg in segments {
            let mut best: Option<(&ShipAction, usize)> = None;
            for action in &self.effective {
                if !action.enabled {
                    continue;
                }
                if block_dangerous && action.dangerous {
                    continue;
                }
                // Check explicit phrases + action name
                let mut best_len = 0usize;
                for phrase in &action.phrases {
                    let norm_p = normalize_phrase(phrase);
                    if norm_p.len() >= 3 && contains_phrase_boundary(&seg, &norm_p) {
                        best_len = best_len.max(norm_p.len());
                    }
                }
                let norm_name = normalize_phrase(&action.name);
                if norm_name.len() >= 4 && contains_phrase_boundary(&seg, &norm_name) {
                    best_len = best_len.max(norm_name.len());
                }
                if best_len > 0 && best.is_none_or(|(_, prev_len)| best_len > prev_len) {
                    best = Some((action, best_len));
                }
            }

            if let Some((action, _)) = best {
                let rep = extract_repeat_hint(&seg);
                if !matched.iter().any(|(id, _)| id == &action.id) {
                    matched.push((action.id.clone(), rep));
                }
            }
        }

        if matched.is_empty() {
            FallbackMatch::None
        } else {
            FallbackMatch::Matched(matched)
        }
    }

    /// Concise action catalog appended to the LLM system prompt when controls are enabled.
    pub fn build_tool_catalog_prompt(&self, cfg: &ControlsConfig) -> String {
        let mut lines = Vec::new();
        lines.push(
            "SCHIFFSSTEUERUNG (Tool `execute_ship_commands`):".to_string(),
        );
        lines.push(
            "- Du kannst Star-Citizen-Schiffssysteme direkt über das Tool `execute_ship_commands` steuern."
                .to_string(),
        );
        lines.push(
            "- Rufe das Tool NUR auf, wenn der Pilot dich explizit um eine Schiffsaktion bittet (auch mehrere in einem Satz, z. B. Fahrwerk + Landeerlaubnis + Schilde). NIEMALS bei reinen Fragen, Statusabfragen oder Smalltalk!"
                .to_string(),
        );
        lines.push(
            "- Gefährliche Befehle (Selbstzerstörung, Schleudersitz/Eject, Pilotensitz verlassen) sind sicherheitsgesperrt — falls der Pilot sie trotzdem verlangt, darfst du die ID trotzdem melden oder ablehnen; die Sicherheits-Sperre blockiert und protokolliert sie automatisch."
                .to_string(),
        );
        if cfg.dry_run {
            lines.push("- Hinweis: Steuerung läuft aktuell im Dry-Run-Testmodus (Simulation).".into());
        }
        lines.push("Verfügbare Aktions-IDs:".to_string());
        for a in &self.effective {
            if !a.enabled {
                continue;
            }
            if cfg.block_dangerous && a.dangerous {
                continue;
            }
            lines.push(format!(
                "  * `{}` — {} [{}]: {}",
                a.id, a.name, a.keys, a.description
            ));
        }
        lines.join("\n")
    }

    /// OpenAI `/chat/completions` `tools` JSON definition.
    pub fn build_openai_tools_json() -> Value {
        json!([
            {
                "type": "function",
                "function": {
                    "name": "execute_ship_commands",
                    "description": "Führt eine oder mehrere Star-Citizen-Schiffsaktionen (Keybinds/Makros) für den Piloten aus. Nur bei expliziten Steuerbefehlen aufrufen.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "commands": {
                                "type": "array",
                                "description": "Geordnete Liste der auszuführenden Schiffsaktionen.",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "action_id": {
                                            "type": "string",
                                            "description": "Exakte Aktions-ID aus dem Katalog im System-Prompt (z. B. 'landing_gear', 'atc_landing', 'master_mode', 'power_shields', 'shields_front')."
                                        },
                                        "repeat": {
                                            "type": "integer",
                                            "description": "Optionale Wiederholungsanzahl (1–10). Weglassen für Standard."
                                        }
                                    },
                                    "required": ["action_id"]
                                }
                            }
                        },
                        "required": ["commands"]
                    }
                }
            }
        ])
    }

    /// Google Gemini `tools` (`functionDeclarations`) JSON definition.
    pub fn build_gemini_tools_json(audio_mode: bool) -> Value {
        let mut props = json!({
            "commands": {
                "type": "ARRAY",
                "description": "Geordnete Liste der auszuführenden Star-Citizen-Schiffsaktionen.",
                "items": {
                    "type": "OBJECT",
                    "properties": {
                        "action_id": {
                            "type": "STRING",
                            "description": "Exakte Aktions-ID aus dem Katalog im System-Prompt (z. B. 'landing_gear', 'atc_landing', 'master_mode', 'power_shields', 'shields_front')."
                        },
                        "repeat": {
                            "type": "INTEGER",
                            "description": "Optionale Wiederholungsanzahl (1 bis 10)."
                        }
                    },
                    "required": ["action_id"]
                }
            }
        });
        if audio_mode {
            props["pilot_transcript"] = json!({
                "type": "STRING",
                "description": "Wörtliche deutsche Transkription dessen, was der Pilot im Audio gesagt hat."
            });
        }
        json!([
            {
                "functionDeclarations": [
                    {
                        "name": "execute_ship_commands",
                        "description": "Führt eine oder mehrere Star-Citizen-Schiffsaktionen (Keybinds/Makros) für den Piloten aus. Nur bei expliziten Steuerbefehlen aufrufen.",
                        "parameters": {
                            "type": "OBJECT",
                            "properties": props,
                            "required": ["commands"]
                        }
                    }
                ]
            }
        ])
    }

    #[allow(dead_code)]
    pub fn store_path(&self) -> &Path {
        &self.store_path
    }
}

fn split_conjunctions(chunk: &str) -> Vec<String> {
    let mut parts = vec![normalize_phrase(chunk)];
    for sep in [" und dann ", " und ", " sowie ", " danach ", " then ", " and "] {
        let mut next = Vec::new();
        for p in parts {
            for piece in p.split(sep) {
                let trimmed = piece.trim();
                if !trimmed.is_empty() {
                    next.push(trimmed.to_string());
                }
            }
        }
        parts = next;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_actions_parse_cleanly_and_have_no_dangerous_combos() {
        let tmp = std::env::temp_dir().join("cora_ctrl_builtin_nonexistent.toml");
        let mgr = ControlManager::new(tmp, "dry_run");
        assert!(mgr.actions().len() >= 25);
        for a in mgr.actions() {
            let steps = parse_key_sequence(&a.keys)
                .unwrap_or_else(|e| panic!("Built-in '{}' has invalid keys '{}': {e}", a.id, a.keys));
            assert!(!a.dangerous, "Built-in '{}' should not be dangerous", a.id);
            assert!(
                check_dangerous_id(&a.id).is_none(),
                "Built-in '{}' tripped dangerous ID check",
                a.id
            );
            for s in &steps {
                assert!(
                    s.dangerous_reason().is_none(),
                    "Built-in '{}' has dangerous keybind '{}'",
                    a.id,
                    a.keys
                );
            }
        }
    }

    #[test]
    fn safety_guards_block_and_log_dangerous_and_pilot_seat() {
        let tmp = std::env::temp_dir().join(format!("cora_ctrl_safety_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut mgr = ControlManager::new(tmp.clone(), "dry_run");

        let mut cfg = ControlsConfig::default();
        cfg.backend = "dry_run".into();
        cfg.dry_run = true;
        cfg.block_dangerous = true;

        let mut state = ShipState::default();
        state.in_pilot_seat = false;

        // 1. Dangerous unknown ID is blocked & logged
        let res = mgr.execute_action(&cfg, &state, "self_destruct", None, "llm");
        assert!(!res.ok);
        assert_eq!(res.outcome, "blocked");
        assert_eq!(mgr.snapshot(true).audit_log.len(), 1);

        // 2. Custom action bound to Backspace is ALSO blocked & logged
        mgr.upsert_action(
            "boom".into(),
            "Boom".into(),
            "Benutzer".into(),
            "Test".into(),
            "Backspace".into(),
            vec!["boom".into()],
            true,
            false,
        )
        .unwrap();
        let res2 = mgr.execute_action(&cfg, &state, "boom", None, "llm");
        assert!(!res2.ok);
        assert_eq!(res2.outcome, "blocked");

        // 3. Pilot-seat check blocks when enabled and not in seat
        cfg.require_pilot_seat = true;
        let res3 = mgr.execute_action(&cfg, &state, "landing_gear", None, "llm");
        assert!(!res3.ok);
        assert_eq!(res3.outcome, "blocked");

        state.in_pilot_seat = true;
        let res4 = mgr.execute_action(&cfg, &state, "landing_gear", None, "llm");
        assert!(res4.ok);
        assert_eq!(res4.outcome, "dry_run");

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn local_fallback_matches_single_multi_repeat_and_blocks_dangerous() {
        let tmp = std::env::temp_dir().join("cora_ctrl_fb_nonexistent.toml");
        let mgr = ControlManager::new(tmp, "dry_run");

        // Single command
        assert_eq!(
            mgr.match_local_fallback("Fahrwerk ausfahren bitte", true),
            FallbackMatch::Matched(vec![("landing_gear".into(), None)])
        );

        // Multi-command with conjunction
        assert_eq!(
            mgr.match_local_fallback("Fahrwerk raus und Landeerlaubnis holen", true),
            FallbackMatch::Matched(vec![
                ("landing_gear".into(), None),
                ("atc_landing".into(), None),
            ])
        );

        // Repeat extraction
        assert_eq!(
            mgr.match_local_fallback("3 mal Energie auf Waffen", true),
            FallbackMatch::Matched(vec![("power_weapons".into(), Some(3))])
        );

        // Word boundary safety ("vielleicht" must NOT trigger "licht")
        assert_eq!(
            mgr.match_local_fallback("Vielleicht fliegen wir später nach Orison", true),
            FallbackMatch::None
        );

        // Dangerous voice attempt blocked
        assert!(matches!(
            mgr.match_local_fallback("Aktiviere die Selbstzerstörung!", true),
            FallbackMatch::DangerousBlocked { .. }
        ));
    }

    #[test]
    fn controls_toml_override_and_reset_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("cora_ctrl_rt_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        {
            let mut mgr = ControlManager::new(tmp.clone(), "dry_run");
            mgr.upsert_action(
                "landing_gear".into(),
                "Fahrwerk Custom".into(),
                "Flug & Landung".into(),
                "Custom key".into(),
                "G".into(),
                vec!["fahrwerk".into()],
                true,
                false,
            )
            .unwrap();
            let a = mgr.find_action("landing_gear").unwrap();
            assert!(a.builtin);
            assert!(a.overridden);
            assert_eq!(a.keys, "G");
        }
        {
            let mut mgr = ControlManager::new(tmp.clone(), "dry_run");
            let a = mgr.find_action("landing_gear").unwrap();
            assert!(a.overridden);
            assert_eq!(a.keys, "G");

            mgr.reset_action("landing_gear").unwrap();
            let reset = mgr.find_action("landing_gear").unwrap();
            assert!(!reset.overridden);
            assert_eq!(reset.keys, "N");
        }
        let _ = std::fs::remove_file(&tmp);
    }
}
