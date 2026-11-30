//! Shadow-Monarch Cockpit color palette, egui visuals, and reusable UI primitives.

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};

// ---------------------------------------------------------------------------
// Shadow-Monarch Cockpit Color Palette
// ---------------------------------------------------------------------------

pub(super) const BG_DEEP: Color32 = Color32::from_rgb(0x0B, 0x0B, 0x14);
pub(super) const BG_CARD: Color32 = Color32::from_rgb(0x13, 0x13, 0x22);
pub(super) const BG_ELEVATED: Color32 = Color32::from_rgb(0x1B, 0x1B, 0x30);
pub(super) const BG_HOVER: Color32 = Color32::from_rgb(0x25, 0x25, 0x44);
pub(super) const BG_WELL: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x1B);
pub(super) const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x2B, 0x28, 0x48);

pub(super) const ACCENT_VIOLET: Color32 = Color32::from_rgb(0x7C, 0x4D, 0xFF);
pub(super) const ACCENT_INDIGO: Color32 = Color32::from_rgb(0x5E, 0x35, 0xB1);
pub(super) const ACCENT_CYAN: Color32 = Color32::from_rgb(0x26, 0xC6, 0xDA);
pub(super) const COLOR_EMERALD: Color32 = Color32::from_rgb(0x4C, 0xAF, 0x50);
pub(super) const COLOR_AMBER: Color32 = Color32::from_rgb(0xFF, 0xB3, 0x00);
pub(super) const COLOR_RED: Color32 = Color32::from_rgb(0xEF, 0x53, 0x50);

pub(super) const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xEA, 0xEA, 0xF5);
pub(super) const TEXT_MUTED: Color32 = Color32::from_rgb(0x9A, 0x9A, 0xB8);
pub(super) const TEXT_DEBUG: Color32 = Color32::from_rgb(0xA7, 0x8B, 0xFA);

pub(super) const DEFAULT_PRON_SAMPLE: &str = "Deine Drake Vulture hat 14 SCU RMC bei CRU-L4 wegen Salvage-Desync verloren – 42k aUEC futsch, dann CTD in 4.10.0.";
pub(super) const MAX_CHAT_ENTRIES: usize = 500;
pub(super) const MAX_DEBUG_LOGS: usize = 1000;
pub(super) const MAX_PAUSED_LOGS: usize = 500;


// ---------------------------------------------------------------------------
// Theme Configuration
// ---------------------------------------------------------------------------

pub(super) fn apply_shadow_monarch_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();

    visuals.panel_fill = BG_DEEP;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_WELL;
    visuals.faint_bg_color = BG_ELEVATED;
    visuals.code_bg_color = BG_WELL;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.selection.bg_fill = ACCENT_INDIGO;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.hyperlink_color = ACCENT_CYAN;
    visuals.warn_fg_color = COLOR_AMBER;
    visuals.error_fg_color = COLOR_RED;

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_VIOLET);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = ACCENT_INDIGO;
    visuals.widgets.active.weak_bg_fill = ACCENT_INDIGO;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_VIOLET);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.widgets.open.bg_fill = BG_HOVER;
    visuals.widgets.open.weak_bg_fill = BG_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT_VIOLET);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = Margin::same(12);
    style.spacing.indent = 16.0;
    style.interaction.tooltip_delay = 0.35;

    ctx.set_style(style);
}

// ---------------------------------------------------------------------------
// UI Helper Primitives
// ---------------------------------------------------------------------------

pub(super) fn card_frame() -> egui::Frame {
    egui::Frame::default()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
}

pub(super) fn tinted_card(fill: Color32, border: Color32) -> egui::Frame {
    egui::Frame::default()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
}

pub(super) fn color_alpha(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

pub(super) fn pill_badge(ui: &mut egui::Ui, text: &str, accent: Color32) -> egui::Response {
    let inner = egui::Frame::default()
        .fill(color_alpha(accent, 34))
        .stroke(Stroke::new(1.0_f32, color_alpha(accent, 140)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(accent));
        });
    inner.response
}

pub(super) fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(14.0).strong().color(ACCENT_CYAN));
    ui.add_space(2.0);
}

pub(super) fn kv_line(ui: &mut egui::Ui, label: &str, value: &str, value_color: Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(label).size(12.0).color(TEXT_MUTED));
        ui.label(RichText::new(value).size(12.5).strong().color(value_color));
    });
}

pub(super) fn accent_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(ACCENT_INDIGO)
        .stroke(Stroke::new(1.0_f32, ACCENT_VIOLET))
        .corner_radius(CornerRadius::same(6))
}

pub(super) fn danger_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(Color32::from_rgb(0x8E, 0x24, 0x24))
        .stroke(Stroke::new(1.0_f32, COLOR_RED))
        .corner_radius(CornerRadius::same(6))
}

pub(super) fn subtle_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(TEXT_PRIMARY))
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(6))
}

