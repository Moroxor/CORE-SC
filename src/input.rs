//! Virtual keyboard input abstraction for Star Citizen ship controls.
//!
//! Architecture:
//! - Clean `InputBackend` trait so Windows `SendInput` can drop in later without touching callers.
//! - On Linux Wayland/X11:
//!   1. Primary: Persistent native `/dev/uinput` virtual keyboard via Linux kernel ioctls
//!      (zero external daemons, <1 ms keystroke latency, exact hold timing for Star Citizen).
//!   2. Fallback: `ydotool` CLI when `/dev/uinput` is not directly writable but `ydotoold` is running.
//! - Cross-platform `DryRunBackend` for risk-free testing and unit tests.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Physical keyboard keys mapped to Linux evdev keycodes (`linux/input-event-codes.h`).
/// On Windows (future `SendInput`), this enum maps cleanly 1:1 to hardware scan codes.
#[repr(u16)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyCode {
    Esc = 1,
    Num1 = 2,
    Num2 = 3,
    Num3 = 4,
    Num4 = 5,
    Num5 = 6,
    Num6 = 7,
    Num7 = 8,
    Num8 = 9,
    Num9 = 10,
    Num0 = 11,
    Minus = 12,
    Equal = 13,
    Backspace = 14,
    Tab = 15,
    Q = 16,
    W = 17,
    E = 18,
    R = 19,
    T = 20,
    Y = 21,
    U = 22,
    I = 23,
    O = 24,
    P = 25,
    LeftBrace = 26,
    RightBrace = 27,
    Enter = 28,
    LeftCtrl = 29,
    A = 30,
    S = 31,
    D = 32,
    F = 33,
    G = 34,
    H = 35,
    J = 36,
    K = 37,
    L = 38,
    Semicolon = 39,
    Apostrophe = 40,
    Grave = 41,
    LeftShift = 42,
    Backslash = 43,
    Z = 44,
    X = 45,
    C = 46,
    V = 47,
    B = 48,
    N = 49,
    M = 50,
    Comma = 51,
    Dot = 52,
    Slash = 53,
    RightShift = 54,
    KpAsterisk = 55,
    LeftAlt = 56,
    Space = 57,
    CapsLock = 58,
    F1 = 59,
    F2 = 60,
    F3 = 61,
    F4 = 62,
    F5 = 63,
    F6 = 64,
    F7 = 65,
    F8 = 66,
    F9 = 67,
    F10 = 68,
    Kp7 = 71,
    Kp8 = 72,
    Kp9 = 73,
    KpMinus = 74,
    Kp4 = 75,
    Kp5 = 76,
    Kp6 = 77,
    KpPlus = 78,
    Kp1 = 79,
    Kp2 = 80,
    Kp3 = 81,
    Kp0 = 82,
    KpDot = 83,
    F11 = 87,
    F12 = 88,
    KpEnter = 96,
    RightCtrl = 97,
    KpSlash = 98,
    SysRq = 99,
    RightAlt = 100,
    Home = 102,
    Up = 103,
    PageUp = 104,
    Left = 105,
    Right = 106,
    End = 107,
    Down = 108,
    PageDown = 109,
    Insert = 110,
    Delete = 111,
    Pause = 119,
    LeftMeta = 125,
    RightMeta = 126,
    F13 = 183,
    F14 = 184,
    F15 = 185,
    F16 = 186,
    F17 = 187,
    F18 = 188,
    F19 = 189,
    F20 = 190,
    F21 = 191,
    F22 = 192,
    F23 = 193,
    F24 = 194,
}

