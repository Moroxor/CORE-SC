//! Defensive UEX Corp API 2.0 wire DTOs and structured query/status models shared with IPC & GUI.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// Defensive serde helpers (UEX API occasionally emits null, 0/1 ints, or mixed numeric types)
// ---------------------------------------------------------------------------

pub(super) fn de_f64_or_zero<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    })
}

pub(super) fn de_u64_or_zero<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_i64().map(|i| i.max(0) as u64))
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    })
}

pub(super) fn de_i64_or_zero<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    })
}

pub(super) fn de_bool_int<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        Some(Value::Bool(b)) => b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.trim().to_lowercase().as_str(), "1" | "true" | "yes"),
        _ => false,
    })
}

pub(super) fn de_string_or_empty<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        Some(Value::String(s)) => s,
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    })
}

// ---------------------------------------------------------------------------
// Raw UEX API 2.0 Wire DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexCommodity {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id: u64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub code: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub slug: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub kind: String,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub weight_scu: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_buy: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_sell: f64,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_available: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_available_live: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_raw: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_refined: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_mineral: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_buyable: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_sellable: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_illegal: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_fuel: bool,
    #[serde(default, deserialize_with = "de_i64_or_zero")]
    pub date_modified: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexTerminal {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id: u64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub nickname: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub code: String,
    #[serde(default, rename = "type", deserialize_with = "de_string_or_empty")]
    pub terminal_type: String,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub mcs: u64,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_available: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_refinery: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_cargo_center: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_refuel: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_repair: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_nqa: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub has_loading_dock: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub has_docking_port: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub has_freight_elevator: bool,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub star_system_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub planet_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub orbit_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub moon_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub space_station_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub outpost_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub city_name: String,
}

impl UexTerminal {
    pub fn is_outpost(&self) -> bool {
        !self.outpost_name.trim().is_empty()
            && self.city_name.trim().is_empty()
            && self.space_station_name.trim().is_empty()
    }

