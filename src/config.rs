//! Application configuration (config.toml + .env) with clean privacy separation for public releases.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub pilot: PilotConfig,
    #[serde(default)]
    pub copilot: CopilotConfig,
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default)]
    pub gemini: GeminiConfig,
    #[serde(default)]
    pub openai: OpenAiConfig,
    #[serde(default)]
    pub tts: TtsConfig,
    #[serde(default)]
    pub ipc: IpcConfig,
    #[serde(default)]
    pub controls: ControlsConfig,
    #[serde(default)]
    pub uex: UexConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    /// "auto" (OpenAI/Groq if configured, else Gemini; cross-fallback) | "openai" | "gemini"
    #[serde(default = "default_llm_provider")]
    pub provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenAiConfig {
    #[serde(default = "default_openai_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_openai_model")]
    pub model: String,
    #[serde(default = "default_openai_stt_model")]
    pub stt_model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PilotConfig {
    #[serde(default = "default_pilot_name")]
    pub name: String,
    #[serde(default)]
    pub game_log: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopilotConfig {
    #[serde(default = "default_copilot_name")]
    pub name: String,
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default = "default_sarcasm")]
    pub sarcasm_level: u8,
    #[serde(default = "default_true")]
    pub proactive_enabled: bool,
    #[serde(default = "default_cooldown")]
    pub proactive_cooldown_secs: u64,
    #[serde(default = "default_true")]
    pub salvage_alerts_enabled: bool,
    /// "short" (1-2 Sätze) | "normal" (2-5 Sätze, Standard) | "detailed" (4-8 Sätze)
    #[serde(default = "default_response_length")]
    pub response_length: String,
    /// Optional complete override for the base persona system prompt (empty = built-in default).
    /// Supports placeholders `{pilot}`, `{bot}`, `{sarcasm}`.
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub custom_instructions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeminiConfig {
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_models")]
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TtsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// "auto" (Google Cloud TTS if key present, else Pocket; auto-fallback) | "google_cloud" | "pocket"
    #[serde(default = "default_tts_backend")]
    pub backend: String,
    #[serde(default)]
    pub google_api_key: String,
    #[serde(default = "default_google_voice")]
    pub google_voice: String,
    #[serde(default = "default_google_speaking_rate")]
    pub google_speaking_rate: f32,
    #[serde(default = "default_google_monthly_cap")]
    pub google_monthly_char_cap: u64,
    #[serde(default = "default_tts_language")]
    pub language: String,
    #[serde(default = "default_tts_voice")]
    pub voice: String,
    #[serde(default = "default_threads")]
    pub threads: usize,
    #[serde(default = "default_true")]
    pub quantize: bool,
    #[serde(default = "default_volume")]
    pub volume: f32,
    #[serde(default = "default_true")]
    pub radio_beep: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IpcConfig {
    #[serde(default)]
    pub socket_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// "auto" (Linux: /dev/uinput -> ydotool fallback) | "uinput" | "ydotool" | "dry_run"
    #[serde(default = "default_controls_backend")]
    pub backend: String,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub require_pilot_seat: bool,
    #[serde(default = "default_true")]
    pub block_dangerous: bool,
    #[serde(default = "default_test_delay_ms")]
    pub test_delay_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UexConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_uex_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    /// TTL for market/price datasets in minutes (default: 30 min).
    #[serde(default = "default_uex_price_ttl_mins")]
    pub price_cache_ttl_mins: u64,
    /// TTL for static catalogues (commodities, terminals, vehicles, refinery methods) in hours (default: 24 h).
    #[serde(default = "default_uex_catalog_ttl_hours")]
    pub catalog_cache_ttl_hours: u64,
    /// Optional default star system filter ("" = all systems, e.g. "Stanton", "Pyro", "Nyx").
    #[serde(default)]
    pub default_star_system: String,
    /// Include illegal commodities / drugs in trade routes by default.
    #[serde(default)]
    pub include_illegal: bool,
    /// Avoid planetary ground outposts (prefer cities & space stations with hangars).
    #[serde(default)]
    pub avoid_outposts: bool,
    /// Optional default trading budget in aUEC (0 = unlimited).
    #[serde(default)]
    pub default_budget_auec: u64,
}

/// Sanitized copy sent to GUI clients (never leaks raw API keys over IPC; reports key status).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafeConfig {
    pub pilot: PilotConfig,
    pub copilot: CopilotConfig,
    pub llm_provider: String,
    pub gemini_models: Vec<String>,
    pub has_api_key: bool,
    pub openai_base_url: String,
    pub openai_model: String,
    pub openai_stt_model: String,
    pub has_openai_api_key: bool,
    pub has_google_tts_api_key: bool,
    #[serde(default)]
    pub has_uex_api_key: bool,
    pub tts: TtsConfig,
    pub ipc: IpcConfig,
    pub controls: ControlsConfig,
    #[serde(default)]
    pub uex: UexConfig,
    pub resolved_game_log: String,
    pub resolved_socket_path: String,
}

fn default_llm_provider() -> String {
    "auto".to_string()
}
fn default_openai_base_url() -> String {
    "https://api.groq.com/openai/v1".to_string()
}
fn default_openai_model() -> String {
    "llama-3.3-70b-versatile".to_string()
}
fn default_openai_stt_model() -> String {
    "whisper-large-v3-turbo".to_string()
}

fn default_pilot_name() -> String {
    "Commander".to_string()
}
fn default_copilot_name() -> String {
    "ARIA".to_string()
}
fn default_lang() -> String {
    "de".to_string()
}
fn default_sarcasm() -> u8 {
    5
}
fn default_true() -> bool {
    true
}
fn default_cooldown() -> u64 {
    10
}
fn default_response_length() -> String {
    "normal".to_string()
}
pub fn normalize_response_length(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "short" | "kurz" => "short".to_string(),
        "detailed" | "ausführlich" | "ausfuehrlich" | "long" | "lang" => "detailed".to_string(),
        _ => "normal".to_string(),
    }
}
fn default_models() -> Vec<String> {
    vec![
        "gemini-3.5-flash-lite".to_string(),
        "gemini-3.8-flash".to_string(),
        "gemini-3.1-flash-lite".to_string(),
        "gemini-4-hydrogen".to_string(),
    ]
}
fn default_tts_language() -> String {
    "german_24l".to_string()
}
fn default_tts_backend() -> String {
    "auto".to_string()
}
fn default_google_voice() -> String {
    crate::tts::google_cloud::DEFAULT_GOOGLE_VOICE.to_string()
}
fn default_google_speaking_rate() -> f32 {
    1.0
}
fn default_google_monthly_cap() -> u64 {
    crate::tts::google_cloud::DEFAULT_GOOGLE_MONTHLY_CAP
}
pub fn normalize_tts_backend(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "google_cloud" | "google" | "cloud" | "chirp" => "google_cloud".to_string(),
        "pocket" | "local" => "pocket".to_string(),
        _ => "auto".to_string(),
    }
}
fn default_tts_voice() -> String {
    "anna".to_string()
}
fn default_threads() -> usize {
    4
}
fn default_volume() -> f32 {
    1.0
}
fn default_controls_backend() -> String {
    "auto".to_string()
}
fn default_test_delay_ms() -> u64 {
    2000
}
pub fn default_uex_base_url() -> String {
    "https://api.uexcorp.space/2.0".to_string()
}
fn default_uex_price_ttl_mins() -> u64 {
    30
}
fn default_uex_catalog_ttl_hours() -> u64 {
    24
}

