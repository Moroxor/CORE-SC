//! Settings sub-tabs: LLM Backend (OpenAI/Groq, Ollama, Gemini) & Speech Output (TTS).

use super::super::CockpitApp;
use super::super::theme::*;
use crate::ipc::ClientCommand;
use eframe::egui::{self, RichText};

impl CockpitApp {
    pub(super) fn render_settings_llm(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section_title(ui, "KI-Backend (OpenAI / Groq & Gemini)");
                ui.add_space(8.0);
                if self.config.has_openai_api_key {
                    pill_badge(ui, "OpenAI/Groq: Bereit", COLOR_EMERALD);
                } else {
                    pill_badge(ui, "OpenAI/Groq: Kein Key", TEXT_MUTED);
                }
                if self.config.has_api_key {
                    pill_badge(ui, "Gemini: Bereit", COLOR_EMERALD);
                } else {
                    pill_badge(ui, "Gemini: Kein Key", COLOR_RED);
                }
            });
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Schnell-Presets:").color(TEXT_MUTED));
                if ui.add(subtle_button("Groq (Free · ~200 ms)")).clicked() {
                    self.settings_form.openai_base_url =
                        "https://api.groq.com/openai/v1".to_string();
                    self.settings_form.openai_model = "llama-3.3-70b-versatile".to_string();
                    self.settings_form.openai_stt_model = "whisper-large-v3-turbo".to_string();
                    self.settings_form.llm_provider = "auto".to_string();
                    self.settings_dirty = true;
                }
                if ui.add(subtle_button("Ollama (Lokal)")).clicked() {
                    self.settings_form.openai_base_url = "http://127.0.0.1:11434/v1".to_string();
                    self.settings_form.openai_model = "llama3.1:8b".to_string();
                    self.settings_form.openai_stt_model.clear();
                    self.settings_form.llm_provider = "openai".to_string();
                    self.settings_dirty = true;
                }
                if ui.add(subtle_button("OpenAI")).clicked() {
                    self.settings_form.openai_base_url = "https://api.openai.com/v1".to_string();
                    self.settings_form.openai_model = "gpt-4o-mini".to_string();
                    self.settings_form.openai_stt_model = "whisper-1".to_string();
                    self.settings_form.llm_provider = "auto".to_string();
                    self.settings_dirty = true;
                }
            });

            ui.add_space(6.0);

            egui::Grid::new("settings_llm_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .min_col_width(180.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Bevorzugter Provider").color(TEXT_MUTED));
                    let prov_label = match self.settings_form.llm_provider.as_str() {
                        "openai" => "OpenAI / Groq (Fallback: Gemini)",
                        "gemini" => "Gemini (Fallback: OpenAI / Groq)",
                        _ => "Auto (OpenAI/Groq → Gemini)",
                    };
                    egui::ComboBox::from_id_salt("settings_llm_provider_combo")
                        .selected_text(prov_label)
                        .width(320.0)
                        .show_ui(ui, |ui| {
                            for (val, lbl) in [
                                ("auto", "Auto (OpenAI/Groq → Gemini)"),
                                ("openai", "OpenAI / Groq (Fallback: Gemini)"),
                                ("gemini", "Gemini (Fallback: OpenAI / Groq)"),
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut self.settings_form.llm_provider,
                                        val.to_string(),
                                        lbl,
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("OpenAI / Groq API-Key").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.new_openai_api_key)
                                .password(true)
                                .hint_text("gsk_… / sk-… (leer = unverändert, bei Ollama leer)")
                                .desired_width(420.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("OpenAI / Groq Base URL").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.openai_base_url)
                                .desired_width(420.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("OpenAI / Groq Modell").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.openai_model)
                                .desired_width(340.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Whisper STT-Modell (PTT)").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.openai_stt_model)
                                .hint_text("whisper-large-v3-turbo (leer = Gemini-Audio-Fallback)")
                                .desired_width(340.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Gemini API-Key").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.new_api_key)
                                .password(true)
                                .hint_text("Neuen Gemini-Key setzen (leer = unverändert)")
                                .desired_width(420.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Gemini-Modelle (kommagetrennt)").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings_form.gemini_models_csv)
                                .desired_width(520.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();
                });
        });
    }

    pub(super) fn render_settings_tts(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section_title(ui, "Sprachausgabe (Google Cloud Chirp 3 HD & Pocket TTS)");
                ui.add_space(8.0);
                if self.config.has_google_tts_api_key {
                    pill_badge(ui, "Google Cloud TTS: Bereit", COLOR_EMERALD);
                } else {
                    pill_badge(ui, "Google Cloud TTS: Kein Key", TEXT_MUTED);
                }
                let cap = self
                    .tts
                    .google_char_cap
                    .max(self.config.tts.google_monthly_char_cap);
                let usage_txt = if cap > 0 {
                    let pct = (self.tts.google_chars_used as f64 / cap as f64) * 100.0;
                    format!(
                        "Monat: {} / {} Zeichen ({:.1}%)",
                        self.tts.google_chars_used, cap, pct
                    )
                } else {
                    format!("Monat: {} Zeichen", self.tts.google_chars_used)
                };
                let usage_col = if cap > 0 && self.tts.google_chars_used >= cap {
                    COLOR_RED
                } else if cap > 0 && self.tts.google_chars_used * 10 >= cap * 8 {
                    COLOR_AMBER
                } else {
                    ACCENT_CYAN
                };
                pill_badge(ui, &usage_txt, usage_col);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, subtle_button("TTS-Test abspielen"))
                        .clicked()
                    {
                        self.send_cmd(ClientCommand::SpeakTest {
                            text: "Bordcomputer-Funkcheck! Fahrwerk und Schilde laufen bei fünfundachtzig Prozent — bereit zum Abflug."
                                .to_string(),
                        });
                    }
                });
            });
            ui.add_space(4.0);

            egui::Grid::new("settings_tts_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .min_col_width(180.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Sprachausgabe").color(TEXT_MUTED));
                    if ui
                        .checkbox(&mut self.settings_form.tts_enabled, "Sprachausgabe aktiv")
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("TTS-Backend").color(TEXT_MUTED));
                    let tb_lbl = match self.settings_form.tts_backend.as_str() {
                        "google_cloud" => "Google Cloud TTS (Fallback: Pocket TTS)",
                        "pocket" => "Pocket TTS (100% lokal auf CPU)",
                        _ => "Auto (Google Cloud → Pocket Fallback)",
                    };
                    egui::ComboBox::from_id_salt("settings_tts_backend_combo")
                        .selected_text(tb_lbl)
                        .width(320.0)
                        .show_ui(ui, |ui| {
                            for (val, lbl) in [
                                ("auto", "Auto (Google Cloud → Pocket Fallback)"),
                                ("google_cloud", "Google Cloud TTS (Fallback: Pocket TTS)"),
                                ("pocket", "Pocket TTS (100% lokal auf CPU)"),
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut self.settings_form.tts_backend,
                                        val.to_string(),
                                        lbl,
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("Google Cloud TTS Key").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(
                                &mut self.settings_form.new_google_tts_api_key,
                            )
                            .password(true)
                            .hint_text("Google Cloud API-Key (leer = unverändert; Cloud TTS API aktivieren)")
                            .desired_width(420.0),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Google-Stimme").color(TEXT_MUTED));
                    let gvoice_lbl = crate::tts::google_cloud::display_voice_label(
                        &self.settings_form.tts_google_voice,
                    );
                    egui::ComboBox::from_id_salt("settings_tts_google_voice_combo")
                        .selected_text(gvoice_lbl)
                        .width(340.0)
                        .show_ui(ui, |ui| {
                            for (id, lbl) in crate::tts::google_cloud::GOOGLE_CLOUD_VOICES {
                                if ui
                                    .selectable_value(
                                        &mut self.settings_form.tts_google_voice,
                                        (*id).to_string(),
                                        *lbl,
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("Cloud-Sprechtempo").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(
                                &mut self.settings_form.tts_google_speaking_rate,
                                0.75..=1.40,
                            )
                            .step_by(0.05)
                            .fixed_decimals(2)
                            .text("×"),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Monats-Schutzlimit").color(TEXT_MUTED));
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add(
                                egui::DragValue::new(
                                    &mut self.settings_form.tts_google_monthly_char_cap,
                                )
                                .range(0..=4_000_000)
                                .speed(10_000)
                                .suffix(" Zeichen"),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                        ui.label(
                            RichText::new(
                                "(Free-Tier: 1 Mio. Chirp 3 HD / Neural2 · 4 Mio. WaveNet · bei Limit → Pocket Fallback)",
                            )
                            .size(11.5)
                            .color(TEXT_MUTED),
                        );
                    });
                    ui.end_row();

                    ui.label(RichText::new("Pocket Sprachmodell").color(TEXT_MUTED));
                    egui::ComboBox::from_id_salt("settings_tts_language_combo")
                        .selected_text(&self.settings_form.tts_language)
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for lang in crate::tts::config::available_languages() {
                                if ui
                                    .selectable_value(
                                        &mut self.settings_form.tts_language,
                                        lang.to_string(),
                                        lang,
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("Pocket Stimme").color(TEXT_MUTED));
                    egui::ComboBox::from_id_salt("settings_tts_voice_combo")
                        .selected_text(&self.settings_form.tts_voice)
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for voice in crate::tts::defaults::PREDEFINED_VOICES {
                                if ui
                                    .selectable_value(
                                        &mut self.settings_form.tts_voice,
                                        (*voice).to_string(),
                                        *voice,
                                    )
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("Quantisierung").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.tts_quantize,
                            "INT8-Quantisierung (schneller & weniger RAM)",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("CPU-Threads").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(&mut self.settings_form.tts_threads, 1..=8)
                                .text("Threads"),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Lautstärke").color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(&mut self.settings_form.tts_volume, 0.0..=2.0)
                                .step_by(0.05)
                                .fixed_decimals(2)
                                .text("×"),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();

                    ui.label(RichText::new("Funk-Piepton").color(TEXT_MUTED));
                    if ui
                        .checkbox(
                            &mut self.settings_form.radio_beep,
                            "Kurzen Funk-Bestätigungston vor Sprachausgabe spielen",
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.end_row();
                });
        });
    }
}
