# Cora-SC — Star Citizen Live AI Co-Pilot

Ein schneller, nativer KI-Bordcomputer für **Star Citizen 4.x** (Linux & Windows) — ausgeliefert als **eine einzige native Rust-Binary (`cora-sc`)** ohne Python, ohne PyTorch, ohne WebView und ohne GPU-Overhead.

---

## Highlights

- **EAC-saubere Architektur:** Telemetrie liest ausschließlich Star Citizens `Game.log` (inkl. `logbackups/` für die Flottenerkennung) — kein Memory-Reading, keine Process-Injection, kein In-Game-Overlay-Hook. Optionale Schiffssteuerung erfolgt sauber auf Betriebssystem-Ebene (Linux Wayland natives `/dev/uinput` + `ydotool`-Fallback + Dry-Run-Modus; vorbereitet für Windows `SendInput`).
- **Optionale Schiffssteuerung & Sprachbefehle (`controls.toml`):**
  - **Primär per nativem LLM Tool-Calling** (`execute_ship_commands` auf OpenAI/Groq **und** Google Gemini) für natürliche & kombinierte Cockpit-Befehle (*„Fahrwerk raus, Landeerlaubnis holen und Schilde nach vorne“*).
  - **Lokaler Offline-Fast-Path als Fallback:** Ist das LLM nicht erreichbar oder rate-limitiert, greift automatisch ein lokaler Phrasen-Matcher (inkl. Kombi-Befehlen & Wiederholungszahlen) mit direkter lokaler TTS-Bestätigung.
  - **Natives persistentes `/dev/uinput`-Keyboard** unter Linux Wayland (**0 externe Daemons, <1 ms Latenz**, exakte Hold-Zeiten & mehrstufige Makros) mit `ydotool`-Fallback und Dry-Run-Testmodus.
  - **34 Star-Citizen-4.x-Standardaktionen & Makros** (Fahrwerk, ATC/Hangar, Autoland, VTOL, Tempomat, Coupled/Decoupled, Scheinwerfer, Master Mode / Quantum, Flight Ready, Strom/Triebwerke/Schilde/Waffen, Energieverteilung `F5–F8`, Schildausrichtung `KP2/4/5/6/7/8/9`, Radar-Ping, Scan/Mining/Salvage, Zielerfassung, Decoy/Noise + *Landeanflug*, *Gefechtsbereitschaft*, *Fluchtmodus*) — alle im Tab **Steuerung** frei anpassbar.
  - **Sicherheits-Guards & Audit-Log:** Gefährliche Befehle (Self-Destruct, Eject, Exit Seat, `Backspace`, `Alt+Y`, langes `Y`) sind aus den Standardaktionen ausgeschlossen und werden bei jedem Versuch blockiert und lückenlos protokolliert. Master-Schalter, Dry-Run, optionaler Pilotensitz-Check und Gefahr-Sperre sind jederzeit in der GUI umschaltbar.
- **Zweistufige Sprachausgabe (Google Cloud Chirp 3: HD + eingebettetes Kyutai Pocket TTS v4.0.1):**
  - **Google Cloud Text-to-Speech (`Chirp 3: HD`, `Neural2`, `WaveNet`):** Standardstimme `de-DE-Chirp3-HD-Leda` + 24 weitere deutsche Stimmen mit natürlicher Gesprächs-Betonung, **0 % CPU-Last**, **0 MB VRAM**, 1 Mio. freie Zeichen/Monat (WaveNet: 4 Mio.), eingebautem **Monats-Schutzlimit (`tts_usage.json`, Standard 900.000 Zeichen)** gegen Überraschungsrechnungen und automatischem Lazy-Fallback auf Pocket TTS (im Cloud-Modus wird Pocket TTS beim Start gar nicht erst in den RAM geladen → ~120 MB Gesamt-RAM!).
  - **Eingebettete Kyutai Pocket TTS v4.0.1 Engine (`xn-ptts`, 100 % lokal & offline):** Reines Rust auf der CPU mit **AVX2-INT8-Quantisierung oder FP32** (`x86-64-v3`, **0 MB VRAM**), nativ Deutsch (`german_24l` Standard + 12 weitere Sprachmodelle), ~100–200 ms TTFA über Lock-Free-Ringbuffer-Streaming (`cpal`), optional mit Cockpit-Funkton (`radio_beep`).