impl Default for UexConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            base_url: default_uex_base_url(),
            api_key: String::new(),
            price_cache_ttl_mins: default_uex_price_ttl_mins(),
            catalog_cache_ttl_hours: default_uex_catalog_ttl_hours(),
            default_star_system: String::new(),
            include_illegal: false,
            avoid_outposts: false,
            default_budget_auec: 0,
        }
    }
}

impl Default for ControlsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            backend: default_controls_backend(),
            dry_run: false,
            require_pilot_seat: false,
            block_dangerous: true,
            test_delay_ms: default_test_delay_ms(),
        }
    }
}

impl Default for PilotConfig {
    fn default() -> Self {
        Self {
            name: default_pilot_name(),
            game_log: String::new(),
        }
    }
}

impl Default for CopilotConfig {
    fn default() -> Self {
        Self {
            name: default_copilot_name(),
            language: default_lang(),
            sarcasm_level: default_sarcasm(),
            proactive_enabled: true,
            proactive_cooldown_secs: default_cooldown(),
            salvage_alerts_enabled: true,
            response_length: default_response_length(),
            system_prompt: String::new(),
            custom_instructions: String::new(),
        }
    }
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: default_llm_provider(),
        }
    }
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            base_url: default_openai_base_url(),
            api_key: String::new(),
            model: default_openai_model(),
            stt_model: default_openai_stt_model(),
        }
    }
}

