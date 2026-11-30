//! Dangerous-command guardrails, German/English phrase normalization, and offline fast-path fallback matcher.

use super::{ControlManager, FallbackMatch, ShipAction};

const DANGEROUS_ID_FRAGMENTS: &[(&str, &str)] = &[
    ("self_destruct", "Selbstzerstörung (Self-Destruct)"),
    ("selfdestruct", "Selbstzerstörung (Self-Destruct)"),
    ("selbstzerst", "Selbstzerstörung (Self-Destruct)"),
    ("eject", "Schleudersitz (Eject)"),
    ("schleudersitz", "Schleudersitz (Eject)"),
    ("exit_seat", "Pilotensitz verlassen (Exit Seat)"),
    ("exitseat", "Pilotensitz verlassen (Exit Seat)"),
    ("suicide", "Selbstzerstörung / Respawn"),
    ("backspace", "Backspace (Selbstzerstörung / Respawn)"),
];

const DANGEROUS_VOICE_PHRASES: &[(&str, &str)] = &[
    ("selbstzerstörung", "Selbstzerstörung (Self-Destruct)"),
    ("selbstzerstoerung", "Selbstzerstörung (Self-Destruct)"),
    ("self destruct", "Selbstzerstörung (Self-Destruct)"),
    ("self-destruct", "Selbstzerstörung (Self-Destruct)"),
    ("spreng das schiff", "Selbstzerstörung (Self-Destruct)"),
    ("schiff sprengen", "Selbstzerstörung (Self-Destruct)"),
    ("schleudersitz", "Schleudersitz (Eject)"),
    ("aussteigen schleudersitz", "Schleudersitz (Eject)"),
    ("eject", "Schleudersitz (Eject)"),
    ("pilotensitz verlassen", "Pilotensitz verlassen (Exit Seat)"),
    ("sitz verlassen", "Pilotensitz verlassen (Exit Seat)"),
    ("exit seat", "Pilotensitz verlassen (Exit Seat)"),
    ("backspace", "Backspace (Selbstzerstörung / Respawn)"),
];

pub fn check_dangerous_id(action_id: &str) -> Option<&'static str> {
    let low = action_id.trim().to_lowercase();
    for (frag, reason) in DANGEROUS_ID_FRAGMENTS {
        if low.contains(frag) {
            return Some(*reason);
        }
    }
    None
}

pub fn check_dangerous_text(text: &str) -> Option<&'static str> {
    let low = normalize_phrase(text);
    for (phrase, reason) in DANGEROUS_VOICE_PHRASES {
        if contains_phrase_boundary(&low, phrase) {
            return Some(*reason);
        }
    }
    None
}

pub(super) fn normalize_phrase(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        let low = ch.to_lowercase();
        for c in low {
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

fn contains_phrase_boundary(haystack_norm: &str, phrase_raw: &str) -> bool {
    let needle = normalize_phrase(phrase_raw);
    if needle.is_empty() || haystack_norm.is_empty() {
        return false;
    }
    let padded_hay = format!(" {haystack_norm} ");
    let padded_needle = format!(" {needle} ");
    padded_hay.contains(&padded_needle)
}

fn extract_repeat_hint(segment_norm: &str) -> Option<u32> {
    let words: Vec<&str> = segment_norm.split_whitespace().collect();
    for (idx, &w) in words.iter().enumerate() {
        match w {
            "zweimal" | "doppelt" => return Some(2),
            "dreimal" => return Some(3),
            "viermal" => return Some(4),
            "fünfmal" | "fuenfmal" => return Some(5),
            "mal" | "x" if idx > 0 => {
                if let Ok(n) = words[idx - 1].parse::<u32>() {
                    return Some(n.clamp(1, 10));
                }
                match words[idx - 1] {
                    "zwei" => return Some(2),
                    "drei" => return Some(3),
                    "vier" => return Some(4),
                    "fünf" | "fuenf" => return Some(5),
                    _ => {}
                }
            }
            _ => {
                if let Some(num_str) = w.strip_suffix("x").or_else(|| w.strip_suffix("mal"))
                    && let Ok(n) = num_str.parse::<u32>()
                    && n >= 1
                {
                    return Some(n.clamp(1, 10));
                }
            }
        }
    }
    None
}

impl ControlManager {
    /// Local offline Fast-Path fallback matcher: ONLY invoked when the LLM fails/is unreachable.
    /// Splits compound pilot commands and matches enabled action phrases with word-boundary safety.
    pub fn match_local_fallback(&self, text: &str, block_dangerous: bool) -> FallbackMatch {
        if block_dangerous
            && let Some(reason) = check_dangerous_text(text)
        {
            return FallbackMatch::DangerousBlocked {
                requested: text.trim().to_string(),
                reason: reason.to_string(),
            };
        }

        let normalized_full = normalize_phrase(text);
        if normalized_full.is_empty() {
            return FallbackMatch::None;
        }

        // Split compound requests on German/English conjunctions and punctuation
        let mut segments: Vec<String> = Vec::new();
        for chunk in text.split([',', ';', '.', '!', '?']) {
            for sub in split_conjunctions(chunk) {
                let norm = normalize_phrase(&sub);
                if !norm.is_empty() {
                    segments.push(norm);
                }
            }
        }
        if segments.is_empty() {
            segments.push(normalized_full);
        }

        let mut matched: Vec<(String, Option<u32>)> = Vec::new();
        for seg in segments {
            let mut best: Option<(&ShipAction, usize)> = None;
            for action in &self.effective {
                if !action.enabled {
                    continue;
                }
                if block_dangerous && action.dangerous {
                    continue;
                }
                // Check explicit phrases + action name
                let mut best_len = 0usize;
                for phrase in &action.phrases {
                    let norm_p = normalize_phrase(phrase);
                    if norm_p.len() >= 3 && contains_phrase_boundary(&seg, &norm_p) {
                        best_len = best_len.max(norm_p.len());
                    }
                }
                let norm_name = normalize_phrase(&action.name);
                if norm_name.len() >= 4 && contains_phrase_boundary(&seg, &norm_name) {
                    best_len = best_len.max(norm_name.len());
                }
                if best_len > 0 && best.is_none_or(|(_, prev_len)| best_len > prev_len) {
                    best = Some((action, best_len));
                }
            }

            if let Some((action, _)) = best {
                let rep = extract_repeat_hint(&seg);
                if !matched.iter().any(|(id, _)| id == &action.id) {
                    matched.push((action.id.clone(), rep));
                }
            }
        }

        if matched.is_empty() {
            FallbackMatch::None
        } else {
            FallbackMatch::Matched(matched)
        }
    }
}

fn split_conjunctions(chunk: &str) -> Vec<String> {
    let mut parts = vec![normalize_phrase(chunk)];
    for sep in [" und dann ", " und ", " sowie ", " danach ", " then ", " and "] {
        let mut next = Vec::new();
        for p in parts {
            for piece in p.split(sep) {
                let trimmed = piece.trim();
                if !trimmed.is_empty() {
                    next.push(trimmed.to_string());
                }
            }
        }
        parts = next;
    }
    parts
}
