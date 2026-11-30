//! Tab 2: Steuerung (Input-Backend, Safety Guards, Action Catalog, Macro Editor, Audit Log).

use super::theme::*;
use super::CockpitApp;
use crate::controls::{ControlAuditEntry, ShipAction};
use crate::ipc::ClientCommand;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

// ---------------------------------------------------------------------------
// Tab 2: Steuerung (Input-Backend, Sicherheits-Guards, Aktionen, Makros, Audit-Log)
// ---------------------------------------------------------------------------

impl CockpitApp {
    pub(super) fn render_controls_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("controls_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Status & Safety Control Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        section_title(ui, "Schiffssteuerung & Input-Backend");
                        ui.add_space(8.0);
                        let (badge_lbl, badge_col) = self.format_controls_badge();
                        pill_badge(ui, &badge_lbl, badge_col);
                        if self.controls.backend_status.uinput_available {
                            pill_badge(ui, "/dev/uinput: bereit", COLOR_EMERALD);
                        } else {
                            pill_badge(ui, "/dev/uinput: —", TEXT_MUTED);
                        }
                        if self.controls.backend_status.ydotool_available {
                            pill_badge(ui, "ydotool: bereit", ACCENT_CYAN);
                        } else {
                            pill_badge(ui, "ydotool: —", TEXT_MUTED);
                        }
                    });

                    if !self.controls.backend_status.detail.is_empty() {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(&self.controls.backend_status.detail)
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Instant safety & mode toggles
                    ui.horizontal_wrapped(|ui| {
                        let mut enabled = self.config.controls.enabled;
                        if ui
                            .add_enabled(
                                self.connected,
                                egui::Checkbox::new(&mut enabled, "Steuerung aktiv (Master)"),
                            )
                            .changed()
                        {
                            self.config.controls.enabled = enabled;
                            self.settings_form.controls_enabled = enabled;
                            self.send_cmd(ClientCommand::SetControlsEnabled { enabled });
                        }

                        ui.add_space(10.0);
                        let mut dry_run = self.config.controls.dry_run;
                        if ui
                            .add_enabled(
                                self.connected,
                                egui::Checkbox::new(&mut dry_run, "Dry-Run (nur simulieren)"),
                            )
                            .on_hover_text(
                                "Simuliert & protokolliert alle Tastendrücke ohne echte Eingaben ans Spiel zu senden",
                            )
                            .changed()
                        {
                            self.config.controls.dry_run = dry_run;
                            self.settings_form.controls_dry_run = dry_run;
                            self.send_cmd(ClientCommand::SetControlsDryRun { enabled: dry_run });
                        }

                        ui.add_space(10.0);
                        let mut pilot_seat = self.config.controls.require_pilot_seat;
                        if ui
                            .add_enabled(
                                self.connected,
                                egui::Checkbox::new(&mut pilot_seat, "Nur im Pilotensitz"),
                            )
                            .on_hover_text(
                                "Blockiert Sprach-/CLI-Befehle, solange Game.log keinen aktiven Pilotensitz meldet",
                            )
                            .changed()
                        {
                            self.config.controls.require_pilot_seat = pilot_seat;
                            self.settings_form.controls_require_pilot_seat = pilot_seat;
                            self.send_cmd(ClientCommand::SetControlsRequirePilotSeat {
                                enabled: pilot_seat,
                            });
                        }

                        ui.add_space(10.0);
                        let mut block_danger = self.config.controls.block_dangerous;
                        if ui
                            .add_enabled(
                                self.connected,
                                egui::Checkbox::new(
                                    &mut block_danger,
                                    "Gefährliche Befehle sperren & loggen",
                                ),
                            )
                            .on_hover_text(
                                "Blockiert & protokolliert Self-Destruct, Eject, Exit Seat sowie Backspace / Alt+Y",
                            )
                            .changed()
                        {
                            self.config.controls.block_dangerous = block_danger;
                            self.settings_form.controls_block_dangerous = block_danger;
                            self.send_cmd(ClientCommand::SetControlsBlockDangerous {
                                enabled: block_danger,
                            });
                        }
                    });

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Backend-Auswahl:").color(TEXT_MUTED));
                        let mut backend_sel = self.config.controls.backend.clone();
                        let cur_lbl = match backend_sel.as_str() {
                            "uinput" => "uinput (nativ Linux)",
                            "ydotool" => "ydotool (Daemon)",
                            "dry_run" => "Dry-Run (Simulation)",
                            _ => "Auto (uinput → ydotool)",
                        };
                        let mut changed_backend = false;
                        egui::ComboBox::from_id_salt("controls_tab_backend_combo")
                            .selected_text(cur_lbl)
                            .width(210.0)
                            .show_ui(ui, |ui| {
                                for (val, lbl) in [
                                    ("auto", "Auto (uinput → ydotool)"),
                                    ("uinput", "uinput (nativ Linux)"),
                                    ("ydotool", "ydotool (Daemon)"),
                                    ("dry_run", "Dry-Run (Simulation)"),
                                ] {
                                    if ui
                                        .selectable_value(&mut backend_sel, val.to_string(), lbl)
                                        .changed()
                                    {
                                        changed_backend = true;
                                    }
                                }
                            });
                        if changed_backend && self.connected {
                            self.config.controls.backend = backend_sel.clone();
                            self.settings_form.controls_backend = backend_sel.clone();
                            self.send_cmd(ClientCommand::SetControlsBackend {
                                backend: backend_sel,
                            });
                        }

                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(format!(
                                "Test-Verzögerung: {} ms (in Einstellungen anpassbar) · Primär: LLM Tool-Calling · Fallback: Lokaler Phrasen-Matcher",
                                self.config.controls.test_delay_ms
                            ))
                            .size(11.5)
                            .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(10.0);

                // 2. Action / Macro Editor Card (controls.toml)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Aktion / Makro erstellen oder anpassen (controls.toml)");
                    ui.label(
                        RichText::new(
                            "Syntax: N · LAlt+N · Hold:B:500 · F5*3 · Makro: LAlt+N; wait:250; N; wait:150; L (evdev-Scancodes; alle Standard-Tasten sind QWERTZ-identisch, Y/Z ggf. beachten).",
                        )
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);

                    egui::Grid::new("controls_editor_grid")
                        .num_columns(4)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("ID:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_id)
                                    .hint_text("z. B. cargo_doors oder landing_gear")
                                    .desired_width(210.0),
                            );
                            ui.label(RichText::new("Name:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_name)
                                    .hint_text("z. B. Frachtrampe öffnen")
                                    .desired_width(240.0),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Tasten / Makro:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_keys)
                                    .hint_text("z. B. LAlt+N; wait:250; N")
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(210.0),
                            );
                            ui.label(RichText::new("Kategorie:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_category)
                                    .hint_text("Benutzer / Flug & Landung / Makros")
                                    .desired_width(240.0),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Sprach-Phrasen:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_phrases)
                                    .hint_text("kommagetrennt, z. B. rampe auf, frachtraum öffnen")
                                    .desired_width(210.0),
                            );
                            ui.label(RichText::new("Beschreibung:").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.ctrl_edit_description)
                                    .hint_text("Kurzinfo für das LLM & Cockpit")
                                    .desired_width(240.0),
                            );
                            ui.end_row();
                        });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.ctrl_edit_enabled, "Aktiv");
                        ui.checkbox(&mut self.ctrl_edit_dangerous, "Als gefährlich markieren");

                        let can_save = self.connected
                            && !self.ctrl_edit_id.trim().is_empty()
                            && !self.ctrl_edit_name.trim().is_empty()
                            && !self.ctrl_edit_keys.trim().is_empty();
                        if ui.add_enabled(can_save, accent_button("Speichern")).clicked() {
                            let phrases: Vec<String> = self
                                .ctrl_edit_phrases
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            self.send_cmd(ClientCommand::ControlUpsertAction {
                                id: self.ctrl_edit_id.trim().to_string(),
                                name: self.ctrl_edit_name.trim().to_string(),
                                category: self.ctrl_edit_category.trim().to_string(),
                                description: self.ctrl_edit_description.trim().to_string(),
                                keys: self.ctrl_edit_keys.trim().to_string(),
                                phrases,
                                enabled: self.ctrl_edit_enabled,
                                dangerous: self.ctrl_edit_dangerous,
                            });
                        }
                        if ui.add(subtle_button("Formular leeren")).clicked() {
                            self.ctrl_edit_id.clear();
                            self.ctrl_edit_name.clear();
                            self.ctrl_edit_category = "Benutzer".to_string();
                            self.ctrl_edit_description.clear();
                            self.ctrl_edit_keys.clear();
                            self.ctrl_edit_phrases.clear();
                            self.ctrl_edit_enabled = true;
                            self.ctrl_edit_dangerous = false;
                        }
                    });
                });

                ui.add_space(10.0);

                // 3. Action Catalog Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        section_title(ui, "Aktions-Katalog");
                        ui.add_space(6.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ctrl_filter)
                                .hint_text("ID, Name, Taste oder Phrase suchen…")
                                .desired_width(240.0),
                        );
                        if !self.ctrl_filter.is_empty() && ui.small_button("✕").clicked() {
                            self.ctrl_filter.clear();
                        }
                    });

                    ui.add_space(4.0);
                    let categories = [
                        "",
                        "Flug & Landung",
                        "Antrieb & Quantum",
                        "Systeme & Start",
                        "Energieverteilung",
                        "Schilde",
                        "Sensoren & Kampf",
                        "Makros",
                        "Benutzer",
                    ];
                    ui.horizontal_wrapped(|ui| {
                        for cat in categories {
                            let selected = self.ctrl_category_filter == cat;
                            let lbl = if cat.is_empty() { "Alle" } else { cat };
                            let btn = egui::Button::new(
                                RichText::new(lbl).size(11.5).color(if selected {
                                    Color32::WHITE
                                } else {
                                    TEXT_MUTED
                                }),
                            )
                            .fill(if selected { ACCENT_INDIGO } else { BG_ELEVATED })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected { ACCENT_VIOLET } else { BORDER_SUBTLE },
                            ))
                            .corner_radius(CornerRadius::same(5));
                            if ui.add(btn).clicked() {
                                self.ctrl_category_filter = cat.to_string();
                            }
                        }
                    });

                    ui.add_space(6.0);

                    let needle = self.ctrl_filter.trim().to_lowercase();
                    let cat_filter = self.ctrl_category_filter.clone();
                    let actions_snapshot: Vec<ShipAction> = self
                        .controls
                        .actions
                        .iter()
                        .filter(|a| {
                            if !cat_filter.is_empty() && a.category != cat_filter {
                                return false;
                            }
                            if needle.is_empty() {
                                return true;
                            }
                            a.id.to_lowercase().contains(&needle)
                                || a.name.to_lowercase().contains(&needle)
                                || a.keys.to_lowercase().contains(&needle)
                                || a.category.to_lowercase().contains(&needle)
                                || a.phrases
                                    .iter()
                                    .any(|p| p.to_lowercase().contains(&needle))
                        })
                        .cloned()
                        .collect();

                    let mut toggle_cmd: Option<(String, bool)> = None;
                    let mut trigger_cmd: Option<String> = None;
                    let mut edit_target: Option<ShipAction> = None;
                    let mut reset_cmd: Option<String> = None;
                    let mut delete_cmd: Option<String> = None;

                    egui::ScrollArea::vertical()
                        .id_salt("controls_catalog_scroll")
                        .max_height(330.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("controls_catalog_grid")
                                .striped(true)
                                .num_columns(6)
                                .spacing([12.0, 6.0])
                                .min_col_width(40.0)
                                .show(ui, |ui| {
                                    ui.label(RichText::new("An").strong().color(TEXT_MUTED));
                                    ui.label(RichText::new("Aktion").strong().color(TEXT_MUTED));
                                    ui.label(RichText::new("Kategorie").strong().color(TEXT_MUTED));
                                    ui.label(RichText::new("Keybind").strong().color(TEXT_MUTED));
                                    ui.label(
                                        RichText::new("Fallback-Phrasen")
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.label(RichText::new("Aktionen").strong().color(TEXT_MUTED));
                                    ui.end_row();

                                    for action in &actions_snapshot {
                                        let mut is_on = action.enabled;
                                        if ui
                                            .add_enabled(
                                                self.connected,
                                                egui::Checkbox::without_text(&mut is_on),
                                            )
                                            .changed()
                                        {
                                            toggle_cmd = Some((action.id.clone(), is_on));
                                        }

                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(&action.name)
                                                        .strong()
                                                        .color(if action.enabled {
                                                            TEXT_PRIMARY
                                                        } else {
                                                            TEXT_MUTED
                                                        }),
                                                );
                                                if action.overridden {
                                                    pill_badge(ui, "Angepasst", COLOR_AMBER);
                                                } else if !action.builtin {
                                                    pill_badge(ui, "Eigen", ACCENT_VIOLET);
                                                }
                                                if action.dangerous {
                                                    pill_badge(ui, "Gefährlich", COLOR_RED);
                                                }
                                            });
                                            ui.label(
                                                RichText::new(&action.id)
                                                    .size(11.0)
                                                    .monospace()
                                                    .color(TEXT_MUTED),
                                            );
                                        });

                                        pill_badge(ui, &action.category, ACCENT_VIOLET);
                                        pill_badge(ui, &action.keys, ACCENT_CYAN);

                                        let phrases_preview = if action.phrases.is_empty() {
                                            "—".to_string()
                                        } else {
                                            let joined = action.phrases.join(", ");
                                            if joined.chars().count() > 36 {
                                                let cut: String = joined.chars().take(35).collect();
                                                format!("{cut}…")
                                            } else {
                                                joined
                                            }
                                        };
                                        let p_lbl = ui.label(
                                            RichText::new(phrases_preview)
                                                .size(11.5)
                                                .color(TEXT_MUTED),
                                        );
                                        if !action.phrases.is_empty() {
                                            p_lbl.on_hover_text(action.phrases.join(", "));
                                        }

                                        ui.horizontal(|ui| {
                                            if ui
                                                .add_enabled(
                                                    self.connected,
                                                    egui::Button::new("Test").small(),
                                                )
                                                .on_hover_text(format!(
                                                    "Löst '{}' nach {} ms aus",
                                                    action.name,
                                                    self.config.controls.test_delay_ms
                                                ))
                                                .clicked()
                                            {
                                                trigger_cmd = Some(action.id.clone());
                                            }
                                            if ui.small_button("Bearbeiten").clicked() {
                                                edit_target = Some(action.clone());
                                            }
                                            if action.builtin && action.overridden {
                                                if ui
                                                    .add_enabled(
                                                        self.connected,
                                                        egui::Button::new("Reset").small(),
                                                    )
                                                    .clicked()
                                                {
                                                    reset_cmd = Some(action.id.clone());
                                                }
                                            } else if !action.builtin
                                                && ui
                                                    .add_enabled(
                                                        self.connected,
                                                        egui::Button::new("Löschen").small(),
                                                    )
                                                    .clicked()
                                            {
                                                delete_cmd = Some(action.id.clone());
                                            }
                                        });
                                        ui.end_row();
                                    }
                                });
                        });

                    if let Some((action_id, enabled)) = toggle_cmd {
                        self.send_cmd(ClientCommand::ControlSetActionEnabled { action_id, enabled });
                    }
                    if let Some(action_id) = trigger_cmd {
                        let delay = if self.config.controls.dry_run
                            || self.config.controls.backend == "dry_run"
                        {
                            0
                        } else {
                            self.config.controls.test_delay_ms
                        };
                        self.send_cmd(ClientCommand::ControlTrigger {
                            action_id,
                            repeat: None,
                            delay_ms: delay,
                        });
                    }
                    if let Some(a) = edit_target {
                        self.ctrl_edit_id = a.id;
                        self.ctrl_edit_name = a.name;
                        self.ctrl_edit_category = a.category;
                        self.ctrl_edit_description = a.description;
                        self.ctrl_edit_keys = a.keys;
                        self.ctrl_edit_phrases = a.phrases.join(", ");
                        self.ctrl_edit_enabled = a.enabled;
                        self.ctrl_edit_dangerous = a.dangerous;
                    }
                    if let Some(action_id) = reset_cmd {
                        self.send_cmd(ClientCommand::ControlResetAction { action_id });
                    }
                    if let Some(action_id) = delete_cmd {
                        self.send_cmd(ClientCommand::ControlDeleteAction { action_id });
                    }
                });

                ui.add_space(10.0);

                // 4. Control & Security Audit Log Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_title(ui, "Steuerungs- & Sicherheits-Protokoll (Audit-Log)");
                        ui.add_space(8.0);
                        pill_badge(
                            ui,
                            &format!("{} Einträge", self.controls.audit_log.len()),
                            TEXT_MUTED,
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    self.connected && !self.controls.audit_log.is_empty(),
                                    subtle_button("Protokoll leeren"),
                                )
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::ControlClearAudit);
                            }
                        });
                    });
                    ui.add_space(6.0);

                    if self.controls.audit_log.is_empty() {
                        ui.label(
                            RichText::new(
                                "Noch keine Steuerbefehle oder Sicherheits-Blockierungen protokolliert.",
                            )
                            .color(TEXT_MUTED),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("controls_audit_scroll")
                            .max_height(210.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Grid::new("controls_audit_grid")
                                    .striped(true)
                                    .num_columns(6)
                                    .spacing([12.0, 5.0])
                                    .min_col_width(55.0)
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("Zeit").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Quelle").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Status").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Aktion").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Tasten").strong().color(TEXT_MUTED));
                                        ui.label(RichText::new("Detail").strong().color(TEXT_MUTED));
                                        ui.end_row();

                                        for entry in self.controls.audit_log.iter().rev() {
                                            render_audit_row(ui, entry);
                                        }
                                    });
                            });
                    }
                });
            });
    }
}

fn render_audit_row(ui: &mut egui::Ui, entry: &ControlAuditEntry) {
    let (status_lbl, status_col) = match entry.outcome.as_str() {
        "executed" => ("Ausgeführt", COLOR_EMERALD),
        "dry_run" => ("Dry-Run", COLOR_AMBER),
        "blocked" => ("Blockiert", COLOR_RED),
        _ => ("Fehler", COLOR_RED),
    };
    ui.label(RichText::new(&entry.ts).monospace().color(TEXT_MUTED));
    pill_badge(ui, &entry.source.to_uppercase(), ACCENT_VIOLET);
    pill_badge(ui, status_lbl, status_col);
    ui.label(RichText::new(&entry.action_name).strong().color(TEXT_PRIMARY));
    ui.label(
        RichText::new(&entry.keys_summary)
            .monospace()
            .color(ACCENT_CYAN),
    );
    ui.label(RichText::new(&entry.detail).size(12.0).color(TEXT_PRIMARY));
    ui.end_row();
}
