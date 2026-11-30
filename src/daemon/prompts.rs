//! Co-pilot text, voice (Push-to-Talk), and proactive event prompt pipelines.

use super::ctx::DaemonCtx;
use crate::audio::MicRecorder;
use crate::ipc::DaemonEvent;
use crate::log_parser::GameEvent;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

pub(super) fn clear_brain_history(ctx: &Arc<DaemonCtx>) {
    if let Ok(mut brain) = ctx.brain.try_lock() {
        brain.clear_history();
        *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = brain.debug.clone();
        drop(brain);
        ctx.broadcast_debug_metrics();
    } else {
        let ctx_bg = ctx.clone();
        thread::spawn(move || {
            let mut brain = ctx_bg.brain.lock().unwrap_or_else(|e| e.into_inner());
            brain.clear_history();
            *ctx_bg.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = brain.debug.clone();
            drop(brain);
            ctx_bg.broadcast_debug_metrics();
        });
    }
}

pub(super) fn note_brain_session_reset(ctx: &Arc<DaemonCtx>, reason: &str) {
    let reason_owned = reason.to_string();
    if let Ok(mut brain) = ctx.brain.try_lock() {
        brain.note_session_reset(&reason_owned);
        *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = brain.debug.clone();
    } else {
        let ctx_bg = ctx.clone();
        thread::spawn(move || {
            let mut brain = ctx_bg.brain.lock().unwrap_or_else(|e| e.into_inner());
            brain.note_session_reset(&reason_owned);
            *ctx_bg.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = brain.debug.clone();
            drop(brain);
            ctx_bg.broadcast_debug_metrics();
        });
    }
}

pub(super) fn handle_text_prompt(ctx: Arc<DaemonCtx>, text: String) {
    let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let state = ctx
        .parser
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .state
        .clone();

    let tts_enabled = cfg.tts.enabled;
    let tool_spec = ctx.build_tool_spec(&cfg);
    let mut first_sentence_ms: Option<u64> = None;
    let t_req = std::time::Instant::now();

    let (reply, dbg) = {
        let mut brain = ctx.brain.lock().unwrap_or_else(|e| e.into_inner());
        let reply = brain.ask_text_stream_with_tools(
            &cfg,
            &text,
            &state,
            tool_spec.as_ref(),
            |sentence| {
                if first_sentence_ms.is_none() {
                    first_sentence_ms = Some(t_req.elapsed().as_millis() as u64);
                }
                if tts_enabled {
                    ctx.enqueue_speak(sentence);
                }
            },
            |req| ctx.execute_llm_tool(&cfg, &state, req, "llm"),
        );
        (reply, brain.debug.clone())
    };
    *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = dbg;

    if let Some(err) = reply.error {
        tracing::error!(target: "brain", "KI Text-Fehler: {err}");
        if !ctx.try_local_control_fallback(&cfg, &state, &text) {
            ctx.push_chat("error", &cfg.copilot.name, err, String::new());
        }
    } else {
        ctx.note_dangerous_attempt_if_unlogged(&cfg, &text, "llm", &reply.executed_tools);
        if !reply.speech.trim().is_empty() {
            let first_s = first_sentence_ms.unwrap_or(reply.latency_ms);
            tracing::info!(
                target: "brain",
                "LLM Stream ({}, TTFT {} ms, 1. Satz {} ms, Total {} ms, Tools: {:?}): {}",
                reply.model,
                reply.ttft_ms,
                first_s,
                reply.latency_ms,
                reply.executed_tools,
                reply.speech
            );
            let tool_suffix = if reply.executed_tools.is_empty() {
                String::new()
            } else {
                format!(" · Tools: {}", reply.executed_tools.len())
            };
            ctx.push_chat(
                "copilot",
                &cfg.copilot.name,
                reply.speech.clone(),
                format!(
                    "{} · TTFT {} ms · Total {} ms{tool_suffix}",
                    reply.model, reply.ttft_ms, reply.latency_ms
                ),
            );
        }
    }
    ctx.broadcast_debug_metrics();
}

