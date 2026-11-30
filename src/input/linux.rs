//! Linux native `/dev/uinput` virtual keyboard backend and `ydotool` CLI fallback.

use super::*;
use anyhow::Context;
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
