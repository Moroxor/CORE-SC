//! Virtual keyboard input abstraction for Star Citizen ship controls.
//!
//! Architecture:
//! - Clean `InputBackend` trait so Windows `SendInput` can drop in later without touching callers.
//! - On Linux Wayland/X11:
//!   1. Primary: Persistent native `/dev/uinput` virtual keyboard via Linux kernel ioctls
//!      (zero external daemons, <1 ms keystroke latency, exact hold timing for Star Citizen).
//!   2. Fallback: `ydotool` CLI when `/dev/uinput` is not directly writable but `ydotoold` is running.
//! - Cross-platform `DryRunBackend` for risk-free testing and unit tests.

mod keys;
#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
use linux as linux_backends;

pub use keys::{KeyChord, KeyCode, KeyStep, format_key_sequence, parse_key_sequence};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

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
