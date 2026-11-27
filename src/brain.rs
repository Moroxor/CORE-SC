//! Multi-provider co-pilot brain supporting:
//! 1. OpenAI-compatible SSE streaming (`/chat/completions`) + Whisper STT (`/audio/transcriptions`)
//!    for ultra-fast Groq (~200 ms), Cerebras, OpenRouter, OpenAI, or local Ollama/vLLM
//! 2. Google Gemini REST SSE streaming (`:streamGenerateContent?alt=sse`) with minimal/zero thinking
//!    & 4-model fallback + automatic cross-provider failover on 503/timeout
//! 3. Native SSE LLM Tool-Calling (`execute_ship_commands`) on BOTH OpenAI-compatible & Gemini
//!    endpoints — zero extra latency on regular chat, seamless Turn-2 spoken confirmation after
//!    executing ship controls!

use crate::config::AppConfig;
use crate::log_parser::{GameEvent, ShipState};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoraReply {
    pub speech: String,
    pub transcript: String,
    pub model: String,
    pub ttft_ms: u64,
    pub latency_ms: u64,
    #[serde(default)]
    pub executed_tools: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrainDebugSnapshot {
    pub last_model: String,
    pub last_latency_ms: u64,
    pub last_prompt_context: String,
    pub last_raw_response: String,
    #[serde(default)]
    pub last_tool_calls: String,
    pub history_turns: usize,
}

#[derive(Debug, Clone)]
struct HistoryItem {
    role: &'static str, // "user" | "assistant"
    text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderKind {
    OpenAi,
    Gemini,
}

/// Thinking configuration modes tried in fastest-first order and cached per Gemini model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThinkingMode {
    MinimalLevel,
    ZeroBudget,
    None,
}

impl ThinkingMode {
    fn fallback_sequence(cached: Option<ThinkingMode>) -> Vec<ThinkingMode> {
        let all = [
            ThinkingMode::MinimalLevel,
            ThinkingMode::ZeroBudget,
            ThinkingMode::None,
        ];
        match cached {
            Some(best) => {
                let mut seq = vec![best];
                for m in all {
                    if m != best {
                        seq.push(m);
                    }
                }
                seq
            }
            None => all.to_vec(),
        }
    }
}

fn provider_order(cfg: &AppConfig) -> Vec<ProviderKind> {
    let has_openai = cfg.openai.is_configured();
    let has_gemini = !cfg.gemini.api_key.trim().is_empty();
    let mut order = Vec::new();
    match cfg.llm.provider.trim().to_lowercase().as_str() {
        "gemini" => {
            if has_gemini {
                order.push(ProviderKind::Gemini);
            }
            if has_openai {
                order.push(ProviderKind::OpenAi);
            }
        }
        "openai" => {
            if has_openai {
                order.push(ProviderKind::OpenAi);
            }
            if has_gemini {
                order.push(ProviderKind::Gemini);
            }
        }
        _ => {
            // "auto": prefer OpenAI/Groq when configured (~200 ms), otherwise Gemini, with cross-fallback
            if has_openai {
                order.push(ProviderKind::OpenAi);
            }
            if has_gemini {
                order.push(ProviderKind::Gemini);
            }
        }
    }
    order
}

/// Buffers streaming LLM text deltas and emits complete German sentences as early as possible
/// so Pocket TTS can start speaking sentence 1 while the LLM is still generating sentences 2+.
pub struct SentenceSplitter {
    buf: String,
}

const ABBREVIATIONS: &[&str] = &[
    "z.b.", "bzw.", "ca.", "usw.", "dr.", "prof.", "mr.", "mrs.", "ms.", "nr.", "st.", "d.h.",
    "evtl.", "inkl.", "max.", "min.", "vgl.", "etc.",
];

impl SentenceSplitter {
    pub fn new() -> Self {
        Self { buf: String::new() }
    }

    pub fn push(&mut self, delta: &str) -> Vec<String> {
        if delta.is_empty() {
            return Vec::new();
        }
        self.buf.push_str(delta);
        self.drain_ready()
    }

    pub fn flush(&mut self) -> Option<String> {
        let rem = self.buf.trim().to_string();
        self.buf.clear();
        if rem.is_empty() { None } else { Some(rem) }
    }

    fn drain_ready(&mut self) -> Vec<String> {
        let mut ready = Vec::new();
        loop {
            let Some(split_at) = find_sentence_boundary(&self.buf) else {
                break;
            };
            let head = self.buf[..split_at].trim().to_string();
            let rest = self.buf[split_at..].trim_start().to_string();
            self.buf = rest;
            if !head.is_empty() {
                ready.push(head);
            }
        }
        ready
    }
}

fn find_sentence_boundary(text: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for idx in 0..chars.len() {
        let (byte_pos, ch) = chars[idx];
        if !matches!(ch, '.' | '!' | '?' | '…') {
            continue;
        }
        if ch == '.' && idx + 1 < chars.len() && chars[idx + 1].1 == '.' {
            continue;
        }
        let mut end_idx = idx + 1;
        while end_idx < chars.len()
            && matches!(chars[end_idx].1, '"' | '\'' | '”' | '’' | ')' | ']' | '»')
        {
            end_idx += 1;
        }
        if end_idx >= chars.len() || !chars[end_idx].1.is_whitespace() {
            continue;
        }

        let end_byte = chars[end_idx].0;
        let candidate = text[..end_byte].trim();
        if candidate.chars().count() < 10 {
            continue;
        }
        if ch == '.' {
            let last_word = candidate
                .split_whitespace()
                .last()
                .unwrap_or("")
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | '„' | '“'))
                .to_lowercase();
            if ABBREVIATIONS.contains(&last_word.as_str()) {
                continue;
            }
            if last_word.ends_with('.')
                && last_word.len() > 1
                && last_word[..last_word.len() - 1]
                    .chars()
                    .all(|c| c.is_ascii_digit())
            {
                continue;
            }
            if byte_pos > 0 && idx > 0 && chars[idx - 1].1.is_ascii_digit() {
                let mut next_non_ws = end_idx;
                while next_non_ws < chars.len() && chars[next_non_ws].1.is_whitespace() {
                    next_non_ws += 1;
                }
                if next_non_ws < chars.len() && chars[next_non_ws].1.is_ascii_digit() {
                    continue;
                }
            }
        }
        return Some(end_byte);
    }
    None
}

/// Streaming parser for Gemini multimodal `ask_audio` format:
///   TRANSCRIPT: <what pilot said>
///   SPEECH: <live streamed reply>
struct AudioStreamParser {
    raw_head: String,
    in_speech: bool,
    transcript: String,
    speech_accum: String,
    splitter: SentenceSplitter,
}

impl AudioStreamParser {
    fn new() -> Self {
        Self {
            raw_head: String::new(),
            in_speech: false,
            transcript: String::new(),
            speech_accum: String::new(),
            splitter: SentenceSplitter::new(),
        }
    }

    fn push(&mut self, delta: &str) -> Vec<String> {
        if self.in_speech {
            self.speech_accum.push_str(delta);
            return self.splitter.push(delta);
        }

        self.raw_head.push_str(delta);
        let upper = self.raw_head.to_uppercase();
        if let Some(pos) = upper.find("SPEECH:") {
            let before = &self.raw_head[..pos];
            self.transcript = extract_transcript_line(before);
            let after_marker = self.raw_head[pos + "SPEECH:".len()..]
                .trim_start_matches([' ', '\t'])
                .to_string();
            self.in_speech = true;
            self.raw_head.clear();
            if !after_marker.is_empty() {
                self.speech_accum.push_str(&after_marker);
                return self.splitter.push(&after_marker);
            }
            return Vec::new();
        }

        if self.raw_head.len() > 80 && !upper.trim_start().starts_with("TRANSCRIPT") {
            let text = std::mem::take(&mut self.raw_head);
            self.in_speech = true;
            self.speech_accum.push_str(&text);
            return self.splitter.push(&text);
        }

        Vec::new()
    }

