# CORE-SC — COckpit Runtime & Event-engine for Star Citizen

A fast, native AI cockpit runtime, telemetry event engine, and co-pilot for **Star Citizen 4.x** (Linux & Windows) — delivered as a **single native Rust binary (`core-sc`)** with zero Python, zero PyTorch, zero WebView, and zero idle GPU overhead.

> **Language note:** CORE-SC's GUI labels and built-in default co-pilot persona are currently written in **German**, while the LLM backend, custom persona prompt, Google Cloud Chirp 3: HD voices, and embedded Pocket TTS (`english` + 12 additional languages) work natively in **English** and other languages via **Settings** or `config.toml`.

---

## Highlights

- **EAC-Clean Architecture:** Telemetry reads exclusively from Star Citizen's `Game.log` (including `logbackups/` for fleet discovery) — no memory reading, no process injection, no in-game overlay hooks. Optional ship controls use standard OS-level virtual keyboard input (Linux `/dev/uinput` + `ydotool` fallback + Dry-Run mode).
- **UEX Corp API 2.0 Market, Trade Route & Refinery Integration (`uex_cache/`):**
  - **Full Read-Only Coverage:** Live prices & terminals for **commodities & salvage** (`RMC`, `CMAT`, legal & illegal), **raw mining ores**, **in-game ship purchases/rentals & SCU specs**, **items/components/weapons**, **refinery yield bonuses & methods**, and **quantum/hydrogen fuel**.
  - **Native Multi-Tool Calling (OpenAI/Groq + Google Gemini):** Ask your co-pilot by voice or chat (*"Where can I sell RMC for the highest price?"*, *"Find the best trade route for my current ship with a 500k budget"*, *"Best refinery for Quantanium?"*) — CORE-SC automatically reads your active ship's SCU capacity from `Game.log`, speaks a concise headset-friendly summary, and **simultaneously updates the interactive table in the Trade / UEX tab**.
  - **Zero-Key Public Access + Persistent 30-Minute Cache:** Works out of the box without an API key (optional `UEX_API_KEY` Bearer token supported in `.env` or Settings). Persists market prices (default 30 min TTL) and static catalogues (24 h TTL) locally in `uex_cache/` with automatic stale-cache fallback if UEX is offline or rate-limited.
- **Optional Ship Controls & Voice Commands (`controls.toml`):**
  - **Native LLM Tool-Calling** (`execute_ship_commands` on OpenAI/Groq **and** Google Gemini) for natural and chained cockpit commands (*"Lower landing gear, request ATC landing permission, and shift shields forward"*).
  - **Local Offline Fast-Path Fallback:** If the LLM is unreachable or rate-limited, a local phrase matcher handles common single, chained, and repeated commands with instant local TTS confirmation.
  - **Persistent Native Linux `/dev/uinput` Virtual Keyboard:** **Zero external daemons, <1 ms keystroke latency**, accurate hold durations, and multi-step macros — plus automatic `ydotool` fallback and a safe **Dry-Run** testing mode.
  - **34 Built-In Star Citizen 4.x Actions & Macros:** Landing gear, ATC/Hangar request, Autoland, VTOL, Cruise Control, Coupled/Decoupled, Headlights, Master Mode / Quantum, Flight Ready, Power/Engines/Shields/Weapons toggles, Power Distribution (`F5–F8`), Shield Facings (`KP2/4/5/6/7/8/9`), Radar Ping, Scan/Mining/Salvage modes, Target Ahead, Decoy/Noise countermeasures, and multi-step macros (*Landing Prep*, *Combat Ready*, *Evasive*) — all editable directly in the GUI.
  - **Safety Guards & Audit Log:** Dangerous commands (`self_destruct`, `eject`, `exit_seat`, `Backspace`, `Alt+Y`, long-hold `Y`) are excluded from built-ins and blocked + logged across every execution path while the dangerous-command guard is active. Master toggle, Dry-Run mode, optional pilot-seat guard, and dangerous-command lock are all switchable live.