fn handle_audio_prompt(ctx: Arc<DaemonCtx>, wav_bytes: Vec<u8>) {
    let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let state = ctx
        .parser
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .state
        .clone();

    let tts_enabled = cfg.tts.enabled;
    let tool_spec = ctx.build_tool_spec(&cfg);
    let mut first_sentence_ms: Option<u64> = None;
    let t_req = std::time::Instant::now();

    let (reply, dbg) = {
        let mut brain = ctx.brain.lock().unwrap_or_else(|e| e.into_inner());
        let reply = brain.ask_audio_stream_with_tools(
            &cfg,
            &wav_bytes,
            &state,
            tool_spec.as_ref(),
            |sentence| {
                if first_sentence_ms.is_none() {
                    first_sentence_ms = Some(t_req.elapsed().as_millis() as u64);
                }
                if tts_enabled {
                    ctx.enqueue_speak(sentence);
                }
            },
            |req| ctx.execute_llm_tool(&cfg, &state, req, "llm"),
        );
        (reply, brain.debug.clone())
    };
    *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = dbg;

    let pilot_label = if cfg.pilot.name.trim().is_empty() {
        "Pilot"
    } else {
        cfg.pilot.name.trim()
    };

    if let Some(err) = reply.error {
        tracing::error!(target: "brain", "KI Audio-Fehler: {err}");
        let tr = reply.transcript.trim().to_string();
        if !tr.is_empty() {
            ctx.push_chat("pilot", pilot_label, tr.clone(), "PTT".to_string());
            if ctx.try_local_control_fallback(&cfg, &state, &tr) {
                ctx.broadcast_debug_metrics();
                return;
            }
        }
        ctx.push_chat("error", &cfg.copilot.name, err, String::new());
    } else {
        let transcript = if reply.transcript.trim().is_empty() {
            "[Sprachnachricht]".to_string()
        } else {
            reply.transcript.trim().to_string()
        };
        ctx.push_chat("pilot", pilot_label, transcript.clone(), "PTT".to_string());
        ctx.note_dangerous_attempt_if_unlogged(&cfg, &transcript, "llm", &reply.executed_tools);

        if !reply.speech.trim().is_empty() {
            let first_s = first_sentence_ms.unwrap_or(reply.latency_ms);
            tracing::info!(
                target: "brain",
                "LLM PTT-Stream ({}, TTFT {} ms, 1. Satz {} ms, Total {} ms, Tools: {:?}): {}",
                reply.model,
                reply.ttft_ms,
                first_s,
                reply.latency_ms,
                reply.executed_tools,
                reply.speech
            );
            let tool_suffix = if reply.executed_tools.is_empty() {
                String::new()
            } else {
                format!(" · Tools: {}", reply.executed_tools.len())
            };
            ctx.push_chat(
                "copilot",
                &cfg.copilot.name,
                reply.speech.clone(),
                format!(
                    "{} · TTFT {} ms · Total {} ms{tool_suffix}",
                    reply.model, reply.ttft_ms, reply.latency_ms
                ),
            );
        }
    }
    ctx.broadcast_debug_metrics();
}

pub(super) fn handle_proactive_event(
    ctx: Arc<DaemonCtx>,
    ev: GameEvent,
    state: crate::log_parser::ShipState,
) {
    let cfg = ctx.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !cfg.copilot.proactive_enabled
        || (ev.kind == "salvage_stolen" && !cfg.copilot.salvage_alerts_enabled)
    {
        return;
    }
    let tts_enabled = cfg.tts.enabled;
    let (maybe_reply, dbg) = {
        let mut brain = ctx.brain.lock().unwrap_or_else(|e| e.into_inner());
        let res = brain.react_to_event_stream(&cfg, &ev, &state, |sentence| {
            if tts_enabled {
                ctx.enqueue_speak(sentence);
            }
        });
        (res, brain.debug.clone())
    };
    *ctx.brain_debug.lock().unwrap_or_else(|e| e.into_inner()) = dbg;

    if let Some(reply) = maybe_reply {
        if let Some(err) = reply.error {
            tracing::warn!(target: "brain", "Proaktive Gemini-Reaktion fehlgeschlagen: {err}");
            ctx.push_chat("error", &cfg.copilot.name, err, "Proaktiv".to_string());
        } else if !reply.speech.trim().is_empty() {
            tracing::info!(
                target: "brain",
                "Proaktiver Kommentar ({}, TTFT {} ms, Total {} ms): {}",
                reply.model,
                reply.ttft_ms,
                reply.latency_ms,
                reply.speech
            );
            ctx.push_chat(
                "copilot",
                &cfg.copilot.name,
                reply.speech.clone(),
                format!(
                    "Proaktiv · {} · TTFT {} ms · Total {} ms",
                    reply.model, reply.ttft_ms, reply.latency_ms
                ),
            );
        }
    }
    ctx.broadcast_debug_metrics();
}

