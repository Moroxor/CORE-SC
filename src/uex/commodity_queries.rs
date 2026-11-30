//! Commodity and raw mining ore price lookup queries across all UEX terminals.

use super::UexManager;
use super::cache::age_hours_from_unix;
use super::matcher::{
    expand_commodity_alias, fuzzy_score, match_commodity, terminal_matches_location,
    terminal_matches_system,
};
use super::routes::{
    effective_buy_price, effective_buy_stock, effective_sell_demand, effective_sell_price,
    format_auec, now_hms,
};
use super::types::*;
use crate::config::UexConfig;
use anyhow::Result;
use chrono::Utc;

impl UexManager {
    /// Queries commodity or raw mining ore prices across all terminals.
    pub fn query_commodity_prices(
        &mut self,
        cfg: &UexConfig,
        params: &PriceSearchParams,
        source: &str,
    ) -> Result<UexQueryResult> {
        let mut warnings = Vec::new();
        let is_raw_mode = matches!(
            params.category.trim().to_ascii_lowercase().as_str(),
            "raw" | "ore" | "ores" | "mining"
        );
        self.ensure_catalogs(cfg, false, &mut warnings)?;
        if is_raw_mode {
            self.ensure_raw_prices(cfg, false, &mut warnings)?;
        } else {
            self.ensure_commodity_prices(cfg, false, &mut warnings)?;
        }

        let terms = self.terminal_index();
        let comms = self.commodity_index();
        let now_unix = Utc::now().timestamp();
        let q_trim = params.query.trim();
        let matched_comm = if q_trim.is_empty() {
            None
        } else {
            match_commodity(&self.commodities.data, q_trim)
        };
        let q_exp = expand_commodity_alias(q_trim);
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

        let mut rows: Vec<CommodityPriceRow> = Vec::new();

        if is_raw_mode {
            for r in &self.raw_prices.data {
                if !q_trim.is_empty() {
                    let id_hit = matched_comm.is_some_and(|c| c.id == r.id_commodity);
                    let txt_hit = fuzzy_score(&r.commodity_name, &q_exp) > 0
                        || r.commodity_code.eq_ignore_ascii_case(q_trim);
                    if !id_hit && !txt_hit {
                        continue;
                    }
                }
                let term = terms.get(&r.id_terminal).copied();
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
                let sp = if r.price_sell > 0.0 {
                    r.price_sell
                } else {
                    r.price_sell_avg
                };
                if sp <= 0.0 {
                    continue;
                }
                rows.push(CommodityPriceRow {
                    commodity: r.commodity_name.clone(),
                    code: r.commodity_code.clone(),
                    is_raw: true,
                    is_illegal: comms.get(&r.id_commodity).is_some_and(|c| c.is_illegal),
                    terminal: term
                        .map(|t| t.name.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| r.terminal_name.clone()),
                    location: term
                        .map(|t| t.display_location())
                        .unwrap_or_else(|| r.terminal_name.clone()),
                    star_system: term.map(|t| t.star_system_name.clone()).unwrap_or_default(),
                    price_buy: 0.0,
                    price_sell: sp,
                    stock_scu: 0.0,
                    demand_scu: 0.0,
                    mcs: term.map(|t| t.mcs).unwrap_or(0),
                    is_nqa: term.is_some_and(|t| t.is_nqa),
                    age_hours: age_hours_from_unix(r.date_modified, now_unix),
                });
            }
        } else {
            for r in &self.commodity_prices.data {
                let comm = comms.get(&r.id_commodity).copied();
                if comm.is_some_and(|c| c.is_illegal) && !params.include_illegal && q_trim.is_empty()
                {
                    continue;
                }
                if !q_trim.is_empty() {
                    let id_hit = matched_comm.is_some_and(|c| c.id == r.id_commodity);
                    let txt_hit = fuzzy_score(&r.commodity_name, &q_exp) > 0
                        || r.commodity_code.eq_ignore_ascii_case(q_trim);
                    if !id_hit && !txt_hit {
                        continue;
                    }
                }
                let term = terms.get(&r.id_terminal).copied();
                if let Some(t) = term {
                    if !t.is_available {
                        continue;
                    }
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
                let bp = effective_buy_price(r);
                let sp = effective_sell_price(r);
                if bp <= 0.0 && sp <= 0.0 {
                    continue;
                }
                rows.push(CommodityPriceRow {
                    commodity: comm
                        .map(|c| c.name.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| r.commodity_name.clone()),
                    code: comm
                        .map(|c| c.code.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| r.commodity_code.clone()),
                    is_raw: comm.is_some_and(|c| c.is_raw),
                    is_illegal: comm.is_some_and(|c| c.is_illegal),
                    terminal: term
                        .map(|t| t.name.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| r.terminal_name.clone()),
                    location: term
                        .map(|t| t.display_location())
                        .unwrap_or_else(|| r.terminal_name.clone()),
                    star_system: term.map(|t| t.star_system_name.clone()).unwrap_or_default(),
                    price_buy: bp,
                    price_sell: sp,
                    stock_scu: effective_buy_stock(r),
                    demand_scu: effective_sell_demand(r),
                    mcs: term.map(|t| t.mcs).unwrap_or(0),
                    is_nqa: term.is_some_and(|t| t.is_nqa),
                    age_hours: age_hours_from_unix(r.date_modified, now_unix),
                });
            }
        }

        match params.mode.trim().to_ascii_lowercase().as_str() {
            "best_buy" | "buy" => {
                rows.retain(|r| r.price_buy > 0.0);
                rows.sort_by(|a, b| a.price_buy.total_cmp(&b.price_buy));
            }
            "best_sell" | "sell" => {
                rows.retain(|r| r.price_sell > 0.0);
                rows.sort_by(|a, b| b.price_sell.total_cmp(&a.price_sell));
            }
            _ => {
                rows.sort_by(|a, b| {
                    b.price_sell
                        .max(b.price_buy)
                        .total_cmp(&a.price_sell.max(a.price_buy))
                });
            }
        }

        let limit = params.limit.clamp(1, 40);
        rows.truncate(limit);

        let label = matched_comm
            .map(|c| c.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if q_trim.is_empty() {
                    if is_raw_mode {
                        "Raw-Erze".into()
                    } else {
                        "Alle Commodities".into()
                    }
                } else {
                    q_trim.to_string()
                }
            });

        let summary = if let Some(first) = rows.first() {
            if first.price_sell > 0.0 && params.mode != "best_buy" {
                format!(
                    "Bester Verkauf für {}: {} bei {} ({} / SCU).",
                    first.commodity,
                    first.location,
                    first.terminal,
                    format_auec(first.price_sell)
                )
            } else {
                format!(
                    "Günstigster Einkauf für {}: {} bei {} ({} / SCU).",
                    first.commodity,
                    first.location,
                    first.terminal,
                    format_auec(first.price_buy)
                )
            }
        } else {
            format!("Keine UEX-Preisdaten für '{label}' gefunden.")
        };

        Ok(UexQueryResult {
            timestamp: now_hms(),
            source: source.to_string(),
            title: format!(
                "{}: {label}",
                if is_raw_mode {
                    "Raw-Erz-Preise"
                } else {
                    "Commodity-Preise"
                }
            ),
            summary,
            warnings,
            payload: UexQueryPayload::CommodityPrices {
                query: label,
                rows,
            },
        })
    }

}
