//! Tab 1: Cockpit (Live Telemetry Sidebar, Funk & Chat log, Bottom Input Bar).

use super::theme::*;
use super::CockpitApp;
use crate::ipc::{ChatEntry, ClientCommand};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

// ---------------------------------------------------------------------------
// Tab 1: Cockpit (Live Telemetry Sidebar + Funk & Chat + Bottom Input Bar)
// ---------------------------------------------------------------------------

impl CockpitApp {
    pub(super) fn render_telemetry_sidebar(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("telemetry_sidebar_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                card_frame().show(ui, |ui| {
                    section_title(ui, "Live Telemetrie");
                    ui.separator();
                    ui.add_space(4.0);

                    // Pilot & Build
                    kv_line(ui, "Pilot:", &self.state.player, TEXT_PRIMARY);
                    kv_line(
                        ui,
                        "Build:",
                        &format!("{} ({})", self.state.branch, self.state.build),
                        TEXT_MUTED,
                    );

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Ship & Pilot Seat
                    kv_line(ui, "Schiff:", &self.state.current_ship, ACCENT_CYAN);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Status:").size(12.0).color(TEXT_MUTED));
                        if self.state.in_pilot_seat {
                            pill_badge(ui, "Im Pilotensitz", COLOR_EMERALD);
                        } else {
                            pill_badge(ui, "Nicht am Steuer", TEXT_MUTED);
                        }
                    });

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Location & Jurisdiction
                    kv_line(ui, "Position:", &self.state.location, TEXT_PRIMARY);
                    kv_line(ui, "Jurisdiction:", &self.state.jurisdiction, TEXT_MUTED);

                    ui.add_space(4.0);
                    // Sector Badges
                    ui.horizontal_wrapped(|ui| {
                        match self.state.armistice_zone {
                            Some(true) => {
                                pill_badge(ui, "Armistice Zone", COLOR_EMERALD);
                            }
                            Some(false) => {
                                pill_badge(ui, "Waffen scharf", COLOR_RED);
                            }
                            None => {
                                pill_badge(ui, "Zone unbekannt", TEXT_MUTED);
                            }
                        }
                        match self.state.monitored_space {
                            Some(true) => {
                                pill_badge(ui, "Monitored", ACCENT_CYAN);
                            }
                            Some(false) => {
                                pill_badge(ui, "Unmonitored", COLOR_AMBER);
                            }
                            None => {
                                pill_badge(ui, "Überwachung ?", TEXT_MUTED);
                            }
                        }
                    });

                    ui.add_space(6.0);
                    // Quantum Target
                    let (qt_text, qt_color) = match (&self.state.quantum_target, self.state.quantum_in_transit) {
                        (Some(dest), true) => (format!("Unterwegs → {dest}"), ACCENT_VIOLET),
                        (Some(dest), false) => (dest.clone(), ACCENT_CYAN),
                        (None, _) => ("Keins".to_string(), TEXT_MUTED),
                    };
                    kv_line(ui, "Quantum-Ziel:", &qt_text, qt_color);

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Active Contracts
                    ui.label(RichText::new("Aktive Aufträge").size(12.0).strong().color(TEXT_MUTED));
                    if self.state.active_contracts.is_empty() {
                        ui.label(RichText::new("  Keine").size(12.0).color(TEXT_MUTED));
                    } else {
                        for contract in &self.state.active_contracts {
                            ui.label(
                                RichText::new(format!("• {contract}"))
                                    .size(12.0)
                                    .color(TEXT_PRIMARY),
                            );
                        }
                    }

                    ui.add_space(6.0);