- **Dual-Backend Speech Synthesis (Google Cloud Chirp 3: HD + Embedded Kyutai Pocket TTS v4.0.1):**
  - **Google Cloud Text-to-Speech (`Chirp 3: HD`, `Neural2`, `WaveNet`):** Expressive conversational intonation, **0% local CPU load**, **0 MB VRAM**, 1M free characters/month (4M for WaveNet), a built-in **monthly safety cap (`tts_usage.json`, default 900,000 chars)** to prevent unexpected billing, and seamless automatic fallback to local Pocket TTS. When Cloud TTS is active at startup, Pocket TTS stays unloaded until needed (~120 MB total RAM for GUI + Daemon).
  - **Embedded Kyutai Pocket TTS v4.0.1 Engine (`xn-ptts`, 100% Local & Offline):** Pure Rust on CPU with **AVX2 INT8 quantization or FP32** (`x86-64-v3`, **0 MB VRAM**), 13 language models (including English, German, French, Spanish, Italian, Portuguese, Dutch), ~100–200 ms time-to-first-audio via lock-free ringbuffer streaming (`cpal`), and optional cockpit radio chirp (`radio_beep`).
- **Single-Binary Rust (`core-sc`) + 0-FPS-Idle GUI over Local IPC:**
  - Clean separation between the headless background daemon (`core-sc daemon`) and the lightweight native `egui` cockpit client (`core-sc gui`) with **7 main tabs** (**Cockpit, Trade / UEX, Controls, Fleet, Events, Pronunciation, Debug**) plus a **dedicated categorized `⚙ Settings` menu** (6 topic tabs: *Pilot & Log, Co-Pilot, LLM Backend, Speech Output, Ship Controls, UEX Corp*) communicating via NDJSON over `$XDG_RUNTIME_DIR/core-sc.sock` (Windows: automatic loopback TCP on `127.0.0.1:47831`).
  - **Reactive 0-FPS-Idle Rendering:** Consumes **0% GPU** while idle and only repaints when the daemon pushes an event or you interact with the window.
- **Multi-Provider LLM Backend with SSE Streaming, Failover & Custom Persona:**
  - Works with **OpenAI-compatible APIs** (**Groq**, **Ollama**, **OpenRouter**, **Cerebras**, **OpenAI**) including pure-Rust multipart **Whisper STT** (`/audio/transcriptions`) **and** the **Google Gemini REST API** (native multimodal audio + 4-model fallback) with automatic cross-provider failover.
  - **Sentence-by-Sentence Streaming Pipeline:** Completed sentences stream straight into TTS and the audio ringbuffer while the LLM is still generating.
  - **Full Persona Control:** Editable **System Prompt** in Settings with `{pilot}`, `{bot}`, `{sarcasm}` placeholders, optional `custom_instructions`, sarcasm slider (`1`–`10`), and selectable **response length** (`short` / `normal` / `detailed`).
- **Star Citizen 4.10 Live Telemetry & Memory Hygiene:**
  - Tracks ship boarding/leaving (multiline ship comms channels), pilot-seat takeover (`GetStarmapRouteSegmentData` + `SetDriver`) & seat exit (`ClearDriver`), Quantum targets, Armistice/Monitored Space, contracts, and mission objectives.
  - Automatically scrubs volatile state and stale conversation turns on CIG Crash Handler, `SystemQuit`, and log truncation/restart; resets Salvage anti-cheat counters after contract completion, and provides a 1-click mute toggle for proactive Salvage-Desync alerts.
- **Two-Stage Pronunciation Dictionary (`pronunciation.toml`) & Number Normalizer:**
  - 130+ built-in Star Citizen rules (`SCU`, `aUEC`, `RMC`, `CMAT`, `TDD`, `HUR-L1`, `CRU-L4`, `CS3`, `400i`, `F7C`, `Quantanium`, …) plus deterministic number normalization for local Pocket TTS.
  - Google Cloud TTS runs a clean pass (Markdown stripping + your custom user rules only) so Chirp 3: HD speaks Star Citizen terms and numbers naturally.
