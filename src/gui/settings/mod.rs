//! Dedicated Settings menu with categorized area tabs (`Pilot & Log`, `Co-Pilot`, `KI-Backend`,
//! `Sprachausgabe`, `Steuerung`, `UEX Corp`) so the main cockpit UI stays uncluttered.

mod controls_uex;
mod general_copilot;
mod llm_tts;

use super::CockpitApp;
use super::settings_form::SettingsForm;
use super::theme::*;
use crate::ipc::ClientCommand;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsSection {
    General,
    Copilot,
    Llm,
    Tts,
    Controls,
    Uex,
}

impl SettingsSection {
    const ALL: [Self; 6] = [
        Self::General,
        Self::Copilot,
        Self::Llm,
        Self::Tts,
        Self::Controls,
        Self::Uex,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::General => "Pilot & Game.log",
            Self::Copilot => "Co-Pilot & Persona",
            Self::Llm => "KI-Backend",
            Self::Tts => "Sprachausgabe (TTS)",
            Self::Controls => "Schiffssteuerung",
            Self::Uex => "UEX Corp (Handel)",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::General => "Pilotenname & Log-Pfad",
            Self::Copilot => "Stil, Sarkasmus & System-Prompt",
            Self::Llm => "OpenAI/Groq, Ollama & Gemini",
            Self::Tts => "Chirp 3 HD & Pocket TTS",
            Self::Controls => "Input-Backend & Safety-Guards",
            Self::Uex => "API-Key, 30-Min-Cache & Filter",
        }
    }
}

impl CockpitApp {
    pub(super) fn render_settings_menu(&mut self, ui: &mut egui::Ui) {
        // Persistent top action header for the dedicated Settings menu
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if ui.add(subtle_button("← Zurück")).clicked() {
                    self.settings_open = false;
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new("⚙ Einstellungen")
                        .size(16.0)
                        .strong()
                        .color(ACCENT_CYAN),
                );
                if self.settings_dirty {
                    pill_badge(ui, "Ungespeicherte Änderungen", COLOR_AMBER);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, accent_button("Speichern & Übernehmen"))
                        .clicked()
                    {
                        let patch = self.settings_form.into_patch();
                        self.settings_form.new_api_key.clear();
                        self.settings_form.new_openai_api_key.clear();
                        self.settings_form.new_google_tts_api_key.clear();
                        self.settings_form.new_uex_api_key.clear();
                        self.settings_dirty = false;
                        self.send_cmd(ClientCommand::UpdateConfig { patch });
                    }
                    if ui
                        .add_enabled(self.settings_dirty, subtle_button("Verwerfen"))
                        .clicked()
                    {
                        self.settings_form = SettingsForm::from_safe(&self.config);
                        self.settings_dirty = false;
                    }
                });
            });
        });

        ui.add_space(10.0);

        // Clean horizontal category tab strip inside the Settings menu
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                for sec in SettingsSection::ALL {
                    let active = self.settings_section == sec;
                    let text = RichText::new(sec.title())
                        .size(12.5)
                        .strong()
                        .color(if active { Color32::WHITE } else { TEXT_MUTED });
                    let btn = egui::Button::new(text)
                        .fill(if active { ACCENT_INDIGO } else { BG_ELEVATED })
                        .stroke(if active {
                            Stroke::new(1.0_f32, ACCENT_VIOLET)
                        } else {
                            Stroke::new(1.0_f32, BORDER_SUBTLE)
                        })
                        .corner_radius(CornerRadius::same(6));
                    if ui.add(btn).on_hover_text(sec.subtitle()).clicked() {
                        self.settings_section = sec;
                    }
                }
            });
        });

        ui.add_space(10.0);

        // Focused single-category scroll pane (no endless wall of controls)
        egui::ScrollArea::vertical()
            .id_salt(("settings_section_scroll", self.settings_section as u8))
            .auto_shrink([false, false])
            .show(ui, |ui| match self.settings_section {
                SettingsSection::General => self.render_settings_general(ui),
                SettingsSection::Copilot => self.render_settings_copilot(ui),
                SettingsSection::Llm => self.render_settings_llm(ui),
                SettingsSection::Tts => self.render_settings_tts(ui),
                SettingsSection::Controls => self.render_settings_controls(ui),
                SettingsSection::Uex => self.render_settings_uex(ui),
            });
    }
}
