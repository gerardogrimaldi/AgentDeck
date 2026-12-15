//! Built-in dark look. Milestone 4 replaces these constants with theme files
//! (Documents\AgentDeck\themes\*.toml) and a live theme editor.

use eframe::egui::{self, Color32};

pub const BG: Color32 = Color32::from_rgb(0x0F, 0x11, 0x17);
pub const BG_ALT: Color32 = Color32::from_rgb(0x16, 0x19, 0x25);
pub const CARD: Color32 = Color32::from_rgb(0x1C, 0x20, 0x30);
pub const BORDER: Color32 = Color32::from_rgb(0x2A, 0x2F, 0x45);
pub const HOVER: Color32 = Color32::from_rgb(0x20, 0x24, 0x36);
pub const SELECTED: Color32 = Color32::from_rgb(0x2A, 0x2F, 0x4A);
pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xE8, 0xF0);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xB8, 0xBD, 0xD0);
pub const MUTED: Color32 = Color32::from_rgb(0x8A, 0x90, 0xA8);
pub const ACCENT: Color32 = Color32::from_rgb(0x8B, 0x7C, 0xF6);
pub const RUNNING: Color32 = Color32::from_rgb(0x3D, 0xDC, 0x97);
pub const WAITING: Color32 = Color32::from_rgb(0xF5, 0xC0, 0x4A);
pub const STOPPED: Color32 = Color32::from_rgb(0x4A, 0x50, 0x68);
pub const FAILED: Color32 = Color32::from_rgb(0xFF, 0x5C, 0x7A);

pub fn apply(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = BG_ALT;
        v.extreme_bg_color = Color32::from_rgb(0x0B, 0x0D, 0x12);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
        v.hyperlink_color = ACCENT;
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x25, 0x2A, 0x3D);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x30, 0x36, 0x50);
        v.widgets.active.weak_bg_fill = ACCENT.gamma_multiply(0.6);
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
    });
}

/// "#RRGGBB" / "#RRGGBBAA" → color.
pub fn hex(s: Option<&str>) -> Option<Color32> {
    let h = s?.strip_prefix('#')?;
    let b = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    match h.len() {
        6 => Some(Color32::from_rgb(b(0)?, b(2)?, b(4)?)),
        8 => Some(Color32::from_rgba_unmultiplied(b(0)?, b(2)?, b(4)?, b(6)?)),
        _ => None,
    }
}

pub fn darken(c: Color32) -> Color32 {
    Color32::from_rgb(
        (c.r() as f32 * 0.45) as u8,
        (c.g() as f32 * 0.45) as u8,
        (c.b() as f32 * 0.45) as u8,
    )
}
