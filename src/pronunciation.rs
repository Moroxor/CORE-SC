//! Regex pronunciation dictionary applied strictly before Pocket TTS synthesis.
//! Keeps Cockpit HUD text untouched while turning Star Citizen acronyms, English terms,
//! ships, locations and version numbers into crisp German phonetics.

use anyhow::{Context, Result};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PronRule {
    pub pattern: String,
    pub replacement: String,
    #[serde(default)]
    pub is_regex: bool,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub category: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct UserPronFile {
    #[serde(default)]
    rules: Vec<PronRule>,
}

struct CompiledRule {
    regex: Regex,
    replacement: String,
}

pub struct PronunciationDict {
    store_path: PathBuf,
    pub user_rules: Vec<PronRule>,
    pub builtin_rules: Vec<PronRule>,
    compiled: Vec<CompiledRule>,
}

fn build_builtin_rules() -> Vec<PronRule> {
    let mut out = Vec::new();
    let rx = |out: &mut Vec<PronRule>, pat: &str, rep: &str, cat: &str| {
        out.push(PronRule {
            pattern: pat.to_string(),
            replacement: rep.to_string(),
            is_regex: true,
            case_sensitive: false,
            category: cat.to_string(),
        });
    };
    let cs_word = |out: &mut Vec<PronRule>, word: &str, rep: &str, cat: &str| {
        out.push(PronRule {
            pattern: format!(r"\b{}\b", regex::escape(word)),
            replacement: rep.to_string(),
            is_regex: true,
            case_sensitive: true,
            category: cat.to_string(),
        });
    };
    let ci_word = |out: &mut Vec<PronRule>, word: &str, rep: &str, cat: &str| {
        out.push(PronRule {
            pattern: format!(r"(?i)\b{}\b", regex::escape(word)),
            replacement: rep.to_string(),
            is_regex: true,
            case_sensitive: false,
            category: cat.to_string(),
        });
    };

    // 1. Structural patterns: Lagrange points, Orbital Markers, CrimeStats, version numbers, units
    rx(&mut out, r"(?i)\bHUR-L(\d+)\b", "Hörsten L $1", "Orte");
    rx(&mut out, r"(?i)\bCRU-L(\d+)\b", "Krusähder L $1", "Orte");
    rx(&mut out, r"(?i)\bARC-L(\d+)\b", "Ark-Korp L $1", "Orte");
    rx(&mut out, r"(?i)\bMIC-L(\d+)\b", "Meikroteck L $1", "Orte");
    rx(&mut out, r"(?i)\bOM-?(\d)\b", "Oh-Em $1", "Orte");
    rx(&mut out, r"(?i)\bCS\s?([1-5])\b", "Kreimstätt $1", "Abkürzungen");
    rx(&mut out, r"\b(\d+)\.(\d+)\.(\d+)\b", "$1 Punkt $2 Punkt $3", "Zahlen");
    rx(&mut out, r"(?i)\b(\d+)\s*k\s*aUEC\b", "$1 Tausend A-Uh-Eh-Zeh", "Einheiten");
    rx(&mut out, r"(?i)\b(\d+)\s*M\s*aUEC\b", "$1 Millionen A-Uh-Eh-Zeh", "Einheiten");
    rx(&mut out, r"(?i)\b(\d+)\s*ms\b", "$1 Millisekunden", "Einheiten");
    rx(&mut out, r"(?i)\b(\d+)\s*m/s\b", "$1 Meter pro Sekunde", "Einheiten");
    rx(&mut out, r"(?i)\b(\d+)\s*km/s\b", "$1 Kilometer pro Sekunde", "Einheiten");

    // 2. Multi-word Star Citizen phrases (must run before single words!)
    ci_word(&mut out, "Quantum Drive", "Kwantum Dreiw", "Gameplay");
    ci_word(&mut out, "Quantum Travel", "Kwantum Träwel", "Gameplay");
    ci_word(&mut out, "Jump Point", "Dschamp Peunt", "Gameplay");
    ci_word(&mut out, "Tractor Beam", "Träktor Biem", "Gameplay");
    ci_word(&mut out, "Armistice Zone", "Armistis Sohn", "Gameplay");
    ci_word(&mut out, "Unmonitored Space", "unüberwachter Raum", "Gameplay");
    ci_word(&mut out, "Monitored Space", "überwachter Raum", "Gameplay");
    ci_word(&mut out, "Crash Handler", "Kräsch-Händler", "Gameplay");
    ci_word(&mut out, "Bounty Hunting", "Baunti Hanting", "Gameplay");
    ci_word(&mut out, "Emergency Services", "Notfall-Rettungsdienst", "Gameplay");
    ci_word(&mut out, "Consolidated Outland", "Konsolideited Autländ", "Hersteller");
    ci_word(&mut out, "Roberts Space Industries", "Roberts Speis Industries", "Hersteller");
    ci_word(&mut out, "Mercury Star Runner", "Mörkjuri Star Ranner", "Schiffe");
    ci_word(&mut out, "Star Runner", "Star Ranner", "Schiffe");
    ci_word(&mut out, "New Babbage", "Nju Bäbbidsch", "Orte");
    ci_word(&mut out, "Grim HEX", "Grim Hex", "Orte");
    ci_word(&mut out, "Baijini Point", "Beidschini Peunt", "Orte");
    ci_word(&mut out, "Everus Harbor", "Ewerus Harbor", "Orte");
    ci_word(&mut out, "Ruin Station", "Ruin Stähschen", "Orte");
    ci_word(&mut out, "Security Post Kareah", "Sekjuriti Post Karia", "Orte");
    ci_word(&mut out, "Shallow Fields", "Schällou Fiehlds", "Orte");
    ci_word(&mut out, "Quantanium", "Kwantanium", "Handel");
    ci_word(&mut out, "Laranite", "Laranait", "Handel");
    ci_word(&mut out, "Bexalite", "Bexalait", "Handel");
    ci_word(&mut out, "Taranite", "Taranait", "Handel");
    ci_word(&mut out, "Agricium", "Agrizium", "Handel");
    ci_word(&mut out, "WiDoW", "Widdoh", "Handel");
    ci_word(&mut out, "Altruciatoxin", "Altruziatoxin", "Handel");
    ci_word(&mut out, "890 Jump", "Achthundertneunzig Dschamp", "Schiffe");

    // 3. Acronyms (case-sensitive where short acronyms could collide with German words!)
    cs_word(&mut out, "SCU", "Es-Zeh-Uh", "Abkürzungen");
    cs_word(&mut out, "aUEC", "A-Uh-Eh-Zeh", "Abkürzungen");
    cs_word(&mut out, "UEC", "Uh-Eh-Zeh", "Abkürzungen");
    cs_word(&mut out, "RMC", "Er-Em-Zeh", "Abkürzungen");
    cs_word(&mut out, "CMAT", "Zeh-Matt", "Abkürzungen");
    cs_word(&mut out, "UEX", "Uh-Eh-Iks", "Abkürzungen");
    cs_word(&mut out, "TDD", "Teh-Deh-Deh", "Abkürzungen");
    cs_word(&mut out, "CBD", "Zeh-Beh-Deh", "Abkürzungen");
    cs_word(&mut out, "NQA", "En-Kuh-Ah", "Abkürzungen");
    cs_word(&mut out, "ROI", "Är-Oh-Ih", "Abkürzungen");
    cs_word(&mut out, "HDMS", "Ha-Deh-Em-Es", "Orte");
    cs_word(&mut out, "ASOP", "A-Sop", "Abkürzungen");
    cs_word(&mut out, "CIG", "Zeh-Ih-Geh", "Abkürzungen");
    cs_word(&mut out, "CTD", "Zeh-Teh-Deh", "Abkürzungen");
    cs_word(&mut out, "HUD", "Hadd", "Abkürzungen");
    cs_word(&mut out, "QT", "Quantum", "Abkürzungen");
    cs_word(&mut out, "QD", "Quantum-Antrieb", "Abkürzungen");
    cs_word(&mut out, "NPC", "En-Peh-Zeh", "Abkürzungen");
    cs_word(&mut out, "NPCs", "En-Peh-Zehs", "Abkürzungen");
    cs_word(&mut out, "PvP", "Peh-Vau-Peh", "Abkürzungen");
    cs_word(&mut out, "PVP", "Peh-Vau-Peh", "Abkürzungen");
    cs_word(&mut out, "PvE", "Peh-Vau-Eh", "Abkürzungen");
    cs_word(&mut out, "PVE", "Peh-Vau-Eh", "Abkürzungen");
    cs_word(&mut out, "FPS", "Ef-Peh-Es", "Abkürzungen");
    cs_word(&mut out, "VRAM", "Vau-Ram", "Abkürzungen");
    cs_word(&mut out, "CPU", "Zeh-Peh-Uh", "Abkürzungen");
    cs_word(&mut out, "GPU", "Geh-Peh-Uh", "Abkürzungen");
    cs_word(&mut out, "EMP", "Eh-Em-Peh", "Abkürzungen");
    cs_word(&mut out, "QED", "Kju-Ih-Die", "Abkürzungen");
    cs_word(&mut out, "ECM", "Ih-Zeh-Em", "Abkürzungen");
    cs_word(&mut out, "EVA", "Eh-Vau-Ah", "Abkürzungen");
    cs_word(&mut out, "VTOL", "Vau-Tol", "Abkürzungen");
    cs_word(&mut out, "MFD", "Em-Ef-Deh", "Abkürzungen");
    cs_word(&mut out, "ATC", "Ah-Teh-Zeh", "Abkürzungen");
    cs_word(&mut out, "POI", "Peh-Oh-Ih", "Abkürzungen");
    cs_word(&mut out, "EAC", "Eh-Ah-Zeh", "Abkürzungen");
    cs_word(&mut out, "PTU", "Peh-Teh-Uh", "Abkürzungen");
    cs_word(&mut out, "PU", "Peh-Uh", "Abkürzungen");
    cs_word(&mut out, "SC", "Star Sitizen", "Abkürzungen");
    cs_word(&mut out, "UEE", "Uh-Eh-Eh", "Abkürzungen");
    cs_word(&mut out, "LTI", "El-Teh-Ih", "Abkürzungen");
    cs_word(&mut out, "CCU", "Zeh-Zeh-Uh", "Abkürzungen");
    cs_word(&mut out, "DPS", "Deh-Peh-Es", "Abkürzungen");
    cs_word(&mut out, "TTK", "Teh-Teh-Kah", "Abkürzungen");
    cs_word(&mut out, "KIA", "Kah-Ih-Ah", "Abkürzungen");
    cs_word(&mut out, "SPK", "Es-Peh-Kah", "Abkürzungen");
    cs_word(&mut out, "HOTAS", "Hotas", "Abkürzungen");
    cs_word(&mut out, "HOSAS", "Hosas", "Abkürzungen");
    cs_word(&mut out, "PTT", "Pusch-tu-Tohk", "Abkürzungen");
    cs_word(&mut out, "TTS", "Teh-Teh-Es", "Abkürzungen");
    cs_word(&mut out, "MSR", "Mörkjuri Star Ranner", "Abkürzungen");
    cs_word(&mut out, "BMM", "Banu Mörtschäntmän", "Abkürzungen");
    cs_word(&mut out, "A18", "Äria Achtzehn", "Orte");
    cs_word(&mut out, "NB", "Nju Bäbbidsch", "Orte");

    // 4. English gameplay terms (including German hyphenated compounds via (?i) word boundaries!)
    rx(&mut out, r"(?i)\bSalvaging\b", "Sälwetsching", "Gameplay");
    rx(&mut out, r"(?i)\bSalvagen\b", "sälwetschen", "Gameplay");
    rx(&mut out, r"(?i)\bSalvage\b", "Sälwetsch", "Gameplay");
    rx(&mut out, r"(?i)\bQuantum\b", "Kwantum", "Gameplay");
    rx(&mut out, r"(?i)\bCrimeStat\b", "Kreimstätt", "Gameplay");
    rx(&mut out, r"(?i)\bJurisdiction\b", "Dschurisdikschen", "Gameplay");
    rx(&mut out, r"(?i)\bDesyncs?\b", "Disink", "Gameplay");
    rx(&mut out, r"(?i)\bgecrasht\b", "gekräscht", "Gameplay");
    rx(&mut out, r"(?i)\bCrashes\b", "Kräsches", "Gameplay");
    rx(&mut out, r"(?i)\bCrash\b", "Kräsch", "Gameplay");
    rx(&mut out, r"(?i)\brespawnt\b", "rispohnt", "Gameplay");
    rx(&mut out, r"(?i)\brespawnen\b", "rispohnen", "Gameplay");
    rx(&mut out, r"(?i)\bRespawn\b", "Rispohn", "Gameplay");
    rx(&mut out, r"(?i)\bBackspace\b", "Bäckspeis", "Gameplay");
    rx(&mut out, r"(?i)\bBounties\b", "Bauntis", "Gameplay");
    rx(&mut out, r"(?i)\bBounty\b", "Baunti", "Gameplay");
    rx(&mut out, r"(?i)\bHauling\b", "Hohling", "Gameplay");
    rx(&mut out, r"(?i)\bMining\b", "Meining", "Gameplay");
    rx(&mut out, r"(?i)\bLooting\b", "Luhting", "Gameplay");
    rx(&mut out, r"(?i)\bLoot\b", "Luht", "Gameplay");
    rx(&mut out, r"(?i)\bThrusters?\b", "Thraster", "Gameplay");
    rx(&mut out, r"(?i)\bCooldown\b", "Kuhldaun", "Gameplay");
    rx(&mut out, r"(?i)\bTimeout\b", "Teimaut", "Gameplay");
    rx(&mut out, r"(?i)\bPatches\b", "Pätsches", "Gameplay");
    rx(&mut out, r"(?i)\bPatch\b", "Pätsch", "Gameplay");
    rx(&mut out, r"(?i)\bGlitches\b", "Glitsches", "Gameplay");
    rx(&mut out, r"(?i)\bGlitch\b", "Glitsch", "Gameplay");
    rx(&mut out, r"(?i)\bBugs\b", "Bags", "Gameplay");
    rx(&mut out, r"(?i)\bBug\b", "Bag", "Gameplay");
    rx(&mut out, r"(?i)\bClaim\b", "Kleim", "Gameplay");
    rx(&mut out, r"(?i)\bHeadset\b", "Hedsett", "Gameplay");
    rx(&mut out, r"(?i)\bAnti-?Cheat\b", "Anti-Tschiet", "Gameplay");
    rx(&mut out, r"(?i)\bStar Citizen\b", "Star Sitizen", "Gameplay");

    // 5. Manufacturers, Ships & Locations
    ci_word(&mut out, "Aegis", "Idschis", "Hersteller");
    ci_word(&mut out, "Crusader", "Krusähder", "Hersteller");
    ci_word(&mut out, "Drake", "Dreik", "Hersteller");
    ci_word(&mut out, "Origin", "Oridschin", "Hersteller");
    ci_word(&mut out, "Greycat", "Greikät", "Hersteller");
    ci_word(&mut out, "Gatac", "Gätäk", "Hersteller");
    ci_word(&mut out, "Hyun", "Hjun", "Schiffe");

    // Alphanumeric ship model designations (resolved before generic number-to-word pass)
    rx(&mut out, r"(?i)\bMk\.?\s*II\b", "Mark Zwei", "Schiffe");
    rx(&mut out, r"(?i)\bMk\.?\s*V\b", "Mark Fünf", "Schiffe");
    rx(&mut out, r"(?i)\bMk(\d+)\b", "Mark $1", "Schiffe");
    cs_word(&mut out, "F7C", "Ef-Sieben-Zeh", "Schiffe");
    cs_word(&mut out, "F7A", "Ef-Sieben-Ah", "Schiffe");
    cs_word(&mut out, "F8C", "Ef-Acht-Zeh", "Schiffe");
    cs_word(&mut out, "C8R", "Zeh-Acht-Er", "Schiffe");
    cs_word(&mut out, "C8X", "Zeh-Acht-Iks", "Schiffe");
    cs_word(&mut out, "C1", "Zeh-Eins", "Schiffe");
    cs_word(&mut out, "C2", "Zeh-Zwei", "Schiffe");
    cs_word(&mut out, "M2", "Em-Zwei", "Schiffe");
    cs_word(&mut out, "A1", "Ah-Eins", "Schiffe");
    cs_word(&mut out, "A2", "Ah-Zwei", "Schiffe");
    rx(&mut out, r"(?i)\b100i\b", "Einhundert Ih", "Schiffe");
    rx(&mut out, r"(?i)\b300i\b", "Dreihundert Ih", "Schiffe");
    rx(&mut out, r"(?i)\b315p\b", "Dreihundertfünfzehn Peh", "Schiffe");
    rx(&mut out, r"(?i)\b325a\b", "Dreihundertfünfundzwanzig Ah", "Schiffe");
    rx(&mut out, r"(?i)\b350r\b", "Dreihundertfünfzig Er", "Schiffe");
    rx(&mut out, r"(?i)\b400i\b", "Vierhundert Ih", "Schiffe");
    rx(&mut out, r"(?i)\b600i\b", "Sechshundert Ih", "Schiffe");
    rx(&mut out, r"(?i)\b85X\b", "Fünfundachtzig Iks", "Schiffe");

    ci_word(&mut out, "Vulture", "Waltscher", "Schiffe");
    ci_word(&mut out, "Corsair", "Korsär", "Schiffe");
    ci_word(&mut out, "Reclaimer", "Rikleimer", "Schiffe");
    ci_word(&mut out, "Cutlass", "Katlass", "Schiffe");
    ci_word(&mut out, "Cutter", "Katter", "Schiffe");
    ci_word(&mut out, "Caterpillar", "Käterpiller", "Schiffe");
    ci_word(&mut out, "Avenger", "Äwendscher", "Schiffe");
    ci_word(&mut out, "Vanguard", "Wängard", "Schiffe");
    ci_word(&mut out, "Eclipse", "Iklips", "Schiffe");
    ci_word(&mut out, "Retaliator", "Ritäliäter", "Schiffe");
    ci_word(&mut out, "Hammerhead", "Hämmerhed", "Schiffe");
    ci_word(&mut out, "Hercules", "Herkules", "Schiffe");
    ci_word(&mut out, "Constellation", "Konstelleischen", "Schiffe");
    ci_word(&mut out, "Carrack", "Kärreck", "Schiffe");
    ci_word(&mut out, "Arrow", "Ärroh", "Schiffe");
    ci_word(&mut out, "Freelancer", "Frielänser", "Schiffe");
    ci_word(&mut out, "Starfarer", "Starfärer", "Schiffe");
    ci_word(&mut out, "Sabre", "Seiber", "Schiffe");
    ci_word(&mut out, "Fury", "Fjuri", "Schiffe");
    ci_word(&mut out, "Guardian", "Gardian", "Schiffe");
    ci_word(&mut out, "Ironclad", "Eirenkläd", "Schiffe");
    ci_word(&mut out, "Phoenix", "Fönix", "Schiffe");

    ci_word(&mut out, "Hurston", "Hörsten", "Orte");
    ci_word(&mut out, "Lorville", "Lorwill", "Orte");
    ci_word(&mut out, "Orison", "Orisen", "Orte");
    ci_word(&mut out, "ArcCorp", "Ark-Korp", "Orte");
    ci_word(&mut out, "Area18", "Äria Achtzehn", "Orte");
    ci_word(&mut out, "microTech", "Meikroteck", "Orte");
    ci_word(&mut out, "Pyro", "Peiro", "Orte");
    ci_word(&mut out, "Stanton", "Stänten", "Orte");
    ci_word(&mut out, "Nyx", "Niks", "Orte");
    ci_word(&mut out, "Levski", "Lewski", "Orte");
    ci_word(&mut out, "Seraphim", "Serafim", "Orte");
    ci_word(&mut out, "Checkmate", "Tscheckmeit", "Orte");
    ci_word(&mut out, "Jumptown", "Dschamptaun", "Orte");

    out
}

fn compile_rule(rule: &PronRule) -> Option<CompiledRule> {
    let pat = if rule.is_regex {
        if rule.case_sensitive || rule.pattern.starts_with("(?") {
            rule.pattern.clone()
        } else {
            format!("(?i){}", rule.pattern)
        }
    } else if rule.case_sensitive {
        format!(r"\b{}\b", regex::escape(&rule.pattern))
    } else {
        format!(r"(?i)\b{}\b", regex::escape(&rule.pattern))
    };
    Regex::new(&pat).ok().map(|regex| CompiledRule {
        regex,
        replacement: rule.replacement.clone(),
    })
}

impl PronunciationDict {
    pub fn new(store_path: PathBuf) -> Self {
        let builtin_rules = build_builtin_rules();
        let mut dict = Self {
            store_path,
            user_rules: Vec::new(),
            builtin_rules,
            compiled: Vec::new(),
        };
        dict.load_user_rules();
        dict.rebuild();
        dict
    }

    pub fn load_user_rules(&mut self) {
        if let Ok(text) = std::fs::read_to_string(&self.store_path)
            && let Ok(parsed) = toml::from_str::<UserPronFile>(&text)
        {
            self.user_rules = parsed.rules;
        }
    }

    pub fn save_user_rules(&self) -> Result<()> {
        let file = UserPronFile {
            rules: self.user_rules.clone(),
        };
        let text = toml::to_string_pretty(&file)?;
        std::fs::write(&self.store_path, text)
            .with_context(|| format!("cannot write {}", self.store_path.display()))?;
        Ok(())
    }

    fn rebuild(&mut self) {
        self.compiled.clear();
        // User rules take precedence over built-in rules
        for r in self.user_rules.iter().chain(self.builtin_rules.iter()) {
            if let Some(c) = compile_rule(r) {
                self.compiled.push(c);
            }
        }
    }

    pub fn add_user_rule(
        &mut self,
        pattern: String,
        replacement: String,
        is_regex: bool,
        case_sensitive: bool,
    ) -> Result<()> {
        let pat = pattern.trim().to_string();
        let rep = replacement.trim().to_string();
        if pat.is_empty() || rep.is_empty() {
            anyhow::bail!("Muster und Aussprache dürfen nicht leer sein.");
        }
        let rule = PronRule {
            pattern: pat.clone(),
            replacement: rep,
            is_regex,
            case_sensitive,
            category: "Benutzer".to_string(),
        };
        if compile_rule(&rule).is_none() {
            anyhow::bail!("Ungültiges Regex-Muster: {pat}");
        }
        self.user_rules.retain(|r| r.pattern != pat);
        self.user_rules.push(rule);
        self.rebuild();
        self.save_user_rules()?;
        Ok(())
    }

    pub fn delete_user_rule(&mut self, pattern: &str) -> Result<()> {
        self.user_rules.retain(|r| r.pattern != pattern);
        self.rebuild();
        self.save_user_rules()?;
        Ok(())
    }

    /// Transforms display text into clean TTS-ready phonetic text (including German number words).
    pub fn normalize_for_tts(&self, input: &str) -> String {
        // Strip markdown formatting characters first
        let mut out = input
            .replace(['`', '*', '_', '#', '>', '[', ']'], "")
            .trim()
            .to_string();
        for rule in &self.compiled {
            out = rule
                .regex
                .replace_all(&out, rule.replacement.as_str())
                .into_owned();
        }
        out = normalize_german_numbers(&out);
        // Collapse repeated spaces
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Light normalization for neural cloud TTS (e.g. Google Chirp 3: HD) which natively pronounces
    /// English Star Citizen terms & German numbers well: strips markdown and applies ONLY custom user rules.
    pub fn normalize_for_cloud_tts(&self, input: &str) -> String {
        let mut out = input
            .replace(['`', '*', '_', '#', '>', '[', ']'], "")
            .trim()
            .to_string();
        for rule in &self.user_rules {
            if let Some(c) = compile_rule(rule) {
                out = c
                    .regex
                    .replace_all(&out, c.replacement.as_str())
                    .into_owned();
            }
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[allow(dead_code)]
    pub fn store_path(&self) -> &Path {
        &self.store_path
    }
}

// ---------------------------------------------------------------------------
// Deterministic German Number-to-Word Normalizer (strictly before Pocket TTS)
// ---------------------------------------------------------------------------

static RE_TIME_HHMM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{1,2}):(\d{2})\b").unwrap());
static RE_PERCENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?P<sign>-?)\b(?P<int>\d+)(?:[.,](?P<frac>\d{1,4}))?\s*%").unwrap());
static RE_MULTIPLIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{1,4})\s*(?:[xX]\b|×)").unwrap());
static RE_THOUSANDS_INT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{1,3}(?:\.\d{3})+)\b").unwrap());
static RE_DECIMAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?P<sign>-?)\b(?P<int>\d+)[.,](?P<frac>\d{1,4})\b").unwrap());
static RE_NUM_RANGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{1,6})\s*[–-]\s*(\d{1,6})\b").unwrap());
static RE_SIGNED_INT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?P<pre>^|[\s(\[„“”\x22])(?P<minus>-)(?P<num>\d+)\b").unwrap());
static RE_BARE_INT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d+)\b").unwrap());

