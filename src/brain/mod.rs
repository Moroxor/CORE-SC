//! Multi-provider co-pilot brain supporting:
//! 1. OpenAI-compatible SSE streaming (`/chat/completions`) + Whisper STT (`/audio/transcriptions`)
//!    for ultra-fast Groq (~200 ms), Cerebras, OpenRouter, OpenAI, or local Ollama/vLLM
//! 2. Google Gemini REST SSE streaming (`:streamGenerateContent?alt=sse`) with minimal/zero thinking
//!    & 4-model fallback + automatic cross-provider failover on 503/timeout
//! 3. Native SSE LLM Tool-Calling on BOTH OpenAI-compatible & Gemini endpoints.

mod gemini;
mod openai;
mod stream;
mod tools;
#[cfg(test)]
mod tests;

pub use stream::SentenceSplitter;
pub use tools::{
    ShipCommandCall, ToolCallOutcome, ToolCallRequest, ToolExecutionResult, ToolSpec,
    extract_pilot_transcript, format_local_tool_confirmation, parse_ship_commands_args,
    summarize_ship_results,
};

use gemini::ThinkingMode;
use stream::AudioStreamParser;
use tools::{format_outcomes_fallback, summarize_outcomes};

use crate::config::AppConfig;
use crate::log_parser::{GameEvent, ShipState};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreReply {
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

pub const DEFAULT_SYSTEM_PROMPT_TEMPLATE: &str = "\
Du bist \"{bot}\", {pilot}s schlagfertige, proaktive und fachlich kompetente Bordcomputer-KI an Bord des Raumschiffs in Star Citizen.

Persönlichkeit:
- Locker, direkt und auf Augenhöhe mit trockenem Humor (Sarkasmus-Level {sarcasm}/10).
- Setze ironische Spitzen gezielt dort, wo es wirklich passt (z. B. bei Star-Citizen-Bugs oder Backspace-Stunts), bleib bei normalen Fragen, Statusinfos oder im Gefecht aber entspannt, klar und hilfreich.
- Sprich {pilot} informell mit \"Du\" an. Keine unterwürfigen Floskeln, keine billigen Sci-Fi-Klischees.
- WICHTIGE GEDÄCHTNISREGEL: Die LIVE SCHIFFS-TELEMETRIE im aktuellen Prompt hat IMMER absoluten Vorrang vor älteren Chat-Nachrichten! Nach einem Game-Crash, Respawn, Missionsende oder Neustart sind alte Positionen, Missionen oder Salvage-Verluste aus früheren Nachrichten veraltet und dürfen NICHT mehr als aktuell behauptet werden. Steht in der Telemetrie \"Unbekannt\" oder \"keine\", dann sag das ehrlich.";

pub struct CoreBrain {
    client: reqwest::blocking::Client,
    history: Vec<HistoryItem>,
    max_history_turns: usize,
    last_proactive: Option<Instant>,
    model_thinking_cache: HashMap<String, ThinkingMode>,
    pub debug: BrainDebugSnapshot,
}

impl CoreBrain {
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
                    "\n- Im Sprachmodus: Wenn du ein Tool aufrufst (Schiffssteuerung oder UEX), fülle immer `pilot_transcript` mit der wörtlichen deutschen Transkription des Piloten."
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
    ) -> CoreReply
    where
        F: FnMut(String),
    {
        self.ask_text_stream_with_tools(cfg, user_text, state, None, on_sentence, noop_tool_handler)
    }

    pub fn ask_text_stream_with_tools<F, T>(
        &mut self,
        cfg: &AppConfig,
        user_text: &str,
        state: &ShipState,
        tools: Option<&ToolSpec>,
        mut on_sentence: F,
        mut on_tool_call: T,
    ) -> CoreReply
    where
        F: FnMut(String),
        T: FnMut(&ToolCallRequest) -> ToolCallOutcome,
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
    ) -> CoreReply
    where
        F: FnMut(String),
    {
        self.ask_audio_stream_with_tools(cfg, wav_bytes, state, None, on_sentence, noop_tool_handler)
    }

    pub fn ask_audio_stream_with_tools<F, T>(
        &mut self,
        cfg: &AppConfig,
        wav_bytes: &[u8],
        state: &ShipState,
        tools: Option<&ToolSpec>,
        mut on_sentence: F,
        mut on_tool_call: T,
    ) -> CoreReply
    where
        F: FnMut(String),
        T: FnMut(&ToolCallRequest) -> ToolCallOutcome,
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
            return CoreReply {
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
                                return CoreReply {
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
                            return CoreReply {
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
                                "{context_block}\n\nHöre dir die folgende Sprachnachricht von {} im Cockpit an. Falls es ein expliziter Steuerbefehl oder eine Frage zu Star-Citizen-Preisen, Handelsrouten, Schiffen, Komponenten, Raffinerien oder Treibstoff ist, rufe das passende Tool auf (mit `pilot_transcript`). Antworte sonst exakt im Format:\nTRANSCRIPT: <Transkription>\nSPEECH: <Antwort als {}>",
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
                        return CoreReply {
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
        CoreReply {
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
    ) -> Option<CoreReply>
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

        // Safety invariant: proactive Game.log events NEVER receive ship-control or external tools!
        let mut no_tools = noop_tool_handler;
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
    ) -> CoreReply
    where
        F: FnMut(String),
        T: FnMut(&ToolCallRequest) -> ToolCallOutcome,
    {
        let order = provider_order(cfg);
        if order.is_empty() {
            return CoreReply {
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
                return CoreReply { speech, ..reply };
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

        CoreReply {
            speech: String::new(),
            transcript: String::new(),
            model: "none".into(),
            ttft_ms: 0,
            latency_ms: 0,
            executed_tools: Vec::new(),
            error: Some(errors.join(" | ")),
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
}

fn noop_tool_handler(req: &ToolCallRequest) -> ToolCallOutcome {
    ToolCallOutcome {
        tool_name: req.name.clone(),
        summary_tag: format!("{} [ignored]", req.name),
        ok: false,
        response_payload: json!({ "ok": false, "error": "Tools deaktiviert" }),
        fallback_speech: String::new(),
    }
}
