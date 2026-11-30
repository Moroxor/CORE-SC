//! Trade / UEX Corp tab: interactive trade-route optimizer & multi-category price explorer
//! (Commodities, Raw Ores, Ships Buy/Rent/Specs, Items, Refineries, Fuel) with live sync from LLM voice lookups.

use super::CockpitApp;
use super::theme::*;
use crate::ipc::ClientCommand;
use crate::uex::{UexQueryPayload, UexQueryResult};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TradeSubTab {
    Routes,
    Prices,
}

#[derive(Debug, Clone)]
pub(super) struct TradeUiState {
    pub(super) sub_tab: TradeSubTab,
    // Route finder inputs
    pub(super) ship_name: String,
    pub(super) scu_text: String,
    pub(super) budget_text: String,
    pub(super) origin: String,
    pub(super) destination: String,
    pub(super) route_system: String,
    pub(super) route_commodity: String,
    pub(super) include_illegal: bool,
    pub(super) avoid_outposts: bool,
    pub(super) sort_by: String,
    // Price search inputs
    pub(super) price_category: String,
    pub(super) price_query: String,
    pub(super) price_system: String,
    pub(super) price_location: String,
    pub(super) price_mode: String,
    pub(super) price_include_illegal: bool,
}

impl Default for TradeUiState {
    fn default() -> Self {
        Self {
            sub_tab: TradeSubTab::Routes,
            ship_name: String::new(),
            scu_text: String::new(),
            budget_text: String::new(),
            origin: String::new(),
            destination: String::new(),
            route_system: String::new(),
            route_commodity: String::new(),
            include_illegal: false,
            avoid_outposts: false,
            sort_by: "profit".to_string(),
            price_category: "commodity".to_string(),
            price_query: String::new(),
            price_system: String::new(),
            price_location: String::new(),
            price_mode: "best_sell".to_string(),
            price_include_illegal: true,
        }
    }
}

fn fmt_cr(val: f64) -> String {
    let n = val.round() as i64;
    if n.abs() >= 1_000_000 {
        format!("{:.2}M", val / 1_000_000.0)
    } else if n.abs() >= 10_000 {
        format!("{:.1}k", val / 1_000.0)
    } else {
        format!("{n}")
    }
}

