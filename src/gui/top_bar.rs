//! Top status bar, live ship/TTS/controls telemetry strip, quick controls, and main tab bar.

use super::theme::*;
use super::{CockpitApp, Tab};
use crate::ipc::ClientCommand;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

// ---------------------------------------------------------------------------
// Top Panel (Status, Telemetry Strip, Quick Controls, Tab Bar)
// ---------------------------------------------------------------------------

impl CockpitApp {
    pub(super) fn render_top_panel(&mut self, ui: &mut egui::Ui) {
        // Row 1a: Identity, Connection Pill & Right-Aligned Quick Controls
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(self.copilot_title())
                    .size(18.0)
                    .strong()
                    .color(ACCENT_VIOLET),
            );
            ui.label(RichText::new("COCKPIT").size(10.5).strong().color(TEXT_MUTED));
            ui.add_space(6.0);

            // Connection pill
            if self.connected {
                let text = if self.debug.daemon_pid > 0 {
                    format!("● Verbunden (PID {})", self.debug.daemon_pid)
                } else {
                    "● Verbunden".to_string()
                };
                pill_badge(ui, &text, COLOR_EMERALD);
            } else if self.connecting {
                pill_badge(ui, "● Verbinde…", COLOR_AMBER);
            } else {
                pill_badge(ui, "● Getrennt", COLOR_RED);
            }

            // Quick controls pushed cleanly to the right
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let settings_lbl = if self.settings_dirty {
                    "⚙ Einstellungen *"
                } else {
                    "⚙ Einstellungen"
                };
                let settings_btn = if self.settings_open {
                    accent_button(settings_lbl)
                } else {
                    subtle_button(settings_lbl)
                };
                if ui
                    .add(settings_btn)
                    .on_hover_text("Öffnet das aufgeräumte Einstellungsmenü (nach Bereichen sortiert)")
                    .clicked()
                {
                    self.settings_open = !self.settings_open;
                }

                if ui
                    .add_enabled(self.connected, danger_button("⏹ Stopp"))
                    .on_hover_text("Laufende Sprachausgabe sofort abbrechen")
                    .clicked()
                {
                    self.send_cmd(ClientCommand::StopAudio);
                }

                let mut tts_on = self.config.tts.enabled;
                if ui
                    .add_enabled(self.connected, egui::Checkbox::new(&mut tts_on, "TTS"))
                    .changed()
                {
                    self.config.tts.enabled = tts_on;
                    self.settings_form.tts_enabled = tts_on;
                    self.send_cmd(ClientCommand::SetTtsEnabled { enabled: tts_on });
                }

                let mut proactive_on = self.config.copilot.proactive_enabled;
                if ui
                    .add_enabled(
                        self.connected,
                        egui::Checkbox::new(&mut proactive_on, "Proaktiv"),
                    )
                    .changed()
                {
                    self.config.copilot.proactive_enabled = proactive_on;
                    self.settings_form.proactive_enabled = proactive_on;
                    self.send_cmd(ClientCommand::SetProactive {
                        enabled: proactive_on,
                    });
                }

