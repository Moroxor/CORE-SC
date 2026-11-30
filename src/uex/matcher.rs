//! Alias and fuzzy matching for Star Citizen commodities, ships, locations, terminals, and items.

use super::types::{UexCommodity, UexTerminal, UexVehicle};
use crate::log_parser::ShipState;

/// Common Star Citizen commodity shorthands & German equivalents -> canonical UEX English names.
const COMMODITY_ALIASES: &[(&str, &str)] = &[
    ("rmc", "recycled material composite"),
    ("recycled material", "recycled material composite"),
    ("salvage", "recycled material composite"),
    ("cmat", "construction materials"),
    ("cmats", "construction materials"),
    ("construction material", "construction materials"),
    ("baumaterial", "construction materials"),
    ("quant", "quantainium"),
    ("quantanium", "quantainium"),
    ("quantainium", "quantainium"),
    ("widow", "widow"),
    ("maze", "maze"),
    ("slam", "slam"),
    ("neon", "neon"),
    ("altrucia", "altruciatoxin"),
    ("etam", "e tam"),
    ("e-tam", "e tam"),
    ("gold", "gold"),
    ("kupfer", "copper"),
    ("eisen", "iron"),
    ("wolfram", "tungsten"),
    ("titan", "titanium"),
    ("korund", "corundum"),
    ("diamant", "diamond"),
    ("diamanten", "diamond"),
    ("beryll", "beryl"),
    ("quarz", "quartz"),
    ("medizin", "medical supplies"),
    ("meds", "medical supplies"),
    ("agrar", "agricultural supplies"),
    ("destilliertes wasser", "distilled spirits"),
    ("schrott", "scrap"),
    ("abfall", "waste"),
];

/// Common Star Citizen location shorthands -> canonical substrings matching UEX terminal/location fields.
const LOCATION_ALIASES: &[(&str, &str)] = &[
    ("a18", "area18"),
    ("area 18", "area18"),
    ("nb", "new babbage"),
    ("microtech", "microtech"),
    ("mt", "microtech"),
    ("hurston", "hurston"),
    ("lorville", "lorville"),
    ("crusader", "crusader"),
    ("orison", "orison"),
    ("arccorp", "arccorp"),
    ("seraphim", "seraphim"),
    ("everus", "everus"),
    ("baijini", "baijini"),
    ("tressler", "port tressler"),
    ("grim hex", "grim hex"),
    ("grimhex", "grim hex"),
    ("gh", "grim hex"),
    ("levski", "levski"),
    ("ruin", "ruin station"),
    ("checkmate", "checkmate"),
    ("orbituary", "orbituary"),
    ("pyro", "pyro"),
    ("stanton", "stanton"),
    ("nyx", "nyx"),
];

pub(super) fn normalize_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        for c in ch.to_lowercase() {
            if c.is_alphanumeric() {
                out.push(c);
                prev_space = false;
            } else if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        }
    }
    out.trim().to_string()
}

pub(super) fn expand_commodity_alias(raw: &str) -> String {
    let norm = normalize_query(raw);
    for (alias, canonical) in COMMODITY_ALIASES {
        if norm == *alias {
            return (*canonical).to_string();
        }
    }
    norm
}

pub(super) fn expand_location_alias(raw: &str) -> String {
    let norm = normalize_query(raw);
    for (alias, canonical) in LOCATION_ALIASES {
        if norm == *alias {
            return (*canonical).to_string();
        }
    }
    norm
}

/// Scores how well a query matches a candidate label (higher is better, 0 = no match).
pub(super) fn fuzzy_score(candidate: &str, query: &str) -> u32 {
    let q = normalize_query(query);
    if q.is_empty() {
        return 0;
    }
    let c = normalize_query(candidate);
    if c.is_empty() {
        return 0;
    }
    if c == q {
        return 1000;
    }
    let q_compact: String = q.chars().filter(|ch| !ch.is_whitespace()).collect();
    let c_compact: String = c.chars().filter(|ch| !ch.is_whitespace()).collect();
    if !q_compact.is_empty() && c_compact == q_compact {
        return 950;
    }
    if c.starts_with(&q) {
        let at_word_end = c.len() == q.len() || c.as_bytes()[q.len()] == b' ';
        if at_word_end {
            return 850;
        }
        if q.len() >= 3 {
            return 780;
        }
    }
    // Whole-phrase match on word boundary (e.g. "xl 1" inside "xl 1 quantum drive", never inside "maxlift")
    if let Some(pos) = c.find(&q) {
        let start_ok = pos == 0 || c.as_bytes()[pos - 1] == b' ';
        let end_pos = pos + q.len();
        let end_ok = end_pos == c.len() || c.as_bytes()[end_pos] == b' ';
        if start_ok && end_ok {
            return 720;
        }
        if start_ok && q.len() >= 3 {
            return 640;
        }
        if q.len() >= 4 {
            return 580;
        }
    }
    let q_tokens: Vec<&str> = q.split_whitespace().collect();
    if q_tokens.is_empty() {
        return 0;
    }
    let c_tokens: Vec<&str> = c.split_whitespace().collect();
    let mut hits = 0u32;
    for qt in &q_tokens {
        let matched = if qt.len() == 1 {
            c_tokens.contains(qt)
        } else if qt.len() == 2 {
            c_tokens.iter().any(|ct| ct == qt || ct.starts_with(qt))
        } else {
            c_tokens.iter().any(|ct| ct == qt || ct.starts_with(qt))
                || (qt.len() >= 4 && c.contains(qt))
        };
        if matched {
            hits += 1;
        }
    }
    if hits == q_tokens.len() as u32 {
        450 + hits * 20
    } else if q_tokens.len() >= 3 && hits + 1 >= q_tokens.len() as u32 {
        220 + hits * 20
    } else {
        0
    }
}