impl KeyCode {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub const ALL: &'static [KeyCode] = &[
        Self::Esc,
        Self::Num1,
        Self::Num2,
        Self::Num3,
        Self::Num4,
        Self::Num5,
        Self::Num6,
        Self::Num7,
        Self::Num8,
        Self::Num9,
        Self::Num0,
        Self::Minus,
        Self::Equal,
        Self::Backspace,
        Self::Tab,
        Self::Q,
        Self::W,
        Self::E,
        Self::R,
        Self::T,
        Self::Y,
        Self::U,
        Self::I,
        Self::O,
        Self::P,
        Self::LeftBrace,
        Self::RightBrace,
        Self::Enter,
        Self::LeftCtrl,
        Self::A,
        Self::S,
        Self::D,
        Self::F,
        Self::G,
        Self::H,
        Self::J,
        Self::K,
        Self::L,
        Self::Semicolon,
        Self::Apostrophe,
        Self::Grave,
        Self::LeftShift,
        Self::Backslash,
        Self::Z,
        Self::X,
        Self::C,
        Self::V,
        Self::B,
        Self::N,
        Self::M,
        Self::Comma,
        Self::Dot,
        Self::Slash,
        Self::RightShift,
        Self::KpAsterisk,
        Self::LeftAlt,
        Self::Space,
        Self::CapsLock,
        Self::F1,
        Self::F2,
        Self::F3,
        Self::F4,
        Self::F5,
        Self::F6,
        Self::F7,
        Self::F8,
        Self::F9,
        Self::F10,
        Self::Kp7,
        Self::Kp8,
        Self::Kp9,
        Self::KpMinus,
        Self::Kp4,
        Self::Kp5,
        Self::Kp6,
        Self::KpPlus,
        Self::Kp1,
        Self::Kp2,
        Self::Kp3,
        Self::Kp0,
        Self::KpDot,
        Self::F11,
        Self::F12,
        Self::KpEnter,
        Self::RightCtrl,
        Self::KpSlash,
        Self::SysRq,
        Self::RightAlt,
        Self::Home,
        Self::Up,
        Self::PageUp,
        Self::Left,
        Self::Right,
        Self::End,
        Self::Down,
        Self::PageDown,
        Self::Insert,
        Self::Delete,
        Self::Pause,
        Self::LeftMeta,
        Self::RightMeta,
        Self::F13,
        Self::F14,
        Self::F15,
        Self::F16,
        Self::F17,
        Self::F18,
        Self::F19,
        Self::F20,
        Self::F21,
        Self::F22,
        Self::F23,
        Self::F24,
    ];

    #[inline]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn evdev_code(self) -> u16 {
        self as u16
    }

    #[allow(dead_code)]
    pub fn is_modifier(self) -> bool {
        matches!(
            self,
            Self::LeftAlt
                | Self::RightAlt
                | Self::LeftCtrl
                | Self::RightCtrl
                | Self::LeftShift
                | Self::RightShift
                | Self::LeftMeta
                | Self::RightMeta
        )
    }

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::Esc => "Esc",
            Self::Num1 => "1",
            Self::Num2 => "2",
            Self::Num3 => "3",
            Self::Num4 => "4",
            Self::Num5 => "5",
            Self::Num6 => "6",
            Self::Num7 => "7",
            Self::Num8 => "8",
            Self::Num9 => "9",
            Self::Num0 => "0",
            Self::Minus => "Minus",
            Self::Equal => "Equal",
            Self::Backspace => "Backspace",
            Self::Tab => "Tab",
            Self::Q => "Q",
            Self::W => "W",
            Self::E => "E",
            Self::R => "R",
            Self::T => "T",
            Self::Y => "Y",
            Self::U => "U",
            Self::I => "I",
            Self::O => "O",
            Self::P => "P",
            Self::LeftBrace => "LeftBrace",
            Self::RightBrace => "RightBrace",
            Self::Enter => "Enter",
            Self::LeftCtrl => "LCtrl",
            Self::A => "A",
            Self::S => "S",
            Self::D => "D",
            Self::F => "F",
            Self::G => "G",
            Self::H => "H",
            Self::J => "J",
            Self::K => "K",
            Self::L => "L",
            Self::Semicolon => "Semicolon",
            Self::Apostrophe => "Apostrophe",
            Self::Grave => "Grave",
            Self::LeftShift => "LShift",
            Self::Backslash => "Backslash",
            Self::Z => "Z",
            Self::X => "X",
            Self::C => "C",
            Self::V => "V",
            Self::B => "B",
            Self::N => "N",
            Self::M => "M",
            Self::Comma => "Comma",
            Self::Dot => "Dot",
            Self::Slash => "Slash",
            Self::RightShift => "RShift",
            Self::KpAsterisk => "KPAsterisk",
            Self::LeftAlt => "LAlt",
            Self::Space => "Space",
            Self::CapsLock => "CapsLock",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::Kp7 => "KP7",
            Self::Kp8 => "KP8",
            Self::Kp9 => "KP9",
            Self::KpMinus => "KPMinus",
            Self::Kp4 => "KP4",
            Self::Kp5 => "KP5",
            Self::Kp6 => "KP6",
            Self::KpPlus => "KPPlus",
            Self::Kp1 => "KP1",
            Self::Kp2 => "KP2",
            Self::Kp3 => "KP3",
            Self::Kp0 => "KP0",
            Self::KpDot => "KPDot",
            Self::F11 => "F11",
            Self::F12 => "F12",
            Self::KpEnter => "KPEnter",
            Self::RightCtrl => "RCtrl",
            Self::KpSlash => "KPSlash",
            Self::SysRq => "SysRq",
            Self::RightAlt => "RAlt",
            Self::Home => "Home",
            Self::Up => "Up",
            Self::PageUp => "PageUp",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::End => "End",
            Self::Down => "Down",
            Self::PageDown => "PageDown",
            Self::Insert => "Insert",
            Self::Delete => "Delete",
            Self::Pause => "Pause",
            Self::LeftMeta => "LMeta",
            Self::RightMeta => "RMeta",
            Self::F13 => "F13",
            Self::F14 => "F14",
            Self::F15 => "F15",
            Self::F16 => "F16",
            Self::F17 => "F17",
            Self::F18 => "F18",
            Self::F19 => "F19",
            Self::F20 => "F20",
            Self::F21 => "F21",
            Self::F22 => "F22",
            Self::F23 => "F23",
            Self::F24 => "F24",
        }
    }

    pub fn parse(token: &str) -> Result<Self> {
        let cleaned = token.trim().to_ascii_uppercase().replace(['_', '-'], "");
        let key = match cleaned.as_str() {
            "ESC" | "ESCAPE" => Self::Esc,
            "1" | "NUM1" | "KEY1" => Self::Num1,
            "2" | "NUM2" | "KEY2" => Self::Num2,
            "3" | "NUM3" | "KEY3" => Self::Num3,
            "4" | "NUM4" | "KEY4" => Self::Num4,
            "5" | "NUM5" | "KEY5" => Self::Num5,
            "6" | "NUM6" | "KEY6" => Self::Num6,
            "7" | "NUM7" | "KEY7" => Self::Num7,
            "8" | "NUM8" | "KEY8" => Self::Num8,
            "9" | "NUM9" | "KEY9" => Self::Num9,
            "0" | "NUM0" | "KEY0" => Self::Num0,
            "MINUS" => Self::Minus,
            "EQUAL" | "EQUALS" => Self::Equal,
            "BACKSPACE" | "BS" => Self::Backspace,
            "TAB" => Self::Tab,
            "Q" => Self::Q,
            "W" => Self::W,
            "E" => Self::E,
            "R" => Self::R,
            "T" => Self::T,
            "Y" => Self::Y,
            "U" => Self::U,
            "I" => Self::I,
            "O" => Self::O,
            "P" => Self::P,
            "LEFTBRACE" | "LBRACKET" => Self::LeftBrace,
            "RIGHTBRACE" | "RBRACKET" => Self::RightBrace,
            "ENTER" | "RETURN" => Self::Enter,
            "LCTRL" | "LEFTCTRL" | "CTRL" | "STRG" | "LSTRG" => Self::LeftCtrl,
            "RCTRL" | "RIGHTCTRL" | "RSTRG" => Self::RightCtrl,
            "A" => Self::A,
            "S" => Self::S,
            "D" => Self::D,
            "F" => Self::F,
            "G" => Self::G,
            "H" => Self::H,
            "J" => Self::J,
            "K" => Self::K,
            "L" => Self::L,
            "SEMICOLON" => Self::Semicolon,
            "APOSTROPHE" | "QUOTE" => Self::Apostrophe,
            "GRAVE" | "TILDE" => Self::Grave,
            "LSHIFT" | "LEFTSHIFT" | "SHIFT" => Self::LeftShift,
            "RSHIFT" | "RIGHTSHIFT" => Self::RightShift,
            "BACKSLASH" => Self::Backslash,
            "Z" => Self::Z,
            "X" => Self::X,
            "C" => Self::C,
            "V" => Self::V,
            "B" => Self::B,
            "N" => Self::N,
            "M" => Self::M,
            "COMMA" => Self::Comma,
            "DOT" | "PERIOD" => Self::Dot,
            "SLASH" => Self::Slash,
            "LALT" | "LEFTALT" | "ALT" => Self::LeftAlt,
            "RALT" | "RIGHTALT" | "ALTGR" => Self::RightAlt,
            "SPACE" | "SPACEBAR" | "LEERTASTE" => Self::Space,
            "CAPSLOCK" | "CAPS" => Self::CapsLock,
            "F1" => Self::F1,
            "F2" => Self::F2,
            "F3" => Self::F3,
            "F4" => Self::F4,
            "F5" => Self::F5,
            "F6" => Self::F6,
            "F7" => Self::F7,
            "F8" => Self::F8,
            "F9" => Self::F9,
            "F10" => Self::F10,
            "F11" => Self::F11,
            "F12" => Self::F12,
            "F13" => Self::F13,
            "F14" => Self::F14,
            "F15" => Self::F15,
            "F16" => Self::F16,
            "F17" => Self::F17,
            "F18" => Self::F18,
            "F19" => Self::F19,
            "F20" => Self::F20,
            "F21" => Self::F21,
            "F22" => Self::F22,
            "F23" => Self::F23,
            "F24" => Self::F24,
            "KP0" | "NUMPAD0" => Self::Kp0,
            "KP1" | "NUMPAD1" => Self::Kp1,
            "KP2" | "NUMPAD2" => Self::Kp2,
            "KP3" | "NUMPAD3" => Self::Kp3,
            "KP4" | "NUMPAD4" => Self::Kp4,
            "KP5" | "NUMPAD5" => Self::Kp5,
            "KP6" | "NUMPAD6" => Self::Kp6,
            "KP7" | "NUMPAD7" => Self::Kp7,
            "KP8" | "NUMPAD8" => Self::Kp8,
            "KP9" | "NUMPAD9" => Self::Kp9,
            "KPASTERISK" | "NUMPADMULTIPLY" => Self::KpAsterisk,
            "KPMINUS" | "NUMPADMINUS" => Self::KpMinus,
            "KPPLUS" | "NUMPADPLUS" => Self::KpPlus,
            "KPDOT" | "NUMPADDOT" => Self::KpDot,
            "KPENTER" | "NUMPADENTER" => Self::KpEnter,
            "KPSLASH" | "NUMPADDIVIDE" => Self::KpSlash,
            "SYSRQ" | "PRINTSCREEN" => Self::SysRq,
            "HOME" | "POS1" => Self::Home,
            "UP" | "ARROWUP" => Self::Up,
            "PAGEUP" | "PGUP" => Self::PageUp,
            "LEFT" | "ARROWLEFT" => Self::Left,
            "RIGHT" | "ARROWRIGHT" => Self::Right,
            "END" | "ENDE" => Self::End,
            "DOWN" | "ARROWDOWN" => Self::Down,
            "PAGEDOWN" | "PGDN" | "PGDOWN" => Self::PageDown,
            "INSERT" | "INS" | "EINFG" => Self::Insert,
            "DELETE" | "DEL" | "ENTF" => Self::Delete,
            "PAUSE" => Self::Pause,
            "LMETA" | "LEFTMETA" | "SUPER" | "WIN" => Self::LeftMeta,
            "RMETA" | "RIGHTMETA" => Self::RightMeta,
            _ => bail!("Unbekannte Taste: '{token}'"),
        };
        Ok(key)
    }
}

