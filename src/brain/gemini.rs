//! Google Gemini REST SSE streaming (`:streamGenerateContent?alt=sse`) with thinking-mode cache and multi-model fallback.

use super::{
    CoreBrain, CoreReply, ToolCallOutcome, ToolCallRequest, ToolSpec,
    extract_pilot_transcript, format_outcomes_fallback, summarize_outcomes,
};
use crate::config::AppConfig;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

/// Thinking configuration modes tried in fastest-first order and cached per Gemini model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ThinkingMode {
    MinimalLevel,
    ZeroBudget,
    None,
}

impl ThinkingMode {
    pub(super) fn fallback_sequence(cached: Option<ThinkingMode>) -> Vec<ThinkingMode> {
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

impl CoreBrain {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stream_gemini<F, T>(
        &mut self,
        cfg: &AppConfig,
        audio_mode: bool,
        current_parts: Vec<Value>,
        max_tokens: u32,
        allow_retry_pass: bool,
        tools: Option<&ToolSpec>,
        mut on_delta: F,
        on_tool_call: &mut T,
    ) -> CoreReply
    where
        F: FnMut(&str),
        T: FnMut(&ToolCallRequest) -> ToolCallOutcome,
    {
        let api_key = cfg.gemini.api_key.trim();
        if api_key.is_empty() {
            return CoreReply {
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

                            // Turn 2 for Gemini Function Calling (Ship Controls and/or UEX)
                            if !fn_calls.is_empty() {
                                let mut outcomes: Vec<ToolCallOutcome> =
                                    Vec::with_capacity(fn_calls.len());
                                let mut fn_resp_parts: Vec<Value> =
                                    Vec::with_capacity(fn_calls.len());

                                for (fn_name, args) in &fn_calls {
                                    if let Some(tr) = extract_pilot_transcript(args)
                                        && extracted_transcript.is_empty()
                                    {
                                        extracted_transcript = tr;
                                    }
                                    let req = ToolCallRequest {
                                        name: fn_name.clone(),
                                        args: args.clone(),
                                    };
                                    let outcome = on_tool_call(&req);
                                    // Gemini requires `functionResponse.response` to be a JSON object.
                                    let resp_obj = if outcome.response_payload.is_object() {
                                        outcome.response_payload.clone()
                                    } else {
                                        json!({ "results": outcome.response_payload })
                                    };
                                    fn_resp_parts.push(json!({
                                        "functionResponse": {
                                            "name": fn_name,
                                            "response": resp_obj
                                        }
                                    }));
                                    outcomes.push(outcome);
                                }

                                executed_summary = summarize_outcomes(&outcomes);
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
                                    let fallback_text = format_outcomes_fallback(&outcomes);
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

                            return CoreReply {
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
        CoreReply {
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
