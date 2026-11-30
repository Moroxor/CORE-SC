//! UEX Corp API 2.0 integration (read-only): persistent 30-minute market / 24-hour catalogue cache,
//! local trade-route optimizer, commodity/raw/ship/item/refinery/fuel lookups, and native LLM tools.

mod asset_queries;
mod cache;
mod commodity_queries;
mod llm_tools;
mod matcher;
mod routes;
#[cfg(test)]
mod tests;
mod types;

pub use llm_tools::{build_uex_tool_spec, dispatch_uex_tool, is_uex_tool_name};
pub use types::{
    PriceSearchParams, RouteSearchParams, UexQueryPayload, UexQueryResult, UexStatusSnapshot,
};

use cache::{CachedDataset, UexHttpClient, format_unix_local};
use crate::config::UexConfig;
use crate::log_parser::ShipState;
use anyhow::Result;
use chrono::Utc;
use std::path::PathBuf;
use types::*;

pub struct UexManager {
    cache_dir: PathBuf,
    http: UexHttpClient,
    last_error: Option<String>,

    // Static catalogues (24h TTL)
    commodities: CachedDataset<UexCommodity>,
    terminals: CachedDataset<UexTerminal>,
    vehicles: CachedDataset<UexVehicle>,
    refinery_methods: CachedDataset<UexRefineryMethod>,

    // Live market/price datasets (30 min TTL by default)
    commodity_prices: CachedDataset<UexCommodityPrice>,
    raw_prices: CachedDataset<UexRawPrice>,
    vehicle_purchase_prices: CachedDataset<UexVehiclePurchasePrice>,
    vehicle_rental_prices: CachedDataset<UexVehicleRentalPrice>,
    item_prices: CachedDataset<UexItemPrice>,
    refinery_yields: CachedDataset<UexRefineryYield>,
    fuel_prices: CachedDataset<UexFuelPrice>,
}

impl UexManager {
    /// Initializes `UexManager` and hydrates any already-cached JSON datasets from disk (0 ms network).
    pub fn new(cache_dir: PathBuf) -> Self {
        let mut mgr = Self {
            cache_dir,
            http: UexHttpClient::new(),
            last_error: None,
            commodities: CachedDataset::new("commodities.json", "commodities", true),
            terminals: CachedDataset::new("terminals.json", "terminals", true),
            vehicles: CachedDataset::new("vehicles.json", "vehicles", true),
            refinery_methods: CachedDataset::new("refineries_methods.json", "refineries_methods", true),
            commodity_prices: CachedDataset::new(
                "commodities_prices_all.json",
                "commodities_prices_all",
                false,
            ),
            raw_prices: CachedDataset::new(
                "commodities_raw_prices_all.json",
                "commodities_raw_prices_all",
                false,
            ),
            vehicle_purchase_prices: CachedDataset::new(
                "vehicles_purchases_prices_all.json",
                "vehicles_purchases_prices_all",
                false,
            ),
            vehicle_rental_prices: CachedDataset::new(
                "vehicles_rentals_prices_all.json",
                "vehicles_rentals_prices_all",
                false,
            ),
            item_prices: CachedDataset::new("items_prices_all.json", "items_prices_all", false),
            refinery_yields: CachedDataset::new("refineries_yields.json", "refineries_yields", false),
            fuel_prices: CachedDataset::new("fuel_prices_all.json", "fuel_prices_all", false),
        };
        mgr.hydrate_from_disk();
        mgr
    }

    fn hydrate_from_disk(&mut self) {
        let dir = self.cache_dir.clone();
        self.commodities.load_from_disk(&dir);
        self.terminals.load_from_disk(&dir);
        self.vehicles.load_from_disk(&dir);
        self.refinery_methods.load_from_disk(&dir);
        self.commodity_prices.load_from_disk(&dir);
        self.raw_prices.load_from_disk(&dir);
        self.vehicle_purchase_prices.load_from_disk(&dir);
        self.vehicle_rental_prices.load_from_disk(&dir);
        self.item_prices.load_from_disk(&dir);
        self.refinery_yields.load_from_disk(&dir);
        self.fuel_prices.load_from_disk(&dir);
    }

