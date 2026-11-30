//! Fleet (Hangar) & Live Game.log Events tabs.

use super::theme::*;
use super::CockpitApp;
use crate::ipc::ClientCommand;
use eframe::egui::{self, RichText};

// ---------------------------------------------------------------------------
// Tab 3: Flotte
// ---------------------------------------------------------------------------

impl CockpitApp {
    pub(super) fn render_fleet_tab(&mut self, ui: &mut egui::Ui) {
        let entitlements = self
            .fleet
            .asop_entitlements
            .or(self.state.asop_entitlements);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                section_title(ui, "Hangar & Flotte");
                ui.add_space(8.0);
                let ent_text = entitlements
                    .map(|n| format!("ASOP-Entitlements: {n}"))
                    .unwrap_or_else(|| "ASOP-Entitlements: —".to_string());
                pill_badge(ui, &ent_text, ACCENT_CYAN);
                pill_badge(
                    ui,
                    &format!("Erkannte Schiffe: {}", self.fleet.entries.len()),
                    ACCENT_VIOLET,
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, accent_button("Logs neu scannen"))
                        .clicked()
                    {
                        self.send_cmd(ClientCommand::FleetScan);
                    }
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            // Add manual ship row
            let mut add_now = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Schiff hinzufügen:").color(TEXT_MUTED));
                let resp = ui.add_enabled(
                    self.connected,
                    egui::TextEdit::singleline(&mut self.fleet_add_input)
                        .hint_text("z. B. Drake Vulture, RSI Zeus Mk II CL")
                        .desired_width(280.0),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    add_now = true;
                }
                if ui
                    .add_enabled(
                        self.connected && !self.fleet_add_input.trim().is_empty(),
                        subtle_button("Hinzufügen"),
                    )
                    .clicked()
                {
                    add_now = true;
                }
            });
            if add_now {
                let ship = self.fleet_add_input.trim().to_string();
                if !ship.is_empty() {
                    self.fleet_add_input.clear();
                    self.send_cmd(ClientCommand::FleetAdd { ship });
                }
            }
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.fleet.entries.is_empty() {
                ui.label(
                    RichText::new(
                        "Noch keine Schiffe in der Flotte. Klicke oben auf 'Logs neu scannen' oder füge manuell ein Schiff hinzu.",
                    )
                    .color(TEXT_MUTED),
                );
                return;
            }

            let mut ship_to_ignore: Option<String> = None;

            egui::ScrollArea::vertical()
                .id_salt("fleet_table_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("fleet_table_grid")
                        .striped(true)
                        .num_columns(6)
                        .spacing([18.0, 8.0])
                        .min_col_width(50.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("#").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Schiff").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Quelle").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Events").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Zuletzt").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Aktion").strong().color(TEXT_MUTED));
                            ui.end_row();

                            for (idx, entry) in self.fleet.entries.iter().enumerate() {
                                ui.label(
                                    RichText::new(format!("{}", idx + 1))
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );
                                ui.label(RichText::new(&entry.name).strong().color(TEXT_PRIMARY));
                                let src_color = if entry.source == "Game.log" {
                                    ACCENT_CYAN
                                } else {
                                    ACCENT_VIOLET
                                };
                                pill_badge(ui, &entry.source, src_color);

                                let ev_str = entry
                                    .events
                                    .map(|n| n.to_string())
                                    .unwrap_or_else(|| "—".to_string());
                                ui.label(RichText::new(ev_str).monospace().color(TEXT_PRIMARY));
                                ui.label(
                                    RichText::new(&entry.last_seen)
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );

                                if ui
                                    .add_enabled(
                                        self.connected,
                                        egui::Button::new("Ausblenden").small(),
                                    )
                                    .clicked()
                                {
                                    ship_to_ignore = Some(entry.name.clone());
                                }
                                ui.end_row();
                            }
                        });
                });

            if let Some(ship) = ship_to_ignore {
                self.send_cmd(ClientCommand::FleetIgnore { ship });
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Tab 3: Events
// ---------------------------------------------------------------------------

impl CockpitApp {
    pub(super) fn render_events_tab(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section_title(ui, "Live Game.log Events");
                ui.add_space(8.0);
                pill_badge(
                    ui,
                    &format!("Aktuelle Events: {}", self.state.recent_events.len()),
                    ACCENT_CYAN,
                );
                pill_badge(
                    ui,
                    &format!("Geparste Zeilen: {}", self.debug.parsed_lines),
                    TEXT_MUTED,
                );
                pill_badge(
                    ui,
                    &format!("Treffer gesamt: {}", self.debug.matched_events),
                    ACCENT_VIOLET,
                );
            });
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.state.recent_events.is_empty() {
                ui.label(
                    RichText::new(
                        "Noch keine Star-Citizen-Events in dieser Session empfangen. Im Tab 'Debug' kannst du jederzeit Test-Szenarien injizieren.",
                    )
                    .color(TEXT_MUTED),
                );
                return;
            }

            egui::ScrollArea::vertical()
                .id_salt("events_list_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("events_table_grid")
                        .striped(true)
                        .num_columns(5)
                        .spacing([14.0, 8.0])
                        .min_col_width(60.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Zeit").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Typ").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Prio").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Proaktiv").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Beschreibung").strong().color(TEXT_MUTED));
                            ui.end_row();

                            for ev in self.state.recent_events.iter().rev() {
                                let (prio_label, prio_color) = match ev.priority {
                                    3.. => ("HOCH", COLOR_RED),
                                    2 => ("MITTEL", COLOR_AMBER),
                                    _ => ("INFO", ACCENT_CYAN),
                                };
                                ui.label(
                                    RichText::new(&ev.timestamp)
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );
                                pill_badge(ui, &ev.kind, prio_color);
                                pill_badge(ui, prio_label, prio_color);
                                ui.label(
                                    RichText::new(if ev.proactive { "Ja" } else { "—" }).color(
                                        if ev.proactive {
                                            COLOR_EMERALD
                                        } else {
                                            TEXT_MUTED
                                        },
                                    ),
                                );
                                ui.label(RichText::new(&ev.summary).color(TEXT_PRIMARY));
                                ui.end_row();
                            }
                        });
                });
        });
    }
}
