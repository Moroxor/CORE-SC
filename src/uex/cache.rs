//! HTTP client + RAM/disk TTL cache (30 min prices / 24 h catalogues) with stale-on-error fallback.

use crate::config::UexConfig;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

const MIN_REQUEST_SPACING: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskEnvelope<T> {
    fetched_at_unix: i64,
    data: Vec<T>,
}

#[derive(Serialize)]
struct DiskEnvelopeRef<'a, T> {
    fetched_at_unix: i64,
    data: &'a [T],
}

#[derive(Debug, Clone)]
pub(super) struct CachedDataset<T> {
    pub(super) filename: &'static str,
    pub(super) endpoint: &'static str,
    pub(super) is_catalog: bool,
    pub(super) fetched_at_unix: Option<i64>,
    pub(super) data: Vec<T>,
}

impl<T: Serialize + DeserializeOwned + Clone> CachedDataset<T> {
    pub(super) fn new(filename: &'static str, endpoint: &'static str, is_catalog: bool) -> Self {
        Self {
            filename,
            endpoint,
            is_catalog,
            fetched_at_unix: None,
            data: Vec::new(),
        }
    }

    pub(super) fn load_from_disk(&mut self, cache_dir: &Path) {
        let path = cache_dir.join(self.filename);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return;
        };
        if let Ok(env) = serde_json::from_str::<DiskEnvelope<T>>(&raw) {
            self.fetched_at_unix = Some(env.fetched_at_unix);
            self.data = env.data;
        }
    }

    pub(super) fn save_to_disk(&self, cache_dir: &Path) {
        let Some(ts) = self.fetched_at_unix else {
            return;
        };
        if std::fs::create_dir_all(cache_dir).is_err() {
            return;
        }
        let env = DiskEnvelopeRef {
            fetched_at_unix: ts,
            data: &self.data,
        };
        let Ok(json) = serde_json::to_string(&env) else {
            return;
        };
        let path = cache_dir.join(self.filename);
        let tmp = cache_dir.join(format!("{}.tmp", self.filename));
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub(super) fn clear(&mut self, cache_dir: &Path) {
        self.fetched_at_unix = None;
        self.data.clear();
        let _ = std::fs::remove_file(cache_dir.join(self.filename));
    }

    pub(super) fn ttl_secs(&self, cfg: &UexConfig) -> i64 {
        if self.is_catalog {
            (cfg.catalog_cache_ttl_hours.clamp(1, 168) * 3600) as i64
        } else {
            (cfg.price_cache_ttl_mins.clamp(5, 1440) * 60) as i64
        }
    }

    pub(super) fn age_secs(&self, now_unix: i64) -> Option<u64> {
        self.fetched_at_unix
            .map(|ts| now_unix.saturating_sub(ts).max(0) as u64)
    }

    pub(super) fn is_fresh(&self, cfg: &UexConfig, now_unix: i64) -> bool {
        let Some(ts) = self.fetched_at_unix else {
            return false;
        };
        if self.data.is_empty() {
            return false;
        }
        now_unix.saturating_sub(ts) < self.ttl_secs(cfg)
    }

    /// Ensures dataset is loaded and fresh; on network/rate-limit error falls back to stale cache if available.
    pub(super) fn ensure_fresh(
        &mut self,
        http: &mut UexHttpClient,
        cfg: &UexConfig,
        cache_dir: &Path,
        force: bool,
    ) -> Result<Option<String>> {
        let now = Utc::now().timestamp();
        if !force && self.is_fresh(cfg, now) {
            return Ok(None);
        }

        match http.get_array::<T>(cfg, self.endpoint) {
            Ok(items) => {
                let count = items.len();
                self.data = items;
                self.fetched_at_unix = Some(Utc::now().timestamp());
                self.save_to_disk(cache_dir);
                tracing::info!(
                    target: "uex",
                    "UEX Dataset '{}' aktualisiert ({count} Einträge, TTL {} {})",
                    self.endpoint,
                    if self.is_catalog {
                        cfg.catalog_cache_ttl_hours
                    } else {
                        cfg.price_cache_ttl_mins
                    },
                    if self.is_catalog { "h" } else { "min" }
                );
                Ok(None)
            }
            Err(err) => {
                if !self.data.is_empty() {
                    let age_mins = self.age_secs(now).unwrap_or(0) / 60;
                    let warn = format!(
                        "UEX-Aktualisierung ({}) fehlgeschlagen ({err:#}) — nutze Cache von vor {age_mins} min.",
                        self.endpoint
                    );
                    tracing::warn!(target: "uex", "{warn}");
                    Ok(Some(warn))
                } else {
                    Err(err).with_context(|| {
                        format!("UEX Endpoint '{}' konnte nicht geladen werden", self.endpoint)
                    })
                }
            }
        }
    }
}

