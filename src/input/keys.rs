//! Physical keycodes, keybind/macro DSL parser & formatter, and dangerous-combo checks.

use anyhow::{Context, Result, bail};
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
