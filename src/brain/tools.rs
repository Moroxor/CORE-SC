//! Generic multi-tool calling types, `ToolSpec::merge`, ship-command parsers, and spoken fallbacks.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct ToolCallRequest {
    pub name: String,
    pub args: Value,
}

#[derive(Debug, Clone)]
pub struct ToolCallOutcome {
    #[allow(dead_code)]
    pub tool_name: String,
    pub summary_tag: String,
    #[allow(dead_code)]
    pub ok: bool,
    pub response_payload: Value,
    pub fallback_speech: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShipCommandCall {
    pub action_id: String,
    #[serde(default)]
    pub repeat: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolExecutionResult {
    pub action_id: String,
    pub action_name: String,
    pub ok: bool,
    pub outcome: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub catalog_prompt: String,
    pub openai_tools: Value,
    pub gemini_tools_text: Value,
    pub gemini_tools_audio: Value,
}

impl ToolSpec {
    /// Merges multiple independent tool specifications (e.g. Ship Controls + UEX Corp) into one combined `ToolSpec`.
    pub fn merge(specs: Vec<ToolSpec>) -> Option<Self> {
        if specs.is_empty() {
            return None;
        }
        let mut prompts = Vec::with_capacity(specs.len());
        let mut openai_arr = Vec::new();
        let mut gemini_text_decls = Vec::new();
        let mut gemini_audio_decls = Vec::new();

        for spec in specs {
            if !spec.catalog_prompt.trim().is_empty() {
                prompts.push(spec.catalog_prompt.trim().to_string());
            }
            if let Some(arr) = spec.openai_tools.as_array() {
                openai_arr.extend(arr.iter().cloned());
            }
            if let Some(decls) = spec.gemini_tools_text[0]["functionDeclarations"].as_array() {
                gemini_text_decls.extend(decls.iter().cloned());
            }
            if let Some(decls) = spec.gemini_tools_audio[0]["functionDeclarations"].as_array() {
                gemini_audio_decls.extend(decls.iter().cloned());
            }
        }

        if openai_arr.is_empty() && gemini_text_decls.is_empty() {
            return None;
        }

        Some(Self {
            catalog_prompt: prompts.join("\n\n"),
            openai_tools: Value::Array(openai_arr),
            gemini_tools_text: json!([{ "functionDeclarations": gemini_text_decls }]),
            gemini_tools_audio: json!([{ "functionDeclarations": gemini_audio_decls }]),
        })
    }
}

/// Extracts optional `pilot_transcript` from any Gemini audio-mode tool call arguments.
pub fn extract_pilot_transcript(args: &Value) -> Option<String> {
    args["pilot_transcript"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Leniently parses `execute_ship_commands` arguments from OpenAI/Groq or Gemini JSON.
pub fn parse_ship_commands_args(args: &Value) -> (Vec<ShipCommandCall>, Option<String>) {
    let pilot_transcript = extract_pilot_transcript(args);

    let mut out = Vec::new();
    if let Some(arr) = args["commands"].as_array() {
        for item in arr {
            if let Some(id) = item.as_str() {
                let clean = id.trim();
                if !clean.is_empty() {
                    out.push(ShipCommandCall {
                        action_id: clean.to_string(),
                        repeat: None,
                    });
                }
            } else if let Some(id) = item["action_id"].as_str() {
                let clean = id.trim();
                if !clean.is_empty() {
                    let repeat = item["repeat"].as_u64().map(|v| (v as u32).clamp(1, 10));
                    out.push(ShipCommandCall {
                        action_id: clean.to_string(),
                        repeat,
                    });
                }
            }
        }
    } else if let Some(id) = args["action_id"].as_str() {
        let clean = id.trim();
        if !clean.is_empty() {
            let repeat = args["repeat"].as_u64().map(|v| (v as u32).clamp(1, 10));
            out.push(ShipCommandCall {
                action_id: clean.to_string(),
                repeat,
            });
        }
    }
    (out, pilot_transcript)
}

/// Builds a crisp spoken fallback confirmation when Turn-2 synthesis fails after ship commands.
pub fn format_local_tool_confirmation(results: &[ToolExecutionResult]) -> String {
    if results.is_empty() {
        return "Kein Steuerbefehl ausgeführt.".into();
    }
    let ok_names: Vec<&str> = results
        .iter()
        .filter(|r| r.ok)
        .map(|r| r.action_name.as_str())
        .collect();
    let blocked: Vec<&str> = results
        .iter()
        .filter(|r| r.outcome == "blocked")
        .map(|r| r.message.as_str())
        .collect();
    let errors: Vec<&str> = results
        .iter()
        .filter(|r| r.outcome == "error")
        .map(|r| r.message.as_str())
        .collect();
    let any_dry = results.iter().any(|r| r.outcome == "dry_run");

    let mut parts = Vec::new();
    if !ok_names.is_empty() {
        if any_dry {
            parts.push(format!("Dry-Run simuliert: {}.", ok_names.join(", ")));
        } else {
            parts.push(format!("Erledigt: {}.", ok_names.join(", ")));
        }
    }
    if !blocked.is_empty() {
        parts.push(blocked.join(" "));
    }
    if !errors.is_empty() {
        parts.push(errors.join(" "));
    }
    parts.join(" ")
}

/// Combines spoken fallbacks from generic tool outcomes when Turn-2 LLM synthesis fails.
pub(super) fn format_outcomes_fallback(outcomes: &[ToolCallOutcome]) -> String {
    let parts: Vec<&str> = outcomes
        .iter()
        .map(|o| o.fallback_speech.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        "Tool-Aufruf abgeschlossen.".into()
    } else {
        parts.join(" ")
    }
}

pub(super) fn summarize_outcomes(outcomes: &[ToolCallOutcome]) -> Vec<String> {
    outcomes.iter().map(|o| o.summary_tag.clone()).collect()
}

pub fn summarize_ship_results(results: &[ToolExecutionResult]) -> String {
    results
        .iter()
        .map(|r| format!("{} [{}]", r.action_name, r.outcome))
        .collect::<Vec<_>>()
        .join(", ")
}
