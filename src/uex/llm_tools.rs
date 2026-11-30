//! Native LLM tool definitions (OpenAI/Groq & Google Gemini) and dispatch for UEX Corp lookups.

use super::UexManager;
use super::types::{PriceSearchParams, RouteSearchParams, UexQueryResult};
use crate::brain::{ToolCallOutcome, ToolCallRequest, ToolSpec};
use crate::config::UexConfig;
use crate::log_parser::ShipState;
use serde_json::{Value, json};

pub const TOOL_COMMODITY_PRICES: &str = "uex_commodity_prices";
pub const TOOL_TRADE_ROUTES: &str = "uex_trade_routes";
pub const TOOL_LOOKUP_PRICES: &str = "uex_lookup_prices";
pub const TOOL_REFINERY_INFO: &str = "uex_refinery_info";

pub fn is_uex_tool_name(name: &str) -> bool {
    matches!(
        name,
        TOOL_COMMODITY_PRICES | TOOL_TRADE_ROUTES | TOOL_LOOKUP_PRICES | TOOL_REFINERY_INFO
    )
}

pub fn build_uex_tool_spec(cfg: &UexConfig) -> ToolSpec {
    let sys_hint = if cfg.default_star_system.trim().is_empty() {
        "alle Systeme".to_string()
    } else {
        cfg.default_star_system.trim().to_string()
    };

    let catalog_prompt = format!(
        "UEX CORP MARKTDATEN & HANDELSROUTEN (Read-Only Live-Cache, TTL {} min):\n\
         - Nutze IMMER die UEX-Tools, wenn der Pilot nach Preisen, Verkaufsorten, Handelsrouten, Schiffs-SCU, Ingame-Schiffskauf/-miete, Komponenten/Waffen/Items, Raffinerie-Boni oder Treibstoffpreisen fragt.\n\
         - Erfinde NIEMALS Preise, Profite oder Stationen aus dem Gedächtnis!\n\
         - Verfügbare UEX-Tools:\n\
           * `{TOOL_COMMODITY_PRICES}`: Einkaufs-/Verkaufspreise für Handelswaren, Salvage (RMC, CMAT) und rohe Mining-Erze (`raw=true`).\n\
           * `{TOOL_TRADE_ROUTES}`: Berechnet profitabelste Handelsrouten (nutzt automatisch das aktuelle Schiff + SCU aus der Telemetrie, wenn der Pilot kein anderes Schiff nennt; Standard-System: {sys_hint}).\n\
           * `{TOOL_LOOKUP_PRICES}`: Ingame-Preise & Kauf-/Mietorte für Schiffe (`vehicle_buy`/`vehicle_rent`/`vehicle_info`), Items/Komponenten/Waffen (`item`) und Treibstoff (`fuel`).\n\
           * `{TOOL_REFINERY_INFO}`: Beste Raffinerie-Ausbeute-Boni (%) für Erze & Vergleich der Raffinerie-Methoden.\n\
         - HEADSET-REGEL: Gib die Ergebnisse natürlich, klar und sprechbar wieder (KEINE Markdown-Tabellen, keine Sternchen) — die vollständige Tabelle erscheint automatisch parallel im Handel/UEX-Tab der GUI. Erwähne kurz relevante Hinweise (z. B. Stock-Limit, Outpost oder ältere UEX-Daten).",
        cfg.price_cache_ttl_mins
    );

    ToolSpec {
        catalog_prompt,
        openai_tools: build_openai_uex_tools(),
        gemini_tools_text: build_gemini_uex_tools(false),
        gemini_tools_audio: build_gemini_uex_tools(true),
    }
}

