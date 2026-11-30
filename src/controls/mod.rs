//! Star Citizen ship control catalog (`controls.toml` + built-in 4.x defaults),
//! safety guardrails (dangerous-command block + audit log, pilot-seat check, dry-run),
//! LLM tool-calling catalog builder, and local offline fast-path phrase fallback.

mod builtins;
mod llm_schema;
mod safety;
#[cfg(test)]
mod tests;

pub use safety::{check_dangerous_id, check_dangerous_text};
use safety::normalize_phrase;

use builtins::build_builtin_actions;
use crate::config::ControlsConfig;
use crate::input::{BackendStatus, InputDriver, format_key_sequence, parse_key_sequence};
use crate::log_parser::ShipState;
use anyhow::{Context, Result, bail};
use chrono::Local;
use serde::{Deserialize, Serialize};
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

    #[allow(dead_code)]
    pub fn store_path(&self) -> &Path {
        &self.store_path
    }
}