impl fmt::Display for KeyCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.canonical_name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyChord {
    pub modifiers: Vec<KeyCode>,
    pub key: KeyCode,
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for m in &self.modifiers {
            write!(f, "{m}+")?;
        }
        write!(f, "{}", self.key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyStep {
    Press {
        chord: KeyChord,
        hold_ms: u64,
        repeat: u32,
        inter_delay_ms: u64,
    },
    Wait {
        ms: u64,
    },
}

impl KeyStep {
    /// Checks whether this step sends a Star Citizen high-risk cockpit keybind
    /// (Self-Destruct `Backspace`, Eject `LAlt+Y`/`RAlt+Y`, or long-hold Exit Seat `Y`).
    pub fn dangerous_reason(&self) -> Option<&'static str> {
        let KeyStep::Press { chord, hold_ms, .. } = self else {
            return None;
        };
        if chord.key == KeyCode::Backspace {
            return Some("Taste 'Backspace' (Standard: Selbstzerstörung / Respawn)");
        }
        let has_alt = chord
            .modifiers
            .iter()
            .any(|m| matches!(m, KeyCode::LeftAlt | KeyCode::RightAlt));
        if chord.key == KeyCode::Y && has_alt {
            return Some("Tastenkombination 'Alt+Y' (Standard: Schleudersitz / Eject)");
        }
        if chord.key == KeyCode::Y && chord.modifiers.is_empty() && *hold_ms >= 300 {
            return Some("Langes Halten von 'Y' (Standard: Pilotensitz verlassen)");
        }
        None
    }
}

/// Parses a compact keybind/macro string into executable steps.
///
/// Supported syntax (semicolon-separated steps):
/// - Simple tap:          `N` (60 ms hold)
/// - Chord:               `LAlt+N` (80 ms hold)
/// - Explicit hold (ms):  `Hold:B:500` or `B:500` or `LAlt+N:120`
/// - Repeat count:        `F5*3` or `KP8:60*2`
/// - Wait / pause (ms):   `wait:250` or `pause:250`
/// - Macro sequence:      `LAlt+N; wait:250; N; wait:150; L`
pub fn parse_key_sequence(spec: &str) -> Result<Vec<KeyStep>> {
    let mut steps = Vec::new();
    for raw_part in spec.split(';') {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        let lower = part.to_ascii_lowercase();
        if let Some(rest) = lower
            .strip_prefix("wait:")
            .or_else(|| lower.strip_prefix("pause:"))
            .or_else(|| lower.strip_prefix("delay:"))
        {
            let ms: u64 = rest
                .trim()
                .trim_end_matches("ms")
                .parse()
                .with_context(|| format!("Ungültige Pause in '{part}'"))?;
            steps.push(KeyStep::Wait {
                ms: ms.clamp(10, 10_000),
            });
            continue;
        }

        // Optional trailing repeat `*N`
        let (before_repeat, repeat) = if let Some((lhs, rhs)) = part.rsplit_once('*') {
            let count: u32 = rhs
                .trim()
                .parse()
                .with_context(|| format!("Ungültige Wiederholungszahl in '{part}'"))?;
            if count == 0 || count > 20 {
                bail!("Wiederholungen in '{part}' müssen zwischen 1 und 20 liegen.");
            }
            (lhs.trim(), count)
        } else {
            (part, 1u32)
        };

        // Optional `Hold:` prefix and `:DURATION` suffix
        let (is_hold_prefix, body) = if let Some(rest) = before_repeat
            .strip_prefix("Hold:")
            .or_else(|| before_repeat.strip_prefix("hold:"))
            .or_else(|| before_repeat.strip_prefix("HOLD:"))
        {
            (true, rest.trim())
        } else {
            (false, before_repeat)
        };

        let (chord_str, explicit_ms) = if let Some((lhs, rhs)) = body.rsplit_once(':') {
            let ms: u64 = rhs
                .trim()
                .trim_end_matches("ms")
                .parse()
                .with_context(|| format!("Ungültige Haltedauer in '{part}'"))?;
            (lhs.trim(), Some(ms.clamp(20, 5_000)))
        } else {
            (body, None)
        };

        let tokens: Vec<&str> = chord_str
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if tokens.is_empty() {
            bail!("Leere Tastensequenz in '{part}'");
        }

        let mut parsed_keys = Vec::with_capacity(tokens.len());
        for tok in tokens {
            parsed_keys.push(KeyCode::parse(tok)?);
        }

        let main_key = parsed_keys.pop().unwrap();
        let modifiers = parsed_keys;
        let hold_ms = explicit_ms.unwrap_or_else(|| {
            if is_hold_prefix {
                500
            } else if !modifiers.is_empty() {
                80
            } else {
                60
            }
        });

        steps.push(KeyStep::Press {
            chord: KeyChord {
                modifiers,
                key: main_key,
            },
            hold_ms,
            repeat,
            inter_delay_ms: 65,
        });
    }

    if steps.is_empty() {
        bail!("Tastensequenz darf nicht leer sein.");
    }
    Ok(steps)
}

pub fn format_key_sequence(steps: &[KeyStep]) -> String {
    steps
        .iter()
        .map(|s| match s {
            KeyStep::Wait { ms } => format!("wait:{ms}"),
            KeyStep::Press {
                chord,
                hold_ms,
                repeat,
                ..
            } => {
                let default_hold = if chord.modifiers.is_empty() { 60 } else { 80 };
                let base = if *hold_ms >= 300 {
                    format!("Hold:{chord}:{hold_ms}")
                } else if *hold_ms != default_hold {
                    format!("{chord}:{hold_ms}")
                } else {
                    format!("{chord}")
                };
                if *repeat > 1 {
                    format!("{base}*{repeat}")
                } else {
                    base
                }
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BackendStatus {
    pub active_backend: String, // "uinput" | "ydotool" | "dry_run" | "unavailable"
    pub uinput_available: bool,
    pub ydotool_available: bool,
    pub detail: String,
}

pub trait InputBackend: Send {
    fn name(&self) -> &'static str;
    fn execute_steps(&mut self, steps: &[KeyStep], repeat_override: Option<u32>) -> Result<Vec<String>>;
}

/// Risk-free simulation backend: logs every keystroke step without sending OS input.
pub struct DryRunBackend;

impl InputBackend for DryRunBackend {
    fn name(&self) -> &'static str {
        "dry_run"
    }

    fn execute_steps(&mut self, steps: &[KeyStep], repeat_override: Option<u32>) -> Result<Vec<String>> {
        let mut trace = Vec::new();
        for step in steps {
            match step {
                KeyStep::Wait { ms } => {
                    trace.push(format!("[Dry-Run] Pause {ms} ms"));
                }
                KeyStep::Press {
                    chord,
                    hold_ms,
                    repeat,
                    ..
                } => {
                    let reps = repeat_override.unwrap_or(*repeat).clamp(1, 20);
                    trace.push(format!(
                        "[Dry-Run] {chord} ({hold_ms} ms{})",
                        if reps > 1 {
                            format!(" ×{reps}")
                        } else {
                            String::new()
                        }
                    ));
                }
            }
        }
        Ok(trace)
    }
}

// ---------------------------------------------------------------------------
// Linux Native `/dev/uinput` Backend (Persistent Virtual Keyboard, 0 Daemons)
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod linux_backends {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Duration;

    const EV_SYN: u16 = 0x00;
    const EV_KEY: u16 = 0x01;
    const SYN_REPORT: u16 = 0x00;
    const BUS_USB: u16 = 0x03;

    // Verified against /usr/include/linux/uinput.h on Linux x86_64:
    const UI_DEV_CREATE: libc::Ioctl = 0x5501 as libc::Ioctl;
    const UI_DEV_DESTROY: libc::Ioctl = 0x5502 as libc::Ioctl;
    const UI_DEV_SETUP: libc::Ioctl = 0x405c_5503 as libc::Ioctl;
    const UI_SET_EVBIT: libc::Ioctl = 0x4004_5564 as libc::Ioctl;
    const UI_SET_KEYBIT: libc::Ioctl = 0x4004_5565 as libc::Ioctl;

    #[repr(C)]
    struct InputId {
        bustype: u16,
        vendor: u16,
        product: u16,
        version: u16,
    }

    #[repr(C)]
    struct UinputSetup {
        id: InputId,
        name: [u8; 80],
        ff_effects_max: u32,
    }

    #[repr(C)]
    struct InputEvent {
        time: libc::timeval,
        type_: u16,
        code: u16,
        value: i32,
    }

    pub fn probe_uinput_writable() -> bool {
        // Non-intrusive access check without creating a virtual device at startup.
        let path = c"/dev/uinput";
        unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
    }

    pub fn find_ydotool_socket() -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Ok(env_sock) = std::env::var("YDOTOOL_SOCKET")
            && !env_sock.trim().is_empty()
        {
            candidates.push(PathBuf::from(env_sock.trim()));
        }
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR")
            && !xdg.trim().is_empty()
        {
            candidates.push(PathBuf::from(&xdg).join(".ydotool_socket"));
        }
        candidates.push(PathBuf::from("/tmp/.ydotool_socket"));
        candidates.push(PathBuf::from("/run/ydotoold/socket"));
        candidates.into_iter().find(|p| p.exists())
    }

    pub fn probe_ydotool_ready() -> Option<PathBuf> {
        let sock = find_ydotool_socket()?;
        let ok = Command::new("which")
            .arg("ydotool")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok { Some(sock) } else { None }
    }

    pub struct LinuxUinputBackend {
        file: File,
    }

    impl LinuxUinputBackend {
        pub fn open() -> Result<Self> {
            let file = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open("/dev/uinput")
                .context(
                    "Konnte /dev/uinput nicht öffnen (prüfe udev-Regel / Gruppe 'input' / ACL)",
                )?;

            let fd = file.as_raw_fd();
            unsafe {
                if libc::ioctl(fd, UI_SET_EVBIT, EV_KEY as libc::c_int) < 0 {
                    bail!(
                        "UI_SET_EVBIT(EV_KEY) fehlgeschlagen: {}",
                        std::io::Error::last_os_error()
                    );
                }
                for &key in KeyCode::ALL {
                    if libc::ioctl(fd, UI_SET_KEYBIT, key.evdev_code() as libc::c_int) < 0 {
                        bail!(
                            "UI_SET_KEYBIT({key}) fehlgeschlagen: {}",
                            std::io::Error::last_os_error()
                        );
                    }
                }

                let mut setup = UinputSetup {
                    id: InputId {
                        bustype: BUS_USB,
                        vendor: 0x1209,
                        product: 0xC05A,
                        version: 1,
                    },
                    name: [0u8; 80],
                    ff_effects_max: 0,
                };
                let label = b"Cora-SC Virtual Cockpit Keyboard";
                setup.name[..label.len()].copy_from_slice(label);

                if libc::ioctl(fd, UI_DEV_SETUP, &setup) < 0 {
                    bail!(
                        "UI_DEV_SETUP fehlgeschlagen: {}",
                        std::io::Error::last_os_error()
                    );
                }
                if libc::ioctl(fd, UI_DEV_CREATE) < 0 {
                    bail!(
                        "UI_DEV_CREATE fehlgeschlagen: {}",
                        std::io::Error::last_os_error()
                    );
                }
            }

            // One-time settle so udev/libinput/Wayland registers the persistent virtual keyboard
            // before the very first keystroke is sent.
            std::thread::sleep(Duration::from_millis(150));
            tracing::info!(
                target: "controls",
                "Persistentes virtuelles Keyboard über /dev/uinput registriert"
            );
            Ok(Self { file })
        }

        fn emit(&mut self, type_: u16, code: u16, value: i32) -> Result<()> {
            let ev = InputEvent {
                time: libc::timeval {
                    tv_sec: 0,
                    tv_usec: 0,
                },
                type_,
                code,
                value,
            };
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    (&ev as *const InputEvent) as *const u8,
                    std::mem::size_of::<InputEvent>(),
                )
            };
            self.file
                .write_all(bytes)
                .context("uinput write_all fehlgeschlagen")?;
            Ok(())
        }

        fn emit_key(&mut self, key: KeyCode, pressed: bool) -> Result<()> {
            self.emit(EV_KEY, key.evdev_code(), if pressed { 1 } else { 0 })?;
            self.emit(EV_SYN, SYN_REPORT, 0)?;
            Ok(())
        }

        fn send_chord(&mut self, chord: &KeyChord, hold_ms: u64) -> Result<()> {
            let mut pressed_mods: Vec<KeyCode> = Vec::with_capacity(chord.modifiers.len());
            let mut main_pressed = false;
            let mut res: Result<()> = Ok(());

            for &m in &chord.modifiers {
                if let Err(e) = self.emit_key(m, true) {
                    res = Err(e);
                    break;
                }
                pressed_mods.push(m);
            }

            if res.is_ok() {
                if !pressed_mods.is_empty() {
                    std::thread::sleep(Duration::from_millis(15));
                }
                if let Err(e) = self.emit_key(chord.key, true) {
                    res = Err(e);
                } else {
                    main_pressed = true;
                    std::thread::sleep(Duration::from_millis(hold_ms.clamp(20, 5_000)));
                }
            }

            // Always release pressed keys in reverse order to guarantee zero stuck keys!
            if main_pressed {
                let _ = self.emit_key(chord.key, false);
                if !pressed_mods.is_empty() {
                    std::thread::sleep(Duration::from_millis(12));
                }
            }
            for m in pressed_mods.into_iter().rev() {
                let _ = self.emit_key(m, false);
            }
            res
        }
    }

    impl Drop for LinuxUinputBackend {
        fn drop(&mut self) {
            unsafe {
                let _ = libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY);
            }
        }
    }

