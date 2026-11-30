//! Asynchronous IPC handlers for UEX Corp cache management, trade-route search, and price lookups.

use super::config_patch::update_and_save_config;
use super::ctx::DaemonCtx;
use super::ipc_session::send_ack;
use crate::ipc::DaemonEvent;
use crate::uex::{PriceSearchParams, RouteSearchParams};
use std::sync::{Arc, mpsc};
use std::thread;

pub(super) fn handle_set_uex_enabled(
    ctx: &Arc<DaemonCtx>,
    client_tx: &mpsc::Sender<DaemonEvent>,
    enabled: bool,
) {
    let res = update_and_save_config(ctx, |cfg| {
        cfg.uex.enabled = enabled;
    });
    match res {
        Ok(safe) => {
            ctx.hub.broadcast(DaemonEvent::ConfigUpdated { config: safe });
            ctx.broadcast_uex_status();
            send_ack(
                ctx,
                client_tx,
                true,
                if enabled {
                    "UEX Corp Integration aktiviert."
                } else {
                    "UEX Corp Integration deaktiviert."
                },
            );
        }
        Err(e) => send_ack(ctx, client_tx, false, format!("Speicherfehler: {e}")),
    }
}

pub(super) fn handle_uex_refresh(
    ctx: &Arc<DaemonCtx>,
    client_tx: &mpsc::Sender<DaemonEvent>,
    force: bool,
) {
    let uex_cfg = ctx
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .uex
        .clone();
    if !uex_cfg.enabled {
        send_ack(
            ctx,
            client_tx,
            false,
            "UEX Corp Integration ist deaktiviert (siehe Einstellungen → UEX Corp).",
        );
        return;
    }

    let ctx_bg = ctx.clone();
    let tx_bg = client_tx.clone();
    thread::spawn(move || {
        let res = {
            let mut uex = ctx_bg.uex.lock().unwrap_or_else(|e| e.into_inner());
            uex.refresh_core(&uex_cfg, force)
        };
        ctx_bg.broadcast_uex_status();
        match res {
            Ok(warnings) => {
                let snap = ctx_bg
                    .uex
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .status_snapshot(&uex_cfg);
                let warn_note = if warnings.is_empty() {
                    String::new()
                } else {
                    format!(" (Hinweise: {})", warnings.join("; "))
                };
                send_ack(
                    &ctx_bg,
                    &tx_bg,
                    true,
                    format!(
                        "UEX synchronisiert: {} Commodities, {} Terminals, {} Schiffe, {} Marktpreise.{warn_note}",
                        snap.commodities_count,
                        snap.terminals_count,
                        snap.vehicles_count,
                        snap.commodity_prices_count
                    ),
                );
            }
            Err(e) => send_ack(&ctx_bg, &tx_bg, false, format!("UEX-Sync fehlgeschlagen: {e:#}")),
        }
    });
}

pub(super) fn handle_uex_clear_cache(
    ctx: &Arc<DaemonCtx>,
    client_tx: &mpsc::Sender<DaemonEvent>,
) {
    ctx.uex
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear_cache();
    *ctx.last_uex_result
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    ctx.broadcast_uex_status();
    send_ack(ctx, client_tx, true, "UEX-Cache vollständig geleert.");
}

pub(super) fn handle_uex_find_routes(
    ctx: &Arc<DaemonCtx>,
    client_tx: &mpsc::Sender<DaemonEvent>,
    params: RouteSearchParams,
) {
    let uex_cfg = ctx
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .uex
        .clone();
    if !uex_cfg.enabled {
        send_ack(ctx, client_tx, false, "UEX Corp Integration ist deaktiviert.");
        return;
    }
    let state = ctx
        .parser
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .state
        .clone();

    let ctx_bg = ctx.clone();
    let tx_bg = client_tx.clone();
    thread::spawn(move || {
        let res = {
            let mut uex = ctx_bg.uex.lock().unwrap_or_else(|e| e.into_inner());
            uex.find_trade_routes(&uex_cfg, &state, &params, "gui")
        };
        match res {
            Ok(qr) => {
                let summary = qr.summary.clone();
                ctx_bg.publish_uex_result(qr);
                send_ack(&ctx_bg, &tx_bg, true, summary);
            }
            Err(e) => {
                ctx_bg.broadcast_uex_status();
                send_ack(
                    &ctx_bg,
                    &tx_bg,
                    false,
                    format!("UEX-Routensuche fehlgeschlagen: {e:#}"),
                );
            }
        }
    });
}

pub(super) fn handle_uex_search_prices(
    ctx: &Arc<DaemonCtx>,
    client_tx: &mpsc::Sender<DaemonEvent>,
    params: PriceSearchParams,
) {
    let uex_cfg = ctx
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .uex
        .clone();
    if !uex_cfg.enabled {
        send_ack(ctx, client_tx, false, "UEX Corp Integration ist deaktiviert.");
        return;
    }

    let ctx_bg = ctx.clone();
    let tx_bg = client_tx.clone();
    thread::spawn(move || {
        let res = {
            let mut uex = ctx_bg.uex.lock().unwrap_or_else(|e| e.into_inner());
            uex.search_prices(&uex_cfg, &params, "gui")
        };
        match res {
            Ok(qr) => {
                let summary = qr.summary.clone();
                ctx_bg.publish_uex_result(qr);
                send_ack(&ctx_bg, &tx_bg, true, summary);
            }
            Err(e) => {
                ctx_bg.broadcast_uex_status();
                send_ack(
                    &ctx_bg,
                    &tx_bg,
                    false,
                    format!("UEX-Preissuche fehlgeschlagen: {e:#}"),
                );
            }
        }
    });
}
