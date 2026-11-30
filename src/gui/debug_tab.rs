//! Debug tab (0-FPS Zero-Idle proof, Event/Log Injector, Pipeline Inspector, Live Logs).

use super::theme::*;
use super::{CockpitApp, LogLevelFilter};
use crate::ipc::ClientCommand;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

// ---------------------------------------------------------------------------
// Tab 6: Debug (Zero-Idle Proof, Event Injector, Pipeline Inspector, Logs)
// ---------------------------------------------------------------------------

impl CockpitApp {
    pub(super) fn render_debug_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical()
            .id_salt("debug_tab_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Status & Zero-Idle Proof Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_title(ui, "Daemon-Status & 0-FPS Zero-Idle-Beweis");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(self.connected, danger_button("Daemon beenden"))
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::ShutdownDaemon);
                            }
                            if ui
                                .add_enabled(
                                    self.connected,
                                    subtle_button("Snapshot aktualisieren"),
                                )
                                .clicked()
                            {
                                self.send_cmd(ClientCommand::RequestSnapshot);
                            }
                        });
                    });
                    ui.add_space(6.0);

                    // Prominent GUI-Repaint-Zähler Box
                    tinted_card(
                        color_alpha(ACCENT_VIOLET, 26),
                        color_alpha(ACCENT_VIOLET, 160),
                    )
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("GUI-Repaint-Zähler:")
                                    .size(14.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(format!("{}", self.rendered_frames))
                                    .size(20.0)
                                    .strong()
                                    .monospace()
                                    .color(ACCENT_CYAN),
                            );
                            ui.label(
                                RichText::new(
                                    "(Maus stillhalten: Zähler friert komplett ein → 0 FPS / 0% Idle-Renderlast, Repaint nur bei IPC-Event)",
                                )
                                .size(12.0)
                                .color(TEXT_MUTED),
                            );
                        });
                    });

                    ui.add_space(8.0);

                    let sock_display = if self.debug.socket_path.is_empty() {
                        self.socket_path.display().to_string()
                    } else {
                        self.debug.socket_path.clone()
                    };
                    let started_display = if self.debug.started_at.is_empty() {
                        "—"
                    } else {
                        self.debug.started_at.as_str()
                    };

                    egui::Grid::new("debug_status_grid")
                        .num_columns(4)
                        .spacing([18.0, 6.0])
                        .min_col_width(120.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Socket-Pfad:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(sock_display)
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(RichText::new("Verbindung:").color(TEXT_MUTED));
                            if self.connected {
                                pill_badge(ui, "Verbunden", COLOR_EMERALD);
                            } else {
                                pill_badge(ui, "Getrennt", COLOR_RED);
                            }
                            ui.end_row();

                            ui.label(RichText::new("Daemon-PID:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(if self.debug.daemon_pid > 0 {
                                    self.debug.daemon_pid.to_string()
                                } else {
                                    "—".to_string()
                                })
                                .monospace()
                                .color(ACCENT_CYAN),
                            );
                            ui.label(RichText::new("Gestartet am (statisch):").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(started_display)
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Verbundene Clients:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(format!("{}", self.debug.connected_clients))
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(RichText::new("IPC RX / TX:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(format!(
                                    "{} RX / {} TX",
                                    self.debug.ipc_rx_count, self.debug.ipc_tx_count
                                ))
                                .monospace()
                                .color(ACCENT_CYAN),
                            );
                            ui.end_row();

                            ui.label(RichText::new("Log-Zeilen geparst:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(format!("{}", self.debug.parsed_lines))
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(RichText::new("Events erkannt:").color(TEXT_MUTED));
                            ui.label(
                                RichText::new(format!("{}", self.debug.matched_events))
                                    .monospace()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.end_row();
                        });
                });

                ui.add_space(10.0);

                // 2. Event- & Logzeilen-Injektor Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Event- & Logzeilen-Injektor");
                    ui.add_space(4.0);

                    let mut inject_now = false;
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 135.0).max(200.0);
                        let resp = ui.add_enabled(
                            self.connected,
                            egui::TextEdit::singleline(&mut self.debug_inject_line)
                                .hint_text("Beliebige rohe Star-Citizen Game.log-Zeile eingeben…")
                                .font(egui::TextStyle::Monospace)
                                .desired_width(width),
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            inject_now = true;
                        }
                        if ui
                            .add_enabled(
                                self.connected && !self.debug_inject_line.trim().is_empty(),
                                accent_button("Zeile injizieren"),
                            )
                            .clicked()
                        {
                            inject_now = true;
                        }
                    });
                    if inject_now {
                        let line = self.debug_inject_line.trim().to_string();
                        if !line.is_empty() {
                            self.debug_inject_line.clear();
                            self.send_cmd(ClientCommand::InjectLogLine { line });
                        }
                    }

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("1-Klick-Szenarien:")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(4.0);

                    let scenarios = [
                        ("Contract Accepted", "contract_accepted"),
                        ("3× Salvage-Drop", "salvage_burst"),
                        ("Contract Complete → Salvage-Reset", "contract_complete"),
                        ("Backspace-Respawn", "respawn"),
                        ("CIG Game Crash → Full Reset", "crash"),
                        ("Session Reset", "session_reset"),
                    ];
                    let mut chosen: Option<&str> = None;
                    ui.horizontal_wrapped(|ui| {
                        for (label, id) in scenarios {
                            if ui
                                .add_enabled(self.connected, subtle_button(label))
                                .clicked()
                            {
                                chosen = Some(id);
                            }
                        }
                    });
                    if let Some(scenario) = chosen {
                        self.send_cmd(ClientCommand::TriggerScenario {
                            scenario: scenario.to_string(),
                        });
                    }
                });

                ui.add_space(10.0);

                // 3. Pipeline-Inspektor (3 CollapsingHeaders)
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_title(ui, "Pipeline-Inspektor");
                    ui.add_space(4.0);

                    // 3a. Letzter Gemini-Aufruf
                    egui::CollapsingHeader::new(
                        RichText::new("Letzter Gemini-Aufruf")
                            .strong()
                            .color(TEXT_PRIMARY),
                    )
                    .id_salt("debug_pipeline_gemini")
                    .default_open(false)
                    .show(ui, |ui| {
                        let brain = &self.debug.brain;
                        ui.horizontal_wrapped(|ui| {
                            pill_badge(
                                ui,
                                &format!(
                                    "Modell: {}",
                                    if brain.last_model.is_empty() {
                                        "—"
                                    } else {
                                        &brain.last_model
                                    }
                                ),
                                ACCENT_CYAN,
                            );
                            pill_badge(
                                ui,
                                &format!("Latenz: {} ms", brain.last_latency_ms),
                                ACCENT_VIOLET,
                            );
                            pill_badge(
                                ui,
                                &format!("History-Turns: {}", brain.history_turns),
                                TEXT_MUTED,
                            );
                            if !brain.last_tool_calls.is_empty() {
                                pill_badge(
                                    ui,
                                    &format!("Tools: {}", brain.last_tool_calls),
                                    COLOR_EMERALD,
                                );
                            }
                        });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Gesendeter Telemetrie-Prompt")
                                    .size(12.0)
                                    .strong()
                                    .color(TEXT_MUTED),
                            );
                            if ui.small_button("Kopieren").clicked() {
                                ctx.copy_text(brain.last_prompt_context.clone());
                            }
                        });
                        let mut prompt_ro: &str = if brain.last_prompt_context.is_empty() {
                            "(noch kein Aufruf)"
                        } else {
                            brain.last_prompt_context.as_str()
                        };
                        egui::ScrollArea::vertical()
                            .id_salt("debug_gemini_prompt_scroll")
                            .max_height(150.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut prompt_ro)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY),
                                );
                            });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Roh-JSON-Antwort")
                                    .size(12.0)
                                    .strong()
                                    .color(TEXT_MUTED),
                            );
                            if ui.small_button("Kopieren").clicked() {
                                ctx.copy_text(brain.last_raw_response.clone());
                            }
                        });
                        let mut raw_ro: &str = if brain.last_raw_response.is_empty() {
                            "(noch keine Antwort)"
                        } else {
                            brain.last_raw_response.as_str()
                        };
                        egui::ScrollArea::vertical()
                            .id_salt("debug_gemini_raw_scroll")
                            .max_height(120.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut raw_ro)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                    });

                    ui.separator();

                    // 3b. Letzte TTS-Synthese
                    egui::CollapsingHeader::new(
                        RichText::new("Letzte TTS-Synthese")
                            .strong()
                            .color(TEXT_PRIMARY),
                    )
                    .id_salt("debug_pipeline_tts")
                    .default_open(false)
                    .show(ui, |ui| {
                        kv_line(
                            ui,
                            "Originaltext:",
                            if self.debug.last_tts_original.is_empty() {
                                "—"
                            } else {
                                &self.debug.last_tts_original
                            },
                            TEXT_PRIMARY,
                        );
                        kv_line(
                            ui,
                            "Normalisierter TTS-Text:",
                            if self.debug.last_tts_normalized.is_empty() {
                                "—"
                            } else {
                                &self.debug.last_tts_normalized
                            },
                            ACCENT_CYAN,
                        );
                        ui.add_space(6.0);

                        if let Some(m) = &self.debug.last_tts_metrics {
                            let realtime_x = if m.rtf > 0.0 {
                                format!("{:.2}× Echtzeit", 1.0 / m.rtf)
                            } else {
                                "—".to_string()
                            };
                            ui.horizontal_wrapped(|ui| {
                                pill_badge(ui, &format!("TTFA: {} ms", m.ttfa_ms), ACCENT_CYAN);
                                pill_badge(
                                    ui,
                                    &format!("Gesamt: {} ms", m.total_ms),
                                    ACCENT_VIOLET,
                                );
                                pill_badge(
                                    ui,
                                    &format!("Audio: {} ms", m.audio_ms),
                                    COLOR_EMERALD,
                                );
                                pill_badge(
                                    ui,
                                    &format!("RTF: {:.2} ({realtime_x})", m.rtf),
                                    if m.rtf <= 1.0 {
                                        COLOR_EMERALD
                                    } else {
                                        COLOR_AMBER
                                    },
                                );
                                pill_badge(
                                    ui,
                                    &format!("Chunks: {} · {} Hz", m.chunks, m.sample_rate),
                                    TEXT_MUTED,
                                );
                            });
                        } else {
                            ui.label(
                                RichText::new("Noch keine TTS-Synthese-Metriken vorhanden.")
                                    .color(TEXT_MUTED),
                            );
                        }
                    });

                    ui.separator();

                    // 3c. Roher ShipState (JSON)
                    egui::CollapsingHeader::new(
                        RichText::new("Roher ShipState (JSON)")
                            .strong()
                            .color(TEXT_PRIMARY),
                    )
                    .id_salt("debug_pipeline_shipstate")
                    .default_open(false)
                    .show(ui, |ui| {
                        let json_pretty = serde_json::to_string_pretty(&self.state)
                            .unwrap_or_else(|e| format!("JSON-Fehler: {e}"));
                        if ui.small_button("JSON kopieren").clicked() {
                            ctx.copy_text(json_pretty.clone());
                        }
                        ui.add_space(4.0);
                        let mut ro: &str = &json_pretty;
                        egui::ScrollArea::vertical()
                            .id_salt("debug_shipstate_json_scroll")
                            .max_height(220.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut ro)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                    });
                });

                ui.add_space(10.0);

                // 4. Live-Daemon-Logstream Card
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_title(ui, "Live-Daemon-Logstream");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(self.connected, subtle_button("Leeren"))
                                .clicked()
                            {
                                self.debug_logs.clear();
                                self.paused_debug_logs.clear();
                                self.send_cmd(ClientCommand::ClearDebugLogs);
                            }

                            if ui.add(subtle_button("Kopieren")).clicked() {
                                let needle = self.debug_log_filter.trim().to_lowercase();
                                let dumped: String = self
                                    .debug_logs
                                    .iter()
                                    .filter(|e| {
                                        self.debug_log_level.matches(&e.level)
                                            && (needle.is_empty()
                                                || e.target.to_lowercase().contains(&needle)
                                                || e.message.to_lowercase().contains(&needle))
                                    })
                                    .map(|e| {
                                        format!(
                                            "{} [{}] {}: {}",
                                            e.ts, e.level, e.target, e.message
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                ctx.copy_text(dumped);
                                self.last_ack = Some((
                                    true,
                                    "Gefilterte Daemon-Logs in die Zwischenablage kopiert.".into(),
                                ));
                            }
                        });
                    });
                    ui.add_space(4.0);

                    // Controls bar (level pills + filter + pause)
                    ui.horizontal_wrapped(|ui| {
                        for lvl in [
                            LogLevelFilter::All,
                            LogLevelFilter::Debug,
                            LogLevelFilter::Info,
                            LogLevelFilter::Warn,
                            LogLevelFilter::Error,
                        ] {
                            let selected = self.debug_log_level == lvl;
                            let btn = egui::Button::new(
                                RichText::new(lvl.label()).size(11.5).strong().color(
                                    if selected {
                                        Color32::WHITE
                                    } else {
                                        TEXT_MUTED
                                    },
                                ),
                            )
                            .fill(if selected { ACCENT_INDIGO } else { BG_ELEVATED })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected {
                                    ACCENT_VIOLET
                                } else {
                                    BORDER_SUBTLE
                                },
                            ))
                            .corner_radius(CornerRadius::same(5));
                            if ui.add(btn).clicked() {
                                self.debug_log_level = lvl;
                            }
                        }

                        ui.add_space(6.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.debug_log_filter)
                                .hint_text("Modul oder Text filtern…")
                                .desired_width(220.0),
                        );

                        let pause_label = if self.debug_logs_paused
                            && !self.paused_debug_logs.is_empty()
                        {
                            format!("Pausiert (+{})", self.paused_debug_logs.len())
                        } else {
                            "Pausiert".to_string()
                        };
                        if ui
                            .checkbox(&mut self.debug_logs_paused, pause_label)
                            .changed()
                            && !self.debug_logs_paused
                        {
                            while let Some(buffered) = self.paused_debug_logs.pop_front() {
                                self.push_debug_log(buffered);
                            }
                        }
                    });

                    ui.add_space(6.0);

                    let needle = self.debug_log_filter.trim().to_lowercase();
                    tinted_card(BG_WELL, BORDER_SUBTLE).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .id_salt("debug_logstream_scroll")
                            .min_scrolled_height(220.0)
                            .max_height(340.0)
                            .stick_to_bottom(!self.debug_logs_paused)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let mut shown = 0usize;
                                for entry in &self.debug_logs {
                                    if !self.debug_log_level.matches(&entry.level) {
                                        continue;
                                    }
                                    if !needle.is_empty()
                                        && !entry.target.to_lowercase().contains(&needle)
                                        && !entry.message.to_lowercase().contains(&needle)
                                    {
                                        continue;
                                    }
                                    shown += 1;
                                    let lvl_color = match entry.level.trim().to_uppercase().as_str()
                                    {
                                        "ERROR" => COLOR_RED,
                                        "WARN" | "WARNING" => COLOR_AMBER,
                                        "INFO" => ACCENT_CYAN,
                                        "DEBUG" => TEXT_DEBUG,
                                        _ => TEXT_MUTED,
                                    };
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.label(
                                            RichText::new(&entry.ts)
                                                .size(11.5)
                                                .monospace()
                                                .color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            RichText::new(format!("[{:5}]", entry.level))
                                                .size(11.5)
                                                .monospace()
                                                .strong()
                                                .color(lvl_color),
                                        );
                                        ui.label(
                                            RichText::new(&entry.target)
                                                .size(11.5)
                                                .monospace()
                                                .color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            RichText::new(&entry.message)
                                                .size(12.0)
                                                .monospace()
                                                .color(TEXT_PRIMARY),
                                        );
                                    });
                                }
                                if shown == 0 {
                                    ui.label(
                                        RichText::new(
                                            "Keine Log-Einträge für den aktuellen Filter.",
                                        )
                                        .monospace()
                                        .color(TEXT_MUTED),
                                    );
                                }
                            });
                    });
                });
            });
    }
}