    impl InputBackend for LinuxUinputBackend {
        fn name(&self) -> &'static str {
            "uinput"
        }

        fn execute_steps(
            &mut self,
            steps: &[KeyStep],
            repeat_override: Option<u32>,
        ) -> Result<Vec<String>> {
            let mut trace = Vec::new();
            for step in steps {
                match step {
                    KeyStep::Wait { ms } => {
                        std::thread::sleep(Duration::from_millis(*ms));
                        trace.push(format!("Pause {ms} ms"));
                    }
                    KeyStep::Press {
                        chord,
                        hold_ms,
                        repeat,
                        inter_delay_ms,
                    } => {
                        let reps = repeat_override.unwrap_or(*repeat).clamp(1, 20);
                        for i in 0..reps {
                            self.send_chord(chord, *hold_ms)?;
                            if i + 1 < reps {
                                std::thread::sleep(Duration::from_millis(*inter_delay_ms));
                            }
                        }
                        trace.push(format!(
                            "{chord} ({hold_ms} ms{})",
                            if reps > 1 {
                                format!(" ×{reps}")
                            } else {
                                String::new()
                            }
                        ));
                    }
                }
            }
            Ok(trace)
        }
    }

    pub struct YdotoolBackend {
        socket_path: PathBuf,
    }

    impl YdotoolBackend {
        pub fn new(socket_path: PathBuf) -> Self {
            Self { socket_path }
        }

        fn run_ydotool(&self, args: &[String]) -> Result<()> {
            let out = Command::new("ydotool")
                .env("YDOTOOL_SOCKET", &self.socket_path)
                .arg("key")
                .args(args)
                .output()
                .context("Konnte 'ydotool' nicht ausführen")?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                bail!("ydotool fehlgeschlagen: {stderr}");
            }
            Ok(())
        }

        fn send_chord(&self, chord: &KeyChord, hold_ms: u64) -> Result<()> {
            let mut down_args = Vec::with_capacity(chord.modifiers.len() + 1);
            for &m in &chord.modifiers {
                down_args.push(format!("{}:1", m.evdev_code()));
            }
            down_args.push(format!("{}:1", chord.key.evdev_code()));

            let mut up_args = Vec::with_capacity(chord.modifiers.len() + 1);
            up_args.push(format!("{}:0", chord.key.evdev_code()));
            for &m in chord.modifiers.iter().rev() {
                up_args.push(format!("{}:0", m.evdev_code()));
            }

            self.run_ydotool(&down_args)?;
            std::thread::sleep(Duration::from_millis(hold_ms.clamp(20, 5_000)));
            self.run_ydotool(&up_args)?;
            Ok(())
        }

        #[allow(dead_code)]
        pub fn socket_path(&self) -> &Path {
            &self.socket_path
        }
    }

    impl InputBackend for YdotoolBackend {
        fn name(&self) -> &'static str {
            "ydotool"
        }

        fn execute_steps(
            &mut self,
            steps: &[KeyStep],
            repeat_override: Option<u32>,
        ) -> Result<Vec<String>> {
            let mut trace = Vec::new();
            for step in steps {
                match step {
                    KeyStep::Wait { ms } => {
                        std::thread::sleep(Duration::from_millis(*ms));
                        trace.push(format!("Pause {ms} ms"));
                    }
                    KeyStep::Press {
                        chord,
                        hold_ms,
                        repeat,
                        inter_delay_ms,
                    } => {
                        let reps = repeat_override.unwrap_or(*repeat).clamp(1, 20);
                        for i in 0..reps {
                            self.send_chord(chord, *hold_ms)?;
                            if i + 1 < reps {
                                std::thread::sleep(Duration::from_millis(*inter_delay_ms));
                            }
                        }
                        trace.push(format!(
                            "{chord} ({hold_ms} ms{}) [ydotool]",
                            if reps > 1 {
                                format!(" ×{reps}")
                            } else {
                                String::new()
                            }
                        ));
                    }
                }
            }
            Ok(trace)
        }
    }

    #[cfg(test)]
    mod abi_tests {
        use super::*;

        #[test]
        fn linux_uinput_abi_sizes_match_kernel() {
            assert_eq!(std::mem::size_of::<UinputSetup>(), 92);
            assert_eq!(std::mem::size_of::<InputEvent>(), 24);
        }
    }
}