fn digit_word(ch: char) -> &'static str {
    match ch {
        '0' => "null",
        '1' => "eins",
        '2' => "zwei",
        '3' => "drei",
        '4' => "vier",
        '5' => "fünf",
        '6' => "sechs",
        '7' => "sieben",
        '8' => "acht",
        '9' => "neun",
        _ => "",
    }
}

fn digits_by_digit(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_digit())
        .map(digit_word)
        .collect::<Vec<_>>()
        .join(" ")
}

fn under_100(n: u64, standalone_one: bool) -> String {
    const ONES: [&str; 20] = [
        "null",
        "eins",
        "zwei",
        "drei",
        "vier",
        "fünf",
        "sechs",
        "sieben",
        "acht",
        "neun",
        "zehn",
        "elf",
        "zwölf",
        "dreizehn",
        "vierzehn",
        "fünfzehn",
        "sechzehn",
        "siebzehn",
        "achtzehn",
        "neunzehn",
    ];
    const TENS: [&str; 10] = [
        "",
        "zehn",
        "zwanzig",
        "dreißig",
        "vierzig",
        "fünfzig",
        "sechzig",
        "siebzig",
        "achtzig",
        "neunzig",
    ];
    if n == 1 && !standalone_one {
        return "ein".to_string();
    }
    if n < 20 {
        return ONES[n as usize].to_string();
    }
    let t = (n / 10) as usize;
    let o = n % 10;
    if o == 0 {
        TENS[t].to_string()
    } else if o == 1 {
        format!("einund{}", TENS[t])
    } else {
        format!("{}und{}", ONES[o as usize], TENS[t])
    }
}

