# Cora-SC — Star Citizen Live AI Co-Pilot

Ein **100 % Read-Only** KI-Bordcomputer für Star Citizen (Linux & Windows) — ausgeliefert als **eine einzige native Rust-Binary (`cora-sc`)** ohne Python, ohne PyTorch, ohne WebView und ohne GPU-Overhead.

---

## Highlights

- **EAC-saubere Architektur:** Telemetrie liest ausschließlich Star Citizens `Game.log` (inkl. `logbackups/` für die Flottenerkennung) — kein Memory-Reading, keine Process-Injection, kein In-Game-Overlay-Hook. Optionale Schiffssteuerung erfolgt sauber über das Betriebssystem (Linux Wayland natives `/dev/uinput` + `ydotool`-Fallback + Dry-Run-Modus).
- **Optionale Sprachbefehle & LLM-Tool-Calling (`controls.toml`):**
  - **Primär per LLM Tool-Calling** (OpenAI/Groq **und** Google Gemini) für natürliche & kombinierte Cockpit-Befehle (*„Fahrwerk raus, Landeerlaubnis holen und Schilde nach vorne“*).
  - **Lokaler Offline-Fast-Path als Fallback:** Sollte das LLM nicht erreichbar sein, greift automatisch ein lokaler Phrasen-Matcher mit direkter Pocket-TTS-Bestätigung.
  - **Natives persistentes `/dev/uinput`-Keyboard** unter Linux Wayland (0 externe Daemons, <1 ms Latenz, exakte Hold-Zeiten & mehrstufige Makros) mit `ydotool`-Fallback und Dry-Run-Modus; erweiterbar für Windows `SendInput`.
  - **Sicherheits-Guards & Audit-Log:** Gefährliche Befehle (Self-Destruct, Eject, Exit Seat, `Backspace`, `LAlt+Y`) werden standardmäßig blockiert und lückenlos protokolliert; Master-Schalter, Dry-Run und optionaler Pilotensitz-Check sind direkt im Tab **Steuerung** und in der Topbar umschaltbar.
- **Single-Binary Rust (`cora-sc`):** Null Python, null PyTorch, null Electron/WebView. Alle Komponenten — Log-Parser, Flottengedächtnis, Multi-Provider-LLM-Client (Groq/OpenAI/Ollama + Gemini), Audio-I/O (`cpal`), GUI (`eframe`/`egui`) und TTS-Engine — stecken in einer kompakten nativen Binary.
- **Eingebettete Kyutai Pocket TTS v4.0.1 Engine (`xn-ptts`):**
  - Reines Rust auf der CPU mit **AVX2-INT8-Quantisierung** (`x86-64-v3`) — **0 MB VRAM**.
  - Nativ Deutsch (`german_24l` Standard, weitere Sprachen verfügbar), Standardstimme `anna` (weitere Stimmen wie `cosette`, `estelle`, `alba`, `vera`, `fantine`, `eponine`, `azelma`, `mary`, `jane`, `eve`, `juergen`).
  - **~100 ms TTFA** (Time-to-First-Audio) durch Lock-Free-Ringbuffer-Live-Streaming direkt über PipeWire/ALSA (Linux), WASAPI (Windows) oder CoreAudio (macOS), optional mit dezentem Cockpit-Funkton (`radio_beep`).
- **Daemon + Dummer 0-FPS-Idle-GUI-Client über Unix-Socket:**
  - Saubere Trennung zwischen Hintergrund-Daemon (`cora-sc daemon`) und leichtgewichtigem nativem GUI-Client (`cora-sc gui`) per NDJSON über einen lokalen Unix-Domain-Socket (`$XDG_RUNTIME_DIR/cora-sc.sock` bzw. `/tmp/cora-sc-<user>.sock`; auf Windows automatischer Loopback-TCP-Fallback auf `127.0.0.1:47831`).
  - **Reaktives 0-FPS-Idle-Rendering:** Im Leerlauf verbraucht das Cockpit-Fenster **0 % GPU-Last** und zeichnet nur neu, wenn der Daemon ein neues Event pusht oder du interagierst.
  - Integrierter **Debug-Tab** mit Live-Daemon-Metriken (PID, Uptime, IPC-Zähler, geparste Zeilen/Events, letzter Prompt-Kontext, TTS-Original vs. normalisiert, TTFA/RTF-Messwerte, Log-Inject & Test-Szenarien).