/// Manages the selected OS input backend with lazy persistent initialization.
pub struct InputDriver {
    backend_pref: String,
    #[cfg(target_os = "linux")]
    persistent_uinput: Option<linux_backends::LinuxUinputBackend>,
}

impl InputDriver {
    pub fn new(backend_pref: &str) -> Self {
        Self {
            backend_pref: normalize_backend_pref(backend_pref),
            #[cfg(target_os = "linux")]
            persistent_uinput: None,
        }
    }

    pub fn set_backend_pref(&mut self, pref: &str) {
        let next = normalize_backend_pref(pref);
        if next != self.backend_pref {
            self.backend_pref = next;
            #[cfg(target_os = "linux")]
            if self.backend_pref != "auto" && self.backend_pref != "uinput" {
                self.persistent_uinput = None;
            }
        }
    }

    #[allow(dead_code)]
    pub fn backend_pref(&self) -> &str {
        &self.backend_pref
    }

    pub fn close(&mut self) {
        #[cfg(target_os = "linux")]
        {
            self.persistent_uinput = None;
        }
    }

    /// Probes backend availability without creating any virtual device.
    pub fn probe_status(&self, dry_run: bool) -> BackendStatus {
        #[cfg(target_os = "linux")]
        let (uinput_ok, ydotool_sock) = (
            self.persistent_uinput.is_some() || linux_backends::probe_uinput_writable(),
            linux_backends::probe_ydotool_ready(),
        );
        #[cfg(not(target_os = "linux"))]
        let (uinput_ok, ydotool_sock): (bool, Option<std::path::PathBuf>) = (false, None);

        let ydotool_ok = ydotool_sock.is_some();

        if dry_run || self.backend_pref == "dry_run" {
            return BackendStatus {
                active_backend: "dry_run".into(),
                uinput_available: uinput_ok,
                ydotool_available: ydotool_ok,
                detail: "Dry-Run aktiv (Tasten werden nur geloggt, nicht ans Spiel gesendet)".into(),
            };
        }

        #[cfg(target_os = "linux")]
        {
            match self.backend_pref.as_str() {
                "uinput" => {
                    if uinput_ok {
                        BackendStatus {
                            active_backend: "uinput".into(),
                            uinput_available: true,
                            ydotool_available: ydotool_ok,
                            detail: if self.persistent_uinput.is_some() {
                                "/dev/uinput aktiv (persistentes virtuelles Keyboard)".into()
                            } else {
                                "/dev/uinput bereit (wird beim ersten Befehl initialisiert)".into()
                            },
                        }
                    } else {
                        BackendStatus {
                            active_backend: "unavailable".into(),
                            uinput_available: false,
                            ydotool_available: ydotool_ok,
                            detail: "/dev/uinput nicht beschreibbar (udev-Regel oder Gruppe 'input' prüfen)".into(),
                        }
                    }
                }
                "ydotool" => {
                    if let Some(sock) = ydotool_sock {
                        BackendStatus {
                            active_backend: "ydotool".into(),
                            uinput_available: uinput_ok,
                            ydotool_available: true,
                            detail: format!("ydotool bereit (Socket: {})", sock.display()),
                        }
                    } else {
                        BackendStatus {
                            active_backend: "unavailable".into(),
                            uinput_available: uinput_ok,
                            ydotool_available: false,
                            detail: "ydotoold läuft nicht oder 'ydotool' nicht gefunden".into(),
                        }
                    }
                }
                _ => {
                    // "auto": prefer native /dev/uinput, fallback to ydotool
                    if uinput_ok {
                        BackendStatus {
                            active_backend: "uinput".into(),
                            uinput_available: true,
                            ydotool_available: ydotool_ok,
                            detail: if self.persistent_uinput.is_some() {
                                "Auto → /dev/uinput aktiv (persistentes virtuelles Keyboard)".into()
                            } else {
                                "Auto → /dev/uinput bereit (0 Daemons, <1 ms Latenz)".into()
                            },
                        }
                    } else if let Some(sock) = ydotool_sock {
                        BackendStatus {
                            active_backend: "ydotool".into(),
                            uinput_available: false,
                            ydotool_available: true,
                            detail: format!("Auto → ydotool-Fallback ({})", sock.display()),
                        }
                    } else {
                        BackendStatus {
                            active_backend: "unavailable".into(),
                            uinput_available: false,
                            ydotool_available: false,
                            detail: "Weder /dev/uinput noch ydotoold verfügbar (Dry-Run oder udev-Berechtigung nutzen)".into(),
                        }
                    }
                }
            }
        }

        #[cfg(not(target_os = "linux"))]
        {
            BackendStatus {
                active_backend: "unavailable".into(),
                uinput_available: false,
                ydotool_available: false,
                detail: "Natives Windows-SendInput folgt in einer späteren Version (Dry-Run verfügbar)".into(),
            }
        }
    }

