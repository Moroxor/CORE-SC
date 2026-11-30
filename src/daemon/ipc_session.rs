//! Per-client NDJSON IPC reader/writer session threads.

use super::commands::handle_client_command;
use super::ctx::DaemonCtx;
use crate::ipc::{ClientCommand, DaemonEvent, IpcStream};
use std::io::BufRead;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

pub(super) fn spawn_client_session(ctx: Arc<DaemonCtx>, stream: IpcStream) {
    let client_id = ctx.hub.next_client_id();
    let write_stream = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[core-ipc] Client-Stream konnte nicht geklont werden: {e:#}");
            return;
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));

    let (ev_tx, ev_rx) = mpsc::channel::<DaemonEvent>();

    // Guarantee FullSnapshot is always the very first line delivered to the client
    // (queued before registering in hub.clients so no concurrent broadcast can arrive ahead of it).
    let expected_clients = ctx.hub.client_count() + 1;
    let initial_snapshot = ctx.build_full_snapshot(Some(expected_clients));
    ctx.hub.send_to(&ev_tx, initial_snapshot);
    ctx.hub.add_client(client_id, ev_tx.clone());

    tracing::info!(
        target: "ipc",
        "IPC-Client #{client_id} verbunden (aktiv: {})",
        ctx.hub.client_count()
    );
    ctx.broadcast_debug_metrics();

    // Dedicated writer thread: strictly NEVER calls `tracing::*` on write errors or broken pipes.
    let ctx_w = ctx.clone();
    thread::spawn(move || {
        let mut ws = write_stream;
        while let Ok(ev) = ev_rx.recv() {
            let is_shutdown = matches!(ev, DaemonEvent::DaemonShuttingDown);
            if ws.write_json_line(&ev).is_err() {
                break;
            }
            if is_shutdown {
                break;
            }
        }
        if ctx_w.hub.remove_client(client_id) {
            ctx_w.broadcast_debug_metrics();
        }
    });

    // Dedicated reader thread
    let ctx_r = ctx;
    thread::spawn(move || {
        let mut reader = stream.into_line_reader();
        let mut line = String::new();
        while !ctx_r.shutdown.load(Ordering::Relaxed) {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    ctx_r.hub.ipc_rx_count.fetch_add(1, Ordering::Relaxed);
                    match serde_json::from_str::<ClientCommand>(trimmed) {
                        Ok(cmd) => handle_client_command(&ctx_r, client_id, &ev_tx, cmd),
                        Err(e) => {
                            tracing::warn!(
                                target: "ipc",
                                "Ungültiges Kommando von Client #{client_id}: {e}"
                            );
                            ctx_r.hub.send_to(
                                &ev_tx,
                                DaemonEvent::CommandAck {
                                    ok: false,
                                    message: format!("Ungültiges Kommando: {e}"),
                                },
                            );
                        }
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    continue;
                }
                Err(_) => break,
            }
        }
        if ctx_r.hub.remove_client(client_id) {
            tracing::info!(
                target: "ipc",
                "IPC-Client #{client_id} getrennt (aktiv: {})",
                ctx_r.hub.client_count()
            );
            ctx_r.broadcast_debug_metrics();
        }
    });
}

pub(super) fn send_ack(
    ctx: &DaemonCtx,
    client_tx: &mpsc::Sender<DaemonEvent>,
    ok: bool,
    message: impl Into<String>,
) {
    ctx.hub.send_to(
        client_tx,
        DaemonEvent::CommandAck {
            ok,
            message: message.into(),
        },
    );
}