                    // Active Objectives
                    ui.label(
                        RichText::new("Aktive Missionsziele")
                            .size(12.0)
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    if self.state.active_objectives.is_empty() {
                        ui.label(RichText::new("  Keine").size(12.0).color(TEXT_MUTED));
                    } else {
                        for obj in &self.state.active_objectives {
                            ui.label(
                                RichText::new(format!("• {obj}"))
                                    .size(12.0)
                                    .color(TEXT_PRIMARY),
                            );
                        }
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Salvage Check + inline Mute/Alert toggle & Reset button
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Salvage-Check")
                                .size(12.0)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(self.connected, egui::Button::new("Reset").small())
                                .on_hover_text("Salvage-Desync-Zähler zurücksetzen")
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::ResetSalvage);
                            }
                            let mut salvage_on = self.config.copilot.salvage_alerts_enabled;
                            if ui
                                .add_enabled(
                                    self.connected,
                                    egui::Checkbox::new(&mut salvage_on, "Ansage"),
                                )
                                .on_hover_text(
                                    "Proaktive Warn-Ansage bei vom Server verworfenem Salvage-Material ein-/ausschalten",
                                )
                                .changed()
                            {
                                self.config.copilot.salvage_alerts_enabled = salvage_on;
                                self.settings_form.salvage_alerts_enabled = salvage_on;
                                self.send_cmd(ClientCommand::SetSalvageAlerts {
                                    enabled: salvage_on,
                                });
                            }
                        });
                    });
                    if self.state.salvage_lost_count > 0 {
                        ui.label(
                            RichText::new(format!(
                                "{}× verworfen ({} Einheiten)",
                                self.state.salvage_lost_count, self.state.salvage_lost_units
                            ))
                            .size(12.5)
                            .strong()
                            .color(if self.state.salvage_lost_count >= 3 {
                                COLOR_RED
                            } else {
                                COLOR_AMBER
                            }),
                        );
                    } else {
                        ui.label(
                            RichText::new("Keine Auffälligkeiten")
                                .size(12.0)
                                .color(COLOR_EMERALD),
                        );
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Client Status
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Client-Status:").size(12.0).color(TEXT_MUTED));
                        if self.state.session_crashed {
                            pill_badge(ui, "CRASHED", COLOR_RED);
                        } else {
                            pill_badge(ui, "Online", COLOR_EMERALD);
                        }
                    });
                });
            });
    }

    pub(super) fn render_cockpit_chat(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            section_title(ui, "Funk & Chat");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} Einträge", self.chat.len()))
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
            });
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical()
            .id_salt("cockpit_chat_scroll")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.chat.is_empty() {
                    card_frame().show(ui, |ui| {
                        ui.label(
                            RichText::new("Funkkanal bereit.")
                                .size(14.0)
                                .strong()
                                .color(ACCENT_CYAN),
                        );
                        ui.label(
                            RichText::new(
                                "Schreibe unten eine Nachricht oder drücke 'Funk starten' für Push-to-Talk. Live-Events aus Star Citizen erscheinen hier automatisch.",
                            )
                            .color(TEXT_MUTED),
                        );
                    });
                    return;
                }

                for entry in &self.chat {
                    render_chat_entry(ui, entry);
                    ui.add_space(6.0);
                }
            });
    }

    pub(super) fn render_chat_input_bar(&mut self, ui: &mut egui::Ui) {
        let mut send_now = false;

        // Row 1: Text input + Send button
        ui.horizontal(|ui| {
            let input_width = (ui.available_width() - 96.0).max(160.0);
            let resp = ui.add_enabled(
                self.connected,
                egui::TextEdit::singleline(&mut self.chat_input)
                    .hint_text("Nachricht oder Frage an Co-Pilot senden… (Enter)")
                    .desired_width(input_width),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                send_now = true;
                resp.request_focus();
            }
            if ui
                .add_enabled(
                    self.connected && !self.chat_input.trim().is_empty(),
                    accent_button("Senden"),
                )
                .clicked()
            {
                send_now = true;
            }
        });

        if send_now {
            let text = self.chat_input.trim().to_string();
            if !text.is_empty() {
                self.chat_input.clear();
                self.send_cmd(ClientCommand::SendText { text });
            }
        }

        ui.add_space(6.0);

        // Row 2: Big Push-to-Talk Toggle, RMS Meter (when recording), Clear History
        ui.horizontal(|ui| {
            let ptt_btn = if self.mic_recording {
                egui::Button::new(
                    RichText::new("⏹ Aufnahme senden")
                        .size(13.5)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(COLOR_RED)
                .stroke(Stroke::new(1.5_f32, Color32::from_rgb(0xFF, 0x8A, 0x80)))
                .corner_radius(CornerRadius::same(8))
                .min_size(egui::vec2(175.0, 32.0))
            } else {
                egui::Button::new(
                    RichText::new("🎙 Funk starten")
                        .size(13.5)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(ACCENT_INDIGO)
                .stroke(Stroke::new(1.5_f32, ACCENT_VIOLET))
                .corner_radius(CornerRadius::same(8))
                .min_size(egui::vec2(175.0, 32.0))
            };

            if ui.add_enabled(self.connected, ptt_btn).clicked() {
                self.send_cmd(ClientCommand::PttToggle);
            }

            if self.mic_recording {
                ui.add_space(8.0);
                // Scale RMS (typically 0.01..0.25 for mic speech) into a readable 0.0..1.0 bar.
                // NEVER call .animate(true) on ProgressBar (that forces 60 FPS repaints!).
                let scaled = (self.mic_rms * 4.5).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(scaled)
                        .desired_width(190.0)
                        .text(format!("Aufnahme · {:.0}%", scaled * 100.0)),
                );
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(self.connected, subtle_button("Verlauf leeren"))
                    .clicked()
                {
                    self.send_cmd(ClientCommand::ClearHistory);
                }
            });
        });
    }
}

