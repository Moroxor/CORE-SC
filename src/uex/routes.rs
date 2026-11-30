//! Local UEX trade-route optimizer (SCU, budget, stock/demand caps, system/location & safety filters).

use super::UexManager;
use super::cache::age_hours_from_unix;
use super::matcher::{
    expand_commodity_alias, fuzzy_score, match_commodity, resolve_ship_and_scu,
    terminal_matches_location, terminal_matches_system,
};
use super::types::*;
use crate::config::UexConfig;
use crate::log_parser::ShipState;
use anyhow::Result;
use chrono::{Local, Utc};
use std::collections::HashMap;

pub(super) fn effective_buy_price(p: &UexCommodityPrice) -> f64 {
    if p.price_buy > 0.0 {
        p.price_buy
    } else {
        p.price_buy_avg
    }
}

pub(super) fn effective_sell_price(p: &UexCommodityPrice) -> f64 {
    if p.price_sell > 0.0 {
        p.price_sell
    } else {
        p.price_sell_avg
    }
}

pub(super) fn effective_buy_stock(p: &UexCommodityPrice) -> f64 {
    if p.scu_buy > 0.0 {
        p.scu_buy
    } else {
        p.scu_buy_avg
    }
}

pub(super) fn effective_sell_demand(p: &UexCommodityPrice) -> f64 {
    if p.scu_sell > 0.0 {
        p.scu_sell
    } else if p.scu_sell_avg > 0.0 {
        p.scu_sell_avg
    } else if p.scu_sell_stock > 0.0 {
        p.scu_sell_stock
    } else {
        p.scu_sell_stock_avg
    }
}

pub(super) fn now_hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

pub(super) fn format_auec(val: f64) -> String {
    let n = val.round() as i64;
    if n.abs() >= 1_000_000 {
        format!("{:.2}M aUEC", val / 1_000_000.0)
    } else if n.abs() >= 10_000 {
        format!("{:.1}k aUEC", val / 1_000.0)
    } else {
        format!("{n} aUEC")
    }
}

impl UexManager {
    pub(super) fn terminal_index(&self) -> HashMap<u64, &UexTerminal> {
        self.terminals.data.iter().map(|t| (t.id, t)).collect()
    }

    pub(super) fn commodity_index(&self) -> HashMap<u64, &UexCommodity> {
        self.commodities.data.iter().map(|c| (c.id, c)).collect()
    }

    pub(super) fn vehicle_index(&self) -> HashMap<u64, &UexVehicle> {
        self.vehicles.data.iter().map(|v| (v.id, v)).collect()
    }