    pub fn execute(
        &mut self,
        steps: &[KeyStep],
        repeat_override: Option<u32>,
        dry_run: bool,
    ) -> Result<(&'static str, Vec<String>)> {
        if dry_run || self.backend_pref == "dry_run" {
            let mut b = DryRunBackend;
            let trace = b.execute_steps(steps, repeat_override)?;
            return Ok((b.name(), trace));
        }

        #[cfg(target_os = "linux")]
        {
            let use_uinput = match self.backend_pref.as_str() {
                "uinput" => true,
                "ydotool" => false,
                _ => self.persistent_uinput.is_some() || linux_backends::probe_uinput_writable(),
            };

            if use_uinput {
                if self.persistent_uinput.is_none() {
                    match linux_backends::LinuxUinputBackend::open() {
                        Ok(dev) => self.persistent_uinput = Some(dev),
                        Err(uinput_err) => {
                            if self.backend_pref == "auto"
                                && let Some(sock) = linux_backends::probe_ydotool_ready()
                            {
                                tracing::warn!(
                                    target: "controls",
                                    "uinput fehlgeschlagen ({uinput_err:#}), weiche auf ydotool aus"
                                );
                                let mut yd = linux_backends::YdotoolBackend::new(sock);
                                let trace = yd.execute_steps(steps, repeat_override)?;
                                return Ok((yd.name(), trace));
                            }
                            return Err(uinput_err);
                        }
                    }
                }
                if let Some(dev) = self.persistent_uinput.as_mut() {
                    let trace = dev.execute_steps(steps, repeat_override)?;
                    return Ok((dev.name(), trace));
                }
            }

            if let Some(sock) = linux_backends::probe_ydotool_ready() {
                let mut yd = linux_backends::YdotoolBackend::new(sock);
                let trace = yd.execute_steps(steps, repeat_override)?;
                return Ok((yd.name(), trace));
            }

            bail!(
                "Kein aktives Linux-Input-Backend verfügbar (/dev/uinput nicht beschreibbar und ydotoold nicht aktiv)"
            );
        }

        #[cfg(not(target_os = "linux"))]
        {
            bail!(
                "Echte Eingabe-Simulation ist auf dieser Plattform noch nicht implementiert (Dry-Run aktivieren zum Testen)"
            );
        }
    }
}

