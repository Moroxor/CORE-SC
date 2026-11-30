use super::cache::{CachedDataset, parse_uex_array_response};
use super::llm_tools::{build_uex_tool_spec, dispatch_uex_tool, TOOL_TRADE_ROUTES};
use super::matcher::{match_commodity, match_vehicle, resolve_ship_and_scu};
use super::types::*;
use super::*;
use crate::brain::ToolCallRequest;
use serde_json::json;

fn seed_manager_with_fixtures(tmp: &std::path::Path) -> UexManager {
    let mut mgr = UexManager::new(tmp.to_path_buf());
    let now = Utc::now().timestamp();

    mgr.commodities.fetched_at_unix = Some(now);
    mgr.commodities.data = vec![
        UexCommodity {
            id: 1,
            name: "Recycled Material Composite".into(),
            code: "RMC".into(),
            slug: "rmc".into(),
            kind: "Salvage".into(),
            weight_scu: 1.0,
            is_available: true,
            is_buyable: true,
            is_sellable: true,
            ..Default::default()
        },
        UexCommodity {
            id: 2,
            name: "Gold".into(),
            code: "GOLD".into(),
            slug: "gold".into(),
            kind: "Metal".into(),
            weight_scu: 1.0,
            is_available: true,
            is_buyable: true,
            is_sellable: true,
            ..Default::default()
        },
        UexCommodity {
            id: 3,
            name: "Maze".into(),
            code: "MAZE".into(),
            slug: "maze".into(),
            kind: "Drug".into(),
            weight_scu: 1.0,
            is_available: true,
            is_buyable: true,
            is_sellable: true,
            is_illegal: true,
            ..Default::default()
        },
    ];

    mgr.terminals.fetched_at_unix = Some(now);
    mgr.terminals.data = vec![
        UexTerminal {
            id: 10,
            name: "SM0-18".into(),
            code: "SM018".into(),
            is_available: true,
            star_system_name: "Stanton".into(),
            planet_name: "microTech".into(),
            outpost_name: "Shubin Mining Facility SM0-18".into(),
            mcs: 32,
            ..Default::default()
        },
        UexTerminal {
            id: 20,
            name: "Orison - TDD".into(),
            code: "ORISON-TDD".into(),
            is_available: true,
            star_system_name: "Stanton".into(),
            planet_name: "Crusader".into(),
            city_name: "Orison".into(),
            mcs: 32,
            ..Default::default()
        },
        UexTerminal {
            id: 30,
            name: "Area18 - TDD".into(),
            code: "A18-TDD".into(),
            is_available: true,
            star_system_name: "Stanton".into(),
            planet_name: "ArcCorp".into(),
            city_name: "Area18".into(),
            mcs: 32,
            ..Default::default()
        },
        UexTerminal {
            id: 40,
            name: "Grim HEX - Admin".into(),
            code: "GH-ADM".into(),
            is_available: true,
            is_nqa: true,
            star_system_name: "Stanton".into(),
            space_station_name: "Grim HEX".into(),
            mcs: 16,
            ..Default::default()
        },
    ];

    mgr.vehicles.fetched_at_unix = Some(now);
    mgr.vehicles.data = vec![
        UexVehicle {
            id: 100,
            name: "Ironclad Assault".into(),
            name_full: "Drake Ironclad Assault".into(),
            slug: "drake-ironclad-assault".into(),
            company_name: "Drake Interplanetary".into(),
            scu: 1152.0,
            pad_type: "L".into(),
            container_sizes: "1,2,4,8,16,24,32".into(),
            is_cargo: true,
            ..Default::default()
        },
        UexVehicle {
            id: 101,
            name: "C2 Hercules".into(),
            name_full: "Crusader C2 Hercules".into(),
            slug: "crusader-c2-hercules".into(),
            company_name: "Crusader Industries".into(),
            scu: 696.0,
            pad_type: "L".into(),
            is_cargo: true,
            ..Default::default()
        },
    ];

    mgr.commodity_prices.fetched_at_unix = Some(now);
    mgr.commodity_prices.data = vec![
        UexCommodityPrice {
            id_commodity: 2,
            id_terminal: 10,
            price_buy: 5800.0,
            scu_buy: 300.0,
            commodity_name: "Gold".into(),
            commodity_code: "GOLD".into(),
            terminal_name: "SM0-18".into(),
            date_modified: now - 3600,
            ..Default::default()
        },
        UexCommodityPrice {
            id_commodity: 2,
            id_terminal: 20,
            price_buy: 6000.0,
            scu_buy: 800.0,
            commodity_name: "Gold".into(),
            commodity_code: "GOLD".into(),
            terminal_name: "Orison - TDD".into(),
            date_modified: now - 1800,
            ..Default::default()
        },
        UexCommodityPrice {
            id_commodity: 2,
            id_terminal: 30,
            price_sell: 7200.0,
            scu_sell: 1200.0,
            commodity_name: "Gold".into(),
            commodity_code: "GOLD".into(),
            terminal_name: "Area18 - TDD".into(),
            date_modified: now - 1200,
            ..Default::default()
        },
        UexCommodityPrice {
            id_commodity: 1,
            id_terminal: 30,
            price_sell: 14200.0,
            scu_sell: 500.0,
            commodity_name: "Recycled Material Composite".into(),
            commodity_code: "RMC".into(),
            terminal_name: "Area18 - TDD".into(),
            date_modified: now - 600,
            ..Default::default()
        },
        UexCommodityPrice {
            id_commodity: 3,
            id_terminal: 10,
            price_buy: 100000.0,
            scu_buy: 50.0,
            commodity_name: "Maze".into(),
            commodity_code: "MAZE".into(),
            terminal_name: "SM0-18".into(),
            date_modified: now - 600,
            ..Default::default()
        },
        UexCommodityPrice {
            id_commodity: 3,
            id_terminal: 40,
            price_sell: 210000.0,
            scu_sell: 100.0,
            commodity_name: "Maze".into(),
            commodity_code: "MAZE".into(),
            terminal_name: "Grim HEX - Admin".into(),
            date_modified: now - 600,
            ..Default::default()
        },
    ];

    mgr.refinery_yields.fetched_at_unix = Some(now);
    mgr.refinery_yields.data = vec![UexRefineryYield {
        id_commodity: 99,
        id_terminal: 50,
        value: 14.0,
        value_week: 13.5,
        commodity_name: "Quantanium".into(),
        star_system_name: "Stanton".into(),
        space_station_name: "CRU-L1 Ambitious Dream Station".into(),
        terminal_name: "CRU-L1 Refinery".into(),
        ..Default::default()
    }];
    mgr.refinery_methods.fetched_at_unix = Some(now);
    mgr.refinery_methods.data = vec![UexRefineryMethod {
        id: 1,
        name: "Dinyx Solventation".into(),
        code: "DINYX".into(),
        rating_yield: 3,
        rating_cost: 1,
        rating_speed: 1,
    }];

    mgr
}