fn render_chat_entry(ui: &mut egui::Ui, entry: &ChatEntry) {
    let (tag_color, fill, border, tag_text) = match entry.sender.as_str() {
        "pilot" => (
            ACCENT_VIOLET,
            Color32::from_rgb(0x18, 0x15, 0x2D),
            color_alpha(ACCENT_VIOLET, 130),
            if entry.label.is_empty() {
                "Pilot"
            } else {
                entry.label.as_str()
            },
        ),
        "copilot" => (
            ACCENT_CYAN,
            Color32::from_rgb(0x12, 0x1A, 0x2B),
            color_alpha(ACCENT_CYAN, 130),
            if entry.label.is_empty() {
                "Co-Pilot"
            } else {
                entry.label.as_str()
            },
        ),
        "event" => (
            COLOR_AMBER,
            Color32::from_rgb(0x1D, 0x19, 0x15),
            color_alpha(COLOR_AMBER, 110),
            if entry.label.is_empty() {
                "Telemetrie"
            } else {
                entry.label.as_str()
            },
        ),
        "action" => {
            let accent = match entry.label.as_str() {
                "Gesperrt" => COLOR_RED,
                "Dry-Run" => COLOR_AMBER,
                _ => COLOR_EMERALD,
            };
            (
                accent,
                color_alpha(accent, 22),
                color_alpha(accent, 130),
                if entry.label.is_empty() {
                    "Steuerung"
                } else {
                    entry.label.as_str()
                },
            )
        }
        "error" => (
            COLOR_RED,
            Color32::from_rgb(0x26, 0x13, 0x18),
            color_alpha(COLOR_RED, 140),
            if entry.label.is_empty() {
                "Fehler"
            } else {
                entry.label.as_str()
            },
        ),
        _ => (
            TEXT_MUTED,
            BG_CARD,
            BORDER_SUBTLE,
            if entry.label.is_empty() {
                "System"
            } else {
                entry.label.as_str()
            },
        ),
    };

    tinted_card(fill, border).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            pill_badge(ui, tag_text, tag_color);
            if !entry.timestamp.is_empty() {
                ui.label(
                    RichText::new(&entry.timestamp)
                        .size(11.0)
                        .monospace()
                        .color(TEXT_MUTED),
                );
            }
            if !entry.meta.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(&entry.meta)
                            .size(11.0)
                            .monospace()
                            .color(TEXT_MUTED),
                    );
                });
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new(&entry.text).size(13.5).color(TEXT_PRIMARY));
    });
}