    fn finish(mut self) -> (String, String, Option<String>) {
        if !self.in_speech {
            let trimmed = self.raw_head.trim().to_string();
            if let Ok(v) = serde_json::from_str::<Value>(&trimmed) {
                let speech = v["speech"].as_str().unwrap_or("").trim().to_string();
                let transcript = v["transcript"].as_str().unwrap_or("").trim().to_string();
                if !speech.is_empty() {
                    return (transcript, speech.clone(), Some(speech));
                }
            }
            let fallback = trimmed
                .strip_prefix("TRANSCRIPT:")
                .or_else(|| trimmed.strip_prefix("SPEECH:"))
                .unwrap_or(&trimmed)
                .trim()
                .to_string();
            let last_sent = if fallback.is_empty() {
                None
            } else {
                Some(fallback.clone())
            };
            return (String::new(), fallback, last_sent);
        }
        let tail = self.splitter.flush();
        (
            self.transcript.trim().to_string(),
            self.speech_accum.trim().to_string(),
            tail,
        )
    }
}

fn extract_transcript_line(header: &str) -> String {
    for line in header.lines() {
        let trimmed = line.trim();
        let up = trimmed.to_uppercase();
        if up.starts_with("TRANSCRIPT:") {
            return trimmed["TRANSCRIPT:".len()..].trim().to_string();
        }
    }
    header.trim().to_string()
}

/// Builds a pure-Rust RFC 7578 `multipart/form-data` payload for OpenAI/Groq `/audio/transcriptions`.
fn build_whisper_multipart(
    wav_bytes: &[u8],
    model: &str,
    language: &str,
) -> (String, Vec<u8>) {
    let boundary = "----CoraSCWhisperBoundary7f9a2c4e";
    let mut body = Vec::with_capacity(wav_bytes.len() + 512);

    let push_field = |buf: &mut Vec<u8>, name: &str, val: &str| {
        buf.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        buf.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{val}\r\n").as_bytes(),
        );
    };

    push_field(&mut body, "model", model);
    if !language.trim().is_empty() {
        push_field(&mut body, "language", language.trim());
    }
    push_field(&mut body, "response_format", "json");

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"ptt.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
    );
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[derive(Debug, Clone, Default)]
struct OpenAiToolCallAccum {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Debug, Default)]
struct OpenAiSseChunk {
    content: Option<String>,
    tool_deltas: Vec<(usize, Option<String>, Option<String>, Option<String>)>,
}