    /// Computes optimal trade routes locally (<5 ms on warm cache) taking active ship SCU,
    /// budget, stock/demand caps, system/location filters, and illegal/outpost preferences into account.
    pub fn find_trade_routes(
        &mut self,
        cfg: &UexConfig,
        state: &ShipState,
        params: &RouteSearchParams,
        source: &str,
    ) -> Result<UexQueryResult> {
        let mut warnings = Vec::new();
        self.ensure_trade_datasets(cfg, false, &mut warnings)?;

        let (ship_label, cargo_scu, matched_veh) = resolve_ship_and_scu(
            &self.vehicles.data,
            state,
            params.ship_name.as_deref(),
            params.cargo_scu,
        );

        let budget_auec = params
            .budget_auec
            .filter(|b| *b > 0)
            .or_else(|| (cfg.default_budget_auec > 0).then_some(cfg.default_budget_auec));
        let include_illegal = params.include_illegal.unwrap_or(cfg.include_illegal);
        let avoid_outposts = params.avoid_outposts.unwrap_or(cfg.avoid_outposts);
        let star_system = params
            .star_system
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let def = cfg.default_star_system.trim();
                (!def.is_empty()).then_some(def)
            });
        let origin_filter = params.origin.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let dest_filter = params
            .destination
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let commodity_filter = params
            .commodity
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let matched_comm_id = commodity_filter
            .and_then(|q| match_commodity(&self.commodities.data, q).map(|c| c.id));
        let comm_query_expanded = commodity_filter.map(expand_commodity_alias);

        let terms = self.terminal_index();
        let comms = self.commodity_index();
        let now_unix = Utc::now().timestamp();

        // Group price rows by commodity ID for O(C * B * S) route evaluation
        let mut by_commodity: HashMap<u64, Vec<&UexCommodityPrice>> = HashMap::new();
        for row in &self.commodity_prices.data {
            if let Some(cid) = matched_comm_id
                && row.id_commodity != cid
            {
                continue;
            }
            if matched_comm_id.is_none()
                && let Some(ref exp) = comm_query_expanded
                && fuzzy_score(&row.commodity_name, exp) == 0
                && !row.commodity_code.eq_ignore_ascii_case(exp)
            {
                continue;
            }
            by_commodity.entry(row.id_commodity).or_default().push(row);
        }

        let mut routes: Vec<TradeRouteRow> = Vec::new();
        let ship_needs_docking = matched_veh.as_ref().is_some_and(|v| v.is_loading_dock);

        for (cid, rows) in by_commodity {
            let comm = comms.get(&cid).copied();
            let is_illegal = comm.is_some_and(|c| c.is_illegal);
            let is_raw = comm.is_some_and(|c| c.is_raw);
            if is_raw || (is_illegal && !include_illegal) {
                continue;
            }
            if let Some(c) = comm
                && !c.is_available
                && !c.is_buyable
            {
                continue;
            }
            let weight_scu = comm
                .map(|c| if c.weight_scu > 0.0 { c.weight_scu } else { 1.0 })
                .unwrap_or(1.0);

            let mut buys: Vec<(&UexCommodityPrice, Option<&UexTerminal>, f64)> = Vec::new();
            let mut sells: Vec<(&UexCommodityPrice, Option<&UexTerminal>, f64)> = Vec::new();

            for &r in &rows {
                let term = terms.get(&r.id_terminal).copied();
                if let Some(t) = term {
                    if !t.is_available {
                        continue;
                    }
                    if avoid_outposts && t.is_outpost() {
                        continue;
                    }
                    if let Some(sys) = star_system
                        && !terminal_matches_system(t, sys)
                    {
                        continue;
                    }
                }
                let bp = effective_buy_price(r);
                let sp = effective_sell_price(r);
                if bp > 0.0 {
                    let ok_origin = match (origin_filter, term) {
                        (Some(f), Some(t)) => terminal_matches_location(t, f),
                        (Some(f), None) => fuzzy_score(&r.terminal_name, f) > 0,
                        (None, _) => true,
                    };
                    if ok_origin {
                        buys.push((r, term, bp));
                    }
                }
                if sp > 0.0 {
                    let ok_dest = match (dest_filter, term) {
                        (Some(f), Some(t)) => terminal_matches_location(t, f),
                        (Some(f), None) => fuzzy_score(&r.terminal_name, f) > 0,
                        (None, _) => true,
                    };
                    if ok_dest {
                        sells.push((r, term, sp));
                    }
                }
            }

            if buys.is_empty() || sells.is_empty() {
                continue;
            }
            // Keep top cheapest buy terminals & top highest sell terminals per commodity to avoid N^2 blowup
            buys.sort_by(|a, b| a.2.total_cmp(&b.2));
            buys.truncate(12);
            sells.sort_by(|a, b| b.2.total_cmp(&a.2));
            sells.truncate(12);

            for &(buy_row, buy_term, buy_price) in &buys {
                for &(sell_row, sell_term, sell_price) in &sells {
                    if buy_row.id_terminal == sell_row.id_terminal || sell_price <= buy_price {
                        continue;
                    }
                    let spread = sell_price - buy_price;
                    let stock_scu = effective_buy_stock(buy_row);
                    let demand_scu = effective_sell_demand(sell_row);

                    let mut haul_scu = cargo_scu;
                    let mut notes = Vec::new();

                    if let Some(budget) = budget_auec {
                        let max_by_budget = (budget as f64 / buy_price).floor();
                        if max_by_budget < haul_scu {
                            haul_scu = max_by_budget;
                            notes.push("Budget-Limit".to_string());
                        }
                    }
                    if stock_scu > 0.0 && stock_scu < haul_scu {
                        haul_scu = stock_scu;
                        notes.push(format!("Stock ~{stock_scu:.0} SCU"));
                    }
                    if demand_scu > 0.0 && demand_scu < haul_scu {
                        haul_scu = demand_scu;
                        notes.push(format!("Demand ~{demand_scu:.0} SCU"));
                    }
                    // Respect unit weight if > 1 SCU
                    let units = (haul_scu / weight_scu).floor();
                    haul_scu = units * weight_scu;
                    if haul_scu < 1.0 {
                        continue;
                    }

                    if is_illegal {
                        notes.push("Illegal".to_string());
                    }
                    if ship_needs_docking {
                        let buy_ok = buy_term.is_some_and(|t| t.has_loading_dock);
                        let sell_ok = sell_term.is_some_and(|t| t.has_loading_dock);
                        if !buy_ok || !sell_ok {
                            notes.push("Kein Loading-Dock".to_string());
                        }
                    }
                    let buy_age = age_hours_from_unix(buy_row.date_modified, now_unix).unwrap_or(0);
                    let sell_age = age_hours_from_unix(sell_row.date_modified, now_unix).unwrap_or(0);
                    if buy_age > 48 || sell_age > 48 {
                        notes.push(format!("Daten {}h alt", buy_age.max(sell_age)));
                    }

                    let investment = haul_scu * buy_price;
                    let total_profit = haul_scu * spread;
                    let roi_pct = if investment > 0.0 {
                        (total_profit / investment) * 100.0
                    } else {
                        0.0
                    };

                    let comm_name = comm
                        .map(|c| c.name.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| buy_row.commodity_name.clone());
                    let comm_code = comm
                        .map(|c| c.code.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| buy_row.commodity_code.clone());

                    routes.push(TradeRouteRow {
                        commodity: comm_name,
                        commodity_code: comm_code,
                        is_illegal,
                        origin_terminal: buy_term
                            .map(|t| t.name.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| buy_row.terminal_name.clone()),
                        origin_location: buy_term
                            .map(|t| t.display_location())
                            .unwrap_or_else(|| buy_row.terminal_name.clone()),
                        origin_system: buy_term
                            .map(|t| t.star_system_name.clone())
                            .unwrap_or_default(),
                        destination_terminal: sell_term
                            .map(|t| t.name.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| sell_row.terminal_name.clone()),
                        destination_location: sell_term
                            .map(|t| t.display_location())
                            .unwrap_or_else(|| sell_row.terminal_name.clone()),
                        destination_system: sell_term
                            .map(|t| t.star_system_name.clone())
                            .unwrap_or_default(),
                        buy_price,
                        sell_price,
                        profit_per_scu: spread,
                        haul_scu,
                        investment,
                        total_profit,
                        roi_pct,
                        origin_stock_scu: stock_scu,
                        dest_demand_scu: demand_scu,
                        origin_is_outpost: buy_term.is_some_and(|t| t.is_outpost()),
                        dest_is_outpost: sell_term.is_some_and(|t| t.is_outpost()),
                        notes,
                    });
                }
            }
        }

        match params.sort_by.trim().to_ascii_lowercase().as_str() {
            "profit_per_scu" | "margin" | "spread" => {
                routes.sort_by(|a, b| b.profit_per_scu.total_cmp(&a.profit_per_scu));
            }
            "roi" => {
                routes.sort_by(|a, b| b.roi_pct.total_cmp(&a.roi_pct));
            }
            _ => {
                routes.sort_by(|a, b| b.total_profit.total_cmp(&a.total_profit));
            }
        }

        let limit = params.limit.clamp(1, 30);
        routes.truncate(limit);

        let summary = if let Some(top) = routes.first() {
            format!(
                "Top-Route für {ship_label} ({cargo_scu:.0} SCU): {} — {} → {} ({} Gewinn, {:.1}% ROI).",
                top.commodity,
                top.origin_terminal,
                top.destination_terminal,
                format_auec(top.total_profit),
                top.roi_pct
            )
        } else {
            format!("Keine passende Handelsroute für {ship_label} ({cargo_scu:.0} SCU) gefunden.")
        };

        let result = UexQueryResult {
            timestamp: now_hms(),
            source: source.to_string(),
            title: format!("Handelsrouten · {ship_label} ({cargo_scu:.0} SCU)"),
            summary,
            warnings,
            payload: UexQueryPayload::Routes {
                ship_label,
                cargo_scu,
                budget_auec,
                rows: routes,
            },
        };
        Ok(result)
    }
}