pub fn build_openai_uex_tools() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": TOOL_COMMODITY_PRICES,
                "description": "Sucht aktuelle UEX-Ankaufs- und Verkaufspreise für Star-Citizen-Handelswaren, Salvage (z. B. RMC, CMAT) oder unraffinierte Mining-Erze.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "commodity": {
                            "type": "string",
                            "description": "Name oder Kürzel der Ware (z. B. 'RMC', 'CMAT', 'Gold', 'Laranite', 'Quantanium', 'Beryl', 'Maze')."
                        },
                        "mode": {
                            "type": "string",
                            "enum": ["best_sell", "best_buy", "all"],
                            "description": "'best_sell' für höchste Verkaufspreise (Standard), 'best_buy' für günstigsten Einkauf."
                        },
                        "raw": {
                            "type": "boolean",
                            "description": "true für unraffinierte Mining-Erze (Raw Ore Preise)."
                        },
                        "star_system": {
                            "type": "string",
                            "description": "Optionaler Systemfilter, z. B. 'Stanton', 'Pyro', 'Nyx'."
                        },
                        "location": {
                            "type": "string",
                            "description": "Optionaler Ort/Station/Planet, z. B. 'Orison', 'Area18', 'GrimHEX'."
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Maximale Anzahl Ergebnisse (1–15, Standard 6)."
                        }
                    },
                    "required": ["commodity"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_TRADE_ROUTES,
                "description": "Berechnet die profitabelsten Star-Citizen-Handelsrouten aus UEX-Marktdaten. Verwendet automatisch das aktuelle Schiff aus der Telemetrie, wenn kein Schiff angegeben ist.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "ship_name": {
                            "type": "string",
                            "description": "Optionaler Schiffsname (z. B. 'C2 Hercules', 'Ironclad Assault', 'Hull B'). Leer lassen für aktuelles Schiff."
                        },
                        "cargo_scu": {
                            "type": "number",
                            "description": "Optionales SCU-Frachtlimit als Override."
                        },
                        "budget_auec": {
                            "type": "integer",
                            "description": "Optionales Einkaufsbudget in aUEC."
                        },
                        "origin": {
                            "type": "string",
                            "description": "Optionaler Startort / Startterminal / Planet (z. B. 'Orison', 'Crusader', 'Lorville')."
                        },
                        "destination": {
                            "type": "string",
                            "description": "Optionaler Zielort / Zielterminal."
                        },
                        "star_system": {
                            "type": "string",
                            "description": "Optionaler Systemfilter (z. B. 'Stanton', 'Pyro', 'Nyx')."
                        },
                        "commodity": {
                            "type": "string",
                            "description": "Optionale Einschränkung auf eine bestimmte Ware."
                        },
                        "include_illegal": {
                            "type": "boolean",
                            "description": "Ob illegale Waren / Drogen berücksichtigt werden sollen."
                        },
                        "avoid_outposts": {
                            "type": "boolean",
                            "description": "true um planetare Outposts auszublenden (nur Städte & Raumstationen)."
                        },
                        "sort_by": {
                            "type": "string",
                            "enum": ["profit", "profit_per_scu", "roi"],
                            "description": "Sortierkriterium (Standard: 'profit')."
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Maximale Anzahl Routen (1–10, Standard 5)."
                        }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_LOOKUP_PRICES,
                "description": "Sucht UEX-Preise & Fundorte für Schiffe (Ingame-Kauf, Miete, SCU-Specs), Items/Komponenten/Waffen oder Treibstoff.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "category": {
                            "type": "string",
                            "enum": ["vehicle_buy", "vehicle_rent", "vehicle_info", "item", "fuel"],
                            "description": "'vehicle_buy' (Schiffskauf), 'vehicle_rent' (Schiffsmiete), 'vehicle_info' (SCU/Pad-Specs), 'item' (Komponenten/Waffen/Rüstung), 'fuel' (Treibstoff)."
                        },
                        "query": {
                            "type": "string",
                            "description": "Suchbegriff, z. B. 'Drake Corsair', 'XL-1', 'FR-76', 'Quantum Fuel'."
                        },
                        "star_system": {
                            "type": "string",
                            "description": "Optionaler Systemfilter ('Stanton', 'Pyro', 'Nyx')."
                        },
                        "location": {
                            "type": "string",
                            "description": "Optionaler Ort/Station."
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Maximale Trefferzahl (1–15, Standard 6)."
                        }
                    },
                    "required": ["category", "query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_REFINERY_INFO,
                "description": "Zeigt die besten Raffinerie-Stationen mit höchstem Yield-Bonus (%) für Mining-Erze sowie die verfügbaren Raffinerie-Methoden.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "ore": {
                            "type": "string",
                            "description": "Name des Erzes (z. B. 'Quantanium', 'Bexalite', 'Taranite', 'Gold', 'Laranite') oder leer für Top-Übersicht."
                        },
                        "star_system": {
                            "type": "string",
                            "description": "Optionaler Systemfilter ('Stanton', 'Pyro', 'Nyx')."
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Maximale Anzahl Stationen (1–15, Standard 6)."
                        }
                    }
                }
            }
        }
    ])
}

fn gemini_decl(name: &str, desc: &str, mut props: Value, required: &[&str], audio_mode: bool) -> Value {
    if audio_mode {
        props["pilot_transcript"] = json!({
            "type": "STRING",
            "description": "Wörtliche deutsche Transkription dessen, was der Pilot im Audio gesagt hat."
        });
    }
    let mut params = json!({
        "type": "OBJECT",
        "properties": props,
    });
    if !required.is_empty() {
        params["required"] = json!(required);
    }
    json!({
        "name": name,
        "description": desc,
        "parameters": params
    })
}