- **Multi-Provider KI-Backend mit SSE-Streaming & Failover:**
  - Unterstützt **OpenAI-kompatible APIs** (z. B. **Groq** für ~200 ms Latenz im Free-Tier, **Ollama** lokal, **OpenRouter**, **Cerebras**, **OpenAI**) samt **Whisper-STT** (`/audio/transcriptions`) **und** die **Google Gemini REST API** (natives Audio-Verständnis + 4-Modell-Fallback).
  - **Satz-für-Satz-Streaming-Pipeline:** Während das LLM noch antwortet, laufen fertige Sätze sofort in Pocket TTS und nahtlos in den permanent offenen Audio-Ringbuffer.
  - **Automatisches Cross-Provider-Failover:** Bei 429/503 oder Timeouts schaltet Cora-SC nahtlos auf das jeweils andere konfigurierte Backend um. 1-Klick-Presets für Groq, Ollama und OpenAI sind direkt im Settings-Tab eingebaut.
- **Globale Push-to-Talk-Hotkeys unter Wayland & KDE:** Dank `cora-sc ctl ptt-toggle` genügt ein nativer Desktop-Kurzbefehl — kein X11-Keylogger, keine Sonderrechte. Audio wird in 16 kHz Mono WAV direkt im RAM aufgezeichnet und direkt an Whisper (Groq/OpenAI) bzw. multimodal an Gemini gesendet.
- **Gedächtnis-Hygiene (Crash-, Quit-, Neustart- & Salvage-Reset):**
  - Erkennt Game-Crashes (CIG Crash Handler), `SystemQuit` sowie Star-Citizen-Neustarts (Log-Truncate / neuer Session-Start) automatisch und bereinigt veraltete Positionen, Schiffe, Pilotensitz-Status, Quantum-Ziele, aktive Missionen, Salvage-Verluste und veraltete Chat-Turns.
  - Nach jedem **abgeschlossenen oder abgebrochenen Auftrag** wird der Salvage-Verlustzähler zusätzlich automatisch zurückgesetzt, damit vergangene Anti-Cheat-/Desync-Drops nicht in den nächsten Auftrag herübergetragen werden.
- **Regex-Aussprache-Wörterbuch (`pronunciation.toml`):** Wandelt Star-Citizen-Abkürzungen (`SCU`, `aUEC`, `RMC`, `CTD`, `CS3`), Lagrange-Punkte (`CRU-L4`, `HUR-L1`), Versionsnummern, Schiffsnamen und englische Gameplay-Begriffe ausschließlich für die Sprachausgabe in saubere deutsche Phonetik um — im Cockpit-HUD bleibt der Originaltext unangetastet.
- **Automatisches Flotten-Gedächtnis (`fleet.json`):** Scannt `Game.log` und `logbackups/` nach geflogenen Schiffen, lernt live dazu und lässt sich über die GUI manuell ergänzen oder filtern.

---

## Architektur

```text
Star Citizen Game.log (Read-Only)
          │
          ▼
┌──────────────────────────────────────────────────────────┐
│  cora-sc daemon                                          │
│  ├─ Live Game.log Parser + Gedächtnis-Hygiene            │
│  ├─ Flotten-Speicher (fleet.json)                        │
│  ├─ Multi-Provider Brain (Groq/OpenAI/Ollama + Gemini)   │
│  ├─ Regex-Aussprache-Wörterbuch (pronunciation.toml)     │
│  └─ Kyutai Pocket TTS v4.0.1 (AVX2-INT8) + cpal Audio    │
└───────────────────────────┬──────────────────────────────┘
                            │ Unix-Socket (NDJSON)
            ┌───────────────┴───────────────┐
            ▼                               ▼
┌────────────────────────┐      ┌──────────────────────────┐
│  cora-sc gui           │      │  cora-sc ctl <befehl>    │
│  0-FPS-Idle egui HUD   │      │  z. B. ptt-toggle für    │
│  + Flotte/Aussprache/  │      │  KDE/Wayland-Hotkeys     │
│    Settings/Debug-Tab  │      └──────────────────────────┘
└────────────────────────┘
```

---

## Schnellstart

### 1. Release herunterladen (oder selbst bauen)

