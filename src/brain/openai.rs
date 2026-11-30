//! OpenAI-compatible SSE streaming (`/chat/completions`) and multipart Whisper STT (`/audio/transcriptions`).

use super::{
    CoraBrain, CoraReply, ToolCallOutcome, ToolCallRequest, ToolSpec,
    format_outcomes_fallback, summarize_outcomes,
};
use crate::config::AppConfig;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::time::Instant;

/// Builds a pure-Rust RFC 7578 `multipart/form-data` payload for OpenAI/Groq `/audio/transcriptions`.
pub(super) fn build_whisper_multipart(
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
pub(super) struct OpenAiToolCallAccum {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) arguments: String,
}

#[derive(Debug, Default)]
pub(super) struct OpenAiSseChunk {
    pub(super) content: Option<String>,
    pub(super) tool_deltas: Vec<(usize, Option<String>, Option<String>, Option<String>)>,
}

pub(super) fn parse_openai_sse_chunk(payload: &str) -> Option<OpenAiSseChunk> {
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

pub(super) fn accumulate_openai_tool_deltas(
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

impl CoraBrain {
    pub(super) fn transcribe_openai_whisper(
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

    pub(super) fn stream_openai_chat<F, T>(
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
        T: FnMut(&ToolCallRequest) -> ToolCallOutcome,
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

        // Turn 2: execute requested tools (Ship Controls and/or UEX) and stream spoken reply
        if !tool_calls.is_empty() {
            let mut assistant_tool_calls = Vec::with_capacity(tool_calls.len());
            let mut tool_messages = Vec::with_capacity(tool_calls.len());
            let mut outcomes: Vec<ToolCallOutcome> = Vec::with_capacity(tool_calls.len());

            for (idx, tc) in tool_calls.iter().enumerate() {
                let call_id = if tc.id.trim().is_empty() {
                    format!("call_{idx}")
                } else {
                    tc.id.clone()
                };
                let args_val: Value =
                    serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
                let req = ToolCallRequest {
                    name: tc.name.clone(),
                    args: args_val,
                };
                let outcome = on_tool_call(&req);
                let content_json = serde_json::to_string(&outcome.response_payload)
                    .unwrap_or_else(|_| "{}".into());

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
                    "content": content_json,
                }));
                outcomes.push(outcome);
            }

            executed_summary = summarize_outcomes(&outcomes);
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
                    let fallback_text = format_outcomes_fallback(&outcomes);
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
}
