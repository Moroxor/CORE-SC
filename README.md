# Cora-SC — Star Citizen Live AI Co-Pilot

A fast, native AI shipboard computer for **Star Citizen 4.x** (Linux & Windows) — delivered as a **single native Rust binary (`cora-sc`)** with zero Python, zero PyTorch, zero WebView, and zero GPU overhead.

---

## Highlights

- **EAC-Clean Architecture:** Telemetry reads exclusively from Star Citizen's `Game.log` (including `logbackups/` for fleet discovery) — no memory reading, no process injection, no in-game overlay hook. Optional ship control uses clean OS-level virtual keyboard input (Linux Wayland native `/dev/uinput` + `ydotool` fallback + Dry-Run mode; ready for future Windows `SendInput`).
- **Optional Ship Controls & Voice Commands (`controls.toml`):**
  - **Primary via Native LLM Tool-Calling** (`execute_ship_commands` on both OpenAI/Groq **and** Google Gemini) for natural and chained cockpit commands (*"Lower landing gear, request ATC landing permission, and shift shields forward"*).
  - **Local Offline Fast-Path Fallback:** If the LLM is unreachable or rate-limited, a local phrase matcher automatically takes over (supporting compound commands and repeat counts) with immediate local TTS confirmation.
  - **Persistent Native Linux `/dev/uinput` Virtual Keyboard:** **Zero external daemons, <1 ms keystroke latency**, accurate hold durations, and multi-step macros — with automatic `ydotool` fallback and Dry-Run testing mode.
  - **34 Built-In Star Citizen 4.x Actions & Macros:** Landing gear, ATC/Hangar request, Autoland, VTOL, Cruise Control, Coupled/Decoupled, Headlights, Master Mode / Quantum, Flight Ready, Power/Engines/Shields/Weapons toggles, Power Distribution (`F5–F8`), Shield Facings (`KP2/4/5/6/7/8/9`), Radar Ping, Scan/Mining/Salvage modes, Target Ahead, Decoy/Noise countermeasures, plus multi-step macros (*Landing Prep*, *Combat Ready*, *Evasive*) — all customizable directly in the **Controls** tab.
  - **Safety Guards & Audit Log:** Dangerous commands (`self_destruct`, `eject`, `exit_seat`, `Backspace`, `Alt+Y`, long-hold `Y`) are excluded from built-ins and blocked + logged across every execution path when the dangerous-command guard is active. Master toggle, Dry-Run mode, optional pilot-seat check, and dangerous-command lock are all switchable in the GUI.
- **Dual-Backend Speech Synthesis (Google Cloud Chirp 3: HD + Embedded Kyutai Pocket TTS v4.0.1):**
  - **Google Cloud Text-to-Speech (`Chirp 3: HD`, `Neural2`, `WaveNet`):** Default voice `de-DE-Chirp3-HD-Leda` + 24 additional voices with expressive conversational intonation, **0% CPU load**, **0 MB VRAM**, 1M free characters/month (4M for WaveNet), a built-in **monthly safety cap (`tts_usage.json`, default 900,000 chars)** to prevent unexpected billing, and seamless automatic fallback to local Pocket TTS. When Cloud TTS is active at startup, Pocket TTS is loaded lazily only if needed (~120 MB total RAM for GUI + Daemon!).
  - **Embedded Kyutai Pocket TTS v4.0.1 Engine (`xn-ptts`, 100% Local & Offline):** Pure Rust on CPU with **AVX2 INT8 quantization or FP32** (`x86-64-v3`, **0 MB VRAM**), native German (`german_24l` default + 12 additional languages), ~100–200 ms TTFA via lock-free ringbuffer streaming (`cpal`), optional cockpit radio chirp (`radio_beep`).
- **UEX Corp API 2.0 Market, Trade Route & Refinery Integration (`uex_cache/`):**
  - **Full Read-Only Coverage:** Live prices & terminals for **commodities & salvage** (`RMC`, `CMAT`, legal & illegal), **raw mining ores**, **in-game ship purchases/rentals & SCU specs**, **items/components/weapons**, **refinery yield bonuses & methods**, and **quantum/hydrogen fuel**.
  - **Native Multi-Tool Calling (OpenAI/Groq + Gemini):** Ask Cora by voice or chat (*"Where can I sell RMC for the highest price?"*, *"Find the best trade route for my current ship with 500k budget"*, *"Best refinery for Quantanium?"*) — Cora automatically pulls your active ship's SCU capacity from `Game.log` telemetry, speaks a clean headset-friendly summary, and **simultaneously syncs the full interactive table into the `Handel / UEX` GUI tab**.
  - **Zero-Key Public Access + Persistent 30-Minute Cache:** Works out of the box without an API key (optional `UEX_API_KEY` Bearer token supported in `.env` or Settings). Persists market data (default 30 min TTL) and static catalogues (24 h TTL) in `uex_cache/` with automatic stale-cache fallback on rate limits or UEX downtime.