Lade das passende Archiv aus den [GitHub Releases](https://github.com/Moroxor/cora-sc/releases) herunter (`cora-sc-<tag>-x86_64-linux.tar.gz` oder `cora-sc-<tag>-x86_64-windows.zip`) und prüfe optional die Prüfsumme gegen `SHA256SUMS`:

```bash
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf cora-sc-*-x86_64-linux.tar.gz
cd cora-sc-*-x86_64-linux
```

### 2. Konfiguration anlegen

Persönliche Daten und API-Keys bleiben strikt in lokalen, gitignorierten Dateien (`config.toml` und `.env`). Erstelle sie aus den mitgelieferten Vorlagen:

```bash
cp config.example.toml config.toml
cp .env.example .env
```

Trage einen kostenlosen [Groq API Key](https://console.groq.com/keys) (empfohlen: ~200 ms Antwortzeit inkl. Whisper-Large-v3-Turbo) und/oder einen [Google Gemini API Key](https://aistudio.google.com/apikey) in `.env` ein:

```dotenv
GROQ_API_KEY=gsk_dein-key-hier
GEMINI_API_KEY=AIza_dein-key-hier
```

Im Standardmodus `provider = "auto"` bevorzugt Cora-SC das extrem schnelle OpenAI/Groq-Backend (sofern konfiguriert) und nutzt Gemini automatisch als Fallback — oder du wählst per 1-Klick-Preset im **Einstellungen**-Tab direkt **Groq**, lokales **Ollama** oder **OpenAI**.

Passe bei Bedarf Pilotennamen, Co-Pilot-Namen, Sarkasmus-Level (`1`–`10`), TTS-Stimme oder den `Game.log`-Pfad in `config.toml` an (bei leerem `game_log` werden typische Windows- und Linux-Wine/LUG-Helper-Pfade automatisch erkannt).

> **Suchreihenfolge für Konfigurationsdateien:** `cora-sc` nutzt zuerst das aktuelle Arbeitsverzeichnis (sofern dort `config.toml` oder `.env` liegt), sonst das Verzeichnis der Binary und andernfalls den Plattform-Konfigurationsordner (z. B. `~/.config/cora-sc/`). Alle Einstellungen lassen sich auch direkt im **Settings-Tab** der GUI bearbeiten.

### 3. Starten

```bash
./cora-sc
```

Beim ersten Start lädt die eingebettete Kyutai-Pocket-TTS-Engine das gewählte Sprachmodell (Standard: `german_24l`) und die Stimm-Gewichte (`anna`) einmalig automatisch von Hugging Face in den lokalen Cache herunter und führt ein kurzes Warmup durch.

---

## CLI-Übersicht

| Befehl | Beschreibung |
| --- | --- |
| `cora-sc` | **Auto-Start:** Startet den Daemon bei Bedarf im Hintergrund und öffnet direkt die GUI. |
| `cora-sc daemon` | Startet ausschließlich den Hintergrund-Daemon (Log-Watcher, Brain, TTS, Audio, IPC-Socket). |
| `cora-sc gui` | Öffnet ausschließlich den reaktiven 0-FPS-Idle-GUI-Client und verbindet sich zum laufenden Daemon. |
| `cora-sc ctl ptt-toggle` | Schaltet Push-to-Talk per Einzeiler um (Start/Stopp der Mikrofonaufnahme). |
| `cora-sc ctl <befehl>` | Weitere Fernsteuerungsbefehle über IPC (z. B. `status`, `ptt-start`, `ptt-stop`, `send`, `speak`, `stop-audio`, `reset-salvage`, `shutdown`). Siehe `cora-sc ctl --help`. |
| `cora-sc --replay <pfad>` | Spielt eine gespeicherte `Game.log`-Datei offline durch den Parser (ideal zum Prüfen von Events & Gedächtnis-Hygiene). |
| `cora-sc --bench-tts` | Führt einen lokalen Pocket-TTS-Benchmark durch und misst TTFA, Gesamtlaufzeit, Audio-Dauer und Real-Time-Factor (`RTF`). |

Alle globalen Optionen (wie benutzerdefinierter Socket-Pfad oder Konfigurationsverzeichnis) zeigt `cora-sc --help`.

---

## Globales Push-to-Talk unter KDE Plasma / Wayland

Da Wayland Anwendungen aus Sicherheitsgründen keinen globalen Keylogger erlaubt, steuerst du Push-to-Talk sauber über `cora-sc ctl ptt-toggle` als Desktop-Kurzbefehl:

1. **KDE Systemeinstellungen** → **Tastatur** → **Kurzbefehle** öffnen.
2. **Neu hinzufügen** → **Befehl oder Skript…** wählen.
3. Befehl eintragen (Pfad an deine Installation anpassen):
   ```bash
   /pfad/zu/cora-sc ctl ptt-toggle
   ```
4. Gewünschte Taste zuweisen (z. B. eine freie Makro-, Maus- oder Funktionstaste).
5. Einmal drücken → Mikrofonaufnahme startet (Cockpit-Funkton + Live-Pegel); erneut drücken → Aufnahme wird direkt an Gemini gesendet und über Pocket TTS beantwortet.

Dasselbe Prinzip funktioniert unter Hyprland, Sway, GNOME, X11, StreamDeck oder HOTAS-/HOSAS-Tastenbelegungen.

---

## Aussprache-Wörterbuch (`pronunciation.toml`)

Über 100 typische Star-Citizen-Regeln (Abkürzungen wie `SCU`, `aUEC`, `RMC`, `CTD`, Lagrange-Punkte wie `HUR-L1`/`CRU-L4`, CrimeStat `CS1`–`CS5`, Versionsnummern, Einheiten, Schiffe, Hersteller & Orte) sind bereits fest eingebaut.

Eigene Regeln haben **Vorrang** vor den eingebauten Regeln und werden in `pronunciation.toml` (gitignored) gespeichert — entweder komfortabel im **Aussprache-Tab** der GUI (inkl. Live-Vorschau & Hörtest) oder direkt in der Datei:

```toml
[[rules]]
pattern = "BMM"
replacement = "Banu Mörtschäntmän"
is_regex = false
case_sensitive = true
category = "Benutzer"

[[rules]]
pattern = '(?i)\bPYR-L(\d+)\b'
replacement = "Peiro L $1"
is_regex = true
case_sensitive = false
category = "Benutzer"
```

Die Umwandlung greift **ausschließlich unmittelbar vor der TTS-Synthese** — Chat-Verlauf und Cockpit-HUD bleiben immer originalgetreu.

---

## Selbst bauen (From Source)

### Voraussetzungen

- **Rust Toolchain** (`rustup`, stable mit Edition 2024 / Rust 1.85+)
- **x86_64-CPU mit AVX2 + FMA (`x86-64-v3`)** — Intel Haswell (4. Gen.) / AMD Zen oder neuer (`.cargo/config.toml` aktiviert `-C target-cpu=x86-64-v3` automatisch für maximale INT8-TTS-Geschwindigkeit).

### System-Pakete (Linux)

**Arch Linux / EndeavourOS:**
```bash
sudo pacman -S --needed alsa-lib pkgconf libxkbcommon wayland
```

**Ubuntu / Debian:**
```bash
sudo apt-get update
sudo apt-get install -y libasound2-dev pkg-config libxkbcommon-dev libwayland-dev
```

### Kompilieren

```bash
git clone https://github.com/Moroxor/cora-sc.git
cd cora-sc
cargo build --release
```

Die fertige Single-Binary liegt anschließend unter `target/release/cora-sc` (bzw. `target\release\cora-sc.exe` unter Windows).

---

## Konfiguration im Überblick (`config.toml` & `.env`)

- `config.toml` — Pilotenname, `game_log`-Pfad, Co-Pilot-Name, Sarkasmus-Level (`1`–`10`), Proaktivität & Cooldown, optionale `custom_instructions`, `[llm]`-Provider-Auswahl (`auto` / `openai` / `gemini`), `[openai]`-Endpunkt/Modelle (Groq, Ollama, OpenAI, Whisper STT), Gemini-Modellliste, TTS-Einstellungen (`language`, `voice`, `threads`, `quantize`, `volume`, `radio_beep`) sowie optionaler `ipc.socket_path`.
- `.env` — Hält `GROQ_API_KEY` / `OPENAI_API_KEY` und/oder `GEMINI_API_KEY` (werden automatisch geladen, falls die Keys in `config.toml` leer sind). Optional können auch `SC_GAME_LOG`, `CORA_LLM_PROVIDER`, `CORA_OPENAI_BASE_URL`, `CORA_OPENAI_MODEL`, `CORA_OPENAI_STT_MODEL` und `CORA_GEMINI_MODEL` per Umgebungsvariable gesetzt werden.
- Lokale Nutzerdateien (`config.toml`, `.env`, `fleet.json`, `pronunciation.toml`) sind in `.gitignore` ausgeschlossen und werden niemals versehentlich ins Repository committet.

---

## Lizenz & Danksagung

- **Cora-SC** steht unter der **MIT-Lizenz**.
- Die eingebettete Sprachsynthese basiert auf der offiziellen **Kyutai Pocket TTS v4.0.1** Rust-Implementierung ([`xn-ptts`](https://github.com/gabrieldemarmiesse/xn-ptts)), ebenfalls lizenziert unter der **MIT-Lizenz**.
- Star Citizen ist eine eingetragene Marke von Cloud Imperium Rights LLC. Dieses Projekt ist ein unabhängiges, inoffizielles Community-Tool und steht in keiner Verbindung zu Cloud Imperium Games.