    pub fn display_location(&self) -> String {
        let mut parts = Vec::new();
        for s in [
            self.city_name.trim(),
            self.space_station_name.trim(),
            self.outpost_name.trim(),
            self.moon_name.trim(),
            self.planet_name.trim(),
            self.star_system_name.trim(),
        ] {
            if !s.is_empty() && !parts.iter().any(|p: &&str| p.eq_ignore_ascii_case(s)) {
                parts.push(s);
            }
        }
        if parts.is_empty() {
            self.name.clone()
        } else {
            parts.join(", ")
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexVehicle {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id: u64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub name_full: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub slug: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub company_name: String,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub scu: f64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub crew: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub pad_type: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub container_sizes: String,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_cargo: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_mining: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_salvage: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_loading_dock: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_concept: bool,
    #[serde(default, deserialize_with = "de_bool_int")]
    pub is_ground_vehicle: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexCommodityPrice {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_commodity: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_terminal: u64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_buy: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_buy_avg: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_sell: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_sell_avg: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub scu_buy: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub scu_buy_avg: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub scu_sell_stock: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub scu_sell_stock_avg: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub scu_sell: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub scu_sell_avg: f64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub status_buy: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub status_sell: u64,
    #[serde(default, deserialize_with = "de_i64_or_zero")]
    pub date_modified: i64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub commodity_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub commodity_code: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub terminal_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub terminal_code: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexRawPrice {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_commodity: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_terminal: u64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_sell: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_sell_avg: f64,
    #[serde(default, deserialize_with = "de_i64_or_zero")]
    pub date_modified: i64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub commodity_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub commodity_code: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub terminal_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexVehiclePurchasePrice {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_vehicle: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_terminal: u64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_buy: f64,
    #[serde(default, deserialize_with = "de_i64_or_zero")]
    pub date_modified: i64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub vehicle_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub terminal_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexVehicleRentalPrice {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_vehicle: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_terminal: u64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_rent: f64,
    #[serde(default, deserialize_with = "de_i64_or_zero")]
    pub date_modified: i64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub vehicle_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub terminal_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexItemPrice {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_item: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_terminal: u64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_buy: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_sell: f64,
    #[serde(default, deserialize_with = "de_i64_or_zero")]
    pub date_modified: i64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub item_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub terminal_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexRefineryYield {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_commodity: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_terminal: u64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub value: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub value_week: f64,
    #[serde(default, deserialize_with = "de_i64_or_zero")]
    pub date_modified: i64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub commodity_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub star_system_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub space_station_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub orbit_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub terminal_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexRefineryMethod {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id: u64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub code: String,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub rating_yield: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub rating_cost: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub rating_speed: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexFuelPrice {
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_commodity: u64,
    #[serde(default, deserialize_with = "de_u64_or_zero")]
    pub id_terminal: u64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_buy: f64,
    #[serde(default, deserialize_with = "de_f64_or_zero")]
    pub price_buy_avg: f64,
    #[serde(default, deserialize_with = "de_i64_or_zero")]
    pub date_modified: i64,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub commodity_name: String,
    #[serde(default, deserialize_with = "de_string_or_empty")]
    pub terminal_name: String,
}

// ---------------------------------------------------------------------------
// Shared IPC / GUI Status & Query Result Models
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UexStatusSnapshot {
    pub enabled: bool,
    pub has_api_key: bool,
    pub base_url: String,
    pub price_cache_ttl_mins: u64,
    pub catalog_cache_ttl_hours: u64,
    pub commodities_count: usize,
    pub terminals_count: usize,
    pub vehicles_count: usize,
    pub commodity_prices_count: usize,
    pub raw_prices_count: usize,
    pub item_prices_count: usize,
    pub refinery_yields_count: usize,
    pub fuel_prices_count: usize,
    pub last_price_sync: String,
    pub price_cache_age_mins: Option<u64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeRouteRow {
    pub commodity: String,
    pub commodity_code: String,
    pub is_illegal: bool,
    pub origin_terminal: String,
    pub origin_location: String,
    pub origin_system: String,
    pub destination_terminal: String,
    pub destination_location: String,
    pub destination_system: String,
    pub buy_price: f64,
    pub sell_price: f64,
    pub profit_per_scu: f64,
    pub haul_scu: f64,
    pub investment: f64,
    pub total_profit: f64,
    pub roi_pct: f64,
    pub origin_stock_scu: f64,
    pub dest_demand_scu: f64,
    pub origin_is_outpost: bool,
    pub dest_is_outpost: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommodityPriceRow {
    pub commodity: String,
    pub code: String,
    pub is_raw: bool,
    pub is_illegal: bool,
    pub terminal: String,
    pub location: String,
    pub star_system: String,
    pub price_buy: f64,
    pub price_sell: f64,
    pub stock_scu: f64,
    pub demand_scu: f64,
    pub mcs: u64,
    pub is_nqa: bool,
    pub age_hours: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehiclePriceRow {
    pub vehicle: String,
    pub company: String,
    pub scu: f64,
    pub pad_type: String,
    pub container_sizes: String,
    pub mode: String, // "buy" | "rent" | "info"
    pub price_auec: f64,
    pub terminal: String,
    pub location: String,
    pub star_system: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemPriceRow {
    pub item: String,
    pub price_buy: f64,
    pub price_sell: f64,
    pub terminal: String,
    pub location: String,
    pub star_system: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefineryYieldRow {
    pub commodity: String,
    pub bonus_pct: f64,
    pub bonus_week_pct: f64,
    pub station: String,
    pub terminal: String,
    pub star_system: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefineryMethodRow {
    pub name: String,
    pub code: String,
    pub yield_rating: u64,
    pub cost_rating: u64,
    pub speed_rating: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuelPriceRow {
    pub fuel_type: String,
    pub price_buy: f64,
    pub price_avg: f64,
    pub terminal: String,
    pub location: String,
    pub star_system: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UexQueryPayload {
    Routes {
        ship_label: String,
        cargo_scu: f64,
        budget_auec: Option<u64>,
        rows: Vec<TradeRouteRow>,
    },
    CommodityPrices {
        query: String,
        rows: Vec<CommodityPriceRow>,
    },
    VehiclePrices {
        query: String,
        rows: Vec<VehiclePriceRow>,
    },
    ItemPrices {
        query: String,
        rows: Vec<ItemPriceRow>,
    },
    Refinery {
        query: String,
        yields: Vec<RefineryYieldRow>,
        methods: Vec<RefineryMethodRow>,
    },
    FuelPrices {
        query: String,
        rows: Vec<FuelPriceRow>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UexQueryResult {
    pub timestamp: String,
    /// `"llm" | "gui" | "ctl"`
    pub source: String,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub payload: UexQueryPayload,
}

#[derive(Debug, Clone, Default)]
pub struct RouteSearchParams {
    pub ship_name: Option<String>,
    pub cargo_scu: Option<f64>,
    pub budget_auec: Option<u64>,
    pub origin: Option<String>,
    pub destination: Option<String>,
    pub star_system: Option<String>,
    pub commodity: Option<String>,
    pub include_illegal: Option<bool>,
    pub avoid_outposts: Option<bool>,
    pub sort_by: String, // "profit" | "profit_per_scu" | "roi"
    pub limit: usize,
}

#[derive(Debug, Clone, Default)]
pub struct PriceSearchParams {
    pub category: String, // "commodity" | "raw" | "vehicle_buy" | "vehicle_rent" | "vehicle_info" | "item" | "refinery" | "fuel"
    pub query: String,
    pub star_system: Option<String>,
    pub location: Option<String>,
    pub mode: String, // "best_sell" | "best_buy" | "all"
    pub include_illegal: bool,
    pub limit: usize,
}