impl CockpitApp {
    pub(super) fn render_trade_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("trade_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Header & Cache Status Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        section_title(ui, "UEX Corp Handel & Marktdaten");
                        ui.add_space(6.0);
                        let (badge_txt, badge_col) = self.format_uex_badge();
                        pill_badge(ui, &badge_txt, badge_col);
                        if self.uex.commodities_count > 0 {
                            pill_badge(
                                ui,
                                &format!(
                                    "{} Waren · {} Terminals · {} Schiffe",
                                    self.uex.commodities_count,
                                    self.uex.terminals_count,
                                    self.uex.vehicles_count
                                ),
                                TEXT_MUTED,
                            );
                        }
                        if self.uex.commodity_prices_count > 0 {
                            pill_badge(
                                ui,
                                &format!("{} Preise (Sync: {})", self.uex.commodity_prices_count, self.uex.last_price_sync),
                                ACCENT_CYAN,
                            );
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    self.connected && self.config.uex.enabled,
                                    accent_button("UEX aktualisieren"),
                                )
                                .on_hover_text("Aktualisiert Kataloge, Commodity-/Raw-Preise, Raffinerien & Fuel von UEX API 2.0")
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::UexRefresh { force: true });
                            }
                            if ui
                                .add(subtle_button("Aus Cockpit übernehmen"))
                                .on_hover_text("Übernimmt aktuelles Schiff & Standort aus der Live-Telemetrie")
                                .clicked()
                            {
                                if !self.state.current_ship.is_empty()
                                    && self.state.current_ship != "Zu Fuß / Unbekannt"
                                {
                                    self.trade_ui.ship_name = self.state.current_ship.clone();
                                    self.trade_ui.scu_text.clear();
                                }
                                if !self.state.location.is_empty()
                                    && self.state.location != "Unbekannt"
                                {
                                    self.trade_ui.origin = self.state.location.clone();
                                }
                            }
                        });
                    });

                    if let Some(ref err) = self.uex.last_error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("⚠ {err}")).color(COLOR_AMBER).size(12.0));
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        for (sub, lbl) in [
                            (TradeSubTab::Routes, "Routen-Finder"),
                            (TradeSubTab::Prices, "Preise & Suche"),
                        ] {
                            let active = self.trade_ui.sub_tab == sub;
                            let btn = egui::Button::new(
                                RichText::new(lbl).size(12.5).strong().color(if active {
                                    Color32::WHITE
                                } else {
                                    TEXT_MUTED
                                }),
                            )
                            .fill(if active { ACCENT_INDIGO } else { BG_ELEVATED })
                            .stroke(if active {
                                Stroke::new(1.0_f32, ACCENT_VIOLET)
                            } else {
                                Stroke::new(1.0_f32, BORDER_SUBTLE)
                            })
                            .corner_radius(CornerRadius::same(6));
                            if ui.add(btn).clicked() {
                                self.trade_ui.sub_tab = sub;
                            }
                        }
                    });
                });

                ui.add_space(10.0);

                // 2. Active Query Form
                match self.trade_ui.sub_tab {
                    TradeSubTab::Routes => self.render_route_search_card(ui),
                    TradeSubTab::Prices => self.render_price_search_card(ui),
                }

                ui.add_space(10.0);

                // 3. Result Table (updated by GUI search OR by Co-Pilot Voice/Chat UEX tool calls!)
                if let Some(result) = self.last_uex_result.clone() {
                    self.render_uex_result_card(ui, &result);
                } else {
                    card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(
                                "Noch keine UEX-Abfrage ausgeführt. Starte oben eine Suche oder frag deinen Co-Piloten per Funk/Chat nach Preisen, Routen, Schiffen, Komponenten oder Raffinerien — die Ergebnisse landen automatisch hier.",
                            )
                            .color(TEXT_MUTED),
                        );
                    });
                }
            });
    }

    fn render_route_search_card(&mut self, ui: &mut egui::Ui) {
        let mut trigger = false;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Grid::new("trade_route_form_grid")
                .num_columns(4)
                .spacing([12.0, 8.0])
                .min_col_width(110.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Schiff").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.trade_ui.ship_name)
                            .hint_text(format!("Auto: {}", self.state.current_ship))
                            .desired_width(210.0),
                    );
                    ui.label(RichText::new("SCU-Override").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.trade_ui.scu_text)
                            .hint_text("leer = Schiff-SCU")
                            .desired_width(130.0),
                    );
                    ui.end_row();

                    ui.label(RichText::new("Startort").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.trade_ui.origin)
                            .hint_text("optional (z. B. Orison, Crusader)")
                            .desired_width(210.0),
                    );
                    ui.label(RichText::new("Zielort").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.trade_ui.destination)
                            .hint_text("optional (z. B. Area18)")
                            .desired_width(210.0),
                    );
                    ui.end_row();

                    ui.label(RichText::new("Budget (aUEC)").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.trade_ui.budget_text)
                            .hint_text("optional (z. B. 500000)")
                            .desired_width(210.0),
                    );
                    ui.label(RichText::new("Ware (optional)").color(TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.trade_ui.route_commodity)
                            .hint_text("z. B. Gold, RMC, Beryl")
                            .desired_width(210.0),
                    );
                    ui.end_row();

                    ui.label(RichText::new("System").color(TEXT_MUTED));
                    let sys_lbl = if self.trade_ui.route_system.is_empty() {
                        "Alle / Standard"
                    } else {
                        self.trade_ui.route_system.as_str()
                    };
                    egui::ComboBox::from_id_salt("trade_route_sys_combo")
                        .selected_text(sys_lbl)
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            for (v, l) in [
                                ("", "Alle / Standard"),
                                ("Stanton", "Stanton"),
                                ("Pyro", "Pyro"),
                                ("Nyx", "Nyx"),
                            ] {
                                ui.selectable_value(&mut self.trade_ui.route_system, v.to_string(), l);
                            }
                        });

                    ui.label(RichText::new("Sortierung").color(TEXT_MUTED));
                    let sort_lbl = match self.trade_ui.sort_by.as_str() {
                        "profit_per_scu" => "Profit pro SCU",
                        "roi" => "ROI (%)",
                        _ => "Gesamt-Profit",
                    };
                    egui::ComboBox::from_id_salt("trade_route_sort_combo")
                        .selected_text(sort_lbl)
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.trade_ui.sort_by, "profit".into(), "Gesamt-Profit");
                            ui.selectable_value(
                                &mut self.trade_ui.sort_by,
                                "profit_per_scu".into(),
                                "Profit pro SCU",
                            );
                            ui.selectable_value(&mut self.trade_ui.sort_by, "roi".into(), "ROI (%)");
                        });
                    ui.end_row();
                });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.trade_ui.include_illegal, "Illegale Waren / Drogen");
                ui.checkbox(&mut self.trade_ui.avoid_outposts, "Keine Outposts (nur Städte/Stationen)");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            self.connected && self.config.uex.enabled,
                            accent_button("Routen suchen"),
                        )
                        .clicked()
                    {
                        trigger = true;
                    }
                });
            });
        });

        if trigger {
            let opt = |s: &str| {
                let t = s.trim();
                (!t.is_empty()).then(|| t.to_string())
            };
            let cargo_scu = self.trade_ui.scu_text.trim().parse::<f64>().ok().filter(|v| *v > 0.0);
            let budget_auec = self
                .trade_ui
                .budget_text
                .replace(['.', ',', '_', ' '], "")
                .parse::<u64>()
                .ok()
                .filter(|v| *v > 0);
            self.send_cmd(ClientCommand::UexFindRoutes {
                ship_name: opt(&self.trade_ui.ship_name),
                cargo_scu,
                budget_auec,
                origin: opt(&self.trade_ui.origin),
                destination: opt(&self.trade_ui.destination),
                star_system: opt(&self.trade_ui.route_system),
                commodity: opt(&self.trade_ui.route_commodity),
                include_illegal: Some(self.trade_ui.include_illegal),
                avoid_outposts: Some(self.trade_ui.avoid_outposts),
                sort_by: self.trade_ui.sort_by.clone(),
                limit: 15,
            });
        }
    }

    fn render_price_search_card(&mut self, ui: &mut egui::Ui) {
        let mut trigger = false;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                for (cat, lbl) in [
                    ("commodity", "Commodities"),
                    ("raw", "Raw-Erze"),
                    ("vehicle_buy", "Schiffe (Kauf)"),
                    ("vehicle_rent", "Schiffe (Miete)"),
                    ("vehicle_info", "Schiffe (SCU)"),
                    ("item", "Items / Komp."),
                    ("refinery", "Raffinerien"),
                    ("fuel", "Treibstoff"),
                ] {
                    let active = self.trade_ui.price_category == cat;
                    let btn = egui::Button::new(
                        RichText::new(lbl).size(12.0).strong().color(if active {
                            Color32::WHITE
                        } else {
                            TEXT_MUTED
                        }),
                    )
                    .fill(if active { ACCENT_INDIGO } else { BG_ELEVATED })
                    .stroke(if active {
                        Stroke::new(1.0_f32, ACCENT_VIOLET)
                    } else {
                        Stroke::new(1.0_f32, BORDER_SUBTLE)
                    })
                    .corner_radius(CornerRadius::same(5));
                    if ui.add(btn).clicked() {
                        self.trade_ui.price_category = cat.to_string();
                    }
                }
            });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.trade_ui.price_query)
                        .hint_text("Suchbegriff (z. B. RMC, Gold, Quantanium, Corsair, XL-1, Quantum Fuel)…")
                        .desired_width(300.0),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    trigger = true;
                }

                let sys_lbl = if self.trade_ui.price_system.is_empty() {
                    "Alle Systeme"
                } else {
                    self.trade_ui.price_system.as_str()
                };
                egui::ComboBox::from_id_salt("trade_price_sys_combo")
                    .selected_text(sys_lbl)
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for (v, l) in [
                            ("", "Alle Systeme"),
                            ("Stanton", "Stanton"),
                            ("Pyro", "Pyro"),
                            ("Nyx", "Nyx"),
                        ] {
                            ui.selectable_value(&mut self.trade_ui.price_system, v.to_string(), l);
                        }
                    });

                if self.trade_ui.price_category == "commodity" {
                    let mode_lbl = match self.trade_ui.price_mode.as_str() {
                        "best_buy" => "Bester Einkauf",
                        "all" => "Alle",
                        _ => "Bester Verkauf",
                    };
                    egui::ComboBox::from_id_salt("trade_price_mode_combo")
                        .selected_text(mode_lbl)
                        .width(130.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.trade_ui.price_mode, "best_sell".into(), "Bester Verkauf");
                            ui.selectable_value(&mut self.trade_ui.price_mode, "best_buy".into(), "Bester Einkauf");
                            ui.selectable_value(&mut self.trade_ui.price_mode, "all".into(), "Alle");
                        });
                }

                if ui
                    .add_enabled(
                        self.connected && self.config.uex.enabled,
                        accent_button("Suchen"),
                    )
                    .clicked()
                {
                    trigger = true;
                }
            });
        });

        if trigger {
            let opt = |s: &str| {
                let t = s.trim();
                (!t.is_empty()).then(|| t.to_string())
            };
            self.send_cmd(ClientCommand::UexSearchPrices {
                category: self.trade_ui.price_category.clone(),
                query: self.trade_ui.price_query.trim().to_string(),
                star_system: opt(&self.trade_ui.price_system),
                location: opt(&self.trade_ui.price_location),
                mode: self.trade_ui.price_mode.clone(),
                include_illegal: self.trade_ui.price_include_illegal,
                limit: 25,
            });
        }
    }

    fn render_uex_result_card(&mut self, ui: &mut egui::Ui, res: &UexQueryResult) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section_title(ui, &res.title);
                ui.add_space(6.0);
                let src_lbl = match res.source.as_str() {
                    "llm" => format!("Co-Pilot Funk/Chat · {}", res.timestamp),
                    "ctl" => format!("CLI · {}", res.timestamp),
                    _ => format!("GUI · {}", res.timestamp),
                };
                pill_badge(
                    ui,
                    &src_lbl,
                    if res.source == "llm" {
                        ACCENT_VIOLET
                    } else {
                        TEXT_MUTED
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, subtle_button("🔊 Vorlesen"))
                        .on_hover_text("Zusammenfassung über die Sprachausgabe vorlesen")
                        .clicked()
                    {
                        self.send_cmd(ClientCommand::SpeakTest {
                            text: res.summary.clone(),
                        });
                    }
                });
            });
            ui.label(RichText::new(&res.summary).size(12.5).color(TEXT_PRIMARY));
            for w in &res.warnings {
                ui.label(RichText::new(format!("⚠ {w}")).size(11.5).color(COLOR_AMBER));
            }
            ui.add_space(6.0);

            match &res.payload {
                UexQueryPayload::Routes { rows, .. } => {
                    if rows.is_empty() {
                        ui.label(RichText::new("Keine Treffer.").color(TEXT_MUTED));
                        return;
                    }
                    egui::ScrollArea::horizontal().id_salt("uex_routes_hscroll").show(ui, |ui| {
                        egui::Grid::new("uex_routes_grid")
                            .striped(true)
                            .num_columns(9)
                            .spacing([12.0, 6.0])
                            .show(ui, |ui| {
                                for h in ["Ware", "Von → Nach", "Kauf", "Verkauf", "+/SCU", "SCU", "Invest", "Profit", "ROI / Hinweise"] {
                                    ui.label(RichText::new(h).strong().size(11.5).color(TEXT_MUTED));
                                }
                                ui.end_row();
                                for r in rows {
                                    let col = if r.is_illegal { COLOR_AMBER } else { TEXT_PRIMARY };
                                    ui.label(RichText::new(&r.commodity).strong().color(col));
                                    ui.label(RichText::new(format!("{} → {}", r.origin_terminal, r.destination_terminal)).color(TEXT_PRIMARY));
                                    ui.label(RichText::new(fmt_cr(r.buy_price)).monospace().color(TEXT_MUTED));
                                    ui.label(RichText::new(fmt_cr(r.sell_price)).monospace().color(ACCENT_CYAN));
                                    ui.label(RichText::new(format!("+{}", fmt_cr(r.profit_per_scu))).monospace().color(COLOR_EMERALD));
                                    ui.label(RichText::new(format!("{:.0}", r.haul_scu)).monospace().color(TEXT_PRIMARY));
                                    ui.label(RichText::new(fmt_cr(r.investment)).monospace().color(TEXT_MUTED));
                                    ui.label(RichText::new(fmt_cr(r.total_profit)).monospace().strong().color(COLOR_EMERALD));
                                    let extra = if r.notes.is_empty() {
                                        format!("{:.1}%", r.roi_pct)
                                    } else {
                                        format!("{:.1}% · {}", r.roi_pct, r.notes.join(", "))
                                    };
                                    ui.label(RichText::new(extra).size(11.5).color(TEXT_MUTED));
                                    ui.end_row();
                                }
                            });
                    });
                }
                UexQueryPayload::CommodityPrices { rows, .. } => {
                    if rows.is_empty() {
                        ui.label(RichText::new("Keine Treffer.").color(TEXT_MUTED));
                        return;
                    }
                    egui::ScrollArea::horizontal().id_salt("uex_comm_hscroll").show(ui, |ui| {
                        egui::Grid::new("uex_comm_grid")
                            .striped(true)
                            .num_columns(7)
                            .spacing([12.0, 6.0])
                            .show(ui, |ui| {
                                for h in ["Ware", "Terminal", "Ort / System", "Kauf", "Verkauf", "Stock / Demand", "Alter"] {
                                    ui.label(RichText::new(h).strong().size(11.5).color(TEXT_MUTED));
                                }
                                ui.end_row();
                                for r in rows {
                                    ui.label(RichText::new(&r.commodity).strong().color(if r.is_illegal { COLOR_AMBER } else { TEXT_PRIMARY }));
                                    ui.label(RichText::new(&r.terminal).color(TEXT_PRIMARY));
                                    ui.label(RichText::new(&r.location).size(11.5).color(TEXT_MUTED));
                                    ui.label(RichText::new(if r.price_buy > 0.0 { fmt_cr(r.price_buy) } else { "—".into() }).monospace().color(TEXT_PRIMARY));
                                    ui.label(RichText::new(if r.price_sell > 0.0 { fmt_cr(r.price_sell) } else { "—".into() }).monospace().color(COLOR_EMERALD));
                                    ui.label(RichText::new(format!("{:.0} / {:.0} SCU", r.stock_scu, r.demand_scu)).monospace().size(11.5).color(TEXT_MUTED));
                                    ui.label(RichText::new(r.age_hours.map(|h| format!("{h}h")).unwrap_or_else(|| "—".into())).monospace().size(11.5).color(TEXT_MUTED));
                                    ui.end_row();
                                }
                            });
                    });
                }
                UexQueryPayload::VehiclePrices { rows, .. } => {
                    egui::Grid::new("uex_veh_grid")
                        .striped(true)
                        .num_columns(6)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            for h in ["Schiff", "SCU", "Pad / Container", "Preis (aUEC)", "Terminal / Status", "Ort"] {
                                ui.label(RichText::new(h).strong().size(11.5).color(TEXT_MUTED));
                            }
                            ui.end_row();
                            for r in rows {
                                ui.label(RichText::new(&r.vehicle).strong().color(TEXT_PRIMARY));
                                ui.label(RichText::new(format!("{:.0}", r.scu)).monospace().color(ACCENT_CYAN));
                                ui.label(RichText::new(format!("{} · {}", r.pad_type, r.container_sizes)).size(11.5).color(TEXT_MUTED));
                                ui.label(RichText::new(if r.price_auec > 0.0 { fmt_cr(r.price_auec) } else { "—".into() }).monospace().color(COLOR_EMERALD));
                                ui.label(RichText::new(&r.terminal).color(TEXT_PRIMARY));
                                ui.label(RichText::new(&r.location).size(11.5).color(TEXT_MUTED));
                                ui.end_row();
                            }
                        });
                }
                UexQueryPayload::ItemPrices { rows, .. } => {
                    egui::Grid::new("uex_item_grid")
                        .striped(true)
                        .num_columns(5)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            for h in ["Item / Komponente", "Kaufpreis", "Verkauf", "Terminal", "Ort"] {
                                ui.label(RichText::new(h).strong().size(11.5).color(TEXT_MUTED));
                            }
                            ui.end_row();
                            for r in rows {
                                ui.label(RichText::new(&r.item).strong().color(TEXT_PRIMARY));
                                ui.label(RichText::new(if r.price_buy > 0.0 { fmt_cr(r.price_buy) } else { "—".into() }).monospace().color(ACCENT_CYAN));
                                ui.label(RichText::new(if r.price_sell > 0.0 { fmt_cr(r.price_sell) } else { "—".into() }).monospace().color(TEXT_MUTED));
                                ui.label(RichText::new(&r.terminal).color(TEXT_PRIMARY));
                                ui.label(RichText::new(&r.location).size(11.5).color(TEXT_MUTED));
                                ui.end_row();
                            }
                        });
                }
                UexQueryPayload::Refinery { yields, methods, .. } => {
                    egui::Grid::new("uex_ref_grid")
                        .striped(true)
                        .num_columns(5)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            for h in ["Erz", "Bonus (%)", "7-Tage Ø", "Station", "System"] {
                                ui.label(RichText::new(h).strong().size(11.5).color(TEXT_MUTED));
                            }
                            ui.end_row();
                            for r in yields {
                                ui.label(RichText::new(&r.commodity).strong().color(TEXT_PRIMARY));
                                let bcol = if r.bonus_pct > 0.0 { COLOR_EMERALD } else if r.bonus_pct < 0.0 { COLOR_RED } else { TEXT_MUTED };
                                ui.label(RichText::new(format!("{:+.1}%", r.bonus_pct)).monospace().strong().color(bcol));
                                ui.label(RichText::new(format!("{:+.1}%", r.bonus_week_pct)).monospace().color(TEXT_MUTED));
                                ui.label(RichText::new(&r.station).color(TEXT_PRIMARY));
                                ui.label(RichText::new(&r.star_system).color(ACCENT_CYAN));
                                ui.end_row();
                            }
                        });
                    if !methods.is_empty() {
                        ui.add_space(10.0);
                        ui.label(RichText::new("Raffinerie-Methoden (1 = niedrig/langsam · 3 = hoch/schnell):").strong().size(12.0).color(ACCENT_CYAN));
                        egui::Grid::new("uex_ref_methods_grid")
                            .striped(true)
                            .num_columns(4)
                            .spacing([14.0, 4.0])
                            .show(ui, |ui| {
                                for h in ["Methode", "Ausbeute", "Kosten", "Tempo"] {
                                    ui.label(RichText::new(h).strong().size(11.5).color(TEXT_MUTED));
                                }
                                ui.end_row();
                                for m in methods {
                                    ui.label(RichText::new(&m.name).color(TEXT_PRIMARY));
                                    ui.label(RichText::new(format!("{}/3", m.yield_rating)).monospace().color(COLOR_EMERALD));
                                    ui.label(RichText::new(format!("{}/3", m.cost_rating)).monospace().color(COLOR_AMBER));
                                    ui.label(RichText::new(format!("{}/3", m.speed_rating)).monospace().color(ACCENT_CYAN));
                                    ui.end_row();
                                }
                            });
                    }
                }
                UexQueryPayload::FuelPrices { rows, .. } => {
                    egui::Grid::new("uex_fuel_grid")
                        .striped(true)
                        .num_columns(5)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            for h in ["Treibstoff", "Preis", "Ø Preis", "Terminal", "Ort"] {
                                ui.label(RichText::new(h).strong().size(11.5).color(TEXT_MUTED));
                            }
                            ui.end_row();
                            for r in rows {
                                ui.label(RichText::new(&r.fuel_type).strong().color(TEXT_PRIMARY));
                                ui.label(RichText::new(fmt_cr(r.price_buy)).monospace().color(COLOR_EMERALD));
                                ui.label(RichText::new(fmt_cr(r.price_avg)).monospace().color(TEXT_MUTED));
                                ui.label(RichText::new(&r.terminal).color(TEXT_PRIMARY));
                                ui.label(RichText::new(&r.location).size(11.5).color(TEXT_MUTED));
                                ui.end_row();
                            }
                        });
                }
            }
        });
    }
}
