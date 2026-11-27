//! Google Cloud Text-to-Speech backend (`Chirp 3: HD`, `Neural2`, `WaveNet`)
//! with persistent HTTP keep-alive, `LINEAR16` 24 kHz WAV decoding, and a local
//! monthly character usage cap (`tts_usage.json`) to guarantee $0 surprise billing
//! with automatic fallback to local Pocket TTS.

use super::TtsSynthMetrics;
use anyhow::{Context, Result, bail};
use base64::Engine;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Cursor;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const DEFAULT_GOOGLE_VOICE: &str = "de-DE-Chirp3-HD-Leda";
pub const DEFAULT_GOOGLE_MONTHLY_CAP: u64 = 900_000;

/// Curated German Google Cloud TTS voices (`(voice_id, display_label)`).
pub const GOOGLE_CLOUD_VOICES: &[(&str, &str)] = &[
    ("de-DE-Chirp3-HD-Leda", "Leda · Chirp 3 HD (lebendig · Standard)"),
    ("de-DE-Chirp3-HD-Kore", "Kore · Chirp 3 HD (klar & direkt)"),
    ("de-DE-Chirp3-HD-Aoede", "Aoede · Chirp 3 HD (warm & gesprächig)"),
    ("de-DE-Chirp3-HD-Zephyr", "Zephyr · Chirp 3 HD (hell & dynamisch)"),
    ("de-DE-Chirp3-HD-Vindemiatrix", "Vindemiatrix · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Laomedeia", "Laomedeia · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Callirrhoe", "Callirrhoe · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Despina", "Despina · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Autonoe", "Autonoe · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Erinome", "Erinome · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Gacrux", "Gacrux · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Pulcherrima", "Pulcherrima · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Sulafat", "Sulafat · Chirp 3 HD (weiblich)"),
    ("de-DE-Chirp3-HD-Achird", "Achird · Chirp 3 HD (männlich)"),
    ("de-DE-Chirp3-HD-Alnilam", "Alnilam · Chirp 3 HD (männlich)"),
    ("de-DE-Chirp3-HD-Charon", "Charon · Chirp 3 HD (männlich)"),
    ("de-DE-Chirp3-HD-Fenrir", "Fenrir · Chirp 3 HD (männlich)"),
    ("de-DE-Chirp3-HD-Orus", "Orus · Chirp 3 HD (männlich)"),
    ("de-DE-Chirp3-HD-Puck", "Puck · Chirp 3 HD (männlich)"),
    ("de-DE-Neural2-G", "Neural2-G · weiblich (1 Mio./Monat frei)"),
    ("de-DE-Neural2-F", "Neural2-F · weiblich (1 Mio./Monat frei)"),
    ("de-DE-Neural2-H", "Neural2-H · männlich (1 Mio./Monat frei)"),
    ("de-DE-Wavenet-G", "WaveNet-G · weiblich (4 Mio./Monat frei)"),
    ("de-DE-Wavenet-F", "WaveNet-F · weiblich (4 Mio./Monat frei)"),
    ("de-DE-Wavenet-H", "WaveNet-H · männlich (4 Mio./Monat frei)"),
];

pub fn extract_language_code(voice_name: &str) -> String {
    let parts: Vec<&str> = voice_name.trim().split('-').collect();
    if parts.len() >= 2 && parts[0].len() == 2 && parts[1].len() == 2 {
        format!("{}-{}", parts[0], parts[1])
    } else {
        "de-DE".to_string()
    }
}

