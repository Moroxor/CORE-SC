//! Star Citizen 4.10.x Game.log regex patterns, manufacturer/location maps, and formatters.

use chrono::{DateTime, Local};
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

pub(super) static MANUFACTURER_MAP: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("AEGS", "Aegis"),
        ("ANVL", "Anvil"),
        ("ARGO", "Argo"),
        ("BANU", "Banu"),
        ("CNOU", "Consolidated Outland"),
        ("CRUS", "Crusader"),
        ("DRAK", "Drake"),
        ("ESPR", "Esperia"),
        ("GAMA", "Gatac"),
        ("GATC", "Gatac"),
        ("GRIN", "Greycat"),
        ("KRIG", "Kruger"),
        ("MIRA", "Mirai"),
        ("MISC", "MISC"),
        ("ORIG", "Origin"),
        ("RSI", "RSI"),
        ("TUMB", "Tumbril"),
        ("VNCL", "Vanduul"),
        ("XIAN", "Aopoa"),
    ])
});

pub(super) static KNOWN_LOCATIONS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("stanton1_lorville", "Lorville (Hurston)"),
        ("stanton2_orison", "Orison (Crusader)"),
        ("orison_loc", "Orison (Crusader)"),
        ("cru_leo", "Seraphim Station (Crusader)"),
        ("stanton3_area18", "Area18 (ArcCorp)"),
        ("stanton4_newbabbage", "New Babbage (microTech)"),
        ("newbabbage", "New Babbage (microTech)"),
        ("ooc_stanton_1_hurston", "Hurston"),
        ("ooc_stanton_2_crusader", "Crusader"),
        ("ooc_stanton_3_arccorp", "ArcCorp"),
        ("ooc_stanton_4_microtech", "microTech"),
        ("nyx_levski", "Levski (Nyx)"),
        ("rr_jp_nyxcastra", "Nyx–Castra Jump Point Station"),
        ("rs_ext_nyx-castra_jp1", "Nyx–Castra Jump Point"),
        ("jp_stantonmagnus", "Stanton–Magnus Jump Point"),
    ])
});