impl OpenAiConfig {
    pub fn is_local_endpoint(&self) -> bool {
        let low = self.base_url.trim().to_lowercase();
        low.starts_with("http://localhost")
            || low.starts_with("http://127.0.0.1")
            || low.starts_with("http://[::1]")
    }

    pub fn is_configured(&self) -> bool {
        !self.base_url.trim().is_empty()
            && !self.model.trim().is_empty()
            && (!self.api_key.trim().is_empty() || self.is_local_endpoint())
    }
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            models: default_models(),
        }
    }
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            backend: default_tts_backend(),
            google_api_key: String::new(),
            google_voice: default_google_voice(),
            google_speaking_rate: default_google_speaking_rate(),
            google_monthly_char_cap: default_google_monthly_cap(),
            language: default_tts_language(),
            voice: default_tts_voice(),
            threads: default_threads(),
            quantize: true,
            volume: default_volume(),
            radio_beep: true,
        }
    }
}

impl TtsConfig {
    pub fn should_use_google_cloud(&self) -> bool {
        let has_key = !self.google_api_key.trim().is_empty();
        match self.backend.as_str() {
            "google_cloud" => has_key,
            "pocket" => false,
            _ => has_key, // "auto": prefer Google Cloud when configured
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            pilot: PilotConfig::default(),
            copilot: CopilotConfig::default(),
            llm: LlmConfig::default(),
            gemini: GeminiConfig::default(),
            openai: OpenAiConfig::default(),
            tts: TtsConfig::default(),
            ipc: IpcConfig::default(),
            controls: ControlsConfig::default(),
            uex: UexConfig::default(),
        }
    }
}

/// Loads key=value pairs from `.env` without modifying process env if already set.
pub fn read_dotenv(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(content) = std::fs::read_to_string(path) else {
        return map;
    };
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

pub fn detect_default_game_log() -> PathBuf {
    let candidates: Vec<PathBuf> = if cfg!(windows) {
        vec![
            PathBuf::from(r"C:\Program Files\Roberts Space Industries\StarCitizen\LIVE\Game.log"),
            PathBuf::from(r"D:\Program Files\Roberts Space Industries\StarCitizen\LIVE\Game.log"),
            PathBuf::from(r"C:\Roberts Space Industries\StarCitizen\LIVE\Game.log"),
        ]
    } else {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        vec![
            home.join("Games/star-citizen/drive_c/Program Files/Roberts Space Industries/StarCitizen/LIVE/Game.log"),
            home.join("Games/starcitizen/drive_c/Program Files/Roberts Space Industries/StarCitizen/LIVE/Game.log"),
            home.join(".wine/drive_c/Program Files/Roberts Space Industries/StarCitizen/LIVE/Game.log"),
        ]
    };
    for cand in &candidates {
        if cand.is_file() {
            return cand.clone();
        }
    }
    candidates.into_iter().next().unwrap_or_else(|| PathBuf::from("Game.log"))
}

pub fn default_socket_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join("cora-sc.sock");
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
    std::env::temp_dir().join(format!("cora-sc-{user}.sock"))
}