pub fn short_voice_label(voice_name: &str) -> String {
    let trimmed = voice_name.trim();
    if let Some(rest) = trimmed.strip_prefix("de-DE-Chirp3-HD-") {
        return rest.to_string();
    }
    if let Some(idx) = trimmed.find("-Chirp3-HD-") {
        return trimmed[idx + "-Chirp3-HD-".len()..].to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("de-DE-") {
        return rest.to_string();
    }
    if trimmed.is_empty() {
        "Leda".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn display_voice_label(voice_name: &str) -> String {
    for (id, label) in GOOGLE_CLOUD_VOICES {
        if id.eq_ignore_ascii_case(voice_name.trim()) {
            return (*label).to_string();
        }
    }
    voice_name.trim().to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct UsageFile {
    month: String,
    chars_used: u64,
    requests: u64,
}

pub struct MonthlyUsageTracker {
    path: PathBuf,
    data: UsageFile,
}

impl MonthlyUsageTracker {
    pub fn new(path: PathBuf) -> Self {
        let current_month = current_month_key();
        let mut data = UsageFile {
            month: current_month.clone(),
            chars_used: 0,
            requests: 0,
        };
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(parsed) = serde_json::from_str::<UsageFile>(&text)
            && parsed.month == current_month
        {
            data = parsed;
        }
        Self { path, data }
    }

    fn ensure_current_month(&mut self) {
        let now_m = current_month_key();
        if self.data.month != now_m {
            self.data = UsageFile {
                month: now_m,
                chars_used: 0,
                requests: 0,
            };
            self.save();
        }
    }

    pub fn chars_used(&mut self) -> u64 {
        self.ensure_current_month();
        self.data.chars_used
    }

    pub fn can_spend(&mut self, chars: u64, cap: u64) -> bool {
        self.ensure_current_month();
        if cap == 0 {
            return true;
        }
        self.data.chars_used.saturating_add(chars) <= cap
    }

    pub fn record_spend(&mut self, chars: u64) {
        self.ensure_current_month();
        self.data.chars_used = self.data.chars_used.saturating_add(chars);
        self.data.requests = self.data.requests.saturating_add(1);
        self.save();
    }

    fn save(&self) {
        if let Ok(text) = serde_json::to_string_pretty(&self.data) {
            let _ = std::fs::write(&self.path, format!("{text}\n"));
        }
    }
}

fn current_month_key() -> String {
    Local::now().format("%Y-%m").to_string()
}

pub fn decode_wav_to_mono_f32(wav_bytes: &[u8]) -> Result<(Vec<f32>, u32)> {
    let cursor = Cursor::new(wav_bytes);
    let mut reader = hound::WavReader::new(cursor).context("Google Cloud TTS lieferte ungültiges WAV")?;
    let spec = reader.spec();
    let channels = (spec.channels as usize).max(1);
    let raw_f32: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => {
            let max_val = ((1i64 << (spec.bits_per_sample.saturating_sub(1).max(1))) - 1) as f32;
            reader
                .samples::<i32>()
                .filter_map(Result::ok)
                .map(|s| (s as f32 / max_val).clamp(-1.0, 1.0))
                .collect()
        }
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .filter_map(Result::ok)
            .map(|s| s.clamp(-1.0, 1.0))
            .collect(),
    };
    if channels == 1 {
        return Ok((raw_f32, spec.sample_rate));
    }
    let mut mono = Vec::with_capacity(raw_f32.len() / channels);
    for frame in raw_f32.chunks(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum / frame.len() as f32);
    }
    Ok((mono, spec.sample_rate))
}

pub struct GoogleCloudTtsClient {
    http: reqwest::blocking::Client,
}

impl GoogleCloudTtsClient {
    pub fn new() -> Self {
        let http = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(18))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        Self { http }
    }

    pub fn synthesize_pcm(
        &self,
        api_key: &str,
        voice: &str,
        speaking_rate: f32,
        text: &str,
    ) -> Result<(Vec<f32>, u32, TtsSynthMetrics)> {
        let key = api_key.trim();
        if key.is_empty() {
            bail!("Kein Google-Cloud-TTS-API-Key konfiguriert.");
        }
        let voice_name = if voice.trim().is_empty() {
            DEFAULT_GOOGLE_VOICE
        } else {
            voice.trim()
        };
        let lang_code = extract_language_code(voice_name);
        let rate = speaking_rate.clamp(0.5, 2.0);

        let mut audio_cfg = json!({
            "audioEncoding": "LINEAR16",
            "sampleRateHertz": 24000,
        });
        if (rate - 1.0).abs() > 0.01 {
            audio_cfg["speakingRate"] = json!(rate);
        }

        let payload = json!({
            "input": { "text": text },
            "voice": {
                "languageCode": lang_code,
                "name": voice_name,
            },
            "audioConfig": audio_cfg,
        });

        let t0 = Instant::now();
        let resp = self
            .http
            .post("https://texttospeech.googleapis.com/v1/text:synthesize")
            .header("X-Goog-Api-Key", key)
            .json(&payload)
            .send()
            .context("Google Cloud TTS HTTP-Anfrage fehlgeschlagen")?;

        let status = resp.status().as_u16();
        let body = resp.text().unwrap_or_default();
        if status != 200 {
            let detail = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| body.replace('\n', " "));
            let short: String = detail.chars().take(180).collect();
            bail!("Google Cloud TTS HTTP {status}: {short}");
        }

        let val: Value =
            serde_json::from_str(&body).context("Google Cloud TTS JSON-Antwort ungültig")?;
        let Some(b64) = val["audioContent"].as_str() else {
            bail!("Google Cloud TTS Antwort enthält kein audioContent");
        };
        let wav_bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .context("Google Cloud TTS Base64-Dekodierung fehlgeschlagen")?;
        let (pcm, sample_rate) = decode_wav_to_mono_f32(&wav_bytes)?;

        let total_ms = t0.elapsed().as_millis().max(1) as u64;
        let audio_ms = (pcm.len() as u64 * 1000) / (sample_rate.max(1) as u64);
        let rtf = if audio_ms > 0 {
            total_ms as f32 / audio_ms as f32
        } else {
            0.0
        };

        let metrics = TtsSynthMetrics {
            ttfa_ms: total_ms,
            total_ms,
            audio_ms,
            rtf,
            chunks: 1,
            sample_rate,
        };
        Ok((pcm, sample_rate, metrics))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_code_and_short_label_extraction() {
        assert_eq!(extract_language_code("de-DE-Chirp3-HD-Leda"), "de-DE");
        assert_eq!(extract_language_code("en-US-Chirp3-HD-Kore"), "en-US");
        assert_eq!(short_voice_label("de-DE-Chirp3-HD-Leda"), "Leda");
        assert_eq!(short_voice_label("de-DE-Neural2-G"), "Neural2-G");
        assert_eq!(short_voice_label("de-DE-Wavenet-H"), "Wavenet-H");
    }

    #[test]
    fn monthly_usage_tracker_cap_and_persistence() {
        let tmp = std::env::temp_dir().join(format!("cora_tts_usage_{}.json", std::process::id()));
        let _ = std::fs::remove_file(&tmp);

        {
            let mut tr = MonthlyUsageTracker::new(tmp.clone());
            assert_eq!(tr.chars_used(), 0);
            assert!(tr.can_spend(500, 1000));
            tr.record_spend(600);
            assert_eq!(tr.chars_used(), 600);
            assert!(tr.can_spend(400, 1000));
            assert!(!tr.can_spend(401, 1000));
            assert!(tr.can_spend(5000, 0)); // 0 = unlimited
        }
        {
            let mut tr = MonthlyUsageTracker::new(tmp.clone());
            assert_eq!(tr.chars_used(), 600);
        }

        // Simulate previous month -> auto-reset
        std::fs::write(&tmp, r#"{"month":"1999-01","chars_used":999999,"requests":99}"#).unwrap();
        let mut tr = MonthlyUsageTracker::new(tmp.clone());
        assert_eq!(tr.chars_used(), 0);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn wav_i16_decoding_to_mono_f32() {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 24_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = hound::WavWriter::new(&mut buf, spec).unwrap();
            w.write_sample(0i16).unwrap();
            w.write_sample(16384i16).unwrap();
            w.write_sample(-16384i16).unwrap();
            w.finalize().unwrap();
        }
        let (pcm, sr) = decode_wav_to_mono_f32(buf.get_ref()).unwrap();
        assert_eq!(sr, 24_000);
        assert_eq!(pcm.len(), 3);
        assert!(pcm[0].abs() < 1e-4);
        assert!((pcm[1] - 0.5).abs() < 0.01);
        assert!((pcm[2] + 0.5).abs() < 0.01);
    }
}