fn under_1000(n: u64, standalone_one: bool) -> String {
    if n < 100 {
        return under_100(n, standalone_one);
    }
    let h = n / 100;
    let rem = n % 100;
    let head = if h == 1 {
        "einhundert".to_string()
    } else {
        format!("{}hundert", under_100(h, false))
    };
    if rem == 0 {
        head
    } else {
        format!("{head}{}", under_100(rem, standalone_one))
    }
}

pub fn number_to_german(n: u64) -> String {
    if n == 0 {
        return "null".to_string();
    }
    if n > 999_999_999 {
        return digits_by_digit(&n.to_string());
    }

    let mut parts: Vec<String> = Vec::new();
    let millions = n / 1_000_000;
    let rem_after_m = n % 1_000_000;
    if millions > 0 {
        if millions == 1 {
            parts.push("eine Million".to_string());
        } else {
            parts.push(format!("{} Millionen", under_1000(millions, false)));
        }
    }

    let thousands = rem_after_m / 1_000;
    let rem = rem_after_m % 1_000;
    let mut sub = String::new();
    if thousands > 0 {
        if thousands == 1 {
            sub.push_str("eintausend");
        } else {
            sub.push_str(&under_1000(thousands, false));
            sub.push_str("tausend");
        }
    }
    if rem > 0 {
        sub.push_str(&under_1000(rem, true));
    }
    if !sub.is_empty() {
        parts.push(sub);
    }

    parts.join(" ")
}