- **Global Push-to-Talk Without Keyloggers:** Trigger `core-sc ctl ptt-toggle` from any Linux desktop shortcut (GNOME, KDE Plasma, Hyprland, Sway) or Windows hotkey tool — no X11 keylogger, no focus loss in-game.
- **Automatic Fleet Memory (`fleet.json`):** Scans `Game.log` and `logbackups/` for flown ships, learns live during sessions, and lets you add or hide ships in the Fleet tab.

---

## Architecture

```text
Star Citizen Game.log (Read-Only)
          │
          ▼
┌───────────────────────────────────────────────────────────────┐
│  core-sc daemon                                               │
│  ├─ Live Game.log Parser (SC 4.10) + Memory Hygiene           │
│  ├─ Fleet Store (fleet.json)                                  │
│  ├─ Multi-Provider Brain (Groq/OpenAI/Ollama + Gemini)        │
│  │    └─ Native SSE Multi-Tool Calling + Offline Fast-Path    │
│  ├─ UEX Corp API 2.0 Client + 30m/24h Cache + Route Optimizer │
│  ├─ Ship Controls (controls.toml → /dev/uinput | ydotool      │
│  │    | Dry-Run + Safety Guards & Audit Log)                  │
│  ├─ Pronunciation Dictionary + Number Normalizer              │
│  └─ TTS: Google Cloud Chirp 3 HD (Monthly Cap)                │
│          ⇄ Auto-Fallback: Kyutai Pocket TTS v4.0.1 + cpal     │
└─────────────────────────────┬─────────────────────────────────┘
                              │ Unix Socket (Linux) / Loopback TCP (Windows)
              ┌───────────────┴────────────────┐
              ▼                                ▼
┌───────────────────────────┐    ┌──────────────────────────────┐
│  core-sc gui              │    │  core-sc ctl <command>       │
│  0-FPS-Idle egui HUD      │    │  ptt-toggle, status,         │
│  Cockpit · Trade / UEX ·  │    │  uex price|routes|refresh,   │
│  Controls · Fleet ·       │    │  action <id>, actions,       │
│  Events · Pronunciation · │    │  controls, salvage-alerts …  │
│  Debug  +  ⚙ Settings     │    └──────────────────────────────┘
└───────────────────────────┘
```

---

## Quick Start (Prebuilt Binary — Recommended)

### System Requirements

- **OS:** 64-bit Linux (Ubuntu/Debian, Fedora, openSUSE, Arch, Mint, Pop!_OS, Bazzite, etc.) or Windows 10/11
- **CPU:** `x86_64` with **AVX2 + FMA (`x86-64-v3`)** — Intel Haswell (4th Gen) / AMD Zen (Ryzen 1000) or newer
- **Linux runtime libraries** (already installed on most desktop systems; install if the prebuilt binary complains about a missing shared library):
  - **Ubuntu / Debian / Linux Mint / Pop!_OS:** `sudo apt install -y libasound2t64 libxkbcommon0 libwayland-client0` *(on Ubuntu 22.04 / Debian 12 use `libasound2` instead of `libasound2t64`)*
  - **Fedora / Nobara:** `sudo dnf install -y alsa-lib libxkbcommon wayland-libs`
  - **openSUSE:** `sudo zypper install -y libasound2 libxkbcommon0 libwayland-client0`
  - **Arch / EndeavourOS / Manjaro:** `sudo pacman -S --needed alsa-lib libxkbcommon wayland`

### 1. Download & Extract

