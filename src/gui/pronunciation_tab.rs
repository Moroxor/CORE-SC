//! Pronunciation Dictionary tab (Live Tester, User Rules, Built-in Rules).

use super::theme::*;
use super::CockpitApp;
use crate::ipc::ClientCommand;
use crate::pronunciation::PronRule;
use eframe::egui::{self, RichText};

// ---------------------------------------------------------------------------
// Tab 4: Aussprache (Live Tester, User Rules, Built-in Rules)
// ---------------------------------------------------------------------------

impl CockpitApp {
    pub(super) fn render_pronunciation_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("pronunciation_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Live Tester Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Aussprache-Live-Tester");
                    ui.label(
                        RichText::new(
                            "Prüft die phonetische Umwandlung vor Pocket TTS. Der Cockpit-Chat bleibt davon unberührt.",
                        )
                        .size(12.0)
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);

                    ui.add(
                        egui::TextEdit::multiline(&mut self.pron_test_input)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        let non_empty = !self.pron_test_input.trim().is_empty();
                        if ui
                            .add_enabled(
                                self.connected && non_empty,
                                subtle_button("Vorschau"),
                            )
                            .clicked()
                        {
                            self.send_cmd(ClientCommand::PronTest {
                                text: self.pron_test_input.clone(),
                                speak: false,
                            });
                        }
                        if ui
                            .add_enabled(
                                self.connected && non_empty,
                                accent_button("Mit Stimme testen"),
                            )
                            .clicked()
                        {
                            self.send_cmd(ClientCommand::PronTest {
                                text: self.pron_test_input.clone(),
                                speak: true,
                            });
                        }
                    });

                    if !self.pron_test_original.is_empty() || !self.pron_test_normalized.is_empty()
                    {
                        ui.add_space(8.0);
                        ui.columns(2, |cols| {
                            tinted_card(BG_WELL, BORDER_SUBTLE).show(&mut cols[0], |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new("Original (HUD)")
                                        .size(11.5)
                                        .strong()
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(&self.pron_test_original)
                                        .size(13.0)
                                        .color(TEXT_PRIMARY),
                                );
                            });
                            tinted_card(BG_WELL, color_alpha(ACCENT_CYAN, 130)).show(
                                &mut cols[1],
                                |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new("TTS-Ausgabe (Phonetik)")
                                            .size(11.5)
                                            .strong()
                                            .color(ACCENT_CYAN),
                                    );
                                    ui.add_space(3.0);
                                    ui.label(
                                        RichText::new(&self.pron_test_normalized)
                                            .size(13.0)
                                            .strong()
                                            .color(ACCENT_CYAN),
                                    );
                                },
                            );
                        });
                    }
                });

                ui.add_space(10.0);

                // 2. User Rules Card (pronunciation.toml)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Eigene Regeln (pronunciation.toml)");
                    ui.label(
                        RichText::new(
                            "Eigene Regeln haben Vorrang vor den eingebauten Standardregeln.",
                        )
                        .size(12.0)
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Muster:").color(TEXT_MUTED));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.pron_new_pattern)
                                .hint_text("z. B. BMM oder (?i)\\bPolaris\\b")
                                .desired_width(210.0),
                        );
                        ui.label(RichText::new("Aussprache:").color(TEXT_MUTED));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.pron_new_replacement)
                                .hint_text("z. B. Banu Handelsschiff")
                                .desired_width(210.0),
                        );
                        ui.checkbox(&mut self.pron_new_is_regex, "Regex");
                        ui.checkbox(&mut self.pron_new_case_sensitive, "Groß/Klein");

                        let can_add = self.connected
                            && !self.pron_new_pattern.trim().is_empty()
                            && !self.pron_new_replacement.trim().is_empty();
                        if ui.add_enabled(can_add, accent_button("Hinzufügen")).clicked() {
                            let pattern = self.pron_new_pattern.trim().to_string();
                            let replacement = self.pron_new_replacement.trim().to_string();
                            let is_regex = self.pron_new_is_regex;
                            let case_sensitive = self.pron_new_case_sensitive;
                            self.pron_new_pattern.clear();
                            self.pron_new_replacement.clear();
                            self.send_cmd(ClientCommand::PronAdd {
                                pattern,
                                replacement,
                                is_regex,
                                case_sensitive,
                            });
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    if self.user_pron_rules.is_empty() {
                        ui.label(
                            RichText::new("Noch keine eigenen Ausspracheregeln definiert.")
                                .color(TEXT_MUTED),
                        );
                    } else {
                        let mut to_delete: Option<String> = None;
                        egui::Grid::new("user_pron_rules_grid")
                            .striped(true)
                            .num_columns(4)
                            .spacing([16.0, 6.0])
                            .min_col_width(70.0)
                            .show(ui, |ui| {
                                ui.label(RichText::new("Muster").strong().color(TEXT_MUTED));
                                ui.label(RichText::new("Aussprache").strong().color(TEXT_MUTED));
                                ui.label(RichText::new("Flags").strong().color(TEXT_MUTED));
                                ui.label(RichText::new("Aktion").strong().color(TEXT_MUTED));
                                ui.end_row();

                                for rule in &self.user_pron_rules {
                                    ui.label(
                                        RichText::new(&rule.pattern)
                                            .monospace()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.label(
                                        RichText::new(&rule.replacement).color(ACCENT_CYAN),
                                    );
                                    let flags = match (rule.is_regex, rule.case_sensitive) {
                                        (true, true) => "Regex · Case",
                                        (true, false) => "Regex",
                                        (false, true) => "Case",
                                        (false, false) => "Wort",
                                    };
                                    pill_badge(ui, flags, ACCENT_VIOLET);
                                    if ui
                                        .add_enabled(
                                            self.connected,
                                            egui::Button::new("Löschen").small(),
                                        )
                                        .clicked()
                                    {
                                        to_delete = Some(rule.pattern.clone());
                                    }
                                    ui.end_row();
                                }
                            });
                        if let Some(pattern) = to_delete {
                            self.send_cmd(ClientCommand::PronDelete { pattern });
                        }
                    }
                });

                ui.add_space(10.0);

                // 3. Built-in Rules (Collapsible + Searchable)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "Eingebaute Regeln ({})",
                            self.builtin_pron_rules.len()
                        ))
                        .size(14.0)
                        .strong()
                        .color(ACCENT_CYAN),
                    )
                    .id_salt("builtin_pron_rules_collapse")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Filter:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.pron_builtin_filter)
                                    .hint_text("Kategorie, Muster oder Aussprache suchen…")
                                    .desired_width(300.0),
                            );
                            if !self.pron_builtin_filter.is_empty()
                                && ui.small_button("✕").clicked()
                            {
                                self.pron_builtin_filter.clear();
                            }
                        });
                        ui.add_space(6.0);

                        let needle = self.pron_builtin_filter.trim().to_lowercase();
                        let filtered: Vec<&PronRule> = self
                            .builtin_pron_rules
                            .iter()
                            .filter(|r| {
                                needle.is_empty()
                                    || r.category.to_lowercase().contains(&needle)
                                    || r.pattern.to_lowercase().contains(&needle)
                                    || r.replacement.to_lowercase().contains(&needle)
                            })
                            .collect();

                        ui.label(
                            RichText::new(format!("{} Regeln angezeigt", filtered.len()))
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(4.0);

                        egui::ScrollArea::vertical()
                            .id_salt("builtin_pron_rules_scroll")
                            .max_height(320.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Grid::new("builtin_pron_rules_grid")
                                    .striped(true)
                                    .num_columns(3)
                                    .spacing([16.0, 5.0])
                                    .min_col_width(80.0)
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new("Kategorie").strong().color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            RichText::new("Muster").strong().color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            RichText::new("Aussprache")
                                                .strong()
                                                .color(TEXT_MUTED),
                                        );
                                        ui.end_row();

                                        for rule in filtered {
                                            pill_badge(ui, &rule.category, ACCENT_VIOLET);
                                            ui.label(
                                                RichText::new(&rule.pattern)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.label(
                                                RichText::new(&rule.replacement)
                                                    .size(12.5)
                                                    .color(ACCENT_CYAN),
                                            );
                                            ui.end_row();
                                        }
                                    });
                            });
                    });
                });
            });
    }
}