#[test]
fn defensive_uex_wire_parsing_handles_nulls_int_bools_and_rate_limits() {
    let raw = r#"{
        "status": "ok",
        "http_code": 200,
        "data": [
            {
                "id": 14,
                "name": "Recycled Material Composite",
                "code": "RMC",
                "slug": null,
                "price_buy": null,
                "price_sell": 14250.5,
                "is_available": 1,
                "is_illegal": 0,
                "is_raw": "0"
            }
        ]
    }"#;
    let parsed: Vec<UexCommodity> = parse_uex_array_response(200, raw).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].code, "RMC");
    assert!(parsed[0].is_available);
    assert!(!parsed[0].is_illegal);
    assert_eq!(parsed[0].price_buy, 0.0);
    assert_eq!(parsed[0].price_sell, 14250.5);

    let rl = r#"{"status":"requests_limit_reached","http_code":429}"#;
    let err = parse_uex_array_response::<UexCommodity>(429, rl).unwrap_err();
    assert!(err.to_string().contains("Rate-Limit"));

    let html = "<!DOCTYPE html><html><body>Cloudflare</body></html>";
    let err2 = parse_uex_array_response::<UexCommodity>(503, html).unwrap_err();
    assert!(err2.to_string().contains("HTML"));
}

#[test]
fn disk_cache_roundtrip_and_30_min_ttl_expiry() {
    let tmp = std::env::temp_dir().join(format!("cora_uex_cache_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let cfg = UexConfig::default(); // 30 min price TTL
    let now = Utc::now().timestamp();

    let mut ds: CachedDataset<UexCommodity> =
        CachedDataset::new("commodities_prices_all.json", "commodities_prices_all", false);
    ds.fetched_at_unix = Some(now - 20 * 60); // 20 min ago -> still fresh
    ds.data = vec![UexCommodity {
        id: 1,
        name: "Gold".into(),
        ..Default::default()
    }];
    ds.save_to_disk(&tmp);
    assert!(ds.is_fresh(&cfg, now));

    let mut loaded: CachedDataset<UexCommodity> =
        CachedDataset::new("commodities_prices_all.json", "commodities_prices_all", false);
    loaded.load_from_disk(&tmp);
    assert_eq!(loaded.data.len(), 1);
    assert!(loaded.is_fresh(&cfg, now));
    assert!(!loaded.is_fresh(&cfg, now + 15 * 60)); // 35 min total -> expired!

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn alias_matching_and_trade_route_optimizer_respects_ship_budget_illegal_and_outposts() {
    let tmp = std::env::temp_dir().join(format!("cora_uex_routes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let mut mgr = seed_manager_with_fixtures(&tmp);
    let cfg = UexConfig::default();

    // Alias matching: RMC & Ironclad Assault from ShipState
    assert_eq!(match_commodity(&mgr.commodities.data, "RMC").unwrap().id, 1);
    assert_eq!(
        match_vehicle(&mgr.vehicles.data, "Drake Ironclad Assault").unwrap().scu,
        1152.0
    );

    let state = ShipState {
        current_ship: "Drake Ironclad Assault".into(),
        ..Default::default()
    };
    let (label, scu, _) = resolve_ship_and_scu(&mgr.vehicles.data, &state, None, None);
    assert_eq!(label, "Drake Ironclad Assault");
    assert_eq!(scu, 1152.0);

    // 1. Default route search (illegal=false, avoid_outposts=false): Gold from Orison (800 SCU) beats SM0-18 (300 SCU stock)
    let res = mgr
        .find_trade_routes(&cfg, &state, &RouteSearchParams::default(), "gui")
        .unwrap();
    let UexQueryPayload::Routes { rows, cargo_scu, .. } = res.payload else {
        panic!("expected routes");
    };
    assert_eq!(cargo_scu, 1152.0);
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| !r.is_illegal));
    assert_eq!(rows[0].commodity, "Gold");
    assert_eq!(rows[0].origin_terminal, "Orison - TDD");
    assert_eq!(rows[0].haul_scu, 800.0); // capped by origin stock

    // 2. Budget cap (600,000 aUEC -> max 100 SCU of Gold @ 6,000)
    let res_budget = mgr
        .find_trade_routes(
            &cfg,
            &state,
            &RouteSearchParams {
                budget_auec: Some(600_000),
                avoid_outposts: Some(true),
                ..Default::default()
            },
            "gui",
        )
        .unwrap();
    let UexQueryPayload::Routes { rows: b_rows, .. } = res_budget.payload else {
        panic!("expected routes");
    };
    assert_eq!(b_rows.len(), 1);
    assert!(!b_rows[0].origin_is_outpost);
    assert_eq!(b_rows[0].haul_scu, 100.0);
    assert_eq!(b_rows[0].total_profit, 120_000.0);

    // 3. Include illegal -> Maze pops up as top profit route!
    let res_illegal = mgr
        .find_trade_routes(
            &cfg,
            &state,
            &RouteSearchParams {
                include_illegal: Some(true),
                ..Default::default()
            },
            "gui",
        )
        .unwrap();
    let UexQueryPayload::Routes { rows: il_rows, .. } = res_illegal.payload else {
        panic!("expected routes");
    };
    assert_eq!(il_rows[0].commodity, "Maze");
    assert!(il_rows[0].is_illegal);
    assert_eq!(il_rows[0].haul_scu, 50.0);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn llm_tool_schemas_and_dispatch_produce_valid_openai_gemini_payloads() {
    let tmp = std::env::temp_dir().join(format!("cora_uex_tools_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let mut mgr = seed_manager_with_fixtures(&tmp);
    let cfg = UexConfig::default();

    let spec = build_uex_tool_spec(&cfg);
    assert_eq!(spec.openai_tools.as_array().unwrap().len(), 4);
    let g_audio = spec.gemini_tools_audio[0]["functionDeclarations"]
        .as_array()
        .unwrap();
    assert_eq!(g_audio.len(), 4);
    for decl in g_audio {
        assert!(
            decl["parameters"]["properties"]["pilot_transcript"].is_object(),
            "Gemini audio declaration '{}' must include pilot_transcript",
            decl["name"]
        );
    }

    let state = ShipState {
        current_ship: "Crusader C2 Hercules".into(),
        ..Default::default()
    };
    let req = ToolCallRequest {
        name: TOOL_TRADE_ROUTES.into(),
        args: json!({ "origin": "Orison", "limit": 3 }),
    };
    let (outcome, qr) = dispatch_uex_tool(&mut mgr, &cfg, &state, &req);
    assert!(outcome.ok);
    assert!(qr.is_some());
    assert!(outcome.fallback_speech.contains("Crusader C2 Hercules"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn fuzzy_matching_precision_prevents_false_positives_for_items_ships_and_ores() {
    // "XL-1" must match "XL-1" / "XL-1 Quantum Drive" and NEVER "MaxLift Tractor Beam Battery"
    assert!(matcher::fuzzy_score("XL-1", "XL-1") >= 950);
    assert!(matcher::fuzzy_score("XL-1 Quantum Drive", "XL-1") >= 700);
    assert_eq!(matcher::fuzzy_score("MaxLift Tractor Beam Battery", "XL-1"), 0);

    // "Cutlass Black" must match "Drake Cutlass Black" and NEVER "Drake Dragonfly Black"
    assert!(matcher::fuzzy_score("Drake Cutlass Black", "Cutlass Black") >= 700);
    assert_eq!(matcher::fuzzy_score("Drake Dragonfly Black", "Cutlass Black"), 0);

    // "Quantanium" (common spelling) resolves to CIG/UEX official "quantainium" and matches "(Ore)"
    let q_exp = matcher::expand_commodity_alias("Quantanium");
    assert_eq!(q_exp, "quantainium");
    assert!(matcher::fuzzy_score("Quantainium (Ore)", &q_exp) >= 700);
}