- **Single-Binary Rust (`cora-sc`) + 0-FPS-Idle GUI over Unix Socket:**
  - Clean split between headless background daemon (`cora-sc daemon`) and lightweight native GUI client (`cora-sc gui`) with **7 main tabs** (**Cockpit, Handel / UEX, Steuerung, Flotte, Events, Aussprache, Debug**) plus a **dedicated categorized `⚙ Einstellungen` menu** (6 topic tabs: *Pilot & Log, Co-Pilot, KI-Backend, Sprachausgabe, Schiffssteuerung, UEX Corp*) communicating over NDJSON on `$XDG_RUNTIME_DIR/cora-sc.sock` (Windows: automatic loopback TCP fallback on `127.0.0.1:47831`).
  - **Reactive 0-FPS-Idle Rendering:** Consumes **0% GPU** while idle and only repaints when the daemon pushes a real event or you interact with the window.
- **Multi-Provider LLM Backend with SSE Streaming, Failover & Custom Persona:**
  - Supports **OpenAI-compatible APIs** (**Groq**, **Ollama**, **OpenRouter**, **Cerebras**, **OpenAI**) including pure-Rust multipart **Whisper STT** (`/audio/transcriptions`) **and** the **Google Gemini REST API** (native multimodal audio + 4-model fallback) with automatic cross-provider failover.
  - **Sentence-by-Sentence Streaming Pipeline:** Completed sentences stream straight into TTS and the persistent audio ringbuffer while the LLM is still generating.
  - **Full Persona Control:** Editable **System Prompt (Persona)** field in Settings with `{pilot}`, `{bot}`, `{sarcasm}` placeholders and Load-Default / Reset buttons, plus optional `custom_instructions`, sarcasm slider (`1`–`10`), and selectable **response length** (`short` / `normal` / `detailed`).
- **Star Citizen 4.10 Live Telemetry & Memory Hygiene:**
  - Tracks ship boarding/leaving (multiline ship comms channels), pilot-seat takeover (`GetStarmapRouteSegmentData` + `SetDriver`) & seat exit (`ClearDriver`), Quantum targets, Armistice/Monitored Space, contracts, and mission objectives.
  - **Crash, Quit, Restart & Salvage Hygiene:** Automatically scrubs stale volatile state and conversation turns on CIG Crash Handler, `SystemQuit`, and log truncation/restart; resets Salvage anti-cheat counters after contract completion, and provides a 1-click mute toggle for proactive Salvage-Desync alerts.
- **Two-Stage Pronunciation Dictionary (`pronunciation.toml`) & German Number Normalizer:**
  - 120+ built-in Star Citizen rules (`SCU`, `aUEC`, `RMC`, `CRU-L4`, `CS3`, `400i`, `F7C`, `Gatac Hyun`, …) plus a deterministic **German number-to-word normalizer** (integers, thousands separators, decimals, times, percentages, ranges, multipliers) before local Pocket TTS.
  - Google Cloud TTS uses a clean pass (markdown stripping + your custom user rules only) so Chirp 3: HD pronounces English Star Citizen terms and numbers naturally.
- **Global Push-to-Talk on KDE Plasma / Wayland:** One-liner `cora-sc ctl ptt-toggle` bound to a native desktop shortcut — no X11 keylogger, no focus loss in-game.
- **Automatic Fleet Memory (`fleet.json`):** Scans `Game.log` and `logbackups/` for flown ships, learns live during sessions, and lets you add or hide ships in the Fleet tab.

---

## Architecture