pub(super) fn start_ptt(ctx: &Arc<DaemonCtx>) -> (bool, String) {
    if ctx.mic_recording.load(Ordering::SeqCst) {
        return (true, "Push-to-Talk läuft bereits.".into());
    }

    ctx.stop_tts_playback();

    let radio_beep = ctx
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tts
        .radio_beep;
    if radio_beep && let Some(out) = ctx.ensure_audio_out() {
        // Give the persistent audio callback one tick (~15 ms) to process `clear()` before queueing the chirp.
        thread::sleep(Duration::from_millis(15));
        out.play_beep(true);
    }

    let hub_cb = ctx.hub.clone();
    match MicRecorder::start(move |rms| {
        hub_cb.broadcast(DaemonEvent::MicLevel {
            recording: true,
            rms,
        });
    }) {
        Ok(rec) => {
            *ctx.mic.lock().unwrap_or_else(|e| e.into_inner()) = Some(rec);
            ctx.mic_recording.store(true, Ordering::SeqCst);
            ctx.hub.broadcast(DaemonEvent::MicLevel {
                recording: true,
                rms: 0.0,
            });
            tracing::info!(target: "audio", "Push-to-Talk gestartet");
            (true, "Push-to-Talk gestartet.".into())
        }
        Err(e) => {
            tracing::error!(target: "audio", "Push-to-Talk Start fehlgeschlagen: {e:#}");
            ctx.mic_recording.store(false, Ordering::SeqCst);
            ctx.hub.broadcast(DaemonEvent::MicLevel {
                recording: false,
                rms: 0.0,
            });
            ctx.push_chat(
                "error",
                "Mikrofon",
                format!("Mikrofon-Fehler: {e}"),
                String::new(),
            );
            (false, format!("Mikrofon-Fehler: {e}"))
        }
    }
}

pub(super) fn stop_ptt(ctx: &Arc<DaemonCtx>) -> (bool, String) {
    let rec = ctx.mic.lock().unwrap_or_else(|e| e.into_inner()).take();
    ctx.mic_recording.store(false, Ordering::SeqCst);
    ctx.hub.broadcast(DaemonEvent::MicLevel {
        recording: false,
        rms: 0.0,
    });

    let Some(recorder) = rec else {
        return (true, "Keine aktive Push-to-Talk-Aufnahme.".into());
    };

    let radio_beep = ctx
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tts
        .radio_beep;
    if radio_beep && let Some(out) = ctx.ensure_audio_out() {
        out.play_beep(false);
    }

    match recorder.stop() {
        Ok(wav) if !wav.is_empty() => {
            tracing::info!(
                target: "audio",
                "Push-to-Talk gestoppt ({} Bytes WAV) – sende an Gemini",
                wav.len()
            );
            let ctx_bg = ctx.clone();
            thread::spawn(move || handle_audio_prompt(ctx_bg, wav));
            (true, "Push-to-Talk gestoppt, Anfrage läuft.".into())
        }
        Ok(_) => {
            tracing::debug!(target: "audio", "Push-to-Talk Aufnahme zu kurz (<0.1s), verworfen");
            (true, "Aufnahme zu kurz, verworfen.".into())
        }
        Err(e) => {
            tracing::error!(target: "audio", "Push-to-Talk Stopp fehlgeschlagen: {e:#}");
            (false, format!("Mikrofon-Stoppfehler: {e}"))
        }
    }
}