pub fn normalize_backend_pref(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "uinput" => "uinput".into(),
        "ydotool" => "ydotool".into(),
        "dry_run" | "dryrun" | "dry-run" => "dry_run".into(),
        _ => "auto".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chords_holds_repeats_and_macros() {
        let steps = parse_key_sequence("LAlt+N; wait:250; Hold:B:500; F5*3").unwrap();
        assert_eq!(steps.len(), 4);

        assert!(matches!(
            &steps[0],
            KeyStep::Press {
                chord: KeyChord { modifiers, key: KeyCode::N },
                hold_ms: 80,
                repeat: 1,
                ..
            } if modifiers == &[KeyCode::LeftAlt]
        ));
        assert_eq!(steps[1], KeyStep::Wait { ms: 250 });
        assert!(matches!(
            &steps[2],
            KeyStep::Press {
                chord: KeyChord { modifiers, key: KeyCode::B },
                hold_ms: 500,
                repeat: 1,
                ..
            } if modifiers.is_empty()
        ));
        assert!(matches!(
            &steps[3],
            KeyStep::Press {
                chord: KeyChord { modifiers, key: KeyCode::F5 },
                hold_ms: 60,
                repeat: 3,
                ..
            } if modifiers.is_empty()
        ));

        let formatted = format_key_sequence(&steps);
        assert_eq!(formatted, "LAlt+N; wait:250; Hold:B:500; F5*3");
    }

    #[test]
    fn detects_dangerous_key_combos() {
        let bs = parse_key_sequence("Backspace").unwrap();
        assert!(bs[0].dangerous_reason().is_some());

        let eject = parse_key_sequence("LAlt+Y").unwrap();
        assert!(eject[0].dangerous_reason().is_some());

        let exit_seat = parse_key_sequence("Hold:Y:500").unwrap();
        assert!(exit_seat[0].dangerous_reason().is_some());

        let safe = parse_key_sequence("LAlt+N").unwrap();
        assert!(safe[0].dangerous_reason().is_none());
    }

    #[test]
    fn dry_run_backend_formats_trace() {
        let steps = parse_key_sequence("F8; wait:120; F5*3").unwrap();
        let mut driver = InputDriver::new("dry_run");
        let (backend, trace) = driver.execute(&steps, None, false).unwrap();
        assert_eq!(backend, "dry_run");
        assert_eq!(trace.len(), 3);
        assert!(trace[2].contains("F5"));
        assert!(trace[2].contains("×3"));
    }
}
