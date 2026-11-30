//! Event-driven background socket reader (0% CPU idle, reactive wakeup on DaemonEvents).

use crate::ipc::{DaemonEvent, IpcStream, is_daemon_running};
use eframe::egui;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

pub(super) enum IpcUpdate {
    Connected { conn_id: u64, writer: IpcStream },
    Event { conn_id: u64, event: DaemonEvent },
    Disconnected { conn_id: u64, reason: String },
}

// ---------------------------------------------------------------------------
// Event-Driven Background Socket Reader (0% CPU idle, reactive wakeup)
// ---------------------------------------------------------------------------

fn spawn_daemon_process(socket_path: &Path) -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("Binary-Pfad nicht ermittelbar: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    #[cfg(unix)]
    if socket_path != crate::config::default_socket_path() {
        cmd.arg("--socket").arg(socket_path);
    }
    #[cfg(not(unix))]
    let _ = socket_path;
    cmd.arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Daemon konnte nicht gestartet werden: {e}"))
}

pub(super) fn spawn_ipc_connection(
    conn_id: u64,
    socket_path: PathBuf,
    tx: Sender<IpcUpdate>,
    ctx: egui::Context,
    start_daemon: bool,
) {
    let _ = thread::Builder::new()
        .name(format!("cora-gui-ipc-{conn_id}"))
        .spawn(move || {
            if start_daemon && !is_daemon_running(&socket_path) {
                if let Err(err) = spawn_daemon_process(&socket_path) {
                    let _ = tx.send(IpcUpdate::Disconnected {
                        conn_id,
                        reason: err,
                    });
                    ctx.request_repaint();
                    return;
                }
            }

            let stream = if start_daemon {
                let mut connected = None;
                let mut last_err = String::new();
                for _ in 0..25 {
                    match IpcStream::connect(&socket_path) {
                        Ok(s) => {
                            connected = Some(s);
                            break;
                        }
                        Err(e) => {
                            last_err = e.to_string();
                            thread::sleep(Duration::from_millis(160));
                        }
                    }
                }
                match connected {
                    Some(s) => s,
                    None => {
                        let _ = tx.send(IpcUpdate::Disconnected {
                            conn_id,
                            reason: format!(
                                "Daemon gestartet, aber Socket nicht erreichbar: {last_err}"
                            ),
                        });
                        ctx.request_repaint();
                        return;
                    }
                }
            } else {
                match IpcStream::connect(&socket_path) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tx.send(IpcUpdate::Disconnected {
                            conn_id,
                            reason: format!(
                                "Kein laufender Daemon auf {} ({e})",
                                socket_path.display()
                            ),
                        });
                        ctx.request_repaint();
                        return;
                    }
                }
            };

            let writer = match stream.try_clone() {
                Ok(w) => w,
                Err(e) => {
                    let _ = tx.send(IpcUpdate::Disconnected {
                        conn_id,
                        reason: format!("Socket-Clone fehlgeschlagen: {e}"),
                    });
                    ctx.request_repaint();
                    return;
                }
            };

            if tx.send(IpcUpdate::Connected { conn_id, writer }).is_err() {
                return;
            }
            ctx.request_repaint();

            // Blocking read_line loop: sleeps in the kernel at 0% CPU until the daemon pushes a line.
            let mut reader = stream.into_line_reader();
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = tx.send(IpcUpdate::Disconnected {
                            conn_id,
                            reason: "Daemon hat die Verbindung getrennt.".into(),
                        });
                        ctx.request_repaint();
                        break;
                    }
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<DaemonEvent>(trimmed) {
                            Ok(event) => {
                                let shutting_down =
                                    matches!(event, DaemonEvent::DaemonShuttingDown);
                                if tx.send(IpcUpdate::Event { conn_id, event }).is_err() {
                                    break;
                                }
                                ctx.request_repaint();
                                if shutting_down {
                                    break;
                                }
                            }
                            Err(err) => {
                                tracing::warn!("Ungültige IPC-Nachricht ignoriert: {err}");
                            }
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(IpcUpdate::Disconnected {
                            conn_id,
                            reason: format!("Socket-Verbindung verloren: {err}"),
                        });
                        ctx.request_repaint();
                        break;
                    }
                }
            }
        });
}