```text
Star Citizen Game.log (Read-Only)
          │
          ▼
┌─────────────────────────────────────────────────────────────┐
│  cora-sc daemon                                             │
│  ├─ Live Game.log Parser (SC 4.10) + Memory Hygiene         │
│  ├─ Fleet Store (fleet.json)                                │
│  ├─ Multi-Provider Brain (Groq/OpenAI/Ollama + Gemini)      │
│  │    └─ Native SSE Multi-Tool Calling + Offline Fast-Path  │
│  ├─ UEX Corp API 2.0 Client + 30-Min Cache + Trade Engine   │
│  ├─ Ship Controls (controls.toml → /dev/uinput | ydotool    │
│  │    | Dry-Run + Safety Guards & Audit Log)                │
│  ├─ Pronunciation Dictionary + Number-to-Word Normalizer    │
│  └─ TTS: Google Cloud Chirp 3 HD (Monthly Cap)              │
│          ⇄ Auto-Fallback: Kyutai Pocket TTS v4.0.1 + cpal   │
└─────────────────────────────┬───────────────────────────────┘
                              │ Unix Socket (NDJSON)
              ┌───────────────┴───────────────┐
              ▼                               ▼
┌──────────────────────────┐    ┌─────────────────────────────┐
│  cora-sc gui             │    │  cora-sc ctl <command>      │
│  0-FPS-Idle egui HUD     │    │  ptt-toggle, action <id>,   │
│  Cockpit · Controls ·    │    │  actions, controls,         │
│  Fleet · Events ·        │    │  salvage-alerts, status …   │
│  Pronunciation ·         │    └─────────────────────────────┘
│  Settings · Debug        │
└──────────────────────────┘
```

---

## Quick Start

### 1. Download a Release (or Build from Source)

