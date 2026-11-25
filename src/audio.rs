//! Cross-platform native Audio I/O via cpal (Linux PipeWire/ALSA, Windows WASAPI, macOS CoreAudio).
//! - Persistent permanently-open cpal output stream backed by a lock-free ringbuffer (fills 0.0 when idle:
//!   zero per-utterance PipeWire reopen latency and zero start-of-sentence clicks)
//! - In-memory 16 kHz mono WAV microphone recorder with live RMS callback during active PTT only.

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// Generates a subtle cockpit radio chirp (mono f32 samples at `sample_rate`).
pub fn make_radio_beep(freq_start: f32, freq_end: f32, duration_s: f32, sample_rate: u32) -> Vec<f32> {
    let n = (sample_rate as f32 * duration_s).max(1.0) as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / sample_rate as f32;
        let p = i as f32 / (n.saturating_sub(1).max(1)) as f32;
        let freq = freq_start + (freq_end - freq_start) * p;
        let env = 0.5 * (1.0 - (std::f32::consts::TAU * p).cos());
        out.push(0.18 * env * (std::f32::consts::TAU * freq * t).sin());
    }
    out
}

/// Linear mono resampler from `src_rate` to `dst_rate`.
pub fn resample_mono(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if samples.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return samples.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((samples.len() as f64) / ratio).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let s0 = samples[idx.min(samples.len() - 1)];
        let s1 = samples[(idx + 1).min(samples.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

/// Permanently open cross-platform cpal output stream.
/// When the lock-free ringbuffer is empty, the audio callback outputs 0.0 (silence) cleanly,
/// eliminating PipeWire/WASAPI stream startup latency and onset clicks.
pub struct PersistentAudioOutput {
    prod: Mutex<ringbuf::HeapProd<f32>>,
    host_rate: u32,
    clear_req: Arc<AtomicBool>,
    volume: Arc<AtomicU32>,
    shutdown_tx: Mutex<Option<mpsc::Sender<()>>>,
    join_handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl PersistentAudioOutput {
    pub fn open(volume: f32) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .context("Kein Standard-Ausgabegerät (cpal) gefunden")?;
        let supported = device
            .default_output_config()
            .context("Audio-Ausgabekonfiguration nicht lesbar")?;
        let host_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let stream_cfg: cpal::StreamConfig = supported.into();

        // ~6 seconds of mono float32 ringbuffer at host sample rate
        let rb = HeapRb::<f32>::new((host_rate as usize) * 6);
        let (prod, mut cons) = rb.split();

        let clear_req = Arc::new(AtomicBool::new(false));
        let vol_bits = Arc::new(AtomicU32::new(volume.clamp(0.0, 2.0).to_bits()));

        let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();

        let clear_cb = clear_req.clone();
        let vol_cb = vol_bits.clone();

        let join_handle = thread::Builder::new()
            .name("cora-audio-out".into())
            .spawn(move || {
                // Strictly use eprintln! in audio callbacks (never tracing!) to stay realtime-safe.
                let err_fn = |err| eprintln!("[cora-audio-out] cpal output error: {err}");

                let build_res = match sample_format {
                    cpal::SampleFormat::F32 => device.build_output_stream(
                        &stream_cfg,
                        move |data: &mut [f32], _| {
                            if clear_cb.swap(false, Ordering::AcqRel) {
                                cons.clear();
                                data.fill(0.0);
                                return;
                            }
                            let vol = f32::from_bits(vol_cb.load(Ordering::Relaxed));
                            for frame in data.chunks_mut(channels) {
                                let s = (cons.try_pop().unwrap_or(0.0) * vol).clamp(-1.0, 1.0);
                                for ch in frame.iter_mut() {
                                    *ch = s;
                                }
                            }
                        },
                        err_fn,
                        None,
                    ),
                    cpal::SampleFormat::I16 => device.build_output_stream(
                        &stream_cfg,
                        move |data: &mut [i16], _| {
                            if clear_cb.swap(false, Ordering::AcqRel) {
                                cons.clear();
                                data.fill(0);
                                return;
                            }
                            let vol = f32::from_bits(vol_cb.load(Ordering::Relaxed));
                            for frame in data.chunks_mut(channels) {
                                let s = (cons.try_pop().unwrap_or(0.0) * vol).clamp(-1.0, 1.0);
                                let v = (s * 32767.0) as i16;
                                for ch in frame.iter_mut() {
                                    *ch = v;
                                }
                            }
                        },
                        err_fn,
                        None,
                    ),
                    cpal::SampleFormat::U16 => device.build_output_stream(
                        &stream_cfg,
                        move |data: &mut [u16], _| {
                            if clear_cb.swap(false, Ordering::AcqRel) {
                                cons.clear();
                                data.fill(32768);
                                return;
                            }
                            let vol = f32::from_bits(vol_cb.load(Ordering::Relaxed));
                            for frame in data.chunks_mut(channels) {
                                let s = (cons.try_pop().unwrap_or(0.0) * vol).clamp(-1.0, 1.0);
                                let v = ((s * 0.5 + 0.5) * 65535.0) as u16;
                                for ch in frame.iter_mut() {
                                    *ch = v;
                                }
                            }
                        },
                        err_fn,
                        None,
                    ),
                    other => {
                        let _ = ready_tx.send(Err(anyhow::anyhow!(
                            "Nicht unterstütztes Audio-Ausgabeformat: {other:?}"
                        )));
                        return;
                    }
                };

                let stream = match build_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(anyhow::anyhow!("cpal stream error: {e}")));
                        return;
                    }
                };
                if let Err(e) = stream.play() {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("cpal play error: {e}")));
                    return;
                }
                let _ = ready_tx.send(Ok(()));

                // Keep stream open indefinitely until daemon shutdown
                let _ = shutdown_rx.recv();
                drop(stream);
            })?;

        ready_rx
            .recv()
            .context("Audio-Ausgabe-Thread vor Start beendet")??;

        Ok(Self {
            prod: Mutex::new(prod),
            host_rate,
            clear_req,
            volume: vol_bits,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            join_handle: Mutex::new(Some(join_handle)),
        })
    }

    pub fn host_rate(&self) -> u32 {
        self.host_rate
    }

    pub fn buffered_samples(&self) -> usize {
        self.prod
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .occupied_len()
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume
            .store(volume.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    /// Immediately clears all queued playback samples on the next audio callback (~5 ms).
    pub fn clear(&self) {
        self.clear_req.store(true, Ordering::Release);
    }

    /// Pushes mono f32 samples at `src_rate` into the persistent live ringbuffer (with backpressure).
    pub fn push_mono(&self, samples: &[f32], src_rate: u32, stop: &AtomicBool) {
        let resampled = resample_mono(samples, src_rate, self.host_rate);
        let mut idx = 0;
        while idx < resampled.len() {
            if stop.load(Ordering::Relaxed) {
                self.clear();
                return;
            }
            let pushed = {
                let mut prod = self.prod.lock().unwrap_or_else(|e| e.into_inner());
                prod.push_slice(&resampled[idx..])
            };
            idx += pushed;
            if idx < resampled.len() {
                thread::sleep(Duration::from_millis(8));
            }
        }
    }

    /// Waits until all queued samples have played out, or stops immediately if `stop` triggers.
    pub fn wait_drained(&self, stop: &AtomicBool) {
        loop {
            if stop.load(Ordering::Relaxed) {
                self.clear();
                return;
            }
            let remaining = {
                let prod = self.prod.lock().unwrap_or_else(|e| e.into_inner());
                prod.occupied_len()
            };
            if remaining == 0 {
                return;
            }
            thread::sleep(Duration::from_millis(12));
        }
    }

    /// Plays a short cockpit radio chirp directly through the persistent stream (non-blocking feel, zero click).
    pub fn play_beep(&self, start: bool) {
        let beep = if start {
            make_radio_beep(680.0, 960.0, 0.07, 24_000)
        } else {
            make_radio_beep(880.0, 560.0, 0.07, 24_000)
        };
        let never_stop = AtomicBool::new(false);
        self.push_mono(&beep, 24_000, &never_stop);
    }
}

impl Drop for PersistentAudioOutput {
    fn drop(&mut self) {
        self.clear();
        if let Some(tx) = self.shutdown_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.join_handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
    }
}

/// Native Push-to-Talk microphone recorder (owns cpal input stream on its own thread).
pub struct MicRecorder {
    stop_tx: Option<mpsc::Sender<()>>,
    result_rx: Option<mpsc::Receiver<Result<Vec<u8>>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MicRecorder {
    pub fn start<F>(on_level: F) -> Result<Self>
    where
        F: Fn(f32) + Send + Sync + 'static,
    {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .context("Kein Standard-Mikrofon (cpal) gefunden")?;
        let supported = device
            .default_input_config()
            .context("Mikrofon-Konfiguration nicht lesbar")?;
        let in_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let stream_cfg: cpal::StreamConfig = supported.into();

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let (result_tx, result_rx) = mpsc::channel::<Result<Vec<u8>>>();

        let handle = thread::Builder::new()
            .name("cora-audio-in".into())
            .spawn(move || {
                let samples: Arc<Mutex<Vec<f32>>> =
                    Arc::new(Mutex::new(Vec::with_capacity(in_rate as usize * 8)));
                let samples_cb = samples.clone();
                let last_emit = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(1)));
                let on_level = Arc::new(on_level);

                let push_mono_and_meter = move |mono: &[f32]| {
                    if mono.is_empty() {
                        return;
                    }
                    if let Ok(mut buf) = samples_cb.lock()
                        && buf.len() < in_rate as usize * 60
                    {
                        buf.extend_from_slice(mono);
                    }
                    if let Ok(mut prev) = last_emit.lock()
                        && prev.elapsed() >= Duration::from_millis(70)
                    {
                        *prev = Instant::now();
                        let rms =
                            (mono.iter().map(|s| s * s).sum::<f32>() / mono.len() as f32).sqrt();
                        on_level(rms.clamp(0.0, 1.0));
                    }
                };

                let err_fn = |err| eprintln!("[cora-audio-in] cpal input error: {err}");
                let build_res = match sample_format {
                    cpal::SampleFormat::F32 => {
                        let cb = push_mono_and_meter;
                        device.build_input_stream(
                            &stream_cfg,
                            move |data: &[f32], _| {
                                let mono: Vec<f32> = data
                                    .chunks(channels)
                                    .map(|f| f.iter().sum::<f32>() / channels as f32)
                                    .collect();
                                cb(&mono);
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::I16 => {
                        let cb = push_mono_and_meter;
                        device.build_input_stream(
                            &stream_cfg,
                            move |data: &[i16], _| {
                                let mono: Vec<f32> = data
                                    .chunks(channels)
                                    .map(|f| {
                                        f.iter().map(|&v| v as f32 / 32768.0).sum::<f32>()
                                            / channels as f32
                                    })
                                    .collect();
                                cb(&mono);
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::U16 => {
                        let cb = push_mono_and_meter;
                        device.build_input_stream(
                            &stream_cfg,
                            move |data: &[u16], _| {
                                let mono: Vec<f32> = data
                                    .chunks(channels)
                                    .map(|f| {
                                        f.iter()
                                            .map(|&v| (v as f32 / 32768.0) - 1.0)
                                            .sum::<f32>()
                                            / channels as f32
                                    })
                                    .collect();
                                cb(&mono);
                            },
                            err_fn,
                            None,
                        )
                    }
                    other => {
                        let _ = ready_tx.send(Err(anyhow::anyhow!(
                            "Nicht unterstütztes Mikrofon-Format: {other:?}"
                        )));
                        return;
                    }
                };

                let stream = match build_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(anyhow::anyhow!("cpal input stream error: {e}")));
                        return;
                    }
                };
                if let Err(e) = stream.play() {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("cpal input play error: {e}")));
                    return;
                }
                let _ = ready_tx.send(Ok(()));

                let _ = stop_rx.recv();
                drop(stream);

                let raw = samples.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let wav_res = encode_wav_16k(&raw, in_rate);
                let _ = result_tx.send(wav_res);
            })?;

        ready_rx
            .recv()
            .context("Mikrofon-Thread vor Start beendet")??;

        Ok(Self {
            stop_tx: Some(stop_tx),
            result_rx: Some(result_rx),
            handle: Some(handle),
        })
    }

    pub fn stop(mut self) -> Result<Vec<u8>> {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        let wav = match self.result_rx.take() {
            Some(rx) => rx.recv().context("Keine Audiodaten vom Mikrofon erhalten")??,
            None => bail!("Recorder bereits gestoppt"),
        };
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        Ok(wav)
    }
}

fn encode_wav_16k(mono_f32: &[f32], src_rate: u32) -> Result<Vec<u8>> {
    let resampled = resample_mono(mono_f32, src_rate, 16_000);
    if resampled.len() < 1_600 {
        return Ok(Vec::new());
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)?;
        for &s in &resampled {
            writer.write_sample((s.clamp(-1.0, 1.0) * 32767.0) as i16)?;
        }
        writer.finalize()?;
    }
    Ok(cursor.into_inner())
}
