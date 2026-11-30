//! LLM tool-calling catalog prompt & OpenAI / Gemini JSON function schemas for ship controls.

use super::ControlManager;
use crate::config::ControlsConfig;
use serde_json::{Value, json};

impl ControlManager {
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
}