pub fn build_gemini_uex_tools(audio_mode: bool) -> Value {
    let decls = vec![
        gemini_decl(
            TOOL_COMMODITY_PRICES,
            "Sucht aktuelle UEX-Ankaufs- und Verkaufspreise für Handelswaren, Salvage (RMC, CMAT) oder unraffinierte Mining-Erze.",
            json!({
                "commodity": { "type": "STRING", "description": "Name oder Kürzel der Ware (z. B. RMC, CMAT, Gold, Quantanium)." },
                "mode": { "type": "STRING", "description": "'best_sell' (Standard), 'best_buy' oder 'all'." },
                "raw": { "type": "BOOLEAN", "description": "true für unraffinierte Mining-Erze." },
                "star_system": { "type": "STRING", "description": "Optionales Sternensystem (Stanton, Pyro, Nyx)." },
                "location": { "type": "STRING", "description": "Optionaler Ort/Station." },
                "limit": { "type": "INTEGER", "description": "Maximale Trefferzahl (1–15)." }
            }),
            &["commodity"],
            audio_mode,
        ),
        gemini_decl(
            TOOL_TRADE_ROUTES,
            "Berechnet profitabelste Star-Citizen-Handelsrouten aus UEX-Marktdaten (nutzt automatisch aktives Schiff aus der Telemetrie).",
            json!({
                "ship_name": { "type": "STRING", "description": "Optionaler Schiffsname (leer = aktuelles Schiff)." },
                "cargo_scu": { "type": "NUMBER", "description": "Optionales SCU-Limit." },
                "budget_auec": { "type": "INTEGER", "description": "Optionales Budget in aUEC." },
                "origin": { "type": "STRING", "description": "Optionaler Startort / Planet / Station." },
                "destination": { "type": "STRING", "description": "Optionaler Zielort." },
                "star_system": { "type": "STRING", "description": "Optionales System (Stanton, Pyro, Nyx)." },
                "commodity": { "type": "STRING", "description": "Optionale Ware." },
                "include_illegal": { "type": "BOOLEAN", "description": "Illegale Waren einschließen." },
                "avoid_outposts": { "type": "BOOLEAN", "description": "Nur Städte & Raumstationen (keine Outposts)." },
                "sort_by": { "type": "STRING", "description": "'profit' (Standard), 'profit_per_scu' oder 'roi'." },
                "limit": { "type": "INTEGER", "description": "Anzahl Routen (1–10)." }
            }),
            &[],
            audio_mode,
        ),
        gemini_decl(
            TOOL_LOOKUP_PRICES,
            "Sucht UEX-Preise & Fundorte für Schiffe (Kauf/Miete/SCU), Items/Komponenten/Waffen oder Treibstoff.",
            json!({
                "category": { "type": "STRING", "description": "'vehicle_buy', 'vehicle_rent', 'vehicle_info', 'item' oder 'fuel'." },
                "query": { "type": "STRING", "description": "Suchbegriff (Schiff, Komponente, Waffe, Fuel)." },
                "star_system": { "type": "STRING", "description": "Optionales System." },
                "location": { "type": "STRING", "description": "Optionaler Ort/Station." },
                "limit": { "type": "INTEGER", "description": "Maximale Trefferzahl (1–15)." }
            }),
            &["category", "query"],
            audio_mode,
        ),
        gemini_decl(
            TOOL_REFINERY_INFO,
            "Zeigt die besten Raffinerien mit höchstem Yield-Bonus (%) pro Erz und vergleicht Raffinerie-Methoden.",
            json!({
                "ore": { "type": "STRING", "description": "Erzname (z. B. Quantanium, Bexalite, Gold) oder leer." },
                "star_system": { "type": "STRING", "description": "Optionales System." },
                "limit": { "type": "INTEGER", "description": "Maximale Anzahl Stationen." }
            }),
            &[],
            audio_mode,
        ),
    ];

    json!([
        {
            "functionDeclarations": decls
        }
    ])
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    v[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Dispatches an LLM UEX tool request and returns both the structured `UexQueryResult` (for GUI sync)
/// and the `ToolCallOutcome` (for Turn-2 LLM synthesis).
pub fn dispatch_uex_tool(
    mgr: &mut UexManager,
    cfg: &UexConfig,
    state: &ShipState,
    req: &ToolCallRequest,
) -> (ToolCallOutcome, Option<UexQueryResult>) {
    if !cfg.enabled {
        let msg = "UEX Corp Integration ist aktuell in den Einstellungen deaktiviert.";
        return (
            ToolCallOutcome {
                tool_name: req.name.clone(),
                summary_tag: "UEX [deaktiviert]".into(),
                ok: false,
                response_payload: json!({ "ok": false, "error": msg }),
                fallback_speech: msg.into(),
            },
            None,
        );
    }

    let args = &req.args;
    let res = match req.name.as_str() {
        TOOL_COMMODITY_PRICES => {
            let raw = args["raw"].as_bool().unwrap_or(false);
            let params = PriceSearchParams {
                category: if raw { "raw".into() } else { "commodity".into() },
                query: opt_str(args, "commodity").unwrap_or_default(),
                star_system: opt_str(args, "star_system"),
                location: opt_str(args, "location"),
                mode: opt_str(args, "mode").unwrap_or_else(|| "best_sell".into()),
                include_illegal: true, // explicit query for e.g. Maze/WiDoW should always work
                limit: args["limit"].as_u64().unwrap_or(6).clamp(1, 15) as usize,
            };
            mgr.query_commodity_prices(cfg, &params, "llm")
        }
        TOOL_TRADE_ROUTES => {
            let params = RouteSearchParams {
                ship_name: opt_str(args, "ship_name"),
                cargo_scu: args["cargo_scu"].as_f64().filter(|v| *v > 0.0),
                budget_auec: args["budget_auec"].as_u64().filter(|v| *v > 0),
                origin: opt_str(args, "origin"),
                destination: opt_str(args, "destination"),
                star_system: opt_str(args, "star_system"),
                commodity: opt_str(args, "commodity"),
                include_illegal: args["include_illegal"].as_bool(),
                avoid_outposts: args["avoid_outposts"].as_bool(),
                sort_by: opt_str(args, "sort_by").unwrap_or_else(|| "profit".into()),
                limit: args["limit"].as_u64().unwrap_or(5).clamp(1, 10) as usize,
            };
            mgr.find_trade_routes(cfg, state, &params, "llm")
        }
        TOOL_LOOKUP_PRICES => {
            let cat = opt_str(args, "category").unwrap_or_else(|| "item".into());
            let params = PriceSearchParams {
                category: cat.clone(),
                query: opt_str(args, "query").unwrap_or_default(),
                star_system: opt_str(args, "star_system"),
                location: opt_str(args, "location"),
                mode: "best_buy".into(),
                include_illegal: true,
                limit: args["limit"].as_u64().unwrap_or(6).clamp(1, 15) as usize,
            };
            match cat.as_str() {
                "vehicle_buy" | "vehicle_rent" | "vehicle_info" => {
                    mgr.query_vehicles(cfg, &params, "llm")
                }
                "fuel" => mgr.query_fuel(cfg, &params, "llm"),
                _ => mgr.query_items(cfg, &params, "llm"),
            }
        }
        TOOL_REFINERY_INFO => {
            let params = PriceSearchParams {
                category: "refinery".into(),
                query: opt_str(args, "ore").unwrap_or_default(),
                star_system: opt_str(args, "star_system"),
                location: None,
                mode: "all".into(),
                include_illegal: false,
                limit: args["limit"].as_u64().unwrap_or(6).clamp(1, 15) as usize,
            };
            mgr.query_refineries(cfg, &params, "llm")
        }
        other => Err(anyhow::anyhow!("Unbekanntes UEX-Tool: {other}")),
    };

    match res {
        Ok(qr) => {
            let summary_tag = format!("{} [ok]", qr.title);
            let fallback_speech = qr.summary.clone();
            let payload = serde_json::to_value(&qr).unwrap_or_else(|_| json!({ "summary": qr.summary }));
            (
                ToolCallOutcome {
                    tool_name: req.name.clone(),
                    summary_tag,
                    ok: true,
                    response_payload: payload,
                    fallback_speech,
                },
                Some(qr),
            )
        }
        Err(e) => {
            let err_msg = format!("UEX-Abfrage fehlgeschlagen: {e:#}");
            tracing::warn!(target: "uex", "{err_msg}");
            (
                ToolCallOutcome {
                    tool_name: req.name.clone(),
                    summary_tag: format!("{} [error]", req.name),
                    ok: false,
                    response_payload: json!({ "ok": false, "error": err_msg }),
                    fallback_speech: err_msg,
                },
                None,
            )
        }
    }
}
