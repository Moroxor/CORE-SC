//! Built-in Star Citizen 4.x ship actions and multi-step macros.

use super::ShipAction;

pub(super) fn build_builtin_actions() -> Vec<ShipAction> {
    let mut out = Vec::new();
    let mut add = |id: &str,
                   name: &str,
                   cat: &str,
                   desc: &str,
                   keys: &str,
                   phrases: &[&str]| {
        out.push(ShipAction {
            id: id.to_string(),
            name: name.to_string(),
            category: cat.to_string(),
            description: desc.to_string(),
            keys: keys.to_string(),
            phrases: phrases.iter().map(|s| (*s).to_string()).collect(),
            enabled: true,
            dangerous: false,
            builtin: true,
            overridden: false,
        });
    };

    // --- Flug & Landung ---
    add(
        "landing_gear",
        "Fahrwerk umschalten",
        "Flug & Landung",
        "Fährt das Fahrwerk aus oder ein (Standard: N).",
        "N",
        &[
            "fahrwerk",
            "fahrwerk raus",
            "fahrwerk rein",
            "fahrwerk ausfahren",
            "fahrwerk einfahren",
            "landegestell",
            "landing gear",
        ],
    );
    add(
        "atc_landing",
        "Landeerlaubnis / Hangar (ATC)",
        "Flug & Landung",
        "Funkt den Landing Service an, um Hangartore zu öffnen oder eine Landeerlaubnis anzufordern (Standard: LAlt+N).",
        "LAlt+N",
        &[
            "landeerlaubnis",
            "landeanfrage",
            "hangar öffnen",
            "hangar anfordern",
            "hangartor öffnen",
            "atc",
            "landing request",
            "starterlaubnis",
        ],
    );
    add(
        "autoland",
        "Autoland",
        "Flug & Landung",
        "Aktiviert die automatische Landung über einem Landepad (Standard: Hold N).",
        "Hold:N:1200",
        &["autoland", "auto land", "automatisch landen"],
    );
    add(
        "vtol",
        "VTOL / Konfiguration",
        "Flug & Landung",
        "Schaltet VTOL-Triebwerke oder Schiffskonfiguration/Flügel um (Standard: K).",
        "K",
        &[
            "vtol",
            "schubdüsen",
            "flügel einklappen",
            "flügel ausklappen",
            "konfiguration umschalten",
        ],
    );
    add(
        "cruise_control",
        "Tempomat (Cruise Control)",
        "Flug & Landung",
        "Schaltet Cruise Control ein oder aus (Standard: C).",
        "C",
        &["tempomat", "cruise control", "reisegeschwindigkeit"],
    );
    add(
        "coupled_mode",
        "Coupled / Decoupled",
        "Flug & Landung",
        "Wechselt zwischen gekoppeltem und entkoppeltem Flugmodus (Standard: LAlt+C).",
        "LAlt+C",
        &["coupled", "decoupled", "entkoppeln", "koppeln", "flugmodus koppeln"],
    );
    add(
        "headlights",
        "Scheinwerfer",
        "Flug & Landung",
        "Schaltet die Schiffsscheinwerfer ein oder aus (Standard: L).",
        "L",
        &[
            "scheinwerfer",
            "licht an",
            "licht aus",
            "schiffslicht",
            "flutlicht",
            "headlights",
        ],
    );

    // --- Antrieb & Quantum ---
    add(
        "master_mode",
        "Master Mode (SCM ↔ NAV)",
        "Antrieb & Quantum",
        "Wechselt zwischen Kampfmodus (SCM) und Navigations-/Quantum-Modus (NAV) (Standard: Hold B).",
        "Hold:B:500",
        &[
            "master mode",
            "quantum modus",
            "nav modus",
            "scm modus",
            "quantum antrieb",
            "quantum bereit",
            "quantum",
        ],
    );
    add(
        "quantum_spool",
        "Quantum-Spool / Mode-Tap",
        "Antrieb & Quantum",
        "Kurzer Druck auf B für Quantum-Submodus oder Spool-Toggle (Standard: B).",
        "B",
        &["quantum spool", "quantum hochfahren", "spoolen"],
    );

    // --- Systeme & Start ---
    add(
        "flight_ready",
        "Flight Ready (Startklar)",
        "Systeme & Start",
        "Fährt alle Schiffssysteme und Triebwerke hoch (Standard: R).",
        "R",
        &[
            "flight ready",
            "startklar",
            "schiff starten",
            "schiff hochfahren",
            "systeme hochfahren",
            "alles hochfahren",
        ],
    );
    add(
        "power_toggle",
        "Hauptstrom umschalten",
        "Systeme & Start",
        "Schaltet die gesamte Stromversorgung des Schiffs ein oder aus (Standard: U).",
        "U",
        &[
            "strom an",
            "strom aus",
            "hauptstrom",
            "stromversorgung",
            "power toggle",
            "reaktor",
        ],
    );
    add(
        "engines_toggle",
        "Triebwerke umschalten",
        "Systeme & Start",
        "Schaltet die Triebwerke ein oder aus (Standard: I).",
        "I",
        &[
            "triebwerke an",
            "triebwerke aus",
            "triebwerke umschalten",
            "antrieb an",
            "antrieb aus",
            "engines toggle",
        ],
    );
    add(
        "shields_toggle",
        "Schilde umschalten",
        "Systeme & Start",
        "Schaltet die Schildgeneratoren ein oder aus (Standard: O).",
        "O",
        &["schilde an", "schilde aus", "schilde umschalten", "shields toggle"],
    );
    add(
        "weapons_toggle",
        "Waffen umschalten",
        "Systeme & Start",
        "Schaltet die Schiffswaffen ein oder aus (Standard: P).",
        "P",
        &[
            "waffen an",
            "waffen aus",
            "waffen scharf",
            "waffen abschalten",
            "weapons toggle",
        ],
    );

    // --- Energieverteilung ---
    add(
        "power_weapons",
        "Energie auf Waffen",
        "Energieverteilung",
        "Erhöht die Energieverteilung zugunsten der Waffen (Standard: F5 ×3).",
        "F5*3",
        &[
            "energie auf waffen",
            "energie waffen",
            "mehr energie waffen",
            "volle waffenenergie",
            "power waffen",
            "power weapons",
        ],
    );
    add(
        "power_engines",
        "Energie auf Antrieb",
        "Energieverteilung",
        "Erhöht die Energieverteilung zugunsten von Triebwerken/Boost (Standard: F6 ×3).",
        "F6*3",
        &[
            "energie auf antrieb",
            "energie antrieb",
            "energie auf triebwerke",
            "energie triebwerke",
            "volle antriebsenergie",
            "power engines",
        ],
    );
    add(
        "power_shields",
        "Energie auf Schilde",
        "Energieverteilung",
        "Erhöht die Energieverteilung zugunsten der Schilde (Standard: F7 ×3).",
        "F7*3",
        &[
            "energie auf schilde",
            "energie schilde",
            "mehr energie schilde",
            "volle schildenergie",
            "power schilde",
            "power shields",
        ],
    );
    add(
        "power_reset",
        "Energie ausgleichen",
        "Energieverteilung",
        "Setzt die Energieverteilung auf ausgeglichenen Standard zurück (Standard: F8).",
        "F8",
        &[
            "energie ausgleichen",
            "energie reset",
            "energie standard",
            "energie balancieren",
            "power reset",
        ],
    );

    // --- Schilde (Ausrichtung) ---
    add(
        "shields_front",
        "Schilde nach vorne",
        "Schilde",
        "Verstärkt die Frontschilde (Standard: KP8 ×2).",
        "KP8*2",
        &["schilde nach vorne", "schilde vorne", "frontschilde", "shields front"],
    );
    add(
        "shields_back",
        "Schilde nach hinten",
        "Schilde",
        "Verstärkt die Heckschilde (Standard: KP2 ×2).",
        "KP2*2",
        &[
            "schilde nach hinten",
            "schilde hinten",
            "heckschilde",
            "shields back",
            "shields rear",
        ],
    );
    add(
        "shields_left",
        "Schilde nach links",
        "Schilde",
        "Verstärkt die Backbord-Schilde (Standard: KP4 ×2).",
        "KP4*2",
        &["schilde nach links", "schilde links", "backbordschilde", "shields left"],
    );
    add(
        "shields_right",
        "Schilde nach rechts",
        "Schilde",
        "Verstärkt die Steuerbord-Schilde (Standard: KP6 ×2).",
        "KP6*2",
        &[
            "schilde nach rechts",
            "schilde rechts",
            "steuerbordschilde",
            "shields right",
        ],
    );
    add(
        "shields_top",
        "Schilde nach oben",
        "Schilde",
        "Verstärkt die oberen Schilde (Standard: KP7 ×2).",
        "KP7*2",
        &["schilde nach oben", "schilde oben", "shields top"],
    );
    add(
        "shields_bottom",
        "Schilde nach unten",
        "Schilde",
        "Verstärkt die unteren Schilde (Standard: KP9 ×2).",
        "KP9*2",
        &["schilde nach unten", "schilde unten", "shields bottom"],
    );
    add(
        "shields_reset",
        "Schilde ausgleichen",
        "Schilde",
        "Verteilt die Schildleistung wieder gleichmäßig auf alle Seiten (Standard: KP5).",
        "KP5",
        &[
            "schilde ausgleichen",
            "schilde reset",
            "schilde standard",
            "schilde balancieren",
            "shields reset",
        ],
    );

    // --- Sensoren, Industrie & Gegenmaßnahmen ---
    add(
        "radar_ping",
        "Radar-Ping",
        "Sensoren & Kampf",
        "Sendet einen aktiven Radar-Scan-Ping aus (Standard: Hold Tab).",
        "Hold:Tab:350",
        &["radar ping", "ping", "pingen", "umgebung scannen", "scan ping"],
    );
    add(
        "scan_mode",
        "Scan-Modus",
        "Sensoren & Kampf",
        "Schaltet den detaillierten Scanner-Modus um (Standard: V).",
        "V",
        &["scan modus", "scanner modus", "scanner an", "scanning mode"],
    );
    add(
        "mining_salvage_mode",
        "Mining- / Salvage-Modus",
        "Sensoren & Kampf",
        "Schaltet Mining- oder Salvage-Operator-Modus um (Standard: M).",
        "M",
        &[
            "mining modus",
            "salvage modus",
            "bergbau modus",
            "abbau modus",
            "salvage mode",
            "mining mode",
        ],
    );
    add(
        "target_ahead",
        "Ziel voraus aufschalten",
        "Sensoren & Kampf",
        "Schaltet das nächste Ziel direkt vor dem Schiff auf (Standard: T).",
        "T",
        &["ziel aufschalten", "ziel anvisieren", "feind aufschalten", "target ahead"],
    );
    add(
        "countermeasure_decoy",
        "Täuschkörper (Decoy)",
        "Sensoren & Kampf",
        "Wirft einen Raketen-Täuschkörper ab (Standard: H).",
        "H:80",
        &["täuschkörper", "decoy", "flares", "raketenabwehr"],
    );
    add(
        "countermeasure_noise",
        "Störfeld (Noise)",
        "Sensoren & Kampf",
        "Zündet ein Störfeld zur Radarunterbrechung (Standard: J).",
        "J:80",
        &["störfeld", "störkörper", "noise", "chaff"],
    );

    // --- Makros ---
    add(
        "macro_landing_prep",
        "Makro: Landeanflug",
        "Makros",
        "Funkt ATC an (LAlt+N), fährt das Fahrwerk aus (N) und schaltet die Scheinwerfer ein (L).",
        "LAlt+N; wait:250; N; wait:150; L",
        &["landeanflug", "landung vorbereiten", "landing prep"],
    );
    add(
        "macro_combat_ready",
        "Makro: Gefechtsbereitschaft",
        "Makros",
        "Gleicht Energie aus (F8), legt volle Energie auf Waffen (F5 ×3) und gleicht Schilde aus (KP5).",
        "F8; wait:120; F5*3; wait:120; KP5",
        &[
            "gefechtsbereitschaft",
            "kampfmodus",
            "alarmstufe rot",
            "combat ready",
        ],
    );
    add(
        "macro_evasive",
        "Makro: Fluchtmodus",
        "Makros",
        "Wirft Täuschkörper (H) und Störfeld (J) ab und verlagert Energie auf den Antrieb (F8 → F6 ×3).",
        "H:80; wait:100; J:80; wait:120; F8; wait:100; F6*3",
        &["fluchtmodus", "notfall flucht", "evasive", "ausweichmanöver"],
    );

    out
}