    pub fn clear_cache(&mut self) {
        let dir = self.cache_dir.clone();
        self.commodities.clear(&dir);
        self.terminals.clear(&dir);
        self.vehicles.clear(&dir);
        self.refinery_methods.clear(&dir);
        self.commodity_prices.clear(&dir);
        self.raw_prices.clear(&dir);
        self.vehicle_purchase_prices.clear(&dir);
        self.vehicle_rental_prices.clear(&dir);
        self.item_prices.clear(&dir);
        self.refinery_yields.clear(&dir);
        self.fuel_prices.clear(&dir);
        self.last_error = None;
        tracing::info!(target: "uex", "Lokaler UEX-Cache geleert ({})", dir.display());
    }

    pub fn status_snapshot(&self, cfg: &UexConfig) -> UexStatusSnapshot {
        let now = Utc::now().timestamp();
        let latest_price_ts = [
            self.commodity_prices.fetched_at_unix,
            self.raw_prices.fetched_at_unix,
            self.vehicle_purchase_prices.fetched_at_unix,
            self.item_prices.fetched_at_unix,
            self.refinery_yields.fetched_at_unix,
            self.fuel_prices.fetched_at_unix,
        ]
        .into_iter()
        .flatten()
        .max();

        let price_cache_age_mins = latest_price_ts
            .map(|ts| (now.saturating_sub(ts).max(0) as u64) / 60);

        UexStatusSnapshot {
            enabled: cfg.enabled,
            has_api_key: !cfg.api_key.trim().is_empty(),
            base_url: cfg.base_url.clone(),
            price_cache_ttl_mins: cfg.price_cache_ttl_mins,
            catalog_cache_ttl_hours: cfg.catalog_cache_ttl_hours,
            commodities_count: self.commodities.data.len(),
            terminals_count: self.terminals.data.len(),
            vehicles_count: self.vehicles.data.len(),
            commodity_prices_count: self.commodity_prices.data.len(),
            raw_prices_count: self.raw_prices.data.len(),
            item_prices_count: self.item_prices.data.len(),
            refinery_yields_count: self.refinery_yields.data.len(),
            fuel_prices_count: self.fuel_prices.data.len(),
            last_price_sync: format_unix_local(latest_price_ts),
            price_cache_age_mins,
            last_error: self.last_error.clone(),
        }
    }