/// Resolves the app data/config directory: uses CWD if `config.toml` or `.env` exists there, else exe dir or `~/.config/cora-sc`.
pub fn resolve_base_dir() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir()
        && (cwd.join("config.toml").is_file()
            || cwd.join(".env").is_file()
            || cwd.join("Cargo.toml").is_file())
    {
        return cwd;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
        && (parent.join("config.toml").is_file() || parent.join(".env").is_file())
    {
        return parent.to_path_buf();
    }
    if let Some(cfg_dir) = dirs::config_dir() {
        let app_dir = cfg_dir.join("cora-sc");
        let _ = std::fs::create_dir_all(&app_dir);
        return app_dir;
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

impl AppConfig {
    pub fn load_from_dir(base_dir: &Path) -> Result<Self> {
        let cfg_path = base_dir.join("config.toml");
        let mut cfg = if cfg_path.is_file() {
            let text = std::fs::read_to_string(&cfg_path)
                .with_context(|| format!("cannot read {}", cfg_path.display()))?;
            toml::from_str::<AppConfig>(&text)
                .with_context(|| format!("invalid TOML in {}", cfg_path.display()))?
        } else {
            AppConfig::default()
        };

        // Load fallback values from .env & environment variables
        let dotenv = read_dotenv(&base_dir.join(".env"));
        let env_or_dotenv = |k: &str| -> Option<String> {
            std::env::var(k)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .or_else(|| dotenv.get(k).cloned().filter(|v| !v.trim().is_empty()))
        };

        if cfg.gemini.api_key.trim().is_empty()
            && let Some(key) = env_or_dotenv("GEMINI_API_KEY")
        {
            cfg.gemini.api_key = key;
        }
        if cfg.openai.api_key.trim().is_empty()
            && let Some(key) = env_or_dotenv("GROQ_API_KEY").or_else(|| env_or_dotenv("OPENAI_API_KEY"))
        {
            cfg.openai.api_key = key;
        }
        if cfg.tts.google_api_key.trim().is_empty()
            && let Some(key) = env_or_dotenv("GOOGLE_CLOUD_TTS_API_KEY")
                .or_else(|| env_or_dotenv("GOOGLE_TTS_API_KEY"))
        {
            cfg.tts.google_api_key = key;
        }
        if cfg.uex.api_key.trim().is_empty()
            && let Some(key) = env_or_dotenv("UEX_API_KEY").or_else(|| env_or_dotenv("UEX_API_TOKEN"))
        {
            cfg.uex.api_key = key;
        }
        if let Some(url) = env_or_dotenv("CORA_UEX_BASE_URL") {
            cfg.uex.base_url = url;
        }
        if let Some(prov) = env_or_dotenv("CORA_LLM_PROVIDER") {
            cfg.llm.provider = prov.to_lowercase();
        }
        if let Some(url) = env_or_dotenv("CORA_OPENAI_BASE_URL") {
            cfg.openai.base_url = url;
        }
        if let Some(model) = env_or_dotenv("CORA_OPENAI_MODEL") {
            cfg.openai.model = model;
        }
        if let Some(stt) = env_or_dotenv("CORA_OPENAI_STT_MODEL") {
            cfg.openai.stt_model = stt;
        }
        if cfg.pilot.game_log.trim().is_empty()
            && let Some(log) = env_or_dotenv("SC_GAME_LOG")
        {
            cfg.pilot.game_log = log;
        }
        if let Some(model) = env_or_dotenv("CORA_GEMINI_MODEL")
            && !cfg.gemini.models.iter().any(|m| m == &model)
        {
            cfg.gemini.models.insert(0, model);
        }
        if !matches!(cfg.llm.provider.as_str(), "auto" | "openai" | "gemini") {
            cfg.llm.provider = default_llm_provider();
        }
        cfg.copilot.sarcasm_level = cfg.copilot.sarcasm_level.clamp(1, 10);
        cfg.copilot.response_length = normalize_response_length(&cfg.copilot.response_length);
        cfg.tts.backend = normalize_tts_backend(&cfg.tts.backend);
        if cfg.tts.google_voice.trim().is_empty() {
            cfg.tts.google_voice = default_google_voice();
        }
        cfg.tts.google_speaking_rate = cfg.tts.google_speaking_rate.clamp(0.5, 2.0);
        cfg.tts.threads = cfg.tts.threads.clamp(1, 16);
        cfg.tts.volume = cfg.tts.volume.clamp(0.0, 2.0);
        cfg.controls.backend = crate::input::normalize_backend_pref(&cfg.controls.backend);
        cfg.controls.test_delay_ms = cfg.controls.test_delay_ms.clamp(0, 10_000);
        if cfg.uex.base_url.trim().is_empty() {
            cfg.uex.base_url = default_uex_base_url();
        } else {
            cfg.uex.base_url = cfg.uex.base_url.trim().trim_end_matches('/').to_string();
        }
        cfg.uex.price_cache_ttl_mins = cfg.uex.price_cache_ttl_mins.clamp(5, 1440);
        cfg.uex.catalog_cache_ttl_hours = cfg.uex.catalog_cache_ttl_hours.clamp(1, 168);
        cfg.uex.default_star_system = cfg.uex.default_star_system.trim().to_string();
        if cfg.gemini.models.is_empty() {
            cfg.gemini.models = default_models();
        }
        Ok(cfg)
    }

    pub fn save_to_dir(&self, base_dir: &Path) -> Result<()> {
        let cfg_path = base_dir.join("config.toml");
        let text = toml::to_string_pretty(self)?;
        std::fs::write(&cfg_path, text)
            .with_context(|| format!("cannot write {}", cfg_path.display()))?;
        Ok(())
    }

    pub fn resolved_game_log(&self) -> PathBuf {
        if self.pilot.game_log.trim().is_empty() {
            detect_default_game_log()
        } else {
            expand_tilde(self.pilot.game_log.trim())
        }
    }

    pub fn resolved_socket_path(&self, override_path: Option<&Path>) -> PathBuf {
        if let Some(p) = override_path {
            return p.to_path_buf();
        }
        if !self.ipc.socket_path.trim().is_empty() {
            return expand_tilde(self.ipc.socket_path.trim());
        }
        default_socket_path()
    }

    pub fn to_safe(&self, socket_override: Option<&Path>) -> SafeConfig {
        let mut safe_tts = self.tts.clone();
        let has_google_tts_api_key = !safe_tts.google_api_key.trim().is_empty();
        // Privacy invariant: NEVER leak raw Google Cloud TTS API key over IPC!
        safe_tts.google_api_key.clear();

        let mut safe_uex = self.uex.clone();
        let has_uex_api_key = !safe_uex.api_key.trim().is_empty();
        // Privacy invariant: NEVER leak raw UEX Bearer token over IPC!
        safe_uex.api_key.clear();

        SafeConfig {
            pilot: self.pilot.clone(),
            copilot: self.copilot.clone(),
            llm_provider: self.llm.provider.clone(),
            gemini_models: self.gemini.models.clone(),
            has_api_key: !self.gemini.api_key.trim().is_empty(),
            openai_base_url: self.openai.base_url.clone(),
            openai_model: self.openai.model.clone(),
            openai_stt_model: self.openai.stt_model.clone(),
            has_openai_api_key: !self.openai.api_key.trim().is_empty()
                || self.openai.is_local_endpoint(),
            has_google_tts_api_key,
            has_uex_api_key,
            tts: safe_tts,
            ipc: self.ipc.clone(),
            controls: self.controls.clone(),
            uex: safe_uex,
            resolved_game_log: self.resolved_game_log().display().to_string(),
            resolved_socket_path: self.resolved_socket_path(socket_override).display().to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_dotenv_fallback() {
        let tmp = std::env::temp_dir().join(format!("cora_cfg_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(
            tmp.join(".env"),
            "GEMINI_API_KEY=test-key-123\nUEX_API_KEY=uex-secret-token\n",
        )
        .unwrap();

        let mut cfg = AppConfig::default();
        cfg.pilot.name = "Tester".into();
        cfg.copilot.name = "Cora".into();
        cfg.tts.voice = "anna".into();
        cfg.uex.price_cache_ttl_mins = 45;
        cfg.uex.include_illegal = true;
        cfg.save_to_dir(&tmp).unwrap();

        let loaded = AppConfig::load_from_dir(&tmp).unwrap();
        assert_eq!(loaded.pilot.name, "Tester");
        assert_eq!(loaded.copilot.name, "Cora");
        assert_eq!(loaded.tts.voice, "anna");
        assert_eq!(loaded.gemini.api_key, "test-key-123");
        assert_eq!(loaded.uex.api_key, "uex-secret-token");
        assert_eq!(loaded.uex.price_cache_ttl_mins, 45);
        assert!(loaded.uex.include_illegal);
        let safe = loaded.to_safe(None);
        assert!(safe.has_api_key);
        assert!(safe.has_uex_api_key);
        assert!(safe.uex.api_key.is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