                let mut controls_on = self.config.controls.enabled;
                if ui
                    .add_enabled(
                        self.connected,
                        egui::Checkbox::new(&mut controls_on, "Steuerung"),
                    )
                    .on_hover_text("Schiffssteuerung per Sprachbefehl & LLM Tool-Calling ein-/ausschalten")
                    .changed()
                {
                    self.config.controls.enabled = controls_on;
                    self.settings_form.controls_enabled = controls_on;
                    self.send_cmd(ClientCommand::SetControlsEnabled {
                        enabled: controls_on,
                    });
                }
            });
        });

        ui.add_space(4.0);

        // Row 1b: Live Ship, Seat, Location, TTS & Controls Status Pills
        ui.horizontal_wrapped(|ui| {
            pill_badge(ui, &self.state.current_ship, ACCENT_CYAN);
            if self.state.in_pilot_seat {
                pill_badge(ui, "Pilotensitz", COLOR_EMERALD);
            } else {
                pill_badge(ui, "Nicht am Steuer", TEXT_MUTED);
            }
            pill_badge(ui, &format!("Ort: {}", self.state.location), TEXT_PRIMARY);

            // TTS status pill (static text/badge — NEVER ui.spinner()!)
            let (tts_label, tts_color) = self.format_tts_badge();
            let tts_resp = pill_badge(ui, &tts_label, tts_color);
            if !self.tts.detail.trim().is_empty() {
                tts_resp.on_hover_text(&self.tts.detail);
            }

            // Controls status pill
            let (ctrl_label, ctrl_color) = self.format_controls_badge();
            let ctrl_resp = pill_badge(ui, &ctrl_label, ctrl_color);
            if !self.controls.backend_status.detail.trim().is_empty() {
                ctrl_resp.on_hover_text(&self.controls.backend_status.detail);
            }

            // UEX status pill
            let (uex_label, uex_color) = self.format_uex_badge();
            let uex_resp = pill_badge(ui, &uex_label, uex_color);
            if uex_resp.clicked() {
                self.settings_open = false;
                self.active_tab = Tab::Trade;
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);

        // Row 2: Clean Main Tabs (Settings lives in its own dedicated menu!)
        ui.horizontal_wrapped(|ui| {
            let tabs = [
                (Tab::Cockpit, "Cockpit".to_string()),
                (Tab::Trade, "Handel / UEX".to_string()),
                (
                    Tab::Controls,
                    if self.controls.actions.is_empty() {
                        "Steuerung".to_string()
                    } else {
                        format!("Steuerung ({})", self.controls.actions.len())
                    },
                ),
                (
                    Tab::Fleet,
                    if self.fleet.entries.is_empty() {
                        "Flotte".to_string()
                    } else {
                        format!("Flotte ({})", self.fleet.entries.len())
                    },
                ),
                (
                    Tab::Events,
                    if self.state.recent_events.is_empty() {
                        "Events".to_string()
                    } else {
                        format!("Events ({})", self.state.recent_events.len())
                    },
                ),
                (Tab::Pronunciation, "Aussprache".to_string()),
                (Tab::Debug, "Debug".to_string()),
            ];

            for (tab, label) in tabs {
                let selected = !self.settings_open && self.active_tab == tab;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(13.0)
                        .strong()
                        .color(if selected {
                            Color32::WHITE
                        } else {
                            TEXT_MUTED
                        }),
                )
                .fill(if selected {
                    ACCENT_INDIGO
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(if selected {
                    Stroke::new(1.0_f32, ACCENT_VIOLET)
                } else {
                    Stroke::new(1.0_f32, Color32::TRANSPARENT)
                })
                .corner_radius(CornerRadius::same(6));

                if ui.add(btn).clicked() {
                    self.settings_open = false;
                    self.active_tab = tab;
                }
            }
        });

        // Disconnected banner (manual reconnect only — zero polling!)
        if !self.connected {
            ui.add_space(8.0);
            tinted_card(color_alpha(COLOR_RED, 28), COLOR_RED).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let msg = if self.connecting {
                        "Verbindung zum Cora-SC-Daemon wird hergestellt…".to_string()
                    } else {
                        self.disconnect_reason.clone().unwrap_or_else(|| {
                            format!(
                                "Getrennt vom Daemon ({}).",
                                self.socket_path.display()
                            )
                        })
                    };
                    ui.label(RichText::new("⚠").strong().color(COLOR_RED));
                    ui.label(RichText::new(msg).color(TEXT_PRIMARY));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.connecting,
                                accent_button("Daemon starten & verbinden"),
                            )
                            .clicked()
                        {
                            self.trigger_connect(true);
                        }
                        if ui
                            .add_enabled(!self.connecting, subtle_button("Neu verbinden"))
                            .clicked()
                        {
                            self.trigger_connect(false);
                        }
                    });
                });
            });
        }

        // Last CommandAck toast banner (manual dismiss — zero timers!)
        if let Some((ok, msg)) = self.last_ack.clone() {
            ui.add_space(6.0);
            let accent = if ok { COLOR_EMERALD } else { COLOR_RED };
            tinted_card(color_alpha(accent, 22), color_alpha(accent, 140)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if ok { "✓" } else { "✕" })
                            .strong()
                            .color(accent),
                    );
                    ui.label(RichText::new(msg).size(12.5).color(TEXT_PRIMARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("✕").clicked() {
                            self.last_ack = None;
                        }
                    });
                });
            });
        }
    }

    fn format_tts_badge(&self) -> (String, Color32) {
        if !self.tts.enabled && !self.config.tts.enabled {
            return ("TTS: Aus".to_string(), TEXT_MUTED);
        }
        let is_cloud = self.tts.active_backend == "google_cloud"
            || (self.tts.active_backend.is_empty()
                && self.config.has_google_tts_api_key
                && self.config.tts.backend != "pocket");
        if is_cloud {
            let v_raw = if self.tts.google_voice.is_empty() {
                self.config.tts.google_voice.as_str()
            } else {
                self.tts.google_voice.as_str()
            };
            let short = crate::tts::google_cloud::short_voice_label(v_raw);
            return match self.tts.state.as_str() {
                "speaking" => (format!("● Spricht · Cloud/{short}"), ACCENT_VIOLET),
                "error" => ("TTS: Fehler".to_string(), COLOR_RED),
                _ => (format!("Bereit · Cloud/{short}"), COLOR_EMERALD),
            };
        }
        let lang = if self.tts.language.is_empty() {
            self.config.tts.language.as_str()
        } else {
            self.tts.language.as_str()
        };
        let voice = if self.tts.voice.is_empty() {
            self.config.tts.voice.as_str()
        } else {
            self.tts.voice.as_str()
        };
        let quant = if self.tts.quantize { "INT8" } else { "FP32" };

        match self.tts.state.as_str() {
            "loading" => (format!("TTS: Lädt… ({lang}/{voice})"), COLOR_AMBER),
            "speaking" => (format!("● Spricht · {voice}"), ACCENT_VIOLET),
            "error" => ("TTS: Fehler".to_string(), COLOR_RED),
            "ready" => (format!("Bereit · {lang}/{voice} · {quant}"), COLOR_EMERALD),
            _ => {
                if !self.tts.enabled {
                    ("TTS: Aus".to_string(), TEXT_MUTED)
                } else {
                    (format!("TTS: Standby · {lang}/{voice} · {quant}"), TEXT_MUTED)
                }
            }
        }
    }

    pub(super) fn format_controls_badge(&self) -> (String, Color32) {
        if !self.config.controls.enabled {
            return ("Steuerung: Aus".to_string(), TEXT_MUTED);
        }
        if self.config.controls.dry_run || self.controls.backend_status.active_backend == "dry_run" {
            return ("Steuerung: Dry-Run".to_string(), COLOR_AMBER);
        }
        match self.controls.backend_status.active_backend.as_str() {
            "uinput" => ("Steuerung: uinput".to_string(), COLOR_EMERALD),
            "ydotool" => ("Steuerung: ydotool".to_string(), ACCENT_CYAN),
            _ => ("Steuerung: Kein Backend".to_string(), COLOR_RED),
        }
    }

    pub(super) fn format_uex_badge(&self) -> (String, Color32) {
        if !self.config.uex.enabled {
            return ("UEX: Aus".to_string(), TEXT_MUTED);
        }
        if self.uex.last_error.is_some() && self.uex.commodity_prices_count == 0 {
            return ("UEX: Fehler".to_string(), COLOR_RED);
        }
        if let Some(age) = self.uex.price_cache_age_mins {
            if age > self.config.uex.price_cache_ttl_mins {
                (format!("UEX: Cache {age} min"), COLOR_AMBER)
            } else {
                (format!("UEX: Bereit ({age} min)"), COLOR_EMERALD)
            }
        } else {
            ("UEX: On-Demand".to_string(), ACCENT_CYAN)
        }
    }
}