Download the archive for your platform from [GitHub Releases](https://github.com/Moroxor/cora-sc/releases) (`cora-sc-<tag>-x86_64-linux.tar.gz` or `cora-sc-<tag>-x86_64-windows.zip`) and optionally verify its checksum against `SHA256SUMS`:

```bash
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf cora-sc-*-x86_64-linux.tar.gz
cd cora-sc-*-x86_64-linux
```

### 2. Create Local Configuration

Personal settings and API keys stay strictly inside local, gitignored files (`config.toml` and `.env`). Copy the provided templates:

```bash
cp config.example.toml config.toml
cp .env.example .env
```

Add your [Google Gemini API Key](https://aistudio.google.com/apikey) and/or a free [Groq API Key](https://console.groq.com/keys) to `.env` — plus an optional Google Cloud Text-to-Speech API Key for **Chirp 3: HD**:

```dotenv
GEMINI_API_KEY=AIza_your-key-here
# Optional (Groq ~200 ms LLM + Whisper STT):
# GROQ_API_KEY=gsk_your-key-here
# Optional (Google Cloud Chirp 3: HD TTS — 1M free chars/month):
# GOOGLE_CLOUD_TTS_API_KEY=AIza_your-cloud-tts-key-here
# Optional (UEX Corp API 2.0 Bearer Token — public read endpoints also work without key):
# UEX_API_KEY=your-uex-bearer-token
```

With the default `provider = "auto"`, Cora-SC prefers OpenAI/Groq when configured and falls back to Gemini automatically — or pick **Groq**, local **Ollama**, or **OpenAI** via 1-click presets in the **Settings** tab, where you can also customize the **System Prompt**, **Response Length**, **TTS backend**, and **Ship Controls**.

> **Configuration lookup order:** `cora-sc` checks the current working directory first (if `config.toml`, `.env`, or `Cargo.toml` is present), then the executable's directory, and finally the platform config directory (e.g. `~/.config/cora-sc/`).

### 3. Launch

```bash
./cora-sc
```

- With a configured **Google Cloud TTS key**, Cora-SC is ready in **<50 ms** without preloading Pocket TTS into RAM.
- In local **Pocket TTS** mode (or on first automatic fallback), Cora-SC downloads the selected model (`german_24l`) and voice weights (`anna`) once from Hugging Face into your local cache.

---

## CLI Reference

| Command | Description |
| --- | --- |
| `cora-sc` | **Auto-start:** Ensures the headless daemon is running and launches the native egui GUI. |
| `cora-sc daemon` | Runs only the headless background daemon (log watcher, brain, controls, TTS, audio, IPC socket). |
| `cora-sc gui` | Launches only the reactive 0-FPS-idle GUI client and connects to the active daemon. |
| `cora-sc ctl status` | Prints daemon, ship telemetry, fleet, TTS (including monthly usage), and ship-controls status. |
| `cora-sc ctl ptt-toggle` | Toggles Push-to-Talk microphone recording (also supports `ptt-start` / `ptt-stop`). |
| `cora-sc ctl say <text>` | Speaks arbitrary text through the daemon's active TTS pipeline. |
| `cora-sc ctl stop-audio` | Immediately aborts active TTS playback. |
| `cora-sc ctl actions` | Lists all available ship control actions, keybinds, and input backend status. |
| `cora-sc ctl action <id> [--repeat N] [--delay-ms MS]` | Triggers a ship action or macro directly via the daemon (e.g. `landing_gear`). |
| `cora-sc ctl controls <on\|off\|dry-run\|live>` | Switches ship input controls or Dry-Run mode on/off from the CLI. |
| `cora-sc ctl uex status\|refresh\|clear-cache` | Inspects, force-refreshes, or clears the local UEX Corp 30-minute market cache. |
| `cora-sc ctl uex price <query> [--category ...] [--system ...]` | Queries live UEX prices (commodities, raw ores, ships, items, refineries, fuel). |
| `cora-sc ctl uex routes [--ship ...] [--scu N] [--budget N] [--from ...]` | Finds top profitable trade routes (defaults to active ship from `Game.log`). |
| `cora-sc ctl salvage-alerts <on\|off>` | Enables or mutes proactive Salvage-Desync voice alerts. |
| `cora-sc ctl reset-salvage` | Manually resets the Salvage anti-cheat loss counter. |
| `cora-sc ctl shutdown` | Cleanly shuts down the daemon (destroying any uinput device and removing the socket). |
| `cora-sc --replay <path>` | Offline replay of a `Game.log` file through the SC 4.10 parser. |
| `cora-sc --bench-tts` | Benchmarks local Pocket TTS (TTFA, total time, audio length, RTF, RMS & peak level). |

Run `cora-sc --help` for global flags such as `--socket <path>`.

---

## Ship Controls & Voice Commands (`controls.toml`)

The **Controls** tab gives you live backend status, all 4 safety toggles, a searchable action catalog, a macro editor, and an **Audit Log**.

- **Linux Wayland Input Backends:**
  - Primary: **persistent virtual keyboard via `/dev/uinput`** (zero external daemons, <1 ms latency). Many distributions (such as Arch/EndeavourOS via `uaccess`) already grant write access to `/dev/uinput` for the active desktop session; otherwise add a udev rule (`KERNEL=="uinput", GROUP="input", MODE="0660"`) or use the automatic **`ydotool` fallback** (when `ydotoold` is running).
  - Use **Dry-Run mode** anytime to test LLM tool-calling and macro timing safely without sending real keystrokes.
- **Keybind & Macro DSL Syntax:**
  - Single tap: `N` (60 ms hold)
  - Chord: `LAlt+N` (80 ms hold)
  - Hold duration: `Hold:B:500` or `Hold:N:1200`
  - Repeat count: `F5*3` or `KP8*2`
  - Multi-step macro: `LAlt+N; wait:250; N; wait:150; L`
- **Safety Guardrails:**
  - Dangerous commands (`self_destruct`, `eject`, `exit_seat`, `Backspace`, `Alt+Y`, long-hold `Y`) are blocked and logged across **all** paths (LLM tool calls, voice/text chat, offline fallback, GUI, CLI) while `block_dangerous` is enabled (default: **on**).
  - Optional **Pilot-Seat Guard** (`require_pilot_seat`): blocks voice/CLI actions unless `Game.log` reports that you are seated in the pilot seat.

---

## Speech Synthesis (Google Cloud Chirp 3: HD & Pocket TTS)

- **Google Cloud Text-to-Speech (recommended for natural intonation):**
  1. Enable the **Cloud Text-to-Speech API** in your Google Cloud project and create an API key.
  2. Paste the key in **Settings → Speech Output → Google Cloud TTS Key** (or set `GOOGLE_CLOUD_TTS_API_KEY=...` in `.env`) and click **Save & Apply**.
  3. **Free Tier & Cost Protection:** Google provides **1,000,000 free characters/month** for **Chirp 3: HD** (`Leda`, `Kore`, `Aoede`, `Zephyr`, …) and **Neural2**, plus **4,000,000 free characters/month** for **WaveNet**. Cora-SC tracks monthly usage locally in `tts_usage.json` and automatically falls back to local **Pocket TTS** once the configurable safety cap (default: `900,000 chars/month`) is reached.
- **Local Kyutai Pocket TTS v4.0.1 (100% Offline & Automatic Fallback):**
  - Supports both **INT8** (faster, smaller) and **FP32** (higher fidelity on modern AVX2 CPUs like Ryzen 5000+).
  - Applies both the regex pronunciation dictionary (`pronunciation.toml`) and the deterministic German number-to-word normalizer immediately before synthesis.

---

## Global Push-to-Talk on KDE Plasma / Wayland

Because Wayland blocks global keyloggers by design, bind `cora-sc ctl ptt-toggle` as a native desktop shortcut:

1. Optionally symlink the binary into `~/.local/bin`:
   ```bash
   mkdir -p ~/.local/bin
   ln -sf /path/to/cora-sc ~/.local/bin/cora-sc
   ```
2. Open **KDE System Settings** → **Keyboard** → **Shortcuts** → **+ Add New** → **Command or Script…**
3. Enter `cora-sc ctl ptt-toggle` *(or the full binary path)*.
4. Assign an unused key — **`F13`–`F24`** (e.g. mapped via mouse/keyboard macro software) or `Pause` work reliably even while Star Citizen runs fullscreen under Wine/XWayland.
5. Press once to start recording (radio chirp, interrupts active TTS); press again to send audio to Whisper/Gemini (+ tool-calling / offline fallback). *(Optional second shortcut: `cora-sc ctl stop-audio`.)*

---

## Pronunciation Dictionary (`pronunciation.toml`)

120+ built-in Star Citizen rules (`SCU`, `aUEC`, `RMC`, `CTD`, `HUR-L1`, `CRU-L4`, `CS1`–`CS5`, `400i`, `F7C`, `Gatac Hyun`, version numbers, units, ships, and locations) are included out of the box. Custom rules take **priority** (and are also applied in Google Cloud TTS mode) and can be managed in the **Pronunciation** tab or directly in `pronunciation.toml`:

```toml
[[rules]]
pattern = "BMM"
replacement = "Banu Merchantman"
is_regex = false
case_sensitive = true
category = "User"
```

Chat history and HUD text always stay untouched.

---

## Building from Source

### Prerequisites

- **Rust Toolchain** (`rustup`, stable with Edition 2024 / Rust 1.85+)
- **x86_64 CPU with AVX2 + FMA (`x86-64-v3`)** — Intel Haswell (4th gen) / AMD Zen or newer (`.cargo/config.toml` enables `-C target-cpu=x86-64-v3` automatically).

### Linux System Dependencies

**Arch Linux / EndeavourOS:**
```bash
sudo pacman -S --needed alsa-lib pkgconf libxkbcommon wayland
```

**Ubuntu / Debian:**
```bash
sudo apt-get update
sudo apt-get install -y libasound2-dev pkg-config libxkbcommon-dev libwayland-dev
```

### Compile

> **Important:** Always build from **inside the project directory** (never with `--manifest-path` from outside) so `.cargo/config.toml` (`-C target-cpu=x86-64-v3`) takes effect for full Pocket TTS SIMD performance.

```bash
git clone https://github.com/Moroxor/cora-sc.git
cd cora-sc
cargo test && cargo build --release
```

The resulting single binary is located at `target/release/cora-sc` (or `target\release\cora-sc.exe` on Windows).

---

## Local Files & Privacy (`.gitignore`)

All personal configs, keys, and local state files stay strictly local and are excluded via `.gitignore`:

- `config.toml` — Pilot name, `game_log` path, persona (`system_prompt`, `custom_instructions`, `sarcasm_level`, `response_length`, `salvage_alerts_enabled`), LLM provider, TTS backend & monthly cap, `[controls]` settings, and IPC socket path.
- `.env` — API keys (`GEMINI_API_KEY`, `GROQ_API_KEY` / `OPENAI_API_KEY`, `GOOGLE_CLOUD_TTS_API_KEY`, optional `UEX_API_KEY`) and optional environment overrides (`SC_GAME_LOG`, `CORA_LLM_PROVIDER`, `CORA_OPENAI_*`, `CORA_GEMINI_MODEL`, `CORA_UEX_BASE_URL`).
- `controls.toml` — Custom ship actions, macros, and overridden default keybinds.
- `pronunciation.toml` — Custom pronunciation rules.
- `fleet.json` — Discovered and manually added fleet data.
- `tts_usage.json` — Local monthly character counter for Google Cloud TTS.
- `uex_cache/` — Local persistent JSON cache for UEX Corp API 2.0 datasets (30 min prices / 24 h catalogues).

---

## License & Acknowledgements

- **Cora-SC** is released under the **MIT License**.
- Embedded local speech synthesis is powered by the official **Kyutai Pocket TTS v4.0.1** Rust implementation ([`xn-ptts`](https://github.com/gabrieldemarmiesse/xn-ptts)), also licensed under the **MIT License**.
- Star Citizen is a registered trademark of Cloud Imperium Rights LLC. This project is an independent, unofficial community tool and is not affiliated with Cloud Imperium Games.
