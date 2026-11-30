//! Multi-client broadcast hub and non-reentrant tracing log capture layer.

use crate::ipc::{DaemonEvent, DebugLogEntry};
use chrono::Local;
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use tracing::Level;
use tracing_subscriber::Layer;

const MAX_DEBUG_LOGS: usize = 500;

thread_local! {
    static IN_TRACE_LAYER: Cell<bool> = const { Cell::new(false) };
}

struct TraceReentrancyGuard;

impl Drop for TraceReentrancyGuard {
    fn drop(&mut self) {
        IN_TRACE_LAYER.with(|flag| flag.set(false));
    }
}

pub(super) struct ClientHub {
    next_id: AtomicU64,
    clients: Mutex<Vec<(u64, mpsc::Sender<DaemonEvent>)>>,
    pub(super) ipc_rx_count: AtomicU64,
    pub(super) ipc_tx_count: AtomicU64,
}

impl ClientHub {
    pub(super) fn new() -> Self {
        Self {
            next_id: AtomicU64::new(0),
            clients: Mutex::new(Vec::new()),
            ipc_rx_count: AtomicU64::new(0),
            ipc_tx_count: AtomicU64::new(0),
        }
    }

    pub(super) fn next_client_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(super) fn add_client(&self, id: u64, tx: mpsc::Sender<DaemonEvent>) {
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        guard.push((id, tx));
    }

    pub(super) fn remove_client(&self, id: u64) -> bool {
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        let before = guard.len();
        guard.retain(|(cid, _)| *cid != id);
        guard.len() < before
    }

    pub(super) fn client_count(&self) -> usize {
        self.clients.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Sends an event to a single client channel. NEVER emits `tracing::*`.
    pub(super) fn send_to(&self, tx: &mpsc::Sender<DaemonEvent>, event: DaemonEvent) -> bool {
        if tx.send(event).is_ok() {
            self.ipc_tx_count.fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// Broadcasts an event to all connected clients, silently pruning dead channels.
    /// Strictly NEVER calls `tracing::*` to guarantee zero tracing-layer recursion.
    pub(super) fn broadcast(&self, event: DaemonEvent) {
        let mut guard = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        let mut sent = 0u64;
        guard.retain(|(_, tx)| {
            if tx.send(event.clone()).is_ok() {
                sent += 1;
                true
            } else {
                false
            }
        });
        if sent > 0 {
            self.ipc_tx_count.fetch_add(sent, Ordering::Relaxed);
        }
    }
}

pub(super) struct DebugLogStore {
    entries: Mutex<VecDeque<DebugLogEntry>>,
    hub: Arc<ClientHub>,
}

impl DebugLogStore {
    pub(super) fn new(hub: Arc<ClientHub>) -> Self {
        Self {
            entries: Mutex::new(VecDeque::with_capacity(MAX_DEBUG_LOGS)),
            hub,
        }
    }

    pub(super) fn push(&self, entry: DebugLogEntry) {
        {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            while guard.len() >= MAX_DEBUG_LOGS {
                guard.pop_front();
            }
            guard.push_back(entry.clone());
        }
        self.hub.broadcast(DaemonEvent::DebugLogAdded { entry });
    }

    pub(super) fn snapshot(&self) -> Vec<DebugLogEntry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub(super) fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.hub.broadcast(DaemonEvent::DebugLogsCleared);
    }
}

struct FieldVisitor {
    message: String,
    fields: Vec<String>,
}

impl FieldVisitor {
    pub(super) fn new() -> Self {
        Self {
            message: String::new(),
            fields: Vec::new(),
        }
    }

    fn finish(self) -> String {
        if self.message.is_empty() {
            self.fields.join(", ")
        } else if self.fields.is_empty() {
            self.message
        } else {
            format!("{} ({})", self.message, self.fields.join(", "))
        }
    }
}

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.fields.push(format!("{}={value:?}", field.name()));
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.fields.push(format!("{}={value}", field.name()));
        }
    }
}

pub(super) struct DaemonTracingLayer {
    pub(super) store: Arc<DebugLogStore>,
}

impl<S: tracing::Subscriber> Layer<S> for DaemonTracingLayer {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let level = *event.metadata().level();
        if !matches!(
            level,
            Level::ERROR | Level::WARN | Level::INFO | Level::DEBUG
        ) {
            return;
        }

        let already_inside = IN_TRACE_LAYER.with(|flag| {
            if flag.get() {
                true
            } else {
                flag.set(true);
                false
            }
        });
        if already_inside {
            return;
        }
        let _guard = TraceReentrancyGuard;

        let mut visitor = FieldVisitor::new();
        event.record(&mut visitor);
        let entry = DebugLogEntry {
            ts: Local::now().format("%H:%M:%S%.3f").to_string(),
            level: level.as_str().to_string(),
            target: event.metadata().target().to_string(),
            message: visitor.finish(),
        };
        self.store.push(entry);
    }
}
