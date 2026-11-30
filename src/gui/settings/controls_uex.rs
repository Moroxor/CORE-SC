//! Settings sub-tabs: Ship Controls & UEX Corp API 2.0 Market Integration.

use super::super::CockpitApp;
use super::super::theme::*;
use crate::ipc::ClientCommand;
use eframe::egui::{self, RichText};

impl CockpitApp {
    pub(super) fn render_settings_controls(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, "Schiffssteuerung & Input-Backend");
            ui.add_space(4.0);

            egui::Grid::new("settings_controls_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .min_col_width(180.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Master-Schalter").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.controls_enabled,
                            "Schiffssteuerung per LLM Tool-Calling & Offline-Fallback aktivieren",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Input-Backend").color(TEXT_MUTED));
                    let b_lbl = match self.settings_form.controls_backend.as_str() {
                        "uinput" => "uinput (nativ Linux)",
                        "ydotool" => "ydotool (Daemon-Fallback)",
                        "dry_run" => "Dry-Run (Simulation)",
                        _ => "Auto (uinput → ydotool)",
                    };
                    egui::ComboBox::from_id_salt("settings_controls_backend_combo")
                        .selected_text(b_lbl)
                        .width(260.0)
                        .show_ui(ui, |ui| {
                            for (val, lbl) in [
                                ("auto", "Auto (uinput → ydotool)"),
                                ("uinput", "uinput (nativ Linux)"),
                                ("ydotool", "ydotool (Daemon-Fallback)"),
                                ("dry_run", "Dry-Run (Simulation)"),
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut self.settings_form.controls_backend,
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

                    ui.label(RichText::new("Dry-Run-Modus").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.controls_dry_run,
                            "Tastendrücke nur simulieren & loggen (keine echten Eingaben)",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Pilotensitz-Guard").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.controls_require_pilot_seat,
                            "Nur ausführen, wenn Game.log den Pilotensitz meldet",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Gefährliche Befehle").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.controls_block_dangerous,
                            "Self-Destruct, Eject, Exit Seat, Backspace & Alt+Y sperren & loggen",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("GUI Test-Verzögerung").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.settings_form.controls_test_delay_ms)
                                .range(0..=10_000)
                                .speed(100)
                                .suffix(" ms"),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();
                });
        });
    }

    pub(super) fn render_settings_uex(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section_title(ui, "UEX Corp API 2.0 (Preise, Routen, Raffinerien & Fuel)");
                ui.add_space(8.0);
                if self.config.uex.enabled {
                    pill_badge(ui, "UEX: Aktiv", COLOR_EMERALD);
                } else {
                    pill_badge(ui, "UEX: Deaktiviert", TEXT_MUTED);
                }
                if self.config.has_uex_api_key {
                    pill_badge(ui, "Bearer-Token gesetzt", ACCENT_CYAN);
                } else {
                    pill_badge(ui, "Public GET (ohne Key)", TEXT_MUTED);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, subtle_button("Cache leeren"))
                        .clicked()
                    {
                        self.send_cmd(ClientCommand::UexClearCache);
                    }
                    if ui
                        .add_enabled(
                            self.connected && self.config.uex.enabled,
                            subtle_button("Jetzt aktualisieren"),
                        )
                        .clicked()
                    {
                        self.send_cmd(ClientCommand::UexRefresh { force: true });
                    }
                });
            });
            ui.add_space(6.0);

            egui::Grid::new("settings_uex_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .min_col_width(190.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("UEX-Integration").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.uex_enabled,
                            "UEX-Tools für Co-Pilot & Handel-Tab aktivieren (Read-Only)",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("UEX API Base URL").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.uex_base_url)
                                .hint_text("https://api.uexcorp.space/2.0")
                                .desired_width(420.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("UEX Bearer-Token (optional)").color(TEXT_MUTED));
                    ui.vertical(|ui| {
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.settings_form.new_uex_api_key)
                                    .password(true)
                                    .hint_text("Optional (leer = unverändert · Public GET läuft auch ohne Key)")
                                    .desired_width(420.0),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                        ui.label(
                            RichText::new("Alternativ via .env: UEX_API_KEY=… (https://uexcorp.space/api/apps)")
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                    ui.end_row();

                    ui.label(RichText::new("Preis-Cache TTL").color(TEXT_MUTED));
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.settings_form.uex_price_cache_ttl_mins)
                                    .range(5..=1440)
                                    .speed(5)
                                    .suffix(" min"),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                        ui.label(
                            RichText::new("(Standard: 30 min · persistiert in uex_cache/)")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    });
                    ui.end_row();

                    ui.label(RichText::new("Katalog-Cache TTL").color(TEXT_MUTED));
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add(
                                egui::DragValue::new(
                                    &mut self.settings_form.uex_catalog_cache_ttl_hours,
                                )
                                .range(1..=168)
                                .speed(1)
                                .suffix(" h"),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                        ui.label(
                            RichText::new("(Commodities, Terminals, Schiffe & Raffinerie-Methoden)")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    });
                    ui.end_row();

                    ui.label(RichText::new("Standard-Sternensystem").color(TEXT_MUTED));
                    let sys_lbl = if self.settings_form.uex_default_star_system.trim().is_empty() {
                        "Alle Systeme"
                    } else {
                        self.settings_form.uex_default_star_system.as_str()
                    };
                    egui::ComboBox::from_id_salt("settings_uex_system_combo")
                        .selected_text(sys_lbl)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (val, lbl) in [
                                ("", "Alle Systeme"),
                                ("Stanton", "Stanton"),
                                ("Pyro", "Pyro"),
                                ("Nyx", "Nyx"),
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut self.settings_form.uex_default_star_system,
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

                    ui.label(RichText::new("Illegale Waren (Standard)").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.uex_include_illegal,
                            "Drogen / Schmuggelwaren standardmäßig in Routenvorschlägen einschließen",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Outposts meiden (Standard)").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.uex_avoid_outposts,
                            "Nur Städte & Raumstationen (instanzierte Hangars, weniger Risiko)",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Standard-Handelsbudget").color(TEXT_MUTED));
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.settings_form.uex_default_budget_auec)
                                    .range(0..=500_000_000)
                                    .speed(25_000)
                                    .suffix(" aUEC"),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                        ui.label(RichText::new("(0 = unbegrenzt)").size(11.5).color(TEXT_MUTED));
                    });
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                kv_line(ui, "Letzter Preis-Sync:", &self.uex.last_price_sync, ACCENT_CYAN);
                ui.add_space(10.0);
                kv_line(
                    ui,
                    "Kataloge:",
                    &format!(
                        "{} Waren · {} Terminals · {} Schiffe",
                        self.uex.commodities_count,
                        self.uex.terminals_count,
                        self.uex.vehicles_count
                    ),
                    TEXT_PRIMARY,
                );
                ui.add_space(10.0);
                kv_line(
                    ui,
                    "Marktdaten:",
                    &format!(
                        "{} Preise · {} Raw · {} Items · {} Raffinerien · {} Fuel",
                        self.uex.commodity_prices_count,
                        self.uex.raw_prices_count,
                        self.uex.item_prices_count,
                        self.uex.refinery_yields_count,
                        self.uex.fuel_prices_count
                    ),
                    TEXT_PRIMARY,
                );
            });
            if let Some(ref err) = self.uex.last_error {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("Letzter UEX-Fehler: {err}")).color(COLOR_RED).size(12.0));
            }
        });
    }
}