Download the latest archive for your platform from [GitHub Releases](https://github.com/Moroxor/core-sc/releases) (`core-sc-<tag>-x86_64-linux.tar.gz` or `core-sc-<tag>-x86_64-windows.zip`) and optionally verify its checksum against `SHA256SUMS`:

**Linux:**
```bash
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf core-sc-*-x86_64-linux.tar.gz
cd core-sc-*-x86_64-linux
```

**Windows (PowerShell):**
```powershell
Expand-Archive .\core-sc-*-x86_64-windows.zip -DestinationPath .\core-sc
cd .\core-sc\core-sc-*-x86_64-windows
```

### 2. Create Local Configuration

Personal settings and API keys stay strictly inside local, gitignored files (`config.toml` and `.env`). Copy the provided templates:

**Linux:**
```bash
cp config.example.toml config.toml
cp .env.example .env
```

**Windows (PowerShell):**
```powershell
Copy-Item config.example.toml config.toml
Copy-Item .env.example .env
```

Open `.env` in any text editor and add at least one LLM key — [Groq](https://console.groq.com/keys) (fast free tier + Whisper STT) and/or [Google Gemini](https://aistudio.google.com/apikey) — or leave both blank if you want to use local **Ollama**:

```dotenv
GEMINI_API_KEY=AIza_your-key-here
# Optional (Groq ~200 ms LLM + Whisper STT — free tier available):
# GROQ_API_KEY=gsk_your-key-here
# Optional (Google Cloud Chirp 3: HD TTS — 1M free chars/month):
# GOOGLE_CLOUD_TTS_API_KEY=AIza_your-cloud-tts-key-here
# Optional (UEX Corp API 2.0 Bearer Token — public read endpoints work without a key):
# UEX_API_KEY=your-uex-bearer-token
```

### 3. Point CORE-SC to Star Citizen's `Game.log` (If Not Auto-Detected)

CORE-SC automatically checks common Star Citizen installation paths on both Windows and Linux. If you installed Star Citizen in a custom folder or Wine/Lutris/LUG-Helper prefix, set `game_log` in `config.toml` (or later in **⚙ Settings → Pilot & Game.log**):

- **Windows:**
  ```toml
  [pilot]
  game_log = 'C:\Program Files\Roberts Space Industries\StarCitizen\LIVE\Game.log'
  ```
- **Linux (LUG Helper / Lutris / Bottles / Wine):**
  ```toml
  [pilot]
  game_log = "~/Games/star-citizen/drive_c/Program Files/Roberts Space Industries/StarCitizen/LIVE/Game.log"
  ```
  *(For PTU/EPTU, replace `LIVE` with `PTU` or `EPTU`.)*

> **Switching your co-pilot to English:** In `config.toml` (or **⚙ Settings**), set `language = "en"` under `[copilot]`, add an English `system_prompt` (e.g. `"You are {bot}, a sharp AI co-pilot for {pilot} in Star Citizen. Answer concisely in English."`), and pick an English voice (`google_voice = "en-US-Chirp3-HD-Leda"` for Cloud TTS or `language = "english"` + `voice = "alba"` for local Pocket TTS).

> **Configuration lookup order:** `core-sc` checks the current working directory first (if `config.toml`, `.env`, or `Cargo.toml` exists), then the executable's directory, and finally the OS config directory (`~/.config/core-sc/` on Linux, `%APPDATA%\core-sc\` on Windows).

### 4. Launch

**Linux:**
```bash
./core-sc
```

**Windows (PowerShell):**
```powershell
.\core-sc.exe
```

This automatically starts the background daemon and opens the native Cockpit window.
- With a **Google Cloud TTS key**, CORE-SC starts in **<50 ms** without loading Pocket TTS into RAM.
- In local **Pocket TTS** mode (or on first automatic fallback), CORE-SC downloads the configured model and voice weights once from Hugging Face into your local cache (`~/.cache/huggingface/`).
- Verify everything from a second terminal anytime: `./core-sc ctl status`.

---

## Building from Source (All Linux Distros & Windows)

### 1. Install the Rust Toolchain via `rustup`

> **Important for Ubuntu / Debian / Mint / Fedora users:** Do **not** install `rustc` from your distro's package manager (`apt install rustc` is usually too old). CORE-SC uses **Rust Edition 2024**, which requires **Rust 1.85 or newer**.

**Linux:**
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
rustc --version   # should be >= 1.85.0
```

**Windows:**
1. Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) and select the **"Desktop development with C++"** workload.
2. Download and run `rustup-init.exe` from [rustup.rs](https://rustup.rs/), then open a new PowerShell window.

### 2. Install Build Dependencies (Linux Only)

Pick your distribution:

**Ubuntu / Debian / Linux Mint / Pop!_OS:**
```bash
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libasound2-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
```

**Fedora / Nobara / RHEL-based:**
```bash
sudo dnf install -y gcc pkgconf-pkg-config alsa-lib-devel libxkbcommon-devel wayland-devel mesa-libGL-devel
```

**openSUSE Tumbleweed / Leap:**
```bash
sudo zypper install -y gcc pkg-config alsa-devel libxkbcommon-devel wayland-devel Mesa-libGL-devel
```

**Arch Linux / EndeavourOS / Manjaro / CachyOS:**
```bash
sudo pacman -S --needed base-devel alsa-lib pkgconf libxkbcommon wayland
```

*(On immutable distros such as **Bazzite / SteamOS / Fedora Silverblue**, build inside a `distrobox` / `toolbox` container or simply download the prebuilt Linux release binary above.)*

### 3. Clone, Test & Compile

> **Important:** Always run `cargo` from **inside the cloned repository directory** (never with `--manifest-path` from outside) so `.cargo/config.toml` (`-C target-cpu=x86-64-v3`) is applied for full Pocket TTS AVX2/INT8 speed.

```bash
git clone https://github.com/Moroxor/core-sc.git
cd core-sc
cargo test && cargo build --release
```

The single native binary is created at:
- **Linux:** `target/release/core-sc`
- **Windows:** `target\release\core-sc.exe`

---

## UEX Corp API 2.0 (Live Prices, Trade Routes & Refineries)

CORE-SC connects directly to the public read-only **UEX Corp API 2.0** (`https://api.uexcorp.space/2.0`, official mirror `https://api.uexcorp.uk/2.0`) — **no API key required** (an optional `UEX_API_KEY` Bearer token can be added in `.env` or **⚙ Settings → UEX Corp**).

- **Lazy Loading & Local Caching (`uex_cache/`):** Zero network calls on daemon startup. Market prices refresh lazily every **30 minutes** (configurable 5–1440 min) and static catalogues (commodities, terminals, ships, refinery methods) every **24 hours**. If UEX is unreachable or rate-limited, CORE-SC falls back to your cached disk snapshot automatically.
- **Voice & Chat Integration:** Just ask naturally — e.g.:
  - *"Where do I get the best sell price for RMC in Stanton?"*
  - *"Find the top 3 trade routes for my ship with 200k budget, no outposts."*
  - *"Where can I buy a Drake Cutlass Black in-game and how much is it?"*
  - *"Which refinery gives the best bonus for Quantanium?"*
- **Live GUI Sync:** Every voice/chat UEX lookup automatically populates the interactive table in the **Trade / UEX** tab so you can read exact terminals, stock/demand, investment, profit, and ROI at a glance.
- **CLI Usage:**
  ```bash
  ./core-sc ctl uex status
  ./core-sc ctl uex refresh
  ./core-sc ctl uex price RMC --system Stanton
  ./core-sc ctl uex price --category ship "Cutlass Black"
  ./core-sc ctl uex price --category refinery Quantanium
  ./core-sc ctl uex routes --budget 250000 --system Stanton --no-outposts
  ```

---

## Ship Controls & Linux `/dev/uinput` Setup (Optional)

> **Optional feature:** Telemetry, Voice/Chat, TTS, Fleet tracking, and UEX Corp all work **100% without** `/dev/uinput`. Only complete the permission step below if you want CORE-SC to press cockpit keybinds inside Star Citizen on Linux.

### Linux `/dev/uinput` Permissions (Ubuntu, Debian, Fedora, openSUSE, etc.)

While Arch/EndeavourOS often grants active desktop users access to `/dev/uinput` automatically via `uaccess`, **Ubuntu, Debian, Mint, Fedora, and openSUSE** typically restrict `/dev/uinput` to `root` by default. Enable clean non-root access once:

```bash
# 1. Load the uinput kernel module now and automatically on boot
sudo modprobe uinput
echo "uinput" | sudo tee /etc/modules-load.d/uinput.conf

# 2. Allow members of the 'input' group to use /dev/uinput
echo 'KERNEL=="uinput", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"' \
  | sudo tee /etc/udev/rules.d/99-core-sc-uinput.rules

# 3. Add your user to the 'input' group and reload udev rules
sudo usermod -aG input "$USER"
sudo udevadm control --reload-rules
sudo udevadm trigger
```

**Log out and back in** (or reboot) for the new `input` group membership to take effect, then verify with:

```bash
ls -l /dev/uinput        # should show: crw-rw---- 1 root input ...
./core-sc ctl actions    # should report /dev/uinput ready ("bereit")
```

- **Fallback & Safe Testing:** If `/dev/uinput` is unavailable, CORE-SC can fall back to `ydotool` (when `ydotoold` is running), or you can enable **Dry-Run mode** in the **Controls** tab to test voice commands and macros safely without sending real keystrokes.
- **Keybind & Macro DSL (`controls.toml`):**
  - Single tap: `N` (60 ms hold)
  - Chord: `LAlt+N` (80 ms hold)
  - Hold duration: `Hold:B:500` or `Hold:N:1200`
  - Repeat count: `F5*3` or `KP8*2`
  - Multi-step macro: `LAlt+N; wait:250; N; wait:150; L`
- **Safety Guardrails:**
  - Dangerous commands (`self_destruct`, `eject`, `exit_seat`, `Backspace`, `Alt+Y`, long-hold `Y`) are blocked and recorded in the Audit Log across **all** paths while `block_dangerous` is enabled (default: **on**).
  - Optional **Pilot-Seat Guard** (`require_pilot_seat`): blocks voice/CLI ship actions unless `Game.log` confirms you are seated in the pilot seat.

---

## Global Push-to-Talk Shortcuts (Linux & Windows)

Wayland blocks global keyloggers by design, so bind `core-sc ctl ptt-toggle` as a native shortcut in your desktop environment. Press once to start recording (radio chirp, interrupts active TTS); press again to send audio. *(Optional second shortcut: `core-sc ctl stop-audio`.)*

First, optionally symlink the binary into your `PATH` (Linux):

```bash
mkdir -p ~/.local/bin
ln -sf /full/path/to/core-sc ~/.local/bin/core-sc
```

### GNOME (Ubuntu / Fedora / Pop!_OS Default)
1. Open **Settings** → **Keyboard** → **Keyboard Shortcuts** → **View and Customize Shortcuts** → **Custom Shortcuts**.
2. Click **+** (Add Shortcut):
   - **Name:** `CORE-SC Push-to-Talk`
   - **Command:** `/home/<your-user>/.local/bin/core-sc ctl ptt-toggle` *(full path recommended on GNOME)*
   - **Shortcut:** Assign an unused key such as `Pause`, `Scroll Lock`, or `F13`–`F24` (mapped via mouse/keyboard software).

### KDE Plasma (Wayland / X11)
1. Open **System Settings** → **Keyboard** → **Shortcuts** → **+ Add New** → **Command or Script…**
2. Enter `core-sc ctl ptt-toggle` *(or the full path to the binary)*.
3. Assign an unused key (`F13`–`F24` or `Pause` work reliably even while Star Citizen runs fullscreen under Wine/XWayland).

### Hyprland / Sway
Add to `~/.config/hypr/hyprland.conf` (or `~/.config/sway/config`):
```ini
# Hyprland
bind = , F13, exec, ~/.local/bin/core-sc ctl ptt-toggle
# Sway
# bindsym F13 exec ~/.local/bin/core-sc ctl ptt-toggle
```

### Windows 10 / 11
- Use the **Push-to-Talk** button directly in the GUI, **or** bind a global hotkey with [AutoHotkey v2](https://www.autohotkey.com/) / Stream Deck / mouse software:
  ```ahk
  ; AutoHotkey v2 example (F13 toggles CORE-SC Push-to-Talk without stealing focus)
  F13::Run('"C:\path\to\core-sc.exe" ctl ptt-toggle', , "Hide")
  ```

---

## Speech Synthesis (Google Cloud Chirp 3: HD & Pocket TTS)

- **Google Cloud Text-to-Speech (recommended for natural intonation):**
  1. Enable the **Cloud Text-to-Speech API** in a Google Cloud project and create an API key.
  2. Paste the key in **⚙ Settings → Speech Output → Google Cloud TTS Key** (or set `GOOGLE_CLOUD_TTS_API_KEY=...` in `.env`) and save.
  3. **Free Tier & Cost Protection:** Google includes **1,000,000 free characters/month** for **Chirp 3: HD** and **Neural2**, plus **4,000,000 free characters/month** for **WaveNet**. CORE-SC tracks monthly usage locally in `tts_usage.json` and automatically switches to local **Pocket TTS** once your configured cap (default `900,000 chars/month`) is reached.
- **Local Kyutai Pocket TTS v4.0.1 (100% Offline & Automatic Fallback):**
  - Supports **INT8** (faster, smaller) and **FP32** (higher fidelity on modern AVX2 CPUs).
  - Applies both the pronunciation dictionary (`pronunciation.toml`) and number normalization before synthesis.

---

## Pronunciation Dictionary (`pronunciation.toml`)

130+ built-in Star Citizen rules (`SCU`, `aUEC`, `RMC`, `CMAT`, `TDD`, `CTD`, `HUR-L1`, `CRU-L4`, `CS1`–`CS5`, `400i`, `F7C`, `Quantanium`, `Laranite`, version numbers, ships, and locations) are included out of the box. Custom rules take **priority** (and are also applied in Google Cloud TTS mode) and can be managed in the **Pronunciation** tab or directly in `pronunciation.toml`:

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

## CLI Reference

| Command | Description |
| --- | --- |
| `core-sc` | **Auto-start:** Ensures the headless daemon is running and launches the native `egui` GUI. |
| `core-sc daemon` | Runs only the headless background daemon (log watcher, brain, UEX, controls, TTS, audio, IPC). |
| `core-sc gui` | Launches only the reactive 0-FPS-idle GUI client and connects to the active daemon. |
| `core-sc ctl status` | Prints daemon, ship telemetry, fleet, UEX cache, TTS (including monthly usage), and controls status. |
| `core-sc ctl ptt-toggle` | Toggles Push-to-Talk microphone recording (also supports `ptt-start` / `ptt-stop`). |
| `core-sc ctl say <text>` | Speaks arbitrary text through the daemon's active TTS pipeline. |
| `core-sc ctl stop-audio` | Immediately aborts active TTS playback. |
| `core-sc ctl uex status\|refresh\|clear-cache` | Inspects, force-refreshes, or clears the local UEX Corp 30-minute market cache. |
| `core-sc ctl uex price <query> [--category ...] [--system ...] [--limit N]` | Queries live UEX prices (`commodity`, `raw`, `ship`/`vehicle_buy`, `vehicle_rent`, `vehicle_info`, `item`, `refinery`, `fuel`). |
| `core-sc ctl uex routes [--ship ...] [--scu N] [--budget N] [--from ...] [--no-outposts] [--limit N]` | Finds top profitable trade routes (defaults to active ship from `Game.log`). |
| `core-sc ctl actions` | Lists all available ship control actions, keybinds, and input backend status. |
| `core-sc ctl action <id> [--repeat N] [--delay-ms MS]` | Triggers a ship action or macro directly via the daemon (e.g. `landing_gear`). |
| `core-sc ctl controls <on\|off\|dry-run\|live>` | Switches ship input controls or Dry-Run mode on/off from the CLI. |
| `core-sc ctl salvage-alerts <on\|off>` | Enables or mutes proactive Salvage-Desync voice alerts. |
| `core-sc ctl reset-salvage` | Manually resets the Salvage anti-cheat loss counter. |
| `core-sc ctl shutdown` | Cleanly shuts down the daemon (destroying any uinput device and removing the socket). |
| `core-sc --replay <path>` | Offline replay of a `Game.log` file through the SC 4.10 parser. |
| `core-sc --bench-tts` | Benchmarks local Pocket TTS (TTFA, total time, audio length, RTF, RMS & peak level). |

Run `core-sc --help` for global flags such as `--socket <path>`.

---

## Troubleshooting

- **Build fails with `edition 2024 is unstable / not supported`:** Your distro's `rustc` is older than Rust 1.85. Install Rust via [`rustup`](https://rustup.rs/) and make sure `$HOME/.cargo/bin` comes before `/usr/bin` in your `PATH`.
- **No audio or microphone not detected on Linux:** Make sure PipeWire's ALSA compatibility layer is installed (`pipewire-alsa` / `pipewire-pulse` on Ubuntu/Fedora/Arch) so `cpal` can open your default input/output device. Test audio synthesis with `./core-sc --bench-tts`.
- **GUI fails to open over Wayland/X11:** Ensure OpenGL drivers (`mesa`) and `libxkbcommon` are installed. On Nvidia + Wayland setups with driver quirks, try forcing XWayland with `WINIT_UNIX_BACKEND=x11 ./core-sc`.
- **`/dev/uinput` permission denied:** Verify `groups` lists `input` (you must log out and back in after `sudo usermod -aG input "$USER"`), check `ls -l /dev/uinput`, or switch the controls backend to `dry_run` / `ydotool` in **⚙ Settings → Ship Controls**.
- **Telemetry shows "Waiting for Game.log" / empty ship state:** Check the detected path via `./core-sc ctl status` and set `pilot.game_log` in `config.toml` (or **⚙ Settings → Pilot & Game.log**) to your exact Star Citizen `LIVE/Game.log` file. You can test any log offline with `./core-sc --replay /path/to/Game.log`.

---

## Local Files & Privacy (`.gitignore`)

All personal configs, API keys, and local state files stay strictly on your machine and are excluded via `.gitignore`:

- `config.toml` — Pilot name, `game_log` path, persona (`system_prompt`, `custom_instructions`, `sarcasm_level`, `response_length`), LLM provider, TTS backend & monthly cap, `[controls]`, `[uex]`, and IPC socket path.
- `.env` — API keys (`GEMINI_API_KEY`, `GROQ_API_KEY` / `OPENAI_API_KEY`, `GOOGLE_CLOUD_TTS_API_KEY`, optional `UEX_API_KEY`) and optional environment overrides (`SC_GAME_LOG`, `CORE_LLM_PROVIDER`, `CORE_OPENAI_*`, `CORE_GEMINI_MODEL`, `CORE_UEX_BASE_URL`).
- `controls.toml` — Custom ship actions, macros, and overridden default keybinds.
- `pronunciation.toml` — Custom pronunciation rules.
- `fleet.json` — Discovered and manually added fleet data.
- `tts_usage.json` — Local monthly character counter for Google Cloud TTS.
- `uex_cache/` — Local persistent JSON cache for UEX Corp API 2.0 datasets (30 min prices / 24 h catalogues).

---

## License & Acknowledgements

- **CORE-SC** is free software released under the **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](LICENSE)**.
- Embedded local speech synthesis is powered by the official **Kyutai Pocket TTS v4.0.1** Rust implementation ([`xn-ptts`](https://github.com/gabrieldemarmiesse/xn-ptts)), licensed under the **MIT License**.
- Live trading, commodity, ship, item, refinery, and fuel data is provided by the community-driven **[UEX Corp API 2.0](https://uexcorp.space/)**.
- Star Citizen is a registered trademark of Cloud Imperium Rights LLC. This project is an independent, unofficial community tool and is not affiliated with Cloud Imperium Games.
