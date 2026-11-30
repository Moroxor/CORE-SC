//! Settings sub-tabs: Pilot & Game.log + Co-Pilot & Persona.

use super::super::CockpitApp;
use super::super::theme::*;
use eframe::egui::{self, RichText};

impl CockpitApp {
    pub(super) fn render_settings_general(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, "Pilot & Star Citizen Game.log");
            ui.add_space(4.0);

            egui::Grid::new("settings_pilot_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .min_col_width(180.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Pilotenname").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.pilot_name)
                                .desired_width(340.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Game.log-Pfad").color(TEXT_MUTED));
                    ui.vertical(|ui| {
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.settings_form.game_log)
                                    .hint_text("Leer lassen für automatische Erkennung")
                                    .desired_width(520.0),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                        ui.label(
                            RichText::new(format!("Aufgelöst: {}", self.config.resolved_game_log))
                                .size(11.5)
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    });
                    ui.end_row();
                });
        });
    }

    pub(super) fn render_settings_copilot(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, "Co-Pilot & Verhalten");
            ui.add_space(4.0);

            egui::Grid::new("settings_copilot_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .min_col_width(180.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Co-Pilot-Name").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.copilot_name)
                                .desired_width(340.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Sarkasmus-Level").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(&mut self.settings_form.sarcasm_level, 1..=10)
                                .text("/ 10"),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Proaktive Kommentare").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.proactive_enabled,
                            "Bei wichtigen Game.log-Events automatisch kommentieren",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Salvage-Warn-Ansage").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.salvage_alerts_enabled,
                            "Warnung ansagen, wenn der Server Salvage-Material verwirft",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Antwortlänge").color(TEXT_MUTED));
                    let len_lbl = match self.settings_form.response_length.as_str() {
                        "short" => "Kurz (1–2 Sätze · Gefecht)",
                        "detailed" => "Ausführlich (4–8 Sätze · Plaudermodus)",
                        _ => "Normal (2–5 Sätze · Ausgewogen)",
                    };
                    egui::ComboBox::from_id_salt("settings_response_length_combo")
                        .selected_text(len_lbl)
                        .width(280.0)
                        .show_ui(ui, |ui| {
                            for (val, lbl) in [
                                ("short", "Kurz (1–2 Sätze · Gefecht)"),
                                ("normal", "Normal (2–5 Sätze · Ausgewogen)"),
                                ("detailed", "Ausführlich (4–8 Sätze · Plaudermodus)"),
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut self.settings_form.response_length,
                                        val.to_string(),
                                        lbl,
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("Proaktiv-Cooldown").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.settings_form.proactive_cooldown_secs)
                                .range(0..=600)
                                .suffix(" s"),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("System-Prompt (Persona)").color(TEXT_MUTED));
                    ui.vertical(|ui| {
                        if ui
                            .add(
                                egui::TextEdit::multiline(&mut self.settings_form.system_prompt)
                                    .desired_rows(7)
                                    .desired_width(520.0)
                                    .hint_text(
                                        "Leer = eingebauter Standard-System-Prompt. Platzhalter: {pilot}, {bot}, {sarcasm}",
                                    ),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add(subtle_button("Standard-Vorlage laden"))
                                .on_hover_text(
                                    "Lädt den eingebauten Standard-System-Prompt ins Textfeld zum Bearbeiten",
                                )
                                .clicked()
                            {
                                self.settings_form.system_prompt =
                                    crate::brain::DEFAULT_SYSTEM_PROMPT_TEMPLATE.to_string();
                                self.settings_dirty = true;
                            }
                            if !self.settings_form.system_prompt.trim().is_empty()
                                && ui
                                    .add(subtle_button("Auf Standard zurücksetzen"))
                                    .clicked()
                            {
                                self.settings_form.system_prompt.clear();
                                self.settings_dirty = true;
                            }
                            if self.settings_form.system_prompt.trim().is_empty() {
                                pill_badge(ui, "Standard aktiv", TEXT_MUTED);
                            } else {
                                pill_badge(ui, "Eigener System-Prompt", ACCENT_VIOLET);
                            }
                        });
                        ui.label(
                            RichText::new(
                                "Antwortlänge, Tool-Calling (Steuerung & UEX) & Audio-Format bleiben automatisch geschützt angehängt.",
                            )
                            .size(11.0)
                            .color(TEXT_MUTED),
                        );
                    });
                    ui.end_row();

                    ui.label(RichText::new("Eigene Stil-Anweisung").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::multiline(&mut self.settings_form.custom_instructions)
                                .desired_rows(4)
                                .desired_width(520.0)
                                .hint_text("Optionale Zusatzregeln für Tonfall oder Fokus…"),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();
                });
        });
    }
}