pub(super) fn match_commodity<'a>(
    commodities: &'a [UexCommodity],
    query: &str,
) -> Option<&'a UexCommodity> {
    let expanded = expand_commodity_alias(query);
    if expanded.is_empty() {
        return None;
    }
    let q_norm = normalize_query(query);
    let mut best: Option<(&UexCommodity, u32)> = None;
    for c in commodities {
        let mut score = 0u32;
        if normalize_query(&c.code) == q_norm || normalize_query(&c.code) == expanded {
            score = score.max(980);
        }
        if normalize_query(&c.slug) == q_norm || normalize_query(&c.slug) == expanded {
            score = score.max(970);
        }
        score = score.max(fuzzy_score(&c.name, &expanded));
        score = score.max(fuzzy_score(&c.name, &q_norm));
        if score > 0 {
            // Prefer non-raw tradeable commodities slightly on ties
            let tie_bonus = if c.is_available { 5 } else { 0 } + if !c.is_raw { 2 } else { 0 };
            let total = score + tie_bonus;
            if best.is_none_or(|(_, prev)| total > prev) {
                best = Some((c, total));
            }
        }
    }
    best.map(|(c, _)| c)
}

pub(super) fn match_vehicle<'a>(
    vehicles: &'a [UexVehicle],
    query: &str,
) -> Option<&'a UexVehicle> {
    let q = normalize_query(query);
    if q.is_empty() || q.contains("zu fuss") || q.contains("unbekannt") {
        return None;
    }
    let mut best: Option<(&UexVehicle, u32)> = None;
    for v in vehicles {
        let mut score = 0u32;
        score = score.max(fuzzy_score(&v.name_full, &q));
        score = score.max(fuzzy_score(&v.name, &q));
        score = score.max(fuzzy_score(&v.slug, &q));
        let combo = format!("{} {}", v.company_name, v.name);
        score = score.max(fuzzy_score(&combo, &q));
        if score >= 350 {
            // Slight bonus for flyable (non-concept) ships with cargo capacity on exact ties
            let bonus = if !v.is_concept { 10 } else { 0 } + if v.scu > 0.0 { 3 } else { 0 };
            let total = score + bonus;
            if best.is_none_or(|(_, prev)| total > prev) {
                best = Some((v, total));
            }
        }
    }
    best.map(|(v, _)| v)
}

/// Resolves effective ship name & SCU capacity from explicit override, `ShipState.current_ship`, or fallback (64 SCU).
pub(super) fn resolve_ship_and_scu(
    vehicles: &[UexVehicle],
    state: &ShipState,
    ship_override: Option<&str>,
    scu_override: Option<f64>,
) -> (String, f64, Option<UexVehicle>) {
    let preferred_name = ship_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let cur = state.current_ship.trim();
            if cur.is_empty() || cur.eq_ignore_ascii_case("Zu Fuß / Unbekannt") {
                None
            } else {
                Some(cur)
            }
        });

    let matched = preferred_name.and_then(|name| match_vehicle(vehicles, name).cloned());

    let scu = match (scu_override.filter(|v| *v > 0.0), matched.as_ref()) {
        (Some(explicit), _) => explicit,
        (None, Some(v)) if v.scu > 0.0 => v.scu,
        _ => 64.0,
    };

    let label = match (preferred_name, matched.as_ref()) {
        (_, Some(v)) if !v.name_full.is_empty() => v.name_full.clone(),
        (Some(name), _) => name.to_string(),
        (None, _) => "Standard-Frachter".to_string(),
    };

    (label, scu, matched)
}

pub(super) fn terminal_matches_system(term: &UexTerminal, system_filter: &str) -> bool {
    let filt = expand_location_alias(system_filter);
    if filt.is_empty() || filt == "alle" || filt == "all" {
        return true;
    }
    let sys = normalize_query(&term.star_system_name);
    !sys.is_empty() && (sys == filt || sys.contains(&filt) || filt.contains(&sys))
}

pub(super) fn terminal_matches_location(term: &UexTerminal, loc_filter: &str) -> bool {
    let filt = expand_location_alias(loc_filter);
    if filt.is_empty() {
        return true;
    }
    let hay = normalize_query(&format!(
        "{} {} {} {} {} {} {} {} {}",
        term.name,
        term.nickname,
        term.code,
        term.city_name,
        term.space_station_name,
        term.outpost_name,
        term.moon_name,
        term.planet_name,
        term.star_system_name
    ));
    if hay.contains(&filt) {
        return true;
    }
    // Also match when Game.log location is e.g. "Orison (Crusader)" -> tokens ["orison", "crusader"]
    let tokens: Vec<&str> = filt.split_whitespace().filter(|t| t.len() >= 3).collect();
    if tokens.is_empty() {
        return false;
    }
    let hits = tokens.iter().filter(|t| hay.contains(*t)).count();
    hits == tokens.len() || (tokens.len() >= 2 && hay.contains(tokens[0]))
}