    pub(super) fn ensure_catalogs(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let dir = self.cache_dir.clone();
        for res in [
            self.commodities.ensure_fresh(&mut self.http, cfg, &dir, force),
            self.terminals.ensure_fresh(&mut self.http, cfg, &dir, force),
            self.vehicles.ensure_fresh(&mut self.http, cfg, &dir, force),
        ] {
            match res {
                Ok(Some(w)) => warnings.push(w),
                Ok(None) => {}
                Err(e) => {
                    self.last_error = Some(format!("{e:#}"));
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    pub(super) fn ensure_commodity_prices(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let dir = self.cache_dir.clone();
        match self
            .commodity_prices
            .ensure_fresh(&mut self.http, cfg, &dir, force)
        {
            Ok(Some(w)) => warnings.push(w),
            Ok(None) => self.last_error = None,
            Err(e) => {
                self.last_error = Some(format!("{e:#}"));
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn ensure_trade_datasets(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        self.ensure_catalogs(cfg, force, warnings)?;
        self.ensure_commodity_prices(cfg, force, warnings)?;
        Ok(())
    }

    pub(super) fn ensure_raw_prices(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let dir = self.cache_dir.clone();
        match self.raw_prices.ensure_fresh(&mut self.http, cfg, &dir, force) {
            Ok(Some(w)) => warnings.push(w),
            Ok(None) => self.last_error = None,
            Err(e) => {
                self.last_error = Some(format!("{e:#}"));
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn ensure_vehicle_purchase_prices(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let dir = self.cache_dir.clone();
        match self
            .vehicle_purchase_prices
            .ensure_fresh(&mut self.http, cfg, &dir, force)
        {
            Ok(Some(w)) => warnings.push(w),
            Ok(None) => self.last_error = None,
            Err(e) => {
                self.last_error = Some(format!("{e:#}"));
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn ensure_vehicle_rental_prices(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let dir = self.cache_dir.clone();
        match self
            .vehicle_rental_prices
            .ensure_fresh(&mut self.http, cfg, &dir, force)
        {
            Ok(Some(w)) => warnings.push(w),
            Ok(None) => self.last_error = None,
            Err(e) => {
                self.last_error = Some(format!("{e:#}"));
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn ensure_item_prices(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let dir = self.cache_dir.clone();
        match self.item_prices.ensure_fresh(&mut self.http, cfg, &dir, force) {
            Ok(Some(w)) => warnings.push(w),
            Ok(None) => self.last_error = None,
            Err(e) => {
                self.last_error = Some(format!("{e:#}"));
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn ensure_refineries(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let dir = self.cache_dir.clone();
        if let Some(w) = self
            .refinery_methods
            .ensure_fresh(&mut self.http, cfg, &dir, force)?
        {
            warnings.push(w);
        }
        match self
            .refinery_yields
            .ensure_fresh(&mut self.http, cfg, &dir, force)
        {
            Ok(Some(w)) => warnings.push(w),
            Ok(None) => self.last_error = None,
            Err(e) => {
                self.last_error = Some(format!("{e:#}"));
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn ensure_fuel_prices(
        &mut self,
        cfg: &UexConfig,
        force: bool,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let dir = self.cache_dir.clone();
        match self.fuel_prices.ensure_fresh(&mut self.http, cfg, &dir, force) {
            Ok(Some(w)) => warnings.push(w),
            Ok(None) => self.last_error = None,
            Err(e) => {
                self.last_error = Some(format!("{e:#}"));
                return Err(e);
            }
        }
        Ok(())
    }

    /// Refreshes core trading datasets (catalogues + commodity prices + raw ores + refineries + fuel).
    pub fn refresh_core(&mut self, cfg: &UexConfig, force: bool) -> Result<Vec<String>> {
        let mut warnings = Vec::new();
        self.ensure_trade_datasets(cfg, force, &mut warnings)?;
        if let Err(e) = self.ensure_raw_prices(cfg, force, &mut warnings) {
            warnings.push(format!("Raw-Erze: {e:#}"));
        }
        if let Err(e) = self.ensure_refineries(cfg, force, &mut warnings) {
            warnings.push(format!("Raffinerien: {e:#}"));
        }
        if let Err(e) = self.ensure_fuel_prices(cfg, force, &mut warnings) {
            warnings.push(format!("Treibstoff: {e:#}"));
        }
        Ok(warnings)
    }

    /// Unified search entry point used by GUI & CLI (`UexSearchPrices`).
    pub fn search_prices(
        &mut self,
        cfg: &UexConfig,
        params: &PriceSearchParams,
        source: &str,
    ) -> Result<UexQueryResult> {
        match params.category.trim().to_ascii_lowercase().as_str() {
            "vehicle_buy" | "vehicle_rent" | "vehicle_info" | "ship" | "ships" | "vehicle"
            | "vehicles" | "rent" | "info" => self.query_vehicles(cfg, params, source),
            "item" | "items" | "component" | "components" | "weapon" | "weapons" => {
                self.query_items(cfg, params, source)
            }
            "refinery" | "refineries" => self.query_refineries(cfg, params, source),
            "fuel" | "quantum" | "hydrogen" => self.query_fuel(cfg, params, source),
            _ => self.query_commodity_prices(cfg, params, source),
        }
    }

    /// Resolves SCU capacity for the currently flown ship (used by GUI "Adopt from Cockpit").
    #[allow(dead_code)]
    pub fn active_ship_scu(&self, state: &ShipState) -> (String, f64) {
        let (label, scu, _) = matcher::resolve_ship_and_scu(&self.vehicles.data, state, None, None);
        (label, scu)
    }
}