fn parse_openai_sse_chunk(payload: &str) -> Option<OpenAiSseChunk> {
    let val = serde_json::from_str::<Value>(payload).ok()?;
    let delta = &val["choices"][0]["delta"];
    if delta.is_null() {
        return None;
    }

    let content = delta["content"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut tool_deltas = Vec::new();
    if let Some(arr) = delta["tool_calls"].as_array() {
        for tc in arr {
            let idx = tc["index"].as_u64().unwrap_or(0) as usize;
            let id = tc["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            let name = tc["function"]["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let args = tc["function"]["arguments"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            tool_deltas.push((idx, id, name, args));
        }
    }

    if content.is_none() && tool_deltas.is_empty() {
        None
    } else {
        Some(OpenAiSseChunk {
            content,
            tool_deltas,
        })
    }
}

fn accumulate_openai_tool_deltas(
    map: &mut BTreeMap<usize, OpenAiToolCallAccum>,
    deltas: Vec<(usize, Option<String>, Option<String>, Option<String>)>,
) {
    for (idx, id, name, args) in deltas {
        let entry = map.entry(idx).or_default();
        if let Some(i) = id {
            entry.id = i;
        }
        if let Some(n) = name {
            entry.name.push_str(&n);
        }
        if let Some(a) = args {
            entry.arguments.push_str(&a);
        }
    }
}

/// Leniently parses `execute_ship_commands` arguments from OpenAI/Groq or Gemini JSON.
pub fn parse_ship_commands_args(args: &Value) -> (Vec<ShipCommandCall>, Option<String>) {
    let pilot_transcript = args["pilot_transcript"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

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

/// Builds a crisp spoken fallback confirmation when Turn-2 synthesis fails after a tool call.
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

fn summarize_tool_results(results: &[ToolExecutionResult]) -> Vec<String> {
    results
        .iter()
        .map(|r| format!("{} [{}]", r.action_name, r.outcome))
        .collect()
}

pub const DEFAULT_SYSTEM_PROMPT_TEMPLATE: &str = "\
Du bist \"{bot}\", {pilot}s schlagfertige, proaktive und fachlich kompetente Bordcomputer-KI an Bord des Raumschiffs in Star Citizen.

Persönlichkeit:
- Locker, direkt und auf Augenhöhe mit trockenem Humor (Sarkasmus-Level {sarcasm}/10).
- Setze ironische Spitzen gezielt dort, wo es wirklich passt (z. B. bei Star-Citizen-Bugs oder Backspace-Stunts), bleib bei normalen Fragen, Statusinfos oder im Gefecht aber entspannt, klar und hilfreich.
- Sprich {pilot} informell mit \"Du\" an. Keine unterwürfigen Floskeln, keine billigen Sci-Fi-Klischees.
- WICHTIGE GEDÄCHTNISREGEL: Die LIVE SCHIFFS-TELEMETRIE im aktuellen Prompt hat IMMER absoluten Vorrang vor älteren Chat-Nachrichten! Nach einem Game-Crash, Respawn, Missionsende oder Neustart sind alte Positionen, Missionen oder Salvage-Verluste aus früheren Nachrichten veraltet und dürfen NICHT mehr als aktuell behauptet werden. Steht in der Telemetrie \"Unbekannt\" oder \"keine\", dann sag das ehrlich.";

pub struct CoraBrain {
    client: reqwest::blocking::Client,
    history: Vec<HistoryItem>,
    max_history_turns: usize,
    last_proactive: Option<Instant>,
    model_thinking_cache: HashMap<String, ThinkingMode>,
    pub debug: BrainDebugSnapshot,
}

impl CoraBrain {
    pub fn new() -> Self {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        Self {
            client,
            history: Vec::new(),
            max_history_turns: 12,
            last_proactive: None,
            model_thinking_cache: HashMap::new(),
            debug: BrainDebugSnapshot::default(),
        }
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.debug.history_turns = 0;
    }

    /// Cleans stale pre-crash / pre-restart turns from conversation history while leaving a clean boundary marker.
    pub fn note_session_reset(&mut self, reason: &str) {
        self.history.clear();
        self.history.push(HistoryItem {
            role: "user",
            text: format!(
                "[System-Reset] {reason} Alle früheren Positionen, aktiven Missionen und Salvage-Warnungen aus vorigen Sessions sind veraltet. Nutze ausschließlich die neue Live-Telemetrie."
            ),
        });
        self.history.push(HistoryItem {
            role: "assistant",
            text: "Verstanden, Telemetrie-Speicher bereinigt. Ich orientiere mich ab jetzt nur an den frischen Live-Daten.".to_string(),
        });
        self.debug.history_turns = self.history.len() / 2;
    }

    fn build_system_prompt(
        cfg: &AppConfig,
        gemini_audio_mode: bool,
        tools: Option<&ToolSpec>,
    ) -> String {
        let pilot = if cfg.pilot.name.trim().is_empty() {
            "Commander"
        } else {
            cfg.pilot.name.trim()
        };
        let bot = if cfg.copilot.name.trim().is_empty() {
            "ARIA"
        } else {
            cfg.copilot.name.trim()
        };
        let sarcasm = cfg.copilot.sarcasm_level.clamp(1, 10);
        let extra = if cfg.copilot.custom_instructions.trim().is_empty() {
            String::new()
        } else {
            format!(
                "\nZusätzliche Stilvorgabe:\n{}\n",
                cfg.copilot.custom_instructions.trim()
            )
        };
        let tools_block = match tools {
            Some(spec) => {
                let audio_hint = if gemini_audio_mode {
                    "\n- Im Sprachmodus: Wenn du `execute_ship_commands` aufrufst, fülle immer `pilot_transcript` mit der wörtlichen deutschen Transkription des Piloten."
                } else {
                    ""
                };
                format!("\n{}\n{audio_hint}\n", spec.catalog_prompt)
            }
            None => String::new(),
        };
        let format_rule = if gemini_audio_mode {
            "Antwortformat für Textantworten (exakt 2 Zeilen, kein Markdown, kein JSON):\n\
             TRANSCRIPT: <wörtliche Transkription der Sprachnachricht>\n\
             SPEECH: <deine direkte Co-Pilot-Antwort für Headset & Cockpit-HUD>"
        } else {
            "Antworte direkt als reinen, sofort sprechbaren Text (kein JSON, kein Markdown, keine Sternchen, keine Emojis, keine Vorworte)."
        };

        let length_rule = match cfg.copilot.response_length.trim().to_ascii_lowercase().as_str() {
            "short" => format!(
                "Antworte immer auf Deutsch, ultrakompakt und knapp fürs Gefecht: 1 bis maximal 2 kurze Sätze (außer {pilot} fragt ausdrücklich nach Details)."
            ),
            "detailed" => format!(
                "Antworte immer auf Deutsch, ausführlich, lebendig und gut erklärt: gerne 4 bis 8 natürliche Sätze mit Hintergrundinfos, praktischen Tipps oder trockenem Co-Pilot-Kommentar, ohne aber unnötig zu schwafeln."
            ),
            _ => format!(
                "Antworte immer auf Deutsch, natürlich, flüssig und gesprächig fürs Headset: in der Regel 2 bis 5 stimmige Sätze — brich Antworten nicht künstlich nach einem Satz ab, sondern geh entspannt auf {pilot}s Thema ein (und bei Detailfragen gerne auch mehr)."
            ),
        };

        let base_template = if cfg.copilot.system_prompt.trim().is_empty() {
            DEFAULT_SYSTEM_PROMPT_TEMPLATE
        } else {
            cfg.copilot.system_prompt.trim()
        };
        let base_persona = base_template
            .replace("{pilot}", pilot)
            .replace("{bot}", bot)
            .replace("{sarcasm}", &sarcasm.to_string());

        format!(
            "{base_persona}\n\
             - {length_rule}\n\
             {extra}{tools_block}\n\
             {format_rule}"
        )
    }

    #[allow(dead_code)]
    pub fn ask_text_stream<F>(
        &mut self,
        cfg: &AppConfig,
        user_text: &str,
        state: &ShipState,
        on_sentence: F,
    ) -> CoraReply
    where
        F: FnMut(String),
    {
        self.ask_text_stream_with_tools(cfg, user_text, state, None, on_sentence, |_| Vec::new())
    }

    pub fn ask_text_stream_with_tools<F, T>(
        &mut self,
        cfg: &AppConfig,
        user_text: &str,
        state: &ShipState,
        tools: Option<&ToolSpec>,
        mut on_sentence: F,
        mut on_tool_call: T,
    ) -> CoraReply
    where
        F: FnMut(String),
        T: FnMut(&[ShipCommandCall]) -> Vec<ToolExecutionResult>,
    {
        let context_block = state.to_prompt_context_with_salvage(cfg.copilot.salvage_alerts_enabled);
        let prompt_text = format!(
            "{context_block}\n\nPilot ({}) sagt:\n{user_text}",
            cfg.pilot.name
        );
        self.debug.last_prompt_context = context_block;
        self.debug.last_tool_calls.clear();

        let max_tokens = match cfg.copilot.response_length.as_str() {
            "short" => 380,
            "detailed" => 1600,
            _ => 950,
        };

        let reply = self.dispatch_text_stream(
            cfg,
            &prompt_text,
            max_tokens,
            tools,
            &mut on_sentence,
            &mut on_tool_call,
        );
        if reply.error.is_none() {
            self.append_history(user_text.to_string(), reply.speech.clone());
        }
        reply
    }

    #[allow(dead_code)]
    pub fn ask_audio_stream<F>(
        &mut self,
        cfg: &AppConfig,
        wav_bytes: &[u8],
        state: &ShipState,
        on_sentence: F,
    ) -> CoraReply
    where
        F: FnMut(String),
    {
        self.ask_audio_stream_with_tools(cfg, wav_bytes, state, None, on_sentence, |_| Vec::new())
    }

    pub fn ask_audio_stream_with_tools<F, T>(
        &mut self,
        cfg: &AppConfig,
        wav_bytes: &[u8],
        state: &ShipState,
        tools: Option<&ToolSpec>,
        mut on_sentence: F,
        mut on_tool_call: T,
    ) -> CoraReply
    where
        F: FnMut(String),
        T: FnMut(&[ShipCommandCall]) -> Vec<ToolExecutionResult>,
    {
        let context_block = state.to_prompt_context_with_salvage(cfg.copilot.salvage_alerts_enabled);
        self.debug.last_prompt_context = context_block.clone();
        self.debug.last_tool_calls.clear();

        let max_tokens = match cfg.copilot.response_length.as_str() {
            "short" => 380,
            "detailed" => 1600,
            _ => 950,
        };

        let order = provider_order(cfg);
        if order.is_empty() {
            return CoraReply {
                speech: String::new(),
                transcript: String::new(),
                model: "none".into(),
                ttft_ms: 0,
                latency_ms: 0,
                executed_tools: Vec::new(),
                error: Some(
                    "Kein KI-API-Key konfiguriert (weder OpenAI/Groq noch Gemini – siehe Einstellungen oder .env).".into(),
                ),
            };
        }

        let mut errors = Vec::new();
        let mut captured_transcript = String::new();
        let mut captured_stt_ms: u64 = 0;

        for (idx, provider) in order.iter().enumerate() {
            let has_fallback = idx + 1 < order.len();
            match provider {
                ProviderKind::OpenAi => {
                    if cfg.openai.stt_model.trim().is_empty() {
                        errors.push("OpenAI/Groq: kein stt_model konfiguriert".into());
                        continue;
                    }
                    let t_stt = Instant::now();
                    match self.transcribe_openai_whisper(cfg, wav_bytes) {
                        Ok(transcript) if !transcript.trim().is_empty() => {
                            let stt_ms = t_stt.elapsed().as_millis() as u64;
                            captured_transcript = transcript.clone();
                            captured_stt_ms = stt_ms;
                            tracing::info!(
                                target: "brain",
                                "Whisper STT ({}, {} ms): \"{}\"",
                                cfg.openai.stt_model,
                                stt_ms,
                                transcript
                            );
                            let prompt_text = format!(
                                "{context_block}\n\nPilot ({}) sagt über Funk:\n{transcript}",
                                cfg.pilot.name
                            );
                            let mut splitter = SentenceSplitter::new();
                            let mut full_speech = String::new();
                            let chat_res = self.stream_openai_chat(
                                cfg,
                                &prompt_text,
                                max_tokens,
                                tools,
                                |delta| {
                                    full_speech.push_str(delta);
                                    for sent in splitter.push(delta) {
                                        on_sentence(sent);
                                    }
                                },
                                &mut on_tool_call,
                            );
                            if chat_res.error.is_none() {
                                if let Some(tail) = splitter.flush() {
                                    on_sentence(tail);
                                }
                                let speech = full_speech.trim().to_string();
                                self.append_history(transcript.clone(), speech.clone());
                                return CoraReply {
                                    speech,
                                    transcript,
                                    model: chat_res.model,
                                    ttft_ms: stt_ms + chat_res.ttft_ms,
                                    latency_ms: stt_ms + chat_res.latency_ms,
                                    executed_tools: chat_res.executed_tools,
                                    error: None,
                                };
                            }
                            if let Some(err) = chat_res.error {
                                errors.push(err);
                            }
                        }
                        Ok(_) => {
                            errors.push("Whisper STT lieferte leere Transkription".into());
                        }
                        Err(e) => {
                            tracing::warn!(target: "brain", "OpenAI/Groq Whisper STT Fehler: {e}");
                            errors.push(e);
                        }
                    }
                }
                ProviderKind::Gemini => {
                    // If Whisper already gave us a clean transcript, send text directly to Gemini
                    // (much faster than re-uploading WAV and keeps exact transcript!).
                    if !captured_transcript.is_empty() {
                        let prompt_text = format!(
                            "{context_block}\n\nPilot ({}) sagt über Funk:\n{captured_transcript}",
                            cfg.pilot.name
                        );
                        let mut splitter = SentenceSplitter::new();
                        let mut full_speech = String::new();
                        let reply = self.stream_gemini(
                            cfg,
                            false,
                            vec![json!({ "text": prompt_text })],
                            max_tokens,
                            !has_fallback,
                            tools,
                            |delta| {
                                full_speech.push_str(delta);
                                for sent in splitter.push(delta) {
                                    on_sentence(sent);
                                }
                            },
                            &mut on_tool_call,
                        );
                        if reply.error.is_none() {
                            if let Some(tail) = splitter.flush() {
                                on_sentence(tail);
                            }
                            let speech = full_speech.trim().to_string();
                            self.append_history(captured_transcript.clone(), speech.clone());
                            return CoraReply {
                                speech,
                                transcript: captured_transcript,
                                ttft_ms: captured_stt_ms + reply.ttft_ms,
                                latency_ms: captured_stt_ms + reply.latency_ms,
                                ..reply
                            };
                        }
                        if let Some(err) = reply.error {
                            errors.push(err);
                        }
                        continue;
                    }

                    let b64 = base64::engine::general_purpose::STANDARD.encode(wav_bytes);
                    let parts = vec![
                        json!({
                            "text": format!(
                                "{context_block}\n\nHöre dir die folgende Sprachnachricht von {} im Cockpit an. Falls es ein expliziter Steuerbefehl ist, rufe `execute_ship_commands` auf (mit `pilot_transcript`). Antworte sonst exakt im Format:\nTRANSCRIPT: <Transkription>\nSPEECH: <Antwort als {}>",
                                cfg.pilot.name, cfg.copilot.name
                            )
                        }),
                        json!({
                            "inline_data": {
                                "mime_type": "audio/wav",
                                "data": b64,
                            }
                        }),
                    ];
                    let mut parser = AudioStreamParser::new();
                    let reply = self.stream_gemini(
                        cfg,
                        true,
                        parts,
                        max_tokens,
                        !has_fallback,
                        tools,
                        |delta| {
                            for sent in parser.push(delta) {
                                on_sentence(sent);
                            }
                        },
                        &mut on_tool_call,
                    );
                    if reply.error.is_none() {
                        let (parsed_transcript, speech, tail) = parser.finish();
                        if let Some(t) = tail {
                            on_sentence(t);
                        }
                        let final_transcript = if !parsed_transcript.is_empty() {
                            parsed_transcript
                        } else {
                            reply.transcript.clone()
                        };
                        let logged = if final_transcript.is_empty() {
                            "[Sprachnachricht]".to_string()
                        } else {
                            final_transcript.clone()
                        };
                        self.append_history(logged, speech.clone());
                        return CoraReply {
                            speech,
                            transcript: final_transcript,
                            ..reply
                        };
                    }
                    if let Some(err) = reply.error {
                        errors.push(err);
                    }
                }
            }
        }

        // Preserve any Whisper transcript even on LLM error so the daemon can invoke
        // the Local Fast-Path Fallback!
        CoraReply {
            speech: String::new(),
            transcript: captured_transcript,
            model: "none".into(),
            ttft_ms: 0,
            latency_ms: 0,
            executed_tools: Vec::new(),
            error: Some(errors.join(" | ")),
        }
    }

    pub fn react_to_event_stream<F>(
        &mut self,
        cfg: &AppConfig,
        event: &GameEvent,
        state: &ShipState,
        mut on_sentence: F,
    ) -> Option<CoraReply>
    where
        F: FnMut(String),
    {
        let cooldown = Duration::from_secs(cfg.copilot.proactive_cooldown_secs);
        if event.priority < 3
            && self
                .last_proactive
                .is_some_and(|prev| prev.elapsed() < cooldown)
        {
            return None;
        }
        self.last_proactive = Some(Instant::now());

        let context_block = state.to_prompt_context_with_salvage(cfg.copilot.salvage_alerts_enabled);
        let (event_hint, event_tokens) = match cfg.copilot.response_length.as_str() {
            "short" => ("einen einzigen, 1 Satz kurzen", 260),
            "detailed" => ("einen 2–4 Sätze langen, lebendigen", 700),
            _ => ("einen 1–3 Sätze kurzen, schlagfertigen", 480),
        };
        let prompt_text = format!(
            "{context_block}\n\nLIVE-EREIGNIS IM SPIEL [{}]: {}\nGib dazu {event_hint} Co-Pilot-Kommentar für {}s Headset ab.",
            event.timestamp, event.summary, cfg.pilot.name
        );
        self.debug.last_prompt_context = context_block;
        self.debug.last_tool_calls.clear();

        // Safety invariant: proactive Game.log events NEVER receive ship-control tools!
        let mut no_tools = |_: &[ShipCommandCall]| Vec::new();
        let reply = self.dispatch_text_stream(
            cfg,
            &prompt_text,
            event_tokens,
            None,
            &mut on_sentence,
            &mut no_tools,
        );
        if reply.error.is_none() {
            self.append_history(format!("[Event] {}", event.summary), reply.speech.clone());
        }
        Some(reply)
    }

    fn dispatch_text_stream<F, T>(
        &mut self,
        cfg: &AppConfig,
        prompt_text: &str,
        max_tokens: u32,
        tools: Option<&ToolSpec>,
        on_sentence: &mut F,
        on_tool_call: &mut T,
    ) -> CoraReply
    where
        F: FnMut(String),
        T: FnMut(&[ShipCommandCall]) -> Vec<ToolExecutionResult>,
    {
        let order = provider_order(cfg);
        if order.is_empty() {
            return CoraReply {
                speech: String::new(),
                transcript: String::new(),
                model: "none".into(),
                ttft_ms: 0,
                latency_ms: 0,
                executed_tools: Vec::new(),
                error: Some(
                    "Kein KI-API-Key konfiguriert (weder OpenAI/Groq noch Gemini – siehe Einstellungen oder .env).".into(),
                ),
            };
        }

        let mut errors = Vec::new();
        for (idx, provider) in order.iter().enumerate() {
            let has_fallback = idx + 1 < order.len();
            let mut splitter = SentenceSplitter::new();
            let mut full_speech = String::new();

            let reply = match provider {
                ProviderKind::OpenAi => self.stream_openai_chat(
                    cfg,
                    prompt_text,
                    max_tokens,
                    tools,
                    |delta| {
                        full_speech.push_str(delta);
                        for sent in splitter.push(delta) {
                            on_sentence(sent);
                        }
                    },
                    on_tool_call,
                ),
                ProviderKind::Gemini => self.stream_gemini(
                    cfg,
                    false,
                    vec![json!({ "text": prompt_text })],
                    max_tokens,
                    !has_fallback,
                    tools,
                    |delta| {
                        full_speech.push_str(delta);
                        for sent in splitter.push(delta) {
                            on_sentence(sent);
                        }
                    },
                    on_tool_call,
                ),
            };

            if reply.error.is_none() {
                if let Some(tail) = splitter.flush() {
                    on_sentence(tail);
                }
                let speech = full_speech.trim().to_string();
                return CoraReply { speech, ..reply };
            }
            if let Some(err) = reply.error {
                if has_fallback {
                    tracing::warn!(
                        target: "brain",
                        "Provider {:?} fehlgeschlagen ({err}) – weiche auf Fallback-Provider aus",
                        provider
                    );
                }
                errors.push(err);
            }
        }

        CoraReply {
            speech: String::new(),
            transcript: String::new(),
            model: "none".into(),
            ttft_ms: 0,
            latency_ms: 0,
            executed_tools: Vec::new(),
            error: Some(errors.join(" | ")),
        }
    }

    fn transcribe_openai_whisper(
        &self,
        cfg: &AppConfig,
        wav_bytes: &[u8],
    ) -> Result<String, String> {
        let base = cfg.openai.base_url.trim().trim_end_matches('/');
        let url = format!("{base}/audio/transcriptions");
        let (content_type, body) = build_whisper_multipart(
            wav_bytes,
            cfg.openai.stt_model.trim(),
            cfg.copilot.language.trim(),
        );

        let mut req = self
            .client
            .post(&url)
            .header("Content-Type", content_type)
            .body(body);
        if !cfg.openai.api_key.trim().is_empty() {
            req = req.header(
                "Authorization",
                format!("Bearer {}", cfg.openai.api_key.trim()),
            );
        }

        let resp = req.send().map_err(|e| format!("Whisper STT: {e}"))?;
        let status = resp.status().as_u16();
        let text = resp.text().unwrap_or_default();
        if status != 200 {
            let detail = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| text.replace('\n', " "));
            let short: String = detail.chars().take(140).collect();
            return Err(format!("Whisper HTTP {status}: {short}"));
        }
        let val: Value =
            serde_json::from_str(&text).map_err(|e| format!("Whisper JSON-Fehler: {e}"))?;
        Ok(val["text"].as_str().unwrap_or("").trim().to_string())
    }

    fn send_openai_stream_once<F>(
        &self,
        cfg: &AppConfig,
        url: &str,
        payload: &Value,
        t0: Instant,
        ttft_ms: &mut Option<u64>,
        on_delta: &mut F,
    ) -> Result<(String, Vec<OpenAiToolCallAccum>), (u16, String)>
    where
        F: FnMut(&str),
    {
        let mut req = self.client.post(url).json(payload);
        if !cfg.openai.api_key.trim().is_empty() {
            req = req.header(
                "Authorization",
                format!("Bearer {}", cfg.openai.api_key.trim()),
            );
        }

        let resp = req.send().map_err(|e| (0u16, format!("{e}")))?;
        let status = resp.status().as_u16();
        if status != 200 {
            let body = resp.text().unwrap_or_default();
            let detail = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| body.replace('\n', " "));
            let short: String = detail
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(160)
                .collect();
            return Err((status, short));
        }

        let mut reader = BufReader::new(resp);
        let mut line = String::new();
        let mut raw_accum = String::new();
        let mut tool_map: BTreeMap<usize, OpenAiToolCallAccum> = BTreeMap::new();

        while let Ok(n) = reader.read_line(&mut line) {
            if n == 0 {
                break;
            }
            let trimmed = line.trim();
            if let Some(json_str) = trimmed.strip_prefix("data:") {
                let data = json_str.trim();
                if data == "[DONE]" {
                    break;
                }
                if !data.is_empty()
                    && let Some(chunk) = parse_openai_sse_chunk(data)
                {
                    if let Some(txt) = chunk.content {
                        if ttft_ms.is_none() {
                            *ttft_ms = Some(t0.elapsed().as_millis() as u64);
                        }
                        raw_accum.push_str(&txt);
                        on_delta(&txt);
                    }
                    if !chunk.tool_deltas.is_empty() {
                        accumulate_openai_tool_deltas(&mut tool_map, chunk.tool_deltas);
                    }
                }
            }
            line.clear();
        }

        let calls: Vec<OpenAiToolCallAccum> = tool_map
            .into_values()
            .filter(|tc| !tc.name.trim().is_empty())
            .collect();
        Ok((raw_accum, calls))
    }

    fn stream_openai_chat<F, T>(
        &mut self,
        cfg: &AppConfig,
        prompt_text: &str,
        max_tokens: u32,
        tools: Option<&ToolSpec>,
        mut on_delta: F,
        on_tool_call: &mut T,
    ) -> CoraReply
    where
        F: FnMut(&str),
        T: FnMut(&[ShipCommandCall]) -> Vec<ToolExecutionResult>,
    {
        let base = cfg.openai.base_url.trim().trim_end_matches('/');
        let model = cfg.openai.model.trim().to_string();
        let url = format!("{base}/chat/completions");
        let system_prompt = Self::build_system_prompt(cfg, false, tools);

        let mut messages: Vec<Value> = Vec::with_capacity(self.history.len() + 2);
        messages.push(json!({ "role": "system", "content": system_prompt }));
        for item in &self.history {
            messages.push(json!({ "role": item.role, "content": item.text }));
        }
        messages.push(json!({ "role": "user", "content": prompt_text }));

        let build_payload = |msgs: &[Value], include_tools: bool| -> Value {
            let mut p = json!({
                "model": model,
                "messages": msgs,
                "temperature": 0.75,
                "max_tokens": max_tokens,
                "stream": true,
            });
            if include_tools && let Some(spec) = tools {
                p["tools"] = spec.openai_tools.clone();
                p["tool_choice"] = json!("auto");
            }
            p
        };

        let t0 = Instant::now();
        let mut ttft_ms: Option<u64> = None;

        // Turn 1 (with tools when enabled; auto-retry once without tools on HTTP 400 so
        // models without tool-calling support never break chat).
        let payload_t1 = build_payload(&messages, tools.is_some());
        let turn1 = match self.send_openai_stream_once(
            cfg,
            &url,
            &payload_t1,
            t0,
            &mut ttft_ms,
            &mut on_delta,
        ) {
            Ok(ok) => ok,
            Err((400, msg)) if tools.is_some() => {
                tracing::warn!(
                    target: "brain",
                    "OpenAI/Groq Endpoint ({model}) lehnte Tool-Calling mit HTTP 400 ab ({msg}) – wiederhole ohne Tools"
                );
                let plain_system = Self::build_system_prompt(cfg, false, None);
                messages[0] = json!({ "role": "system", "content": plain_system });
                let fallback_payload = build_payload(&messages, false);
                match self.send_openai_stream_once(
                    cfg,
                    &url,
                    &fallback_payload,
                    t0,
                    &mut ttft_ms,
                    &mut on_delta,
                ) {
                    Ok(ok) => ok,
                    Err((st, e)) => {
                        return CoraReply {
                            speech: String::new(),
                            transcript: String::new(),
                            model: model.clone(),
                            ttft_ms: 0,
                            latency_ms: t0.elapsed().as_millis() as u64,
                            executed_tools: Vec::new(),
                            error: Some(if st > 0 {
                                format!("{model} HTTP {st}: {e}")
                            } else {
                                format!("{model}: {e}")
                            }),
                        };
                    }
                }
            }
            Err((st, e)) => {
                return CoraReply {
                    speech: String::new(),
                    transcript: String::new(),
                    model: model.clone(),
                    ttft_ms: 0,
                    latency_ms: t0.elapsed().as_millis() as u64,
                    executed_tools: Vec::new(),
                    error: Some(if st > 0 {
                        format!("{model} HTTP {st}: {e}")
                    } else {
                        format!("{model}: {e}")
                    }),
                };
            }
        };

        let (mut raw_accum, tool_calls) = turn1;
        let mut executed_summary = Vec::new();

        // Turn 2: execute ship commands and stream spoken confirmation
        if !tool_calls.is_empty() {
            let mut assistant_tool_calls = Vec::with_capacity(tool_calls.len());
            let mut tool_messages = Vec::with_capacity(tool_calls.len());
            let mut all_results: Vec<ToolExecutionResult> = Vec::new();

            for (idx, tc) in tool_calls.iter().enumerate() {
                let call_id = if tc.id.trim().is_empty() {
                    format!("call_{idx}")
                } else {
                    tc.id.clone()
                };
                let args_val: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
                let (cmds, _) = parse_ship_commands_args(&args_val);
                let results = if tc.name == "execute_ship_commands" && !cmds.is_empty() {
                    on_tool_call(&cmds)
                } else if !cmds.is_empty() {
                    on_tool_call(&cmds)
                } else {
                    vec![ToolExecutionResult {
                        action_id: tc.name.clone(),
                        action_name: tc.name.clone(),
                        ok: false,
                        outcome: "error".into(),
                        message: "Keine gültigen Aktions-IDs im Tool-Aufruf übergeben.".into(),
                    }]
                };

                all_results.extend(results.clone());
                assistant_tool_calls.push(json!({
                    "id": call_id,
                    "type": "function",
                    "function": {
                        "name": tc.name,
                        "arguments": if tc.arguments.trim().is_empty() { "{}" } else { tc.arguments.as_str() }
                    }
                }));
                tool_messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call_id,
                    "content": serde_json::to_string(&results).unwrap_or_else(|_| "[]".into()),
                }));
            }

            executed_summary = summarize_tool_results(&all_results);
            self.debug.last_tool_calls = executed_summary.join(", ");

            messages.push(json!({
                "role": "assistant",
                "content": if raw_accum.trim().is_empty() { Value::Null } else { json!(raw_accum) },
                "tool_calls": assistant_tool_calls,
            }));
            messages.extend(tool_messages);

            let payload_t2 = build_payload(&messages, false);
            match self.send_openai_stream_once(
                cfg,
                &url,
                &payload_t2,
                t0,
                &mut ttft_ms,
                &mut on_delta,
            ) {
                Ok((t2_text, _)) => {
                    if !raw_accum.is_empty() && !t2_text.is_empty() {
                        raw_accum.push(' ');
                    }
                    raw_accum.push_str(&t2_text);
                }
                Err((st, e)) => {
                    tracing::warn!(
                        target: "brain",
                        "OpenAI Tool-Turn-2 fehlgeschlagen ({st}: {e}) – nutze lokale Bestätigung"
                    );
                    let fallback_text = format_local_tool_confirmation(&all_results);
                    if ttft_ms.is_none() {
                        ttft_ms = Some(t0.elapsed().as_millis() as u64);
                    }
                    raw_accum.push_str(&fallback_text);
                    on_delta(&fallback_text);
                }
            }
        }

        let latency_ms = t0.elapsed().as_millis() as u64;
        let ttft = ttft_ms.unwrap_or(latency_ms);
        if raw_accum.trim().is_empty() {
            return CoraReply {
                speech: String::new(),
                transcript: String::new(),
                model,
                ttft_ms: ttft,
                latency_ms,
                executed_tools: executed_summary,
                error: Some("Leerer SSE-Stream vom OpenAI-kompatiblen Endpoint".into()),
            };
        }

        self.debug.last_model = model.clone();
        self.debug.last_latency_ms = latency_ms;
        self.debug.last_raw_response = raw_accum.clone();

        CoraReply {
            speech: raw_accum.trim().to_string(),
            transcript: String::new(),
            model,
            ttft_ms: ttft,
            latency_ms,
            executed_tools: executed_summary,
            error: None,
        }
    }

    fn append_history(&mut self, user_msg: String, assistant_msg: String) {
        self.history.push(HistoryItem {
            role: "user",
            text: user_msg,
        });
        self.history.push(HistoryItem {
            role: "assistant",
            text: assistant_msg,
        });
        let max_items = self.max_history_turns * 2;
        if self.history.len() > max_items {
            let drain_count = self.history.len() - max_items;
            self.history.drain(0..drain_count);
        }
        self.debug.history_turns = self.history.len() / 2;
    }

    #[allow(clippy::too_many_arguments)]
    fn stream_gemini<F, T>(
        &mut self,
        cfg: &AppConfig,
        audio_mode: bool,
        current_parts: Vec<Value>,
        max_tokens: u32,
        allow_retry_pass: bool,
        tools: Option<&ToolSpec>,
        mut on_delta: F,
        on_tool_call: &mut T,
    ) -> CoraReply
    where
        F: FnMut(&str),
        T: FnMut(&[ShipCommandCall]) -> Vec<ToolExecutionResult>,
    {
        let api_key = cfg.gemini.api_key.trim();
        if api_key.is_empty() {
            return CoraReply {
                speech: String::new(),
                transcript: String::new(),
                model: "none".into(),
                ttft_ms: 0,
                latency_ms: 0,
                executed_tools: Vec::new(),
                error: Some("Kein GEMINI_API_KEY konfiguriert.".into()),
            };
        }

        let system_prompt = Self::build_system_prompt(cfg, audio_mode, tools);
        let mut contents: Vec<Value> = self
            .history
            .iter()
            .map(|item| {
                let role = if item.role == "assistant" {
                    "model"
                } else {
                    "user"
                };
                json!({
                    "role": role,
                    "parts": [{ "text": item.text }]
                })
            })
            .collect();
        contents.push(json!({
            "role": "user",
            "parts": current_parts
        }));

        let make_payload = |mode: ThinkingMode, turn_contents: &[Value], with_tools: bool| -> Value {
            let mut gen_cfg = json!({
                "temperature": 0.75,
                "maxOutputTokens": max_tokens,
            });
            match mode {
                ThinkingMode::MinimalLevel => {
                    gen_cfg["thinkingConfig"] = json!({ "thinkingLevel": "minimal" });
                }
                ThinkingMode::ZeroBudget => {
                    gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": 0 });
                }
                ThinkingMode::None => {}
            }
            let mut body = json!({
                "system_instruction": { "parts": [{ "text": system_prompt }] },
                "contents": turn_contents,
                "generationConfig": gen_cfg,
            });
            if with_tools && let Some(spec) = tools {
                body["tools"] = if audio_mode {
                    spec.gemini_tools_audio.clone()
                } else {
                    spec.gemini_tools_text.clone()
                };
            }
            body
        };

        let mut errors = Vec::new();
        let mut transient_models = Vec::new();
        let max_passes = if allow_retry_pass { 2 } else { 1 };

        for pass in 0..max_passes {
            let models_to_try: Vec<String> = if pass == 0 {
                cfg.gemini.models.clone()
            } else {
                if transient_models.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1200));
                transient_models.clone()
            };

            for model in models_to_try {
                let url = format!(
                    "https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent?alt=sse"
                );
                let modes =
                    ThinkingMode::fallback_sequence(self.model_thinking_cache.get(&model).copied());

                for mode in modes {
                    let t0 = Instant::now();
                    let res = self
                        .client
                        .post(&url)
                        .header("x-goog-api-key", api_key)
                        .json(&make_payload(mode, &contents, tools.is_some()))
                        .send();

                    match res {
                        Ok(resp) => {
                            let status = resp.status().as_u16();
                            if status == 400 && mode != ThinkingMode::None {
                                continue;
                            }
                            if status != 200 {
                                let body = resp.text().unwrap_or_default();
                                let detail = serde_json::from_str::<Value>(&body)
                                    .ok()
                                    .and_then(|v| {
                                        v["error"]["message"].as_str().map(str::to_string)
                                    })
                                    .unwrap_or_else(|| body.replace('\n', " "));
                                let short: String = detail
                                    .lines()
                                    .next()
                                    .unwrap_or("")
                                    .chars()
                                    .take(140)
                                    .collect();
                                errors.push(format!("{model} HTTP {status}: {short}"));
                                if pass == 0 && matches!(status, 500 | 502 | 503 | 504) {
                                    transient_models.push(model.clone());
                                }
                                break;
                            }

                            self.model_thinking_cache.insert(model.clone(), mode);

                            let mut reader = BufReader::new(resp);
                            let mut line = String::new();
                            let mut raw_accum = String::new();
                            let mut ttft_ms: Option<u64> = None;
                            let mut model_parts: Vec<Value> = Vec::new();
                            let mut fn_calls: Vec<(String, Value)> = Vec::new();

                            while let Ok(n) = reader.read_line(&mut line) {
                                if n == 0 {
                                    break;
                                }
                                let trimmed = line.trim();
                                if let Some(json_str) = trimmed.strip_prefix("data:") {
                                    let payload = json_str.trim();
                                    if !payload.is_empty()
                                        && payload != "[DONE]"
                                        && let Ok(val) = serde_json::from_str::<Value>(payload)
                                        && let Some(parts) =
                                            val["candidates"][0]["content"]["parts"].as_array()
                                    {
                                        for p in parts {
                                            if p["functionCall"].is_object() {
                                                let name = p["functionCall"]["name"]
                                                    .as_str()
                                                    .unwrap_or("")
                                                    .to_string();
                                                let args = p["functionCall"]["args"].clone();
                                                if !name.is_empty() {
                                                    fn_calls.push((name, args));
                                                    model_parts.push(p.clone());
                                                }
                                                continue;
                                            }
                                            if p["thought"].as_bool().unwrap_or(false) {
                                                if p.get("thoughtSignature").is_some() {
                                                    model_parts.push(p.clone());
                                                }
                                                continue;
                                            }
                                            if let Some(txt) = p["text"].as_str()
                                                && !txt.is_empty()
                                            {
                                                if ttft_ms.is_none() {
                                                    ttft_ms = Some(t0.elapsed().as_millis() as u64);
                                                }
                                                raw_accum.push_str(txt);
                                                on_delta(txt);
                                            }
                                        }
                                    }
                                }
                                line.clear();
                            }

                            let mut extracted_transcript = String::new();
                            let mut executed_summary = Vec::new();

                            // Turn 2 for Gemini Function Calling
                            if !fn_calls.is_empty() {
                                let mut all_results: Vec<ToolExecutionResult> = Vec::new();
                                let mut fn_resp_parts: Vec<Value> = Vec::with_capacity(fn_calls.len());

                                for (fn_name, args) in &fn_calls {
                                    let (cmds, maybe_tr) = parse_ship_commands_args(args);
                                    if let Some(tr) = maybe_tr
                                        && extracted_transcript.is_empty()
                                    {
                                        extracted_transcript = tr;
                                    }
                                    let results = if !cmds.is_empty() {
                                        on_tool_call(&cmds)
                                    } else {
                                        vec![ToolExecutionResult {
                                            action_id: fn_name.clone(),
                                            action_name: fn_name.clone(),
                                            ok: false,
                                            outcome: "error".into(),
                                            message: "Keine gültigen Aktions-IDs übergeben.".into(),
                                        }]
                                    };
                                    all_results.extend(results.clone());
                                    fn_resp_parts.push(json!({
                                        "functionResponse": {
                                            "name": fn_name,
                                            "response": { "results": results }
                                        }
                                    }));
                                }

                                executed_summary = summarize_tool_results(&all_results);
                                self.debug.last_tool_calls = executed_summary.join(", ");

                                let mut turn2_contents = contents.clone();
                                turn2_contents.push(json!({
                                    "role": "model",
                                    "parts": model_parts,
                                }));
                                turn2_contents.push(json!({
                                    "role": "user",
                                    "parts": fn_resp_parts,
                                }));

                                let res2 = self
                                    .client
                                    .post(&url)
                                    .header("x-goog-api-key", api_key)
                                    .json(&make_payload(mode, &turn2_contents, false))
                                    .send();

                                let mut got_turn2_text = false;
                                if let Ok(resp2) = res2
                                    && resp2.status().as_u16() == 200
                                {
                                    let mut reader2 = BufReader::new(resp2);
                                    let mut line2 = String::new();
                                    while let Ok(n) = reader2.read_line(&mut line2) {
                                        if n == 0 {
                                            break;
                                        }
                                        let trimmed = line2.trim();
                                        if let Some(json_str) = trimmed.strip_prefix("data:") {
                                            let payload = json_str.trim();
                                            if !payload.is_empty()
                                                && payload != "[DONE]"
                                                && let Ok(val) = serde_json::from_str::<Value>(payload)
                                                && let Some(parts) =
                                                    val["candidates"][0]["content"]["parts"]
                                                        .as_array()
                                            {
                                                for p in parts {
                                                    if p["thought"].as_bool().unwrap_or(false) {
                                                        continue;
                                                    }
                                                    if let Some(txt) = p["text"].as_str()
                                                        && !txt.is_empty()
                                                    {
                                                        if ttft_ms.is_none() {
                                                            ttft_ms =
                                                                Some(t0.elapsed().as_millis() as u64);
                                                        }
                                                        got_turn2_text = true;
                                                        raw_accum.push_str(txt);
                                                        on_delta(txt);
                                                    }
                                                }
                                            }
                                        }
                                        line2.clear();
                                    }
                                }

                                if !got_turn2_text {
                                    let fallback_text = format_local_tool_confirmation(&all_results);
                                    if ttft_ms.is_none() {
                                        ttft_ms = Some(t0.elapsed().as_millis() as u64);
                                    }
                                    raw_accum.push_str(&fallback_text);
                                    on_delta(&fallback_text);
                                }
                            }

                            let latency_ms = t0.elapsed().as_millis() as u64;
                            let ttft = ttft_ms.unwrap_or(latency_ms);
                            if raw_accum.trim().is_empty() {
                                errors.push(format!("{model}: Leerer SSE-Stream von Gemini"));
                                break;
                            }

                            self.debug.last_model = model.clone();
                            self.debug.last_latency_ms = latency_ms;
                            self.debug.last_raw_response = raw_accum.clone();

                            return CoraReply {
                                speech: raw_accum.trim().to_string(),
                                transcript: extracted_transcript,
                                model,
                                ttft_ms: ttft,
                                latency_ms,
                                executed_tools: executed_summary,
                                error: None,
                            };
                        }
                        Err(e) => {
                            errors.push(format!("{model}: {e}"));
                            if pass == 0 && e.is_timeout() {
                                transient_models.push(model.clone());
                            }
                            break;
                        }
                    }
                }
            }
        }

        let summary = if errors.is_empty() {
            "Unbekannter Gemini-Fehler".to_string()
        } else {
            errors
                .into_iter()
                .rev()
                .take(4)
                .rev()
                .collect::<Vec<_>>()
                .join(" | ")
        };
        CoraReply {
            speech: String::new(),
            transcript: String::new(),
            model: "none".into(),
            ttft_ms: 0,
            latency_ms: 0,
            executed_tools: Vec::new(),
            error: Some(summary),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_splitter_streams_cleanly_and_protects_versions_and_abbrevs() {
        let mut s = SentenceSplitter::new();
        assert!(s.push("In Star Citizen 4.10.0 ").is_empty());
        assert!(s.push("gibt es z.B. oft Desyncs").is_empty());
        let out = s.push(". Aber deine Vulture hält durch! ");
        assert_eq!(
            out,
            vec![
                "In Star Citizen 4.10.0 gibt es z.B. oft Desyncs.",
                "Aber deine Vulture hält durch!"
            ]
        );
        assert!(s.push("Bleib wachsam").is_empty());
        assert_eq!(s.flush().as_deref(), Some("Bleib wachsam"));
    }

    #[test]
    fn audio_stream_parser_separates_transcript_and_streams_speech_sentences() {
        let mut p = AudioStreamParser::new();
        assert!(p.push("TRANSCRIPT: Wo bin ich gerade?\n").is_empty());
        let s1 = p.push("SPEECH: Du bist bei Orison. ");
        assert_eq!(s1, vec!["Du bist bei Orison."]);
        let s2 = p.push("Deine Vulture wartet im Hangar.");
        assert!(s2.is_empty());
        let (tr, sp, tail) = p.finish();
        assert_eq!(tr, "Wo bin ich gerade?");
        assert_eq!(sp, "Du bist bei Orison. Deine Vulture wartet im Hangar.");
        assert_eq!(tail.as_deref(), Some("Deine Vulture wartet im Hangar."));
    }

    #[test]
    fn openai_sse_delta_and_whisper_multipart_and_provider_routing() {
        let chunk = r#"{"choices":[{"delta":{"content":"Alles klar!"}}]}"#;
        let parsed = parse_openai_sse_chunk(chunk).unwrap();
        assert_eq!(parsed.content.as_deref(), Some("Alles klar!"));

        let (ct, body) = build_whisper_multipart(b"RIFFtest", "whisper-large-v3-turbo", "de");
        assert!(ct.starts_with("multipart/form-data; boundary="));
        let body_str = String::from_utf8_lossy(&body);
        assert!(body_str.contains("whisper-large-v3-turbo"));
        assert!(body_str.contains("filename=\"ptt.wav\""));
        assert!(body_str.contains("RIFFtest"));

        let mut cfg = AppConfig::default();
        cfg.gemini.api_key = "g-key".into();
        assert_eq!(provider_order(&cfg), vec![ProviderKind::Gemini]);

        cfg.openai.api_key = "gsk-key".into();
        assert_eq!(
            provider_order(&cfg),
            vec![ProviderKind::OpenAi, ProviderKind::Gemini]
        );

        cfg.llm.provider = "gemini".into();
        assert_eq!(
            provider_order(&cfg),
            vec![ProviderKind::Gemini, ProviderKind::OpenAi]
        );
    }

    #[test]
    fn openai_sse_tool_call_streaming_and_arg_parsing() {
        let mut map = BTreeMap::new();
        let c1 = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_abc","type":"function","function":{"name":"execute_ship_commands","arguments":"{\"commands\":[{\"action_id\":"}}]}}]}"#;
        let c2 = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"landing_gear\"},{\"action_id\":\"power_shields\",\"repeat\":3}]}"}}]}}]}"#;

        accumulate_openai_tool_deltas(&mut map, parse_openai_sse_chunk(c1).unwrap().tool_deltas);
        accumulate_openai_tool_deltas(&mut map, parse_openai_sse_chunk(c2).unwrap().tool_deltas);

        let tc = map.get(&0).unwrap();
        assert_eq!(tc.id, "call_abc");
        assert_eq!(tc.name, "execute_ship_commands");
        let val: Value = serde_json::from_str(&tc.arguments).unwrap();
        let (cmds, _) = parse_ship_commands_args(&val);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].action_id, "landing_gear");
        assert_eq!(cmds[0].repeat, None);
        assert_eq!(cmds[1].action_id, "power_shields");
        assert_eq!(cmds[1].repeat, Some(3));
    }

    #[test]
    fn gemini_tool_args_with_pilot_transcript_and_local_confirmation() {
        let args = json!({
            "pilot_transcript": "Fahrwerk raus und Schilde nach vorne",
            "commands": [
                { "action_id": "landing_gear" },
                { "action_id": "shields_front", "repeat": 2 }
            ]
        });
        let (cmds, tr) = parse_ship_commands_args(&args);
        assert_eq!(tr.as_deref(), Some("Fahrwerk raus und Schilde nach vorne"));
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[1].repeat, Some(2));

        let msg = format_local_tool_confirmation(&[
            ToolExecutionResult {
                action_id: "landing_gear".into(),
                action_name: "Fahrwerk umschalten".into(),
                ok: true,
                outcome: "executed".into(),
                message: "Ausgeführt".into(),
            },
            ToolExecutionResult {
                action_id: "self_destruct".into(),
                action_name: "GESPERRT".into(),
                ok: false,
                outcome: "blocked".into(),
                message: "Blockiert: Selbstzerstörung".into(),
            },
        ]);
        assert!(msg.contains("Fahrwerk umschalten"));
        assert!(msg.contains("Blockiert"));
    }

    #[test]
    fn custom_system_prompt_supports_placeholders_and_preserves_technical_blocks() {
        let mut cfg = AppConfig::default();
        cfg.pilot.name = "Andy".into();
        cfg.copilot.name = "Cora".into();
        cfg.copilot.sarcasm_level = 8;
        cfg.copilot.system_prompt =
            "Du bist {bot} für {pilot} (Sarkasmus {sarcasm}/10). Bleib knallhart direkt.".into();

        let prompt = CoraBrain::build_system_prompt(&cfg, true, None);
        assert!(prompt.contains("Du bist Cora für Andy (Sarkasmus 8/10). Bleib knallhart direkt."));
        assert!(prompt.contains("TRANSCRIPT:"));
        assert!(prompt.contains("SPEECH:"));
        assert!(!prompt.contains("billigen Sci-Fi-Klischees"));
    }
}
