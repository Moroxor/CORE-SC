//! UEX price & metadata queries for ships (buy/rent/SCU), items/components, refineries, and fuel.

use super::UexManager;
use super::matcher::{
    expand_commodity_alias, fuzzy_score, match_vehicle, normalize_query,
    terminal_matches_location, terminal_matches_system,
};
use super::routes::{format_auec, now_hms};
use super::types::*;
use crate::config::UexConfig;
use anyhow::Result;

impl UexManager {
    /// Queries in-game ship purchase prices, rental prices, or ship specs (SCU, pad, containers).
    pub fn query_vehicles(
        &mut self,
        cfg: &UexConfig,
        params: &PriceSearchParams,
        source: &str,
    ) -> Result<UexQueryResult> {
        let mut warnings = Vec::new();
        self.ensure_catalogs(cfg, false, &mut warnings)?;
        let mode = match params.category.trim().to_ascii_lowercase().as_str() {
            "vehicle_rent" | "rent" => "rent",
            "vehicle_info" | "info" => "info",
            _ => "buy",
        };
        if mode == "buy" {
            self.ensure_vehicle_purchase_prices(cfg, false, &mut warnings)?;
        } else if mode == "rent" {
            self.ensure_vehicle_rental_prices(cfg, false, &mut warnings)?;
        }

        let terms = self.terminal_index();
        let vehs = self.vehicle_index();
        let q_trim = params.query.trim();
        let matched_v = if q_trim.is_empty() {
            None
        } else {
            match_vehicle(&self.vehicles.data, q_trim)
        };
        let sys_filter = params
            .star_system
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let mut rows: Vec<VehiclePriceRow> = if mode == "buy" {
            let mut scored: Vec<(u32, VehiclePriceRow)> = Vec::new();
            for p in &self.vehicle_purchase_prices.data {
                let veh = vehs.get(&p.id_vehicle).copied();
                let score = if q_trim.is_empty() {
                    100
                } else if matched_v.is_some_and(|v| v.id == p.id_vehicle) {
                    1000
                } else {
                    fuzzy_score(&p.vehicle_name, q_trim)
                        .max(veh.map(|v| fuzzy_score(&v.name_full, q_trim)).unwrap_or(0))
                };
                if score == 0 {
                    continue;
                }
                let term = terms.get(&p.id_terminal).copied();
                if let (Some(sys), Some(t)) = (sys_filter, term)
                    && !terminal_matches_system(t, sys)
                {
                    continue;
                }
                if p.price_buy <= 0.0 {
                    continue;
                }
                scored.push((
                    score,
                    VehiclePriceRow {
                        vehicle: veh
                            .map(|v| v.name_full.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| p.vehicle_name.clone()),
                        company: veh.map(|v| v.company_name.clone()).unwrap_or_default(),
                        scu: veh.map(|v| v.scu).unwrap_or(0.0),
                        pad_type: veh.map(|v| v.pad_type.clone()).unwrap_or_default(),
                        container_sizes: veh.map(|v| v.container_sizes.clone()).unwrap_or_default(),
                        mode: "buy".into(),
                        price_auec: p.price_buy,
                        terminal: term
                            .map(|t| t.name.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| p.terminal_name.clone()),
                        location: term
                            .map(|t| t.display_location())
                            .unwrap_or_else(|| p.terminal_name.clone()),
                        star_system: term.map(|t| t.star_system_name.clone()).unwrap_or_default(),
                    },
                ));
            }
            if scored.iter().any(|(s, _)| *s >= 1000) {
                scored.retain(|(s, _)| *s >= 1000);
            }
            scored.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| a.1.price_auec.total_cmp(&b.1.price_auec))
            });
            scored.into_iter().map(|(_, r)| r).collect()
        } else if mode == "rent" {
            let mut scored: Vec<(u32, VehiclePriceRow)> = Vec::new();
            for p in &self.vehicle_rental_prices.data {
                let veh = vehs.get(&p.id_vehicle).copied();
                let score = if q_trim.is_empty() {
                    100
                } else if matched_v.is_some_and(|v| v.id == p.id_vehicle) {
                    1000
                } else {
                    fuzzy_score(&p.vehicle_name, q_trim)
                        .max(veh.map(|v| fuzzy_score(&v.name_full, q_trim)).unwrap_or(0))
                };
                if score == 0 {
                    continue;
                }
                let term = terms.get(&p.id_terminal).copied();
                if let (Some(sys), Some(t)) = (sys_filter, term)
                    && !terminal_matches_system(t, sys)
                {
                    continue;
                }
                if p.price_rent <= 0.0 {
                    continue;
                }
                scored.push((
                    score,
                    VehiclePriceRow {
                        vehicle: veh
                            .map(|v| v.name_full.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| p.vehicle_name.clone()),
                        company: veh.map(|v| v.company_name.clone()).unwrap_or_default(),
                        scu: veh.map(|v| v.scu).unwrap_or(0.0),
                        pad_type: veh.map(|v| v.pad_type.clone()).unwrap_or_default(),
                        container_sizes: veh.map(|v| v.container_sizes.clone()).unwrap_or_default(),
                        mode: "rent".into(),
                        price_auec: p.price_rent,
                        terminal: term
                            .map(|t| t.name.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| p.terminal_name.clone()),
                        location: term
                            .map(|t| t.display_location())
                            .unwrap_or_else(|| p.terminal_name.clone()),
                        star_system: term.map(|t| t.star_system_name.clone()).unwrap_or_default(),
                    },
                ));
            }
            if scored.iter().any(|(s, _)| *s >= 1000) {
                scored.retain(|(s, _)| *s >= 1000);
            }
            scored.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| a.1.price_auec.total_cmp(&b.1.price_auec))
            });
            scored.into_iter().map(|(_, r)| r).collect()
        } else {
            // Vehicle info/specs lookup (e.g., cargo SCU, pad size)
            let mut scored: Vec<(u32, VehiclePriceRow)> = Vec::new();
            for v in &self.vehicles.data {
                let score = if q_trim.is_empty() {
                    100
                } else {
                    fuzzy_score(&v.name_full, q_trim).max(fuzzy_score(&v.name, q_trim))
                };
                if score == 0 {
                    continue;
                }
                scored.push((
                    score,
                    VehiclePriceRow {
                        vehicle: if v.name_full.is_empty() {
                            v.name.clone()
                        } else {
                            v.name_full.clone()
                        },
                        company: v.company_name.clone(),
                        scu: v.scu,
                        pad_type: v.pad_type.clone(),
                        container_sizes: v.container_sizes.clone(),
                        mode: "info".into(),
                        price_auec: 0.0,
                        terminal: if v.is_concept {
                            "Konzept".into()
                        } else {
                            "Flugbereit".into()
                        },
                        location: v.crew.clone(),
                        star_system: String::new(),
                    },
                ));
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.scu.total_cmp(&a.1.scu)));
            scored.into_iter().map(|(_, r)| r).collect()
        };

        let limit = params.limit.clamp(1, 30);
        rows.truncate(limit);

        let summary = if let Some(first) = rows.first() {
            match mode {
                "rent" => format!(
                    "{} ({:.0} SCU): Miete ab {} / Tag bei {}.",
                    first.vehicle,
                    first.scu,
                    format_auec(first.price_auec),
                    first.terminal
                ),
                "info" => format!(
                    "{}: {:.0} SCU Frachtraum (Pad: {}, Container: {}).",
                    first.vehicle, first.scu, first.pad_type, first.container_sizes
                ),
                _ => format!(
                    "{} ({:.0} SCU): Ingame-Kaufpreis {} bei {}.",
                    first.vehicle,
                    first.scu,
                    format_auec(first.price_auec),
                    first.terminal
                ),
            }
        } else {
            format!("Keine Schiffsdaten für '{}' in UEX gefunden.", q_trim)
        };

        Ok(UexQueryResult {
            timestamp: now_hms(),
            source: source.to_string(),
            title: format!(
                "Schiffe ({}): {}",
                match mode {
                    "rent" => "Miete",
                    "info" => "Specs/SCU",
                    _ => "Ingame-Kauf",
                },
                if q_trim.is_empty() { "Alle" } else { q_trim }
            ),
            summary,
            warnings,
            payload: UexQueryPayload::VehiclePrices {
                query: q_trim.to_string(),
                rows,
            },
        })
    }

    /// Queries ship components, weapons, armor & FPS gear prices.
    pub fn query_items(
        &mut self,
        cfg: &UexConfig,
        params: &PriceSearchParams,
        source: &str,
    ) -> Result<UexQueryResult> {
        let mut warnings = Vec::new();
        self.ensure_catalogs(cfg, false, &mut warnings)?;
        self.ensure_item_prices(cfg, false, &mut warnings)?;

        let terms = self.terminal_index();
        let q_trim = params.query.trim();
        let sys_filter = params
            .star_system
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let loc_filter = params
            .location
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let mut scored: Vec<(u32, ItemPriceRow)> = Vec::new();
        for p in &self.item_prices.data {
            if p.item_name.trim().is_empty() || (p.price_buy <= 0.0 && p.price_sell <= 0.0) {
                continue;
            }
            let score = if q_trim.is_empty() {
                100
            } else {
                fuzzy_score(&p.item_name, q_trim)
            };
            if score == 0 {
                continue;
            }
            let term = terms.get(&p.id_terminal).copied();
            if let Some(t) = term {
                if let Some(sys) = sys_filter
                    && !terminal_matches_system(t, sys)
                {
                    continue;
                }
                if let Some(loc) = loc_filter
                    && !terminal_matches_location(t, loc)
                {
                    continue;
                }
            }
            scored.push((
                score,
                ItemPriceRow {
                    item: p.item_name.clone(),
                    price_buy: p.price_buy,
                    price_sell: p.price_sell,
                    terminal: term
                        .map(|t| t.name.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| p.terminal_name.clone()),
                    location: term
                        .map(|t| t.display_location())
                        .unwrap_or_else(|| p.terminal_name.clone()),
                    star_system: term.map(|t| t.star_system_name.clone()).unwrap_or_default(),
                },
            ));
        }

        scored.sort_by(|a, b| {
            b.0.cmp(&a.0).then_with(|| {
                let pa = if a.1.price_buy > 0.0 {
                    a.1.price_buy
                } else {
                    f64::MAX
                };
                let pb = if b.1.price_buy > 0.0 {
                    b.1.price_buy
                } else {
                    f64::MAX
                };
                pa.total_cmp(&pb)
            })
        });

        let limit = params.limit.clamp(1, 35);
        let rows: Vec<ItemPriceRow> = scored.into_iter().take(limit).map(|(_, r)| r).collect();

        let summary = if let Some(first) = rows.first() {
            if first.price_buy > 0.0 {
                format!(
                    "{}: günstigster Kauf für {} bei {} ({}).",
                    first.item,
                    format_auec(first.price_buy),
                    first.terminal,
                    first.location
                )
            } else {
                format!(
                    "{}: Verkaufswert {} bei {}.",
                    first.item,
                    format_auec(first.price_sell),
                    first.terminal
                )
            }
        } else {
            format!("Keine Items/Komponenten für '{}' gefunden.", q_trim)
        };

        Ok(UexQueryResult {
            timestamp: now_hms(),
            source: source.to_string(),
            title: format!(
                "Items & Komponenten: {}",
                if q_trim.is_empty() { "Alle" } else { q_trim }
            ),
            summary,
            warnings,
            payload: UexQueryPayload::ItemPrices {
                query: q_trim.to_string(),
                rows,
            },
        })
    }

    /// Queries refinery specialization yield bonuses and refining methods.
    pub fn query_refineries(
        &mut self,
        cfg: &UexConfig,
        params: &PriceSearchParams,
        source: &str,
    ) -> Result<UexQueryResult> {
        let mut warnings = Vec::new();
        self.ensure_refineries(cfg, false, &mut warnings)?;

        let q_trim = params.query.trim();
        let q_exp = expand_commodity_alias(q_trim);
        let sys_filter = params
            .star_system
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let mut yields: Vec<RefineryYieldRow> = self
            .refinery_yields
            .data
            .iter()
            .filter(|y| {
                if !q_trim.is_empty()
                    && fuzzy_score(&y.commodity_name, &q_exp) == 0
                    && fuzzy_score(&y.commodity_name, q_trim) == 0
                    && fuzzy_score(&y.space_station_name, q_trim) == 0
                    && fuzzy_score(&y.terminal_name, q_trim) == 0
                {
                    return false;
                }
                if let Some(sys) = sys_filter {
                    let s_norm = normalize_query(&y.star_system_name);
                    let f_norm = normalize_query(sys);
                    if !f_norm.is_empty()
                        && f_norm != "alle"
                        && !s_norm.contains(&f_norm)
                    {
                        return false;
                    }
                }
                true
            })
            .map(|y| RefineryYieldRow {
                commodity: y.commodity_name.clone(),
                bonus_pct: y.value,
                bonus_week_pct: y.value_week,
                station: if !y.space_station_name.is_empty() {
                    y.space_station_name.clone()
                } else if !y.orbit_name.is_empty() {
                    y.orbit_name.clone()
                } else {
                    y.terminal_name.clone()
                },
                terminal: y.terminal_name.clone(),
                star_system: y.star_system_name.clone(),
            })
            .collect();

        yields.sort_by(|a, b| b.bonus_pct.total_cmp(&a.bonus_pct));
        let limit = params.limit.clamp(1, 30);
        yields.truncate(limit);

        let mut methods: Vec<RefineryMethodRow> = self
            .refinery_methods
            .data
            .iter()
            .map(|m| RefineryMethodRow {
                name: m.name.clone(),
                code: m.code.clone(),
                yield_rating: m.rating_yield,
                cost_rating: m.rating_cost,
                speed_rating: m.rating_speed,
            })
            .collect();
        methods.sort_by(|a, b| {
            b.yield_rating
                .cmp(&a.yield_rating)
                .then_with(|| a.cost_rating.cmp(&b.cost_rating))
        });

        let summary = if let Some(top) = yields.first() {
            format!(
                "Bester Raffinerie-Bonus für {}: {:+.1}% bei {} ({}).",
                top.commodity, top.bonus_pct, top.station, top.star_system
            )
        } else {
            format!("Keine Raffinerie-Boni für '{}' gefunden.", q_trim)
        };

        Ok(UexQueryResult {
            timestamp: now_hms(),
            source: source.to_string(),
            title: format!(
                "Raffinerien: {}",
                if q_trim.is_empty() { "Alle Erze" } else { q_trim }
            ),
            summary,
            warnings,
            payload: UexQueryPayload::Refinery {
                query: q_trim.to_string(),
                yields,
                methods,
            },
        })
    }

    /// Queries quantum & hydrogen fuel prices across stations/terminals.
    pub fn query_fuel(
        &mut self,
        cfg: &UexConfig,
        params: &PriceSearchParams,
        source: &str,
    ) -> Result<UexQueryResult> {
        let mut warnings = Vec::new();
        self.ensure_catalogs(cfg, false, &mut warnings)?;
        self.ensure_fuel_prices(cfg, false, &mut warnings)?;

        let terms = self.terminal_index();
        let q_trim = params.query.trim();
        let sys_filter = params
            .star_system
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let loc_filter = params
            .location
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let mut rows: Vec<FuelPriceRow> = Vec::new();
        for f in &self.fuel_prices.data {
            let price = if f.price_buy > 0.0 {
                f.price_buy
            } else {
                f.price_buy_avg
            };
            if price <= 0.0 {
                continue;
            }
            let term = terms.get(&f.id_terminal).copied();
            if let Some(t) = term {
                if let Some(sys) = sys_filter
                    && !terminal_matches_system(t, sys)
                {
                    continue;
                }
                if let Some(loc) = loc_filter
                    && !terminal_matches_location(t, loc)
                {
                    continue;
                }
            }
            if !q_trim.is_empty()
                && fuzzy_score(&f.commodity_name, q_trim) == 0
                && fuzzy_score(&f.terminal_name, q_trim) == 0
                && !term.is_some_and(|t| terminal_matches_location(t, q_trim))
            {
                continue;
            }
            rows.push(FuelPriceRow {
                fuel_type: f.commodity_name.clone(),
                price_buy: price,
                price_avg: f.price_buy_avg,
                terminal: term
                    .map(|t| t.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| f.terminal_name.clone()),
                location: term
                    .map(|t| t.display_location())
                    .unwrap_or_else(|| f.terminal_name.clone()),
                star_system: term.map(|t| t.star_system_name.clone()).unwrap_or_default(),
            });
        }

        rows.sort_by(|a, b| a.price_buy.total_cmp(&b.price_buy));
        let limit = params.limit.clamp(1, 30);
        rows.truncate(limit);

        let summary = if let Some(first) = rows.first() {
            format!(
                "Günstigster {}: {} bei {} ({}).",
                first.fuel_type,
                format_auec(first.price_buy),
                first.terminal,
                first.location
            )
        } else {
            "Keine Treibstoffpreise für diese Filter gefunden.".to_string()
        };

        Ok(UexQueryResult {
            timestamp: now_hms(),
            source: source.to_string(),
            title: format!(
                "Treibstoffpreise: {}",
                if q_trim.is_empty() { "Alle" } else { q_trim }
            ),
            summary,
            warnings,
            payload: UexQueryPayload::FuelPrices {
                query: q_trim.to_string(),
                rows,
            },
        })
    }
}