fn number_str_to_german(raw: &str) -> String {
    let trimmed = raw.trim_start_matches('0');
    if trimmed.is_empty() {
        return "null".to_string();
    }
    if trimmed.len() > 9 {
        return digits_by_digit(raw);
    }
    match trimmed.parse::<u64>() {
        Ok(n) => number_to_german(n),
        Err(_) => digits_by_digit(raw),
    }
}

fn decimal_to_german(sign: &str, int_raw: &str, frac_raw: &str) -> String {
    let prefix = if sign == "-" { "minus " } else { "" };
    let int_words = number_str_to_german(int_raw);
    let frac_words = if frac_raw.len() == 1 {
        digit_word(frac_raw.chars().next().unwrap_or('0')).to_string()
    } else {
        digits_by_digit(frac_raw)
    };
    format!("{prefix}{int_words} Komma {frac_words}")
}

pub fn normalize_german_numbers(input: &str) -> String {
    // 1. Time (HH:MM)
    let out = RE_TIME_HHMM.replace_all(input, |caps: &Captures| {
        let Ok(h) = caps[1].parse::<u64>() else {
            return caps[0].to_string();
        };
        let Ok(m) = caps[2].parse::<u64>() else {
            return caps[0].to_string();
        };
        if h > 24 || m > 59 {
            return caps[0].to_string();
        }
        let h_word = if h == 1 {
            "ein".to_string()
        } else {
            number_to_german(h)
        };
        if m == 0 {
            format!("{h_word} Uhr")
        } else {
            format!("{h_word} Uhr {}", number_to_german(m))
        }
    });

    // 2. Percent (e.g. 85%, 12,5%, -5%)
    let out = RE_PERCENT.replace_all(&out, |caps: &Captures| {
        let sign = caps.name("sign").map(|m| m.as_str()).unwrap_or("");
        let int_part = &caps["int"];
        if let Some(frac) = caps.name("frac") {
            format!("{} Prozent", decimal_to_german(sign, int_part, frac.as_str()))
        } else {
            let prefix = if sign == "-" { "minus " } else { "" };
            format!("{prefix}{} Prozent", number_str_to_german(int_part))
        }
    });

    // 3. Multipliers (e.g. 3x, 3× -> dreimal)
    let out = RE_MULTIPLIER.replace_all(&out, |caps: &Captures| {
        let Ok(n) = caps[1].parse::<u64>() else {
            return caps[0].to_string();
        };
        if n == 0 || n > 1000 {
            return caps[0].to_string();
        }
        if n == 1 {
            "einmal".to_string()
        } else {
            format!("{}mal", number_to_german(n))
        }
    });

    // 4. German thousands-grouped integers (e.g. 1.500, 42.500, 1.250.000)
    let out = RE_THOUSANDS_INT.replace_all(&out, |caps: &Captures| {
        let stripped = caps[1].replace('.', "");
        number_str_to_german(&stripped)
    });

    // 5. Decimals (e.g. 3,5 or 0.67)
    let out = RE_DECIMAL.replace_all(&out, |caps: &Captures| {
        let sign = caps.name("sign").map(|m| m.as_str()).unwrap_or("");
        decimal_to_german(sign, &caps["int"], &caps["frac"])
    });

    // 6. Number ranges (e.g. 1–3 or 10-20 -> eins bis drei)
    let out = RE_NUM_RANGE.replace_all(&out, |caps: &Captures| {
        format!(
            "{} bis {}",
            number_str_to_german(&caps[1]),
            number_str_to_german(&caps[2])
        )
    });

    // 7. Explicitly negative standalone integers (e.g. " -12 ")
    let out = RE_SIGNED_INT.replace_all(&out, |caps: &Captures| {
        format!(
            "{}minus {}",
            &caps["pre"],
            number_str_to_german(&caps["num"])
        )
    });

    // 8. Remaining standalone integers
    let out = RE_BARE_INT.replace_all(&out, |caps: &Captures| number_str_to_german(&caps[1]));

    out.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_acronyms_ships_locations_and_compounds() {
        let tmp = std::env::temp_dir().join("core_pron_test_nonexistent.toml");
        let dict = PronunciationDict::new(tmp);
        let src = "Deine Drake Vulture hat 14 SCU RMC bei CRU-L4 wegen Salvage-Desync verloren – 42k aUEC futsch, dann CTD in 4.10.0.";
        let got = dict.normalize_for_tts(src);
        assert!(got.contains("Dreik Waltscher"), "got: {got}");
        assert!(got.contains("vierzehn Es-Zeh-Uh Er-Em-Zeh"), "got: {got}");
        assert!(got.contains("Krusähder L vier"), "got: {got}");
        assert!(got.contains("Sälwetsch-Disink"), "got: {got}");
        assert!(got.contains("zweiundvierzig Tausend A-Uh-Eh-Zeh"), "got: {got}");
        assert!(got.contains("Zeh-Teh-Deh"), "got: {got}");
        assert!(got.contains("vier Punkt zehn Punkt null"), "got: {got}");
    }

    #[test]
    fn normalizes_german_numbers_times_percents_decimals_and_ship_codes() {
        let tmp = std::env::temp_dir().join("core_pron_nums_nonexistent.toml");
        let dict = PronunciationDict::new(tmp);

        assert_eq!(number_to_german(0), "null");
        assert_eq!(number_to_german(1), "eins");
        assert_eq!(number_to_german(16), "sechzehn");
        assert_eq!(number_to_german(17), "siebzehn");
        assert_eq!(number_to_german(21), "einundzwanzig");
        assert_eq!(number_to_german(42), "zweiundvierzig");
        assert_eq!(number_to_german(100), "einhundert");
        assert_eq!(number_to_german(1450), "eintausendvierhundertfünfzig");
        assert_eq!(number_to_german(42500), "zweiundvierzigtausendfünfhundert");
        assert_eq!(number_to_german(1_250_000), "eine Million zweihundertfünfzigtausend");

        let s = dict.normalize_for_tts(
            "Um 23:45 sind 85% Schilde auf der 400i und F7C aktiv: 42.500 aUEC, 3,5 SCU, 3× Boost, 1–3 Sätze, -12 Grad.",
        );
        assert!(s.contains("dreiundzwanzig Uhr fünfundvierzig"), "got: {s}");
        assert!(s.contains("fünfundachtzig Prozent"), "got: {s}");
        assert!(s.contains("Vierhundert Ih"), "got: {s}");
        assert!(s.contains("Ef-Sieben-Zeh"), "got: {s}");
        assert!(s.contains("zweiundvierzigtausendfünfhundert A-Uh-Eh-Zeh"), "got: {s}");
        assert!(s.contains("drei Komma fünf Es-Zeh-Uh"), "got: {s}");
        assert!(s.contains("dreimal"), "got: {s}");
        assert!(s.contains("eins bis drei"), "got: {s}");
        assert!(s.contains("minus zwölf"), "got: {s}");
    }

    #[test]
    fn preserves_clean_german_loanwords_and_supports_user_override() {
        let tmp = std::env::temp_dir().join(format!("core_pron_override_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut dict = PronunciationDict::new(tmp.clone());
        let plain = dict.normalize_for_tts("Pilot im Cockpit, Server im Hangar stabil.");
        assert_eq!(plain, "Pilot im Cockpit, Server im Hangar stabil.");

        dict.add_user_rule("BMM".into(), "Banu Handelsschiff".into(), false, true)
            .unwrap();
        let custom = dict.normalize_for_tts("Wann kommt endlich die BMM?");
        assert!(custom.contains("Banu Handelsschiff"), "got: {custom}");
        let _ = std::fs::remove_file(&tmp);
    }
}