- **Single-Binary Rust (`cora-sc`) + 0-FPS-Idle-GUI über Unix-Socket:**
  - Saubere Trennung zwischen Hintergrund-Daemon (`cora-sc daemon`) und leichtgewichtigem nativem GUI-Client (`cora-sc gui`) mit **7 Tabs** (**Cockpit, Steuerung, Flotte, Events, Aussprache, Einstellungen, Debug**) per NDJSON über `$XDG_RUNTIME_DIR/cora-sc.sock` (Windows: Loopback-TCP `127.0.0.1:47831`).
  - **Reaktives 0-FPS-Idle-Rendering:** Im Leerlauf verbraucht das Cockpit-Fenster **0 % GPU-Last** und zeichnet ausschließlich bei echten Daemon-Events oder Nutzerinteraktion neu.
- **Multi-Provider KI-Backend mit SSE-Streaming, Failover & anpassbarer Persona:**
  - Unterstützt **OpenAI-kompatible APIs** (**Groq**, **Ollama**, **OpenRouter**, **Cerebras**, **OpenAI**) samt reinem Rust-Multipart-**Whisper-STT** (`/audio/transcriptions`) **und** die **Google Gemini REST API** (natives Audio-Verständnis + 4-Modell-Fallback) inkl. automatischem Cross-Provider-Failover.
  - **Satz-für-Satz-Streaming-Pipeline:** Fertige Sätze laufen sofort in die TTS-Engine und nahtlos in den permanent offenen Audio-Ringbuffer.
  - **Volle Persona-Kontrolle:** Frei editierbarer **System-Prompt (Persona)** mit Platzhaltern (`{pilot}`, `{bot}`, `{sarcasm}`), Vorlage-/Reset-Buttons, `custom_instructions`, Sarkasmus-Slider (`1`–`10`) und konfigurierbarer **Antwortlänge** (`Kurz` / `Normal` / `Ausführlich`).
- **Star Citizen 4.10 Live-Telemetrie & Gedächtnis-Hygiene:**
  - Erkennt Schiff-Betreten/-Verlassen (mehrzeilige Ship-Comms-Channels), Pilotensitz-Übernahme (`GetStarmapRouteSegmentData` + `SetDriver`) und Ausstieg (`ClearDriver`), Quantum-Routen, Armistice/Monitored Space, Aufträge & Missionsziele.
  - **Crash-, Quit-, Neustart- & Salvage-Hygiene:** Bereinigt veraltete Telemetrie und Chat-Kontext automatisch bei Crash Handler, `SystemQuit` und Log-Neustart; Salvage-Desync-Zähler wird nach Missionsende automatisch zurückgesetzt, und proaktive Salvage-Warn-Ansagen lassen sich per 1-Klick-Schalter (**Ansage**) im Cockpit stummschalten.
- **Zweistufiges Aussprache-Wörterbuch (`pronunciation.toml`) & deutscher Zahlen-Normalisierer:**
  - Über 120 eingebaute Star-Citizen-Regeln (`SCU`, `aUEC`, `RMC`, `CRU-L4`, `CS3`, `400i`, `F7C`, `Gatac Hyun`, …) plus ein deterministischer **deutscher Zahlen-zu-Wort-Normalisierer** (Zahlen, Tausenderpunkte, Dezimalzahlen, Uhrzeiten, Prozente, Bereiche, Multiplikatoren) für Pocket TTS.
  - Google Cloud TTS nutzt einen schlanken Cloud-Pfad (Markdown-Filter + deine eigenen Benutzerregeln), damit Chirp 3: HD englische SC-Begriffe und Zahlen nativ betont.
