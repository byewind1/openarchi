//! Centralized dark theme tokens, contrast helpers, and tabular numeric formatting.
#![allow(dead_code)]

use eframe::egui::{Align, Color32, FontId, Layout, RichText, Ui};

// Surface hierarchy
pub const CHROME: Color32 = Color32::from_rgb(33, 36, 39);
pub const PANEL: Color32 = Color32::from_rgb(45, 48, 51);
pub const PANEL_ALT: Color32 = Color32::from_rgb(56, 60, 64);
pub const SURFACE_INPUT: Color32 = Color32::from_rgb(36, 40, 44);
pub const PAPER: Color32 = Color32::from_rgb(250, 250, 248);

// Borders and strokes
pub const BORDER: Color32 = Color32::from_rgb(78, 84, 89);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(66, 71, 76);
pub const STROKE_HAIRLINE: f32 = 1.0;
pub const STROKE_FOCUS: f32 = 1.5;

// Text and interactive states
pub const INK: Color32 = Color32::from_rgb(232, 236, 238);
pub const MUTED: Color32 = Color32::from_rgb(162, 171, 176);
pub const DISABLED_INK: Color32 = Color32::from_rgb(112, 119, 124);
pub const ACCENT: Color32 = Color32::from_rgb(74, 160, 211);
pub const ACCENT_BRIGHT: Color32 = Color32::from_rgb(122, 198, 242);
pub const SELECTED_BG: Color32 = Color32::from_rgb(36, 77, 102);
pub const HOVER_BG: Color32 = Color32::from_rgb(70, 76, 81);
pub const ACTIVE_BG: Color32 = Color32::from_rgb(44, 88, 115);

// Semantic states
pub const SUCCESS: Color32 = Color32::from_rgb(82, 196, 132);
pub const SUCCESS_BG: Color32 = Color32::from_rgb(24, 108, 58);
pub const WARNING: Color32 = Color32::from_rgb(236, 182, 74);
pub const WARNING_BG: Color32 = Color32::from_rgb(126, 76, 16);
pub const ERROR: Color32 = Color32::from_rgb(246, 146, 134);
pub const LOCK: Color32 = Color32::from_rgb(238, 178, 72);
pub const LOCK_BG: Color32 = Color32::from_rgb(96, 68, 22);
pub const BRANCH_BG: Color32 = Color32::from_rgb(94, 62, 18);
pub const BRANCH_FG: Color32 = Color32::from_rgb(252, 220, 148);
pub const BRANCH_ACCENT: Color32 = Color32::from_rgb(242, 188, 78);

// Lightweight floating viewport capsule
pub fn floating_capsule_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(44, 48, 52, 216)
}
pub fn floating_capsule_border() -> Color32 {
    Color32::from_rgba_unmultiplied(128, 138, 145, 110)
}

// Corner radius tiers
pub const RADIUS_SM: u8 = 3;
pub const RADIUS_MD: u8 = 5;
pub const RADIUS_LG: u8 = 8;
pub const RADIUS_PILL: u8 = 12;

// Typography scale
pub const SIZE_MICRO: f32 = 10.0;
pub const SIZE_SMALL: f32 = 11.0;
pub const SIZE_BODY: f32 = 12.5;
pub const SIZE_TITLE: f32 = 14.5;

fn linearize_channel(channel: u8) -> f64 {
    let srgb = f64::from(channel) / 255.0;
    if srgb <= 0.04045 {
        srgb / 12.92
    } else {
        ((srgb + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 2.1 relative luminance for an opaque sRGB color.
pub fn relative_luminance(color: Color32) -> f64 {
    0.2126 * linearize_channel(color.r())
        + 0.7152 * linearize_channel(color.g())
        + 0.0722 * linearize_channel(color.b())
}

/// WCAG 2.1 contrast ratio between two opaque colors (range `1.0..=21.0`).
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Monospace/tabular rich text for aligned numeric metrics and readouts.
pub fn mono_text(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text.into())
        .font(FontId::monospace(size))
        .color(color)
}

pub fn fmt_length_m(value: f64) -> String {
    format!("{value:.3} m")
}

pub fn fmt_angle_deg(value: f64) -> String {
    format!("{value:.1}°")
}

pub fn fmt_area_m2(value: f64) -> String {
    format!("{value:.2} m²")
}

pub fn fmt_ratio(value: f64) -> String {
    format!("{value:.2}")
}

pub fn fmt_percent(value: f64) -> String {
    format!("{:.2}%", value * 100.0)
}

/// Right-aligned tabular numeric cell for two-column grids and ledgers.
pub fn numeric_cell(ui: &mut Ui, text: impl Into<String>, color: Color32) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.label(mono_text(text, SIZE_SMALL, color));
    });
}