pub static RE_TS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^<(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d+Z)>").unwrap());
pub(super) static RE_BRANCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Branch:\s+(\S+)").unwrap());
pub(super) static RE_BUILD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[CIG\]\s+build_version\[(\d+)\]").unwrap());
pub(super) static RE_PLAYER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Player\[([A-Za-z0-9_\-]+)\]|user \[([A-Za-z0-9_\-]+)\]").unwrap());
pub(super) static RE_LOCATION_INV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<RequestLocationInventory>.*?Player\[([^\]]+)\].*?Location\[([^\]]+)\]").unwrap()
});
pub static RE_VEHICLE_CTRL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Vehicle Control Flow>.*?CVehicleMovementBase::(SetDriver|ClearDriver):.*?'([^']+)'")
        .unwrap()
});
pub static RE_NAV_PILOT_SEAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\[ItemNavigation\].*?\|\s*([A-Za-z0-9_]+)\[\d+\]\|CSCItemNavigation::GetStarmapRouteSegmentData\|",
    )
    .unwrap()
});
pub(super) static RE_SHIP_CHANNEL_JOIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"<SHUDEvent_OnNotification> Added notification "You have joined channel '([^':\r\n]+?)\s*:\s*([^'\r\n]+)'"#,
    )
    .unwrap()
});
pub(super) static RE_SHIP_CHANNEL_LEAVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"<SHUDEvent_OnNotification> Added notification "You have left (?:the )?channel '([^':\r\n]+?)\s*:\s*([^'\r\n]+)'"#,
    )
    .unwrap()
});
pub static RE_QT_SELECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Player Selected Quantum Target - Local>.*?\|\s*([A-Za-z0-9_]+)\[\d+\]\|.*?selected point\s+(\S+)\s+as their destination").unwrap()
});
pub(super) static RE_QT_ARRIVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Quantum Drive Arrived - Arrived at Final Destination>.*?\|\s*([A-Za-z0-9_]+)\[\d+\]\|")
        .unwrap()
});
pub(super) static RE_HUD_NOTIF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<SHUDEvent_OnNotification> Added notification "([^"\r\n]+)"#).unwrap());
pub(super) static RE_SALVAGE_NOTARGET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<SetSalvageRepairAmmoCount_NoTarget>.*?user \[([^\]]+)\].*?add \[(\d+)\] ammo")
        .unwrap()
});
pub(super) static RE_VEHICLE_DESTROYED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Vehicle Destroyed> Vehicle '([^']+)' \[\d+\] class '([^']+)'.*?destroyed: reason \[([^\]]+)\].*?killer '([^']*)'").unwrap()
});
pub(super) static RE_ACTOR_DEATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Actor Death> CActor::Kill: '([^']+)' \[\d+\] in zone '([^']*)'.*?killed by '([^']+)'")
        .unwrap()
});
pub(super) static RE_CORPSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"CSCActorCorpseUtils::PopulateItemPortForItemRecoveryEntitlement").unwrap()
});
pub(super) static RE_CRASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Cloud Imperium Games public crash handler taking over").unwrap());
pub(super) static RE_QUIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<SystemQuit>.*?reason=([^,]+),\s*exitCode=(-?\d+)").unwrap());
pub static RE_ENTITLEMENTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<VehicleListQuery>.*?Retrieved\s+(\d+)\s+entitlements\s+out\s+of\s+(\d+)\s+vehicules")
        .unwrap()
});
pub(super) static RE_ENTITY_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_\d{6,}$").unwrap());
pub(super) static RE_ENTITY_TAGS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)_(PU|AI|CRIM|Tutorial)+$").unwrap());
pub(super) static RE_LOC_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(ooc_|rs_ext_|rr_)").unwrap());
pub(super) static RE_LOC_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)_loc$").unwrap());

pub fn format_ship_name(raw_name: &str) -> String {
    let cleaned = RE_ENTITY_SUFFIX.replace(raw_name.trim(), "");
    let cleaned = RE_ENTITY_TAGS.replace(&cleaned, "");
    let parts: Vec<&str> = cleaned.split('_').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return raw_name.trim().to_string();
    }
    if let Some(mfg) = MANUFACTURER_MAP.get(parts[0].to_uppercase().as_str())
        && parts.len() > 1
    {
        return format!("{mfg} {}", parts[1..].join(" "));
    }
    parts.join(" ")
}

pub fn format_location_name(raw_loc: &str) -> String {
    let key = raw_loc.trim().to_lowercase();
    if let Some(known) = KNOWN_LOCATIONS.get(key.as_str()) {
        return (*known).to_string();
    }
    let cleaned = RE_LOC_PREFIX.replace(raw_loc.trim(), "");
    let cleaned = RE_LOC_SUFFIX.replace(&cleaned, "");
    let replaced = cleaned.replace(['_', '-'], " ");
    replaced
        .split_whitespace()
        .map(|w| {
            if w.chars().all(|c| c.is_lowercase() || !c.is_alphabetic()) {
                let mut ch = w.chars();
                match ch.next() {
                    Some(first) => format!("{}{}", first.to_uppercase(), ch.as_str()),
                    None => String::new(),
                }
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_local_time(line: &str, fallback: Option<&str>) -> String {
    if let Some(caps) = RE_TS.captures(line)
        && let Ok(dt) = DateTime::parse_from_rfc3339(&caps[1])
    {
        return dt.with_timezone(&Local).format("%H:%M:%S").to_string();
    }
    fallback
        .map(str::to_string)
        .unwrap_or_else(|| Local::now().format("%H:%M:%S").to_string())
}


pub(super) fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let low = text.to_lowercase();
    if low.starts_with(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}