- **Globales Push-to-Talk unter KDE Plasma / Wayland:** Einzeiler `cora-sc ctl ptt-toggle` als nativer Desktop-Kurzbefehl — kein Keylogger, kein Fokusverlust im Spiel.
- **Automatisches Flotten-Gedächtnis (`fleet.json`):** Scannt `Game.log` und `logbackups/` nach geflogenen Schiffen, lernt live dazu und lässt sich im Flotten-Tab pflegen.

---

## Architektur

```text
Star Citizen Game.log (Read-Only)
          │
          ▼
┌─────────────────────────────────────────────────────────────┐
│  cora-sc daemon                                             │
│  ├─ Live Game.log Parser (SC 4.10) + Gedächtnis-Hygiene     │
│  ├─ Flotten-Speicher (fleet.json)                           │
│  ├─ Multi-Provider Brain (Groq/OpenAI/Ollama + Gemini)      │
│  │    └─ Natives SSE Tool-Calling + Offline-Fast-Path       │
│  ├─ Schiffssteuerung (controls.toml → /dev/uinput | ydotool │
│  │    | Dry-Run + Sicherheits-Guards & Audit-Log)           │
│  ├─ Aussprache-Wörterbuch + DE-Zahlen-Normalisierer         │
│  └─ TTS: Google Cloud Chirp 3 HD (Monats-Cap)               │
│          ⇄ Auto-Fallback: Kyutai Pocket TTS v4.0.1 + cpal   │
└─────────────────────────────┬───────────────────────────────┘
                              │ Unix-Socket (NDJSON)
              ┌───────────────┴───────────────┐
              ▼                               ▼
┌──────────────────────────┐    ┌─────────────────────────────┐
│  cora-sc gui             │    │  cora-sc ctl <befehl>       │
│  0-FPS-Idle egui HUD     │    │  ptt-toggle, action <id>,   │
│  Cockpit · Steuerung ·   │    │  actions, controls,         │
│  Flotte · Events ·       │    │  salvage-alerts, status …   │
│  Aussprache · Settings · │    └─────────────────────────────┘
│  Debug                   │
└──────────────────────────┘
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

Persönliche Daten und API-Keys bleiben strikt in lokalen, gitignorierten Dateien (`config.toml` und `.env`). Erstelle sie aus den Vorlagen:

```bash
cp config.example.toml config.toml
cp .env.example .env
```

Trage deinen [Google Gemini API Key](https://aistudio.google.com/apikey) und/oder einen kostenlosen [Groq API Key](https://console.groq.com/keys) in `.env` ein — optional auch deinen Google Cloud Text-to-Speech API Key für **Chirp 3: HD**:

```dotenv
GEMINI_API_KEY=AIza_dein-key-hier
# Optional (Groq ~200 ms + Whisper STT):
# GROQ_API_KEY=gsk_dein-key-hier
# Optional (Google Cloud Chirp 3 HD TTS — 1 Mio. Zeichen/Monat kostenlos):
# GOOGLE_CLOUD_TTS_API_KEY=AIza_dein-cloud-tts-key-hier
```

Im Standardmodus `provider = "auto"` bevorzugt Cora-SC OpenAI/Groq (sofern konfiguriert) und nutzt Gemini automatisch als Fallback — alle Einstellungen (inkl. 1-Klick-Presets für **Groq**, **Ollama** und **OpenAI**, **System-Prompt**, **Antwortlänge**, **TTS-Backend** und **Schiffssteuerung**) lassen sich auch direkt im Tab **Einstellungen** der GUI bearbeiten.

> **Suchreihenfolge für Konfigurationsdateien:** `cora-sc` nutzt zuerst das aktuelle Arbeitsverzeichnis (sofern dort `config.toml`, `.env` oder `Cargo.toml` liegt), sonst das Verzeichnis der Binary und andernfalls den Plattform-Konfigurationsordner (z. B. `~/.config/cora-sc/`).

### 3. Starten

```bash
./cora-sc
```

- Mit konfiguriertem **Google Cloud TTS Key** ist Cora-SC in **<50 ms** direkt bereit (`Bereit · Cloud/Leda`), ohne Pocket TTS in den RAM zu laden.
- Im lokalen **Pocket-TTS-Modus** (oder beim ersten Fallback) lädt Cora-SC das gewählte Sprachmodell (`german_24l`) und die Stimm-Gewichte (`anna`) einmalig automatisch von Hugging Face in den lokalen Cache.

---

## CLI-Übersicht

| Befehl | Beschreibung |
| --- | --- |
| `cora-sc` | **Auto-Start:** Startet den Daemon bei Bedarf im Hintergrund und öffnet direkt die GUI. |
| `cora-sc daemon` | Startet ausschließlich den Hintergrund-Daemon (Log-Watcher, Brain, Steuerung, TTS, Audio, IPC-Socket). |
| `cora-sc gui` | Öffnet ausschließlich den reaktiven 0-FPS-Idle-GUI-Client und verbindet sich zum laufenden Daemon. |
| `cora-sc ctl status` | Zeigt Daemon-, Telemetrie-, Flotten-, TTS- (inkl. Monatsverbrauch) und Steuerungs-Status an. |
| `cora-sc ctl ptt-toggle` | Schaltet Push-to-Talk per Einzeiler um (Start/Stopp der Mikrofonaufnahme; auch `ptt-start` / `ptt-stop`). |
| `cora-sc ctl say <text>` | Spricht beliebigen Text über die aktive TTS-Pipeline des Daemons. |
| `cora-sc ctl stop-audio` | Bricht die laufende Sprachausgabe sofort ab. |
| `cora-sc ctl actions` | Listet alle verfügbaren Schiffsaktionen, Keybinds und den Input-Backend-Status auf. |
| `cora-sc ctl action <id> [--repeat N] [--delay-ms MS]` | Löst eine Schiffsaktion oder ein Makro direkt über den Daemon aus (z. B. `landing_gear`). |
| `cora-sc ctl controls <on\|off\|dry-run\|live>` | Schaltet Schiffssteuerung oder Dry-Run-Modus direkt per CLI um. |
| `cora-sc ctl salvage-alerts <on\|off>` | Schaltet proaktive Salvage-Desync-Warnansagen an oder aus. |
| `cora-sc ctl reset-salvage` | Setzt den Salvage-AntiCheat-Zähler manuell zurück. |
| `cora-sc ctl shutdown` | Fährt den laufenden Daemon sauber herunter (inkl. uinput- & Socket-Aufräumen). |
| `cora-sc --replay <pfad>` | Spielt eine `Game.log`-Datei offline durch den SC-4.10-Parser. |
| `cora-sc --bench-tts` | Misst Pocket-TTS-Latenz (TTFA, Gesamtdauer, Audio-Länge, RTF & Pegel). |

Alle globalen Optionen (wie `--socket <pfad>`) zeigt `cora-sc --help`.

---

## Schiffssteuerung & Sprachbefehle (`controls.toml`)

Im Tab **Steuerung** siehst du Backend-Status, alle 4 Sicherheits-Schalter, den durchsuchbaren Aktions-Katalog, den Makro-Editor und das **Audit-Log**.

- **Input-Backend unter Linux Wayland:**
  - Primär nutzt Cora-SC ein **persistentes virtuelles Keyboard direkt über `/dev/uinput`** (keine externen Daemons nötig). Auf vielen Distributionen (z. B. Arch/EndeavourOS mit `uaccess`) darf dein Desktop-User bereits direkt auf `/dev/uinput` schreiben; alternativ hilft eine udev-Regel (`KERNEL=="uinput", GROUP="input", MODE="0660"`) oder der automatische **`ydotool`-Fallback** (sofern `ydotoold` läuft).
  - Zum risikofreien Testen steht jederzeit der **Dry-Run-Modus** bereit (protokolliert alle Tasten & Makros ohne echte Eingaben ans Spiel).
- **Keybind- & Makro-Syntax:**
  - Einzelner Tap: `N` (60 ms Hold)
  - Kombination: `LAlt+N` (80 ms Hold)
  - Gedrückt halten: `Hold:B:500` oder `Hold:N:1200`
  - Wiederholen: `F5*3` oder `KP8*2`
  - Mehrstufiges Makro: `LAlt+N; wait:250; N; wait:150; L`
- **Sicherheits-Guards:**
  - Gefährliche Befehle (`self_destruct`, `eject`, `exit_seat`, `Backspace`, `Alt+Y`, langes `Y`) werden bei aktivem `block_dangerous` (Standard: **an**) in *allen* Pfaden (LLM Tool-Calling, Sprache/Text, Offline-Fallback, GUI, CLI) blockiert und rot im Audit-Log vermerkt.
  - Optionaler **Pilotensitz-Guard** (`require_pilot_seat`): blockiert Sprach-/CLI-Befehle, solange `Game.log` keinen aktiven Pilotensitz meldet.

---

## Sprachausgabe (Google Cloud Chirp 3: HD & Pocket TTS)

- **Google Cloud Text-to-Speech (empfohlen für natürliche Betonung):**
  1. Im Google-Cloud-Projekt die **Cloud Text-to-Speech API** aktivieren und API-Key erstellen.
  2. Key im Tab **Einstellungen → Sprachausgabe → Google Cloud TTS Key** eintragen (oder in `.env` als `GOOGLE_CLOUD_TTS_API_KEY=...`) und **Speichern & Übernehmen** klicken.
  3. **Free-Tier & Kostenschutz:** Google gewährt monatlich **1.000.000 Zeichen** kostenlos für **Chirp 3: HD** (`Leda`, `Kore`, `Aoede`, `Zephyr`, …) und **Neural2** sowie **4.000.000 Zeichen** für **WaveNet**. Cora-SC protokolliert deinen Verbrauch lokal in `tts_usage.json` und fällt ab dem konfigurierbaren Schutzlimit (Standard: `900.000 Zeichen/Monat`) automatisch auf **Pocket TTS** zurück.
- **Lokales Pocket TTS v4.0.1 (100 % offline & automatischer Fallback):**
  - Läuft wahlweise im **INT8**-Modus (schneller & sparsamer) oder **FP32**-Modus (klarere Qualität auf schnellen AVX2-CPUs wie Ryzen 5000+).
  - Vor der Synthese greifen automatisch das Regex-Aussprache-Wörterbuch (`pronunciation.toml`) **und** der deutsche Zahlen-Normalisierer (`42.500` → *„zweiundvierzigtausendfünfhundert“*, `23:45` → *„dreiundzwanzig Uhr fünfundvierzig“*, `85%` → *„fünfundachtzig Prozent“*).

---

## Globales Push-to-Talk unter KDE Plasma / Wayland

Da Wayland Anwendungen keinen globalen Keylogger erlaubt, steuerst du Push-to-Talk sauber über `cora-sc ctl ptt-toggle` als Desktop-Kurzbefehl:

1. Optional einmal verlinken:
   ```bash
   mkdir -p ~/.local/bin
   ln -sf /pfad/zu/cora-sc ~/.local/bin/cora-sc
   ```
2. **KDE Systemeinstellungen** → **Tastatur** → **Kurzbefehle** → **+ Neu hinzufügen** → **Befehl oder Skript…**
3. Befehl eintragen: `cora-sc ctl ptt-toggle` *(oder vollständiger Binary-Pfad)*
4. Eine freie Taste zuweisen — ideal für Vollbild-Spiele unter Wayland/XWayland sind **`F13`–`F24`** (z. B. per Maus-/Tastatur-Software gemappt) oder `Pause`.
5. 1× drücken → Aufnahme startet (Funk-Piepton, stoppt laufendes TTS); 2× drücken → Aufnahme geht an Whisper/Gemini (+ Tool-Calling / Offline-Fallback) und Cora antwortet. *(Optionaler zweiter Kurzbefehl: `cora-sc ctl stop-audio`.)*

---

## Aussprache-Wörterbuch (`pronunciation.toml`)

Über 120 Star-Citizen-Regeln (`SCU`, `aUEC`, `RMC`, `CTD`, `HUR-L1`, `CRU-L4`, `CS1`–`CS5`, `400i`, `F7C`, `Gatac Hyun`, Versionsnummern, Einheiten, Schiffe & Orte) sind eingebaut. Eigene Regeln haben **Vorrang** (und greifen auch im Google-Cloud-TTS-Modus!) und werden im Tab **Aussprache** oder direkt in `pronunciation.toml` gepflegt:

```toml
[[rules]]
pattern = "BMM"
replacement = "Banu Mörtschäntmän"
is_regex = false
case_sensitive = true
category = "Benutzer"
```

Chat-Verlauf und Cockpit-HUD bleiben davon immer unberührt.

---

## Selbst bauen (From Source)

### Voraussetzungen

- **Rust Toolchain** (`rustup`, stable mit Edition 2024 / Rust 1.85+)
- **x86_64-CPU mit AVX2 + FMA (`x86-64-v3`)** — Intel Haswell (4. Gen.) / AMD Zen oder neuer (`.cargo/config.toml` aktiviert `-C target-cpu=x86-64-v3` automatisch).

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

> **Wichtig:** Immer direkt **aus dem Projektordner** bauen (nicht per `--manifest-path` von außerhalb), damit `.cargo/config.toml` (`-C target-cpu=x86-64-v3`) greift und Pocket TTS mit vollem AVX2-Tempo läuft.

```bash
git clone https://github.com/Moroxor/cora-sc.git
cd cora-sc
cargo test && cargo build --release
```

Die fertige Single-Binary liegt anschließend unter `target/release/cora-sc` (bzw. `target\release\cora-sc.exe` unter Windows).

---

## Lokale Dateien & Privacy (`.gitignore`)

Alle persönlichen Konfigurationen, Keys und lokalen Zustandsdateien bleiben strikt lokal und sind in `.gitignore` ausgeschlossen:

- `config.toml` — Pilot, `game_log`, Persona (`system_prompt`, `custom_instructions`, `sarcasm_level`, `response_length`, `salvage_alerts_enabled`), LLM-Provider, TTS-Backend & Monats-Cap, `[controls]`-Optionen & IPC-Socket.
- `.env` — API-Keys (`GEMINI_API_KEY`, `GROQ_API_KEY` / `OPENAI_API_KEY`, `GOOGLE_CLOUD_TTS_API_KEY`) sowie optionale Env-Overrides (`SC_GAME_LOG`, `CORA_LLM_PROVIDER`, `CORA_OPENAI_*`, `CORA_GEMINI_MODEL`).
- `controls.toml` — Eigene Schiffsaktionen, Makros & überschriebene Standard-Keybinds.
- `pronunciation.toml` — Eigene Ausspracheregeln.
- `fleet.json` — Gelernte & manuelle Flottendaten.
- `tts_usage.json` — Lokaler monatlicher Zeichenzähler für Google Cloud TTS.

---

## Lizenz & Danksagung

- **Cora-SC** steht unter der **MIT-Lizenz**.
- Die lokale Sprachsynthese basiert auf der offiziellen **Kyutai Pocket TTS v4.0.1** Rust-Implementierung ([`xn-ptts`](https://github.com/gabrieldemarmiesse/xn-ptts)), ebenfalls unter der **MIT-Lizenz**.
- Star Citizen ist eine eingetragene Marke von Cloud Imperium Rights LLC. Dieses Projekt ist ein unabhängiges, inoffizielles Community-Tool und steht in keiner Verbindung zu Cloud Imperium Games.
