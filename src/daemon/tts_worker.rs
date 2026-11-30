//! Background TTS synthesis worker (Google Cloud Chirp 3 HD with automatic local Pocket TTS fallback).

use super::ctx::{DaemonCtx, TtsJob};
use crate::tts::google_cloud::{GoogleCloudTtsClient, MonthlyUsageTracker, short_voice_label};
use crate::tts::PocketEngine;
use anyhow::Result;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

pub(super) fn spawn_tts_worker(ctx: Arc<DaemonCtx>, rx: mpsc::Receiver<TtsJob>) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("cora-tts".into())
        .spawn(move || {
            let mut engine: Option<PocketEngine> = None;
            let google_client = GoogleCloudTtsClient::new();
            let mut google_usage = MonthlyUsageTracker::new(ctx.base_dir.join("tts_usage.json"));

            let ensure_engine = |engine: &mut Option<PocketEngine>,
                                 ctx: &DaemonCtx,
                                 language: &str,
                                 voice: &str,
                                 quantize: bool,
                                 threads: usize,
                                 force_reload: bool|
             -> Result<()> {
                let needs_load = force_reload
                    || match engine.as_ref() {
                        Some(e) => {
                            e.language != language
                                || e.quantize != quantize
                                || e.threads != threads
                        }
                        None => true,
                    };
                if !needs_load {
                    return Ok(());
                }

                let mode = if quantize { "INT8" } else { "FP32" };
                tracing::info!(
                    target: "tts",
                    "Lade Pocket TTS Modell '{language}' ({mode}, {threads} Threads, Stimme '{voice}')…"
                );
                ctx.update_tts_status(|st| {
                    st.state = "loading".into();
                    st.detail = format!("Lade {language} ({mode}, {threads}T)…");
                    st.language = language.to_string();
                    st.voice = voice.to_string();
                    st.quantize = quantize;
                    st.threads = threads;
                });

                // Drop existing model first to free RAM before loading the new model.
                *engine = None;

                match PocketEngine::load(language, quantize, threads) {
                    Ok(mut loaded) => {
                        if let Err(e) = loaded.warmup(voice) {
                            tracing::warn!(
                                target: "tts",
                                "Warmup für Stimme '{voice}' fehlgeschlagen: {e:#}"
                            );
                        }
                        let lang_actual = loaded.language.clone();
                        let threads_actual = loaded.threads;
                        *engine = Some(loaded);
                        tracing::info!(
                            target: "tts",
                            "Pocket TTS bereit ({lang_actual} · {voice} · {mode} · {threads_actual}T)"
                        );
                        ctx.update_tts_status(|st| {
                            st.state = "ready".into();
                            st.detail = format!("Bereit ({lang_actual} · {voice} · {mode})");
                            st.language = lang_actual;
                            st.voice = voice.to_string();
                            st.quantize = quantize;
                            st.threads = threads_actual;
                        });
                        Ok(())
                    }
                    Err(e) => {
                        tracing::error!(target: "tts", "Pocket TTS Ladefehler: {e:#}");
                        ctx.update_tts_status(|st| {
                            st.state = "error".into();
                            st.detail = format!("Ladefehler: {e}");
                        });
                        Err(e)
                    }
                }
            };

            let mut pending_job: Option<TtsJob> = None;
            loop {
                let job = match pending_job.take() {
                    Some(j) => j,
                    None => match rx.recv() {
                        Ok(j) => j,
                        Err(_) => break,
                    },
                };
                match job {
                    TtsJob::Shutdown => break,
                    TtsJob::Preload {
                        language,
                        voice,
                        quantize,
                        threads,
                    } => {
                        let _ = ensure_engine(
                            &mut engine,
                            &ctx,
                            &language,
                            &voice,
                            quantize,
                            threads,
                            false,
                        );
                    }
                    TtsJob::Reload {
                        language,
                        voice,
                        quantize,
                        threads,
                    } => {
                        let _ = ensure_engine(
                            &mut engine,
                            &ctx,
                            &language,
                            &voice,
                            quantize,
                            threads,
                            true,
                        );
                    }
                    TtsJob::PreloadVoice { voice } => {
                        if let Some(eng) = engine.as_mut() {
                            let lang = eng.language.clone();
                            let mode = if eng.quantize { "INT8" } else { "FP32" };
                            ctx.update_tts_status(|st| {
                                st.state = "loading".into();
                                st.detail = format!("Lade Stimme '{voice}'…");
                                st.voice = voice.clone();
                            });
                            match eng.preload_voice(&voice) {
                                Ok(()) => {
                                    tracing::info!(target: "tts", "Stimme '{voice}' geladen");
                                    ctx.update_tts_status(|st| {
                                        st.state = "ready".into();
                                        st.detail = format!("Bereit ({lang} · {voice} · {mode})");
                                        st.voice = voice.clone();
                                    });
                                }
                                Err(e) => {
                                    tracing::error!(
                                        target: "tts",
                                        "Stimme '{voice}' Ladefehler: {e:#}"
                                    );
                                    ctx.update_tts_status(|st| {
                                        st.state = "error".into();
                                        st.detail = format!("Stimmen-Fehler: {e}");
                                    });
                                }
                            }
                        } else {
                            let tts_cfg = ctx
                                .config
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .tts
                                .clone();
                            if tts_cfg.enabled {
                                let _ = ensure_engine(
                                    &mut engine,
                                    &ctx,
                                    &tts_cfg.language,
                                    &voice,
                                    tts_cfg.quantize,
                                    tts_cfg.threads,
                                    false,
                                );
                            }
                        }
                    }
                    TtsJob::Speak {
                        generation,
                        original_text,
                        normalized_text,
                        cloud_text,
                        use_google_cloud,
                        google_api_key,
                        google_voice,
                        google_speaking_rate,
                        google_monthly_char_cap,
                        voice,
                        language,
                        quantize,
                        threads,
                        volume,
                    } => {
                        if generation != ctx.tts_generation.load(Ordering::SeqCst) {
                            tracing::debug!(target: "tts", "Abgebrochener TTS-Job verworfen");
                            continue;
                        }
                        ctx.stop_audio.store(false, Ordering::SeqCst);
                        if generation != ctx.tts_generation.load(Ordering::SeqCst) {
                            ctx.stop_audio.store(true, Ordering::SeqCst);
                            continue;
                        }

                        let Some(audio_out) = ctx.ensure_audio_out() else {
                            ctx.update_tts_status(|st| {
                                st.state = "error".into();
                                st.detail = "Kein Audio-Ausgabegerät verfügbar".into();
                            });
                            continue;
                        };
                        audio_out.set_volume(volume);

                        // 1. Try Google Cloud TTS (Chirp 3: HD / Neural2 / WaveNet) when enabled & within monthly safety cap.
                        let mut cloud_handled = false;
                        if use_google_cloud
                            && !google_api_key.trim().is_empty()
                            && !cloud_text.trim().is_empty()
                        {
                            let char_cost = cloud_text.chars().count() as u64;
                            if google_usage.can_spend(char_cost, google_monthly_char_cap) {
                                let short_lbl = short_voice_label(&google_voice);
                                ctx.update_tts_status(|st| {
                                    st.active_backend = "google_cloud".into();
                                    st.state = "speaking".into();
                                    st.detail = format!("Spricht (Cloud · {short_lbl})…");
                                    st.google_voice = google_voice.clone();
                                    st.google_char_cap = google_monthly_char_cap;
                                    st.volume = volume;
                                });

                                tracing::debug!(
                                    target: "tts",
                                    "Google Cloud TTS ({google_voice}): \"{cloud_text}\""
                                );

                                match google_client.synthesize_pcm(
                                    &google_api_key,
                                    &google_voice,
                                    google_speaking_rate,
                                    &cloud_text,
                                ) {
                                    Ok((pcm, sample_rate, metrics)) => {
                                        google_usage.record_spend(char_cost);
                                        let used_now = google_usage.chars_used();
                                        if !ctx.stop_audio.load(Ordering::Relaxed) && !pcm.is_empty()
                                        {
                                            audio_out.push_mono(&pcm, sample_rate, &ctx.stop_audio);
                                        }

                                        let mut next_job_opt: Option<TtsJob> = None;
                                        loop {
                                            if ctx.stop_audio.load(Ordering::Relaxed) {
                                                audio_out.clear();
                                                break;
                                            }
                                            if let Ok(next_job) = rx.try_recv() {
                                                next_job_opt = Some(next_job);
                                                break;
                                            }
                                            if audio_out.buffered_samples() == 0 {
                                                break;
                                            }
                                            match rx.recv_timeout(Duration::from_millis(12)) {
                                                Ok(next_job) => {
                                                    next_job_opt = Some(next_job);
                                                    break;
                                                }
                                                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                                                Err(mpsc::RecvTimeoutError::Disconnected) => {
                                                    audio_out.wait_drained(&ctx.stop_audio);
                                                    break;
                                                }
                                            }
                                        }

                                        let has_followup =
                                            matches!(next_job_opt, Some(TtsJob::Speak { .. }));
                                        let aborted = ctx.stop_audio.load(Ordering::Relaxed);
                                        tracing::info!(
                                            target: "tts",
                                            "Google Cloud TTS {} ({short_lbl}): TTFA={}ms, Audio={}ms, RTF={:.2}x, Monat={}/{}",
                                            if aborted { "gestoppt" } else { "fertig" },
                                            metrics.ttfa_ms,
                                            metrics.audio_ms,
                                            metrics.rtf,
                                            used_now,
                                            google_monthly_char_cap
                                        );
                                        {
                                            let mut dbg = ctx
                                                .tts_debug
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner());
                                            dbg.last_original = original_text.clone();
                                            dbg.last_normalized = cloud_text.clone();
                                            dbg.last_metrics = Some(metrics);
                                        }
                                        ctx.update_tts_status(|st| {
                                            st.active_backend = "google_cloud".into();
                                            st.google_voice = google_voice.clone();
                                            st.google_chars_used = used_now;
                                            st.google_char_cap = google_monthly_char_cap;
                                            if !has_followup {
                                                st.state = "ready".into();
                                                st.detail =
                                                    format!("Bereit (Google Cloud · {short_lbl})");
                                            }
                                        });
                                        ctx.broadcast_debug_metrics();
                                        pending_job = next_job_opt;
                                        cloud_handled = true;
                                    }
                                    Err(e) => {
                                        tracing::warn!(
                                            target: "tts",
                                            "Google Cloud TTS fehlgeschlagen ({e:#}) – weiche automatisch auf lokales Pocket TTS aus"
                                        );
                                    }
                                }
                            } else {
                                let used_now = google_usage.chars_used();
                                tracing::warn!(
                                    target: "tts",
                                    "Google Cloud TTS Monats-Schutzlimit erreicht ({used_now}/{google_monthly_char_cap} Zeichen) – weiche auf lokales Pocket TTS aus"
                                );
                                ctx.update_tts_status(|st| {
                                    st.google_chars_used = used_now;
                                    st.google_char_cap = google_monthly_char_cap;
                                });
                            }
                        }

                        if cloud_handled {
                            continue;
                        }

                        // 2. Local Pocket TTS path (primary when configured or seamless fallback)
                        if ensure_engine(
                            &mut engine,
                            &ctx,
                            &language,
                            &voice,
                            quantize,
                            threads,
                            false,
                        )
                        .is_err()
                        {
                            continue;
                        }

                        let Some(eng) = engine.as_mut() else {
                            continue;
                        };

                        let lang_actual = eng.language.clone();
                        let mode = if eng.quantize { "INT8" } else { "FP32" };
                        let sample_rate = eng.sample_rate();

                        ctx.update_tts_status(|st| {
                            st.active_backend = "pocket".into();
                            st.state = "speaking".into();
                            st.detail = format!("Spricht ({voice})…");
                            st.language = lang_actual.clone();
                            st.voice = voice.clone();
                            st.quantize = quantize;
                            st.threads = threads;
                            st.volume = volume;
                        });

                        tracing::debug!(
                            target: "tts",
                            "Synthese ({voice}): \"{normalized_text}\""
                        );

                        let audio_cb = audio_out.clone();
                        let stop_ref = ctx.stop_audio.clone();
                        let mut on_chunk = |pcm: &[f32]| -> Result<()> {
                            if pcm.is_empty() || stop_ref.load(Ordering::Relaxed) {
                                return Ok(());
                            }
                            audio_cb.push_mono(pcm, sample_rate, &stop_ref);
                            Ok(())
                        };

                        let synth_res = eng.stream_text(
                            &voice,
                            &normalized_text,
                            &ctx.stop_audio,
                            &mut on_chunk,
                        );

                        // Seamless pipelining: wait for the persistent ringbuffer to drain ONLY while
                        // no follow-up sentence arrives. The moment Gemini streams sentence 2 into `rx`,
                        // wake up immediately and synthesize it right behind sentence 1 with zero gap!
                        let mut next_job_opt: Option<TtsJob> = None;
                        loop {
                            if ctx.stop_audio.load(Ordering::Relaxed) {
                                audio_out.clear();
                                break;
                            }
                            if let Ok(next_job) = rx.try_recv() {
                                next_job_opt = Some(next_job);
                                break;
                            }
                            if audio_out.buffered_samples() == 0 {
                                break;
                            }
                            match rx.recv_timeout(Duration::from_millis(12)) {
                                Ok(next_job) => {
                                    next_job_opt = Some(next_job);
                                    break;
                                }
                                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                                Err(mpsc::RecvTimeoutError::Disconnected) => {
                                    audio_out.wait_drained(&ctx.stop_audio);
                                    break;
                                }
                            }
                        }

                        let has_followup_speak = matches!(next_job_opt, Some(TtsJob::Speak { .. }));

                        match synth_res {
                            Ok(metrics) => {
                                let aborted = ctx.stop_audio.load(Ordering::Relaxed);
                                tracing::info!(
                                    target: "tts",
                                    "TTS {}: TTFA={}ms, Total={}ms, Audio={}ms, RTF={:.2}x, Chunks={}",
                                    if aborted { "gestoppt" } else { "fertig" },
                                    metrics.ttfa_ms,
                                    metrics.total_ms,
                                    metrics.audio_ms,
                                    metrics.rtf,
                                    metrics.chunks
                                );
                                {
                                    let mut dbg =
                                        ctx.tts_debug.lock().unwrap_or_else(|e| e.into_inner());
                                    dbg.last_original = original_text;
                                    dbg.last_normalized = normalized_text;
                                    dbg.last_metrics = Some(metrics);
                                }
                                if !has_followup_speak {
                                    ctx.update_tts_status(|st| {
                                        st.state = "ready".into();
                                        st.detail =
                                            format!("Bereit ({lang_actual} · {voice} · {mode})");
                                    });
                                }
                                ctx.broadcast_debug_metrics();
                            }
                            Err(e) => {
                                tracing::error!(target: "tts", "TTS-Synthesefehler: {e:#}");
                                {
                                    let mut dbg =
                                        ctx.tts_debug.lock().unwrap_or_else(|e| e.into_inner());
                                    dbg.last_original = original_text;
                                    dbg.last_normalized = normalized_text;
                                }
                                ctx.update_tts_status(|st| {
                                    st.state = "error".into();
                                    st.detail = format!("Fehler: {e}");
                                });
                                ctx.broadcast_debug_metrics();
                            }
                        }

                        if let Some(next_job) = next_job_opt {
                            pending_job = Some(next_job);
                        }
                    }
                }
            }
        })
        .expect("failed to spawn cora-tts thread")
}