pub(super) struct UexHttpClient {
    client: reqwest::blocking::Client,
    last_request: Option<Instant>,
}

impl UexHttpClient {
    pub(super) fn new() -> Self {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(25))
            .user_agent(format!("CORE-SC/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        Self {
            client,
            last_request: None,
        }
    }

    pub(super) fn get_array<T: DeserializeOwned>(
        &mut self,
        cfg: &UexConfig,
        endpoint: &str,
    ) -> Result<Vec<T>> {
        if let Some(prev) = self.last_request {
            let elapsed = prev.elapsed();
            if elapsed < MIN_REQUEST_SPACING {
                std::thread::sleep(MIN_REQUEST_SPACING - elapsed);
            }
        }
        self.last_request = Some(Instant::now());

        let base = if cfg.base_url.trim().is_empty() {
            crate::config::default_uex_base_url()
        } else {
            cfg.base_url.trim().trim_end_matches('/').to_string()
        };
        let ep = endpoint.trim_start_matches('/');
        let url = format!("{base}/{ep}");

        let mut req = self.client.get(&url).header("Accept", "application/json");
        if !cfg.api_key.trim().is_empty() {
            req = req.header("Authorization", format!("Bearer {}", cfg.api_key.trim()));
        }

        tracing::debug!(target: "uex", "GET {url}");
        let resp = req
            .send()
            .with_context(|| format!("Netzwerkfehler bei {url}"))?;
        let status = resp.status().as_u16();
        let body = resp.text().unwrap_or_default();

        parse_uex_array_response(status, &body)
    }
}

/// Parses a UEX Corp API 2.0 `{ status, http_code, data }` JSON payload safely.
pub(super) fn parse_uex_array_response<T: DeserializeOwned>(
    http_status: u16,
    body: &str,
) -> Result<Vec<T>> {
    let trimmed = body.trim();
    if trimmed.starts_with("<!DOCTYPE") || trimmed.starts_with("<html") {
        bail!("UEX lieferte HTML statt JSON (HTTP {http_status}, ggf. Wartung/Cloudflare).");
    }
    if http_status == 429 {
        bail!("UEX API Rate-Limit erreicht (HTTP 429). Bitte später erneut versuchen.");
    }

    let val: Value = serde_json::from_str(trimmed)
        .with_context(|| format!("Ungültige UEX JSON-Antwort (HTTP {http_status})"))?;

    let api_status = val["status"].as_str().unwrap_or("");
    if api_status.eq_ignore_ascii_case("requests_limit_reached") {
        bail!("UEX API Rate-Limit erreicht (requests_limit_reached).");
    }
    if http_status >= 400 || (!api_status.is_empty() && !api_status.eq_ignore_ascii_case("ok")) {
        let msg = val["message"]
            .as_str()
            .or_else(|| val["error"].as_str())
            .unwrap_or(api_status);
        bail!("UEX Fehler (HTTP {http_status}, status='{api_status}'): {msg}");
    }

    match &val["data"] {
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                if let Ok(parsed) = serde_json::from_value::<T>(item.clone()) {
                    out.push(parsed);
                }
            }
            Ok(out)
        }
        Value::Null => Ok(Vec::new()),
        single if single.is_object() => {
            let parsed = serde_json::from_value::<T>(single.clone())?;
            Ok(vec![parsed])
        }
        _ => Ok(Vec::new()),
    }
}

pub(super) fn format_unix_local(ts: Option<i64>) -> String {
    let Some(secs) = ts else {
        return "Noch nicht geladen".to_string();
    };
    DateTime::<Utc>::from_timestamp(secs, 0)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "Unbekannt".to_string())
}

pub(super) fn age_hours_from_unix(ts: i64, now_unix: i64) -> Option<u64> {
    if ts <= 0 {
        return None;
    }
    Some((now_unix.saturating_sub(ts).max(0) as u64) / 3600)
}
