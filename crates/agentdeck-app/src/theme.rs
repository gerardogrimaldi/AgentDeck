//! The active theme at runtime. Every color/size the UI uses comes from here, set from a
//! `agentdeck_core::theme::Theme` (files in Documents\AgentDeck\themes, built-ins, live edits).

use agentdeck_core::theme::{Density, Theme};
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, TextStyle,
};
use std::sync::{Arc, RwLock};

#[derive(Clone, Copy)]
pub struct Pal {
    pub glass: crate::glass::Glass,
    pub bg: Color32,
    pub bg_alt: Color32,
    pub card: Color32,
    pub border: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub running: Color32,
    pub waiting: Color32,
    pub stopped: Color32,
    pub failed: Color32,
    pub radius_panel: f32,
    pub layout: agentdeck_core::theme::Layout,
    pub sidebar_width: f32,
    pub editor_width: f32,
    pub sidebar_row: f32,
    pub dark: bool,
}

static PAL: RwLock<Option<Pal>> = RwLock::new(None);
static FONTS_KEY: RwLock<String> = RwLock::new(String::new());
static BOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The bold font family, when one could be loaded.
pub fn bold_family() -> Option<FontFamily> {
    BOLD.load(std::sync::atomic::Ordering::Relaxed)
        .then(|| FontFamily::Name("bold".into()))
}

/// Console fonts chosen by single panes (registered as extra font families).
static PANE_FONTS: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Pane fonts that were found and loaded (lowercase names).
static PANE_LOADED: RwLock<Vec<String>> = RwLock::new(Vec::new());

fn pane_family_name(name: &str) -> FontFamily {
    FontFamily::Name(format!("pane:{}", name.trim().to_lowercase()).into())
}

/// Font family for a pane's own console font, if it was found and loaded.
pub fn pane_font_family(name: &str) -> Option<FontFamily> {
    let n = name.trim().to_lowercase();
    PANE_LOADED
        .read()
        .ok()
        .filter(|v| v.contains(&n))
        .map(|_| pane_family_name(&n))
}

/// Tell the theme which per-pane console fonts exist; fonts reload only if the list changed.
pub fn set_pane_fonts(ctx: &egui::Context, t: &Theme, mut fonts: Vec<String>) {
    fonts.retain(|f| !f.trim().is_empty());
    fonts.sort();
    fonts.dedup();
    let same = PANE_FONTS.read().map(|v| *v == fonts).unwrap_or(false);
    if !same {
        if let Ok(mut w) = PANE_FONTS.write() {
            *w = fonts;
        }
        apply(ctx, t);
    }
}

pub(crate) fn pal() -> Pal {
    PAL.read()
        .ok()
        .and_then(|p| *p)
        .unwrap_or_else(|| palette_of(&Theme::default()))
}

/// A text size made for the original 14 pt interface, scaled to the interface size now.
pub fn fs(base: f32) -> f32 {
    let ui = UI_SIZE.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0;
    let ui = if ui > 0.0 { ui } else { 16.0 };
    (base * ui / 14.0).round()
}
/// The interface text size now (theme size × density), in hundredths.
static UI_SIZE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Room around the window's edges for the density now, in hundredths.
static ROOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

/// How roomy the window's frame is (1 = comfortable; compact less, spacious more).
pub fn room() -> f32 {
    ROOM.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0
}
/// A margin of the window's frame, scaled to the density.
pub fn m(base: f32) -> i8 {
    (base * room()).round().clamp(0.0, 120.0) as i8
}

pub fn bg_alt() -> Color32 {
    pal().bg_alt
}
/// A console wants a look (badge on its tab and space).
pub fn attention() -> Color32 {
    Color32::from_rgb(0xF9, 0x73, 0x16)
}

/// The outer frame: top bar and sidebars.
pub fn chrome() -> Color32 {
    pal().bg
}
/// The rounded content area that the active tab opens into.
pub fn panel() -> Color32 {
    pal().bg_alt
}
/// Corner radius of the content panel.
pub fn panel_radius() -> f32 {
    (pal().radius_panel * 1.5).clamp(0.0, 16.0)
}
pub fn card() -> Color32 {
    pal().card
}
/// Let toolbar icons brighten the glass without covering the decoration.
pub fn icon_hover() -> Color32 {
    let p = pal();
    if p.glass.enabled {
        p.text.gamma_multiply(p.glass.hover_opacity)
    } else {
        p.hover
    }
}

pub fn hover() -> Color32 {
    pal().hover
}
pub fn selected() -> Color32 {
    pal().selected
}
pub fn text() -> Color32 {
    pal().text
}
pub fn text_dim() -> Color32 {
    pal().text_dim
}
pub fn muted() -> Color32 {
    pal().muted
}
pub fn accent() -> Color32 {
    pal().accent
}
pub fn running() -> Color32 {
    pal().running
}
pub fn waiting() -> Color32 {
    pal().waiting
}
pub fn stopped() -> Color32 {
    pal().stopped
}
pub fn failed() -> Color32 {
    pal().failed
}
pub fn radius() -> f32 {
    pal().radius_panel
}
pub fn sidebar_width() -> f32 {
    pal().sidebar_width
}
pub fn editor_width() -> f32 {
    pal().editor_width
}
pub fn sidebar_row() -> f32 {
    pal().sidebar_row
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

pub fn to_hex(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

fn c(s: &str) -> Color32 {
    hex(Some(s)).unwrap_or(Color32::MAGENTA)
}

/// Tint used for "this space's color" fills: darker on dark themes, lighter on light ones.
pub fn darken(col: Color32) -> Color32 {
    let k = if pal().dark { 0.45 } else { 0.0 };
    if pal().dark {
        Color32::from_rgb(
            (col.r() as f32 * k) as u8,
            (col.g() as f32 * k) as u8,
            (col.b() as f32 * k) as u8,
        )
    } else {
        let mix = |x: u8| (x as f32 + (255.0 - x as f32) * 0.65) as u8;
        Color32::from_rgb(mix(col.r()), mix(col.g()), mix(col.b()))
    }
}

fn with_opacity(col: Color32, o: f32) -> Color32 {
    let [r, g, b, a] = col.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (a as f32 * o) as u8)
}

fn palette_of(t: &Theme) -> Pal {
    let k = &t.colors;
    let o = t.window.opacity.clamp(0.6, 1.0);
    Pal {
        glass: crate::glass::Glass {
            enabled: t.window.glass,
            lights: t.window.christmas_lights,
            decoration: t.window.decoration,
            blink: t.window.blink_lights,
            opacity: t.window.glass_opacity / 100.0,
            brightness: t.window.light_brightness / 100.0,
            hover_opacity: t.window.hover_opacity / 100.0,
            button_opacity: t.window.button_opacity / 100.0,
            card_shadow: t.window.card_shadow / 100.0,
            button_shadow: t.window.button_shadow / 100.0,
            glass_reflection: t.window.glass_reflection / 100.0,
            card_border: t.window.card_border / 100.0,
            button_border: t.window.button_border / 100.0,
            card_glow: t.window.card_glow / 100.0,
            diffusion: t.window.diffusion / 100.0,
        },
        bg: with_opacity(c(&k.bg), o),
        bg_alt: with_opacity(c(&k.bg_alt), o),
        card: with_opacity(c(&k.surface), o),
        border: c(&k.border),
        hover: c(&k.hover),
        selected: c(&k.selected),
        text: c(&k.text),
        text_dim: c(&k.text_dim),
        muted: c(&k.text_muted),
        accent: c(&k.accent),
        running: c(&k.running),
        waiting: c(&k.waiting),
        stopped: c(&k.stopped),
        failed: c(&k.failed),
        radius_panel: t.shape.radius_panel,
        layout: t.layout,
        sidebar_width: t.layout.sidebar_width,
        editor_width: t.layout.editor_width,
        sidebar_row: t.layout.sidebar_row * t.layout.density.factor().max(0.85),
        dark: is_dark(t),
    }
}

/// A dark theme or a light one, from its background (not a setting: it can't disagree with
/// the colors).
pub fn is_dark(t: &Theme) -> bool {
    let b = c(&t.colors.bg);
    let l = 0.2126 * b.r() as f32 + 0.7152 * b.g() as f32 + 0.0722 * b.b() as f32;
    l < 128.0
}

fn cr(r: f32) -> CornerRadius {
    CornerRadius::same(r.clamp(0.0, 255.0) as u8)
}

/// Apply a theme to the whole UI. Cheap to call often; fonts reload only when they change.
pub fn apply(ctx: &egui::Context, t: &Theme) -> Vec<String> {
    let mut notes = Vec::new();
    let p = palette_of(t);
    if let Ok(mut w) = PAL.write() {
        *w = Some(p);
    }
    let k = &t.colors;
    let dark = is_dark(t);
    ctx.set_visuals(if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    });
    let d = t.layout.density.factor();
    let sp = t.layout.spacing * d;
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.dark_mode = dark;
        v.panel_fill = p.bg;
        v.window_fill = p.bg_alt;
        v.faint_bg_color = p.card;
        v.extreme_bg_color = c(&k.input);
        v.override_text_color = Some(p.text);
        v.selection.bg_fill = c(&k.selection);
        v.selection.stroke.color = p.text;
        v.hyperlink_color = p.accent;
        v.window_stroke.color = p.border.gamma_multiply(0.6);
        v.window_stroke.width = t.shape.border_width;
        v.window_corner_radius = cr(t.shape.radius_window);
        v.menu_corner_radius = cr(t.shape.radius_panel);
        v.window_shadow = egui::Shadow {
            offset: [
                t.shape.shadow.offset[0] as i8,
                t.shape.shadow.offset[1] as i8,
            ],
            blur: t.shape.shadow.blur.clamp(0.0, 255.0) as u8,
            spread: 0,
            color: c(&t.shape.shadow.color),
        };
        v.popup_shadow = v.window_shadow;
        let (btn, btn_h) = (c(&k.button), c(&k.button_hover));
        for (w, fill) in [
            (&mut v.widgets.inactive, btn),
            (&mut v.widgets.hovered, btn_h),
            (&mut v.widgets.active, p.accent.gamma_multiply(0.6)),
            (&mut v.widgets.open, btn_h),
        ] {
            w.weak_bg_fill = if p.glass.enabled {
                fill.gamma_multiply(0.78)
            } else {
                fill
            };
            w.bg_fill = fill;
            w.corner_radius = cr(t.shape.radius_button);
            w.fg_stroke.color = p.text;
        }
        if p.glass.enabled {
            let glass = p.glass;
            let hover = crate::glass::wash(p.accent, glass.hover_opacity);
            v.widgets.inactive.weak_bg_fill = p.text.gamma_multiply(glass.button_opacity * 0.22);
            v.widgets.hovered.weak_bg_fill = v.widgets.inactive.weak_bg_fill.blend(hover);
            v.widgets.open.weak_bg_fill = hover;
            v.widgets.active.weak_bg_fill = p.accent.gamma_multiply(0.32);
            v.widgets.hovered.expansion = 0.0;
            v.widgets.active.expansion = 0.0;
            v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
            v.widgets.hovered.bg_stroke = egui::Stroke::NONE;
            v.widgets.active.bg_stroke = egui::Stroke::NONE;
            v.widgets.open.bg_stroke = egui::Stroke::NONE;
        }
        v.widgets.noninteractive.bg_stroke.color = p.border;
        v.widgets.noninteractive.bg_stroke.width = t.shape.border_width;
        v.widgets.noninteractive.fg_stroke.color = p.text_dim;
        v.widgets.noninteractive.corner_radius = cr(t.shape.radius_panel);
        v.widgets.hovered.bg_stroke.color = p.accent.gamma_multiply(0.6);
        s.spacing.item_spacing = egui::vec2(sp, sp);
        s.spacing.button_padding = egui::vec2(14.0 * d, 8.0 * d);
        // a row is as tall as a button really is (its text and padding), so a label and the
        // control beside it share one middle
        let text_row = (t.font.ui.size * t.layout.density.text() * 1.33).ceil();
        s.spacing.interact_size.y = (text_row + 16.0 * d).max(30.0 * d).round();
        // roomy menus and popups, like the window's frame
        s.spacing.menu_margin = egui::Margin::same((12.0 * d) as i8);
        s.spacing.menu_spacing = 6.0 * d;
        s.spacing.window_margin = egui::Margin::same((24.0 * d) as i8);
        s.spacing.icon_spacing = 8.0;
        // fewer lines: no guide line beside indented sections, separators only as spacing
        v.indent_has_left_vline = false;
        v.widgets.noninteractive.bg_stroke.color = p.border.gamma_multiply(0.5);
        // scrollbars sit beside the content instead of floating over buttons
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.bar_inner_margin = 4.0;
        v.popup_shadow = egui::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        if p.glass.enabled {
            // Keep text legible where popups overlap terminal output.
            v.window_fill = p.bg_alt.gamma_multiply(0.90 + 0.10 * p.glass.opacity);
            v.window_stroke = egui::Stroke::NONE;
            v.menu_corner_radius = cr(t.shape.radius_panel.clamp(6., 12.));
            s.spacing.menu_margin = egui::Margin::symmetric((10. * d) as i8, (7. * d) as i8);
            v.popup_shadow = egui::Shadow {
                offset: [0, 4],
                blur: 16,
                spread: 0,
                color: Color32::from_black_alpha((160. * p.glass.card_shadow) as u8),
            };
        }
        let ui = t.font.ui.size * t.layout.density.text();
        UI_SIZE.store((ui * 100.0) as u32, std::sync::atomic::Ordering::Relaxed);
        ROOM.store(
            (t.layout.density.room() * 100.0) as u32,
            std::sync::atomic::Ordering::Relaxed,
        );
        // code-looking text in the app (commands on cards, color codes) follows the interface
        // size; the console size (font.mono.size) only sizes the consoles
        let mono = (ui * 0.93).round();
        s.text_styles = [
            (TextStyle::Small, FontId::proportional((ui * 0.8).round())),
            (TextStyle::Body, FontId::proportional(ui)),
            (TextStyle::Button, FontId::proportional(ui)),
            (
                TextStyle::Heading,
                FontId::proportional(ui * t.font.heading_scale),
            ),
            (TextStyle::Monospace, FontId::monospace(mono)),
        ]
        .into();
    });
    // window zoom was removed from the UI (blurry, fought with the terminal font size)
    ctx.set_zoom_factor(1.0);
    // Ctrl +/- size the terminal font of the space instead of zooming the whole window
    ctx.options_mut(|o| o.zoom_with_keyboard = false);

    // fonts (only when they change: rebuilding the atlas is expensive)
    let pane_fonts = PANE_FONTS.read().map(|v| v.clone()).unwrap_or_default();
    let key = format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}",
        t.font.ui.family, t.font.ui.file, t.font.mono.family, t.font.mono.file, pane_fonts
    );
    let changed = FONTS_KEY.read().map(|k| *k != key).unwrap_or(true);
    if changed {
        let mut defs = FontDefinitions::default();
        // symbols (▸ ⋯ ✎ ■ …) come from the system's symbol font, as a fallback after the
        // theme and built-in fonts; loading only this one keeps memory low
        if let Some(bytes) = system_font(SYMBOL_FONTS) {
            defs.font_data
                .insert("symbols".into(), Arc::new(FontData::from_owned(bytes)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                defs.families.entry(fam).or_default().push("symbols".into());
            }
        }
        // a second face for the few symbols some Linux symbol fonts lack (⎇), and last the
        // built-in console font, which has the arrows (↻ ↑ ↶)
        if let Some(bytes) = system_font(MORE_SYMBOL_FONTS) {
            defs.font_data
                .insert("more-symbols".into(), Arc::new(FontData::from_owned(bytes)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                defs.families
                    .entry(fam)
                    .or_default()
                    .push("more-symbols".into());
            }
        }
        defs.families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("Hack".into());
        for (spec, family, label) in [
            (&t.font.ui, FontFamily::Proportional, "ui"),
            (&t.font.mono, FontFamily::Monospace, "mono"),
        ] {
            let path = spec
                .file
                .as_deref()
                .map(|f| std::path::PathBuf::from(agentdeck_core::util::expand(f)))
                .or_else(|| agentdeck_core::theme::find_font(&spec.family));
            if let Some(path) = path {
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        let name = format!("theme-{label}");
                        defs.font_data
                            .insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
                        defs.families.entry(family).or_default().insert(0, name);
                    }
                    Err(e) => notes.push(format!("font {}: {e}", path.display())),
                }
            } else if (spec.family != "default" && !windows_font_elsewhere(&spec.family))
                || spec.file.is_some()
            {
                notes.push(format!(
                    "font '{}' not found; using the built-in one",
                    spec.family
                ));
            }
        }
        // fonts picked by single panes: their own family, falling back to the console fonts
        let mono_fallback = defs
            .families
            .get(&FontFamily::Monospace)
            .cloned()
            .unwrap_or_default();
        let mut loaded = Vec::new();
        for f in &pane_fonts {
            let Some(path) = agentdeck_core::theme::find_font(f) else {
                notes.push(format!(
                    "font '{f}' not found; that pane uses the console font"
                ));
                continue;
            };
            let family = pane_family_name(f);
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let name = format!("pane-{}", f.to_lowercase());
                    defs.font_data
                        .insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
                    let mut list = vec![name];
                    list.extend(mono_fallback.iter().cloned());
                    defs.families.insert(family, list);
                    loaded.push(f.trim().to_lowercase());
                }
                Err(e) => notes.push(format!("font {}: {e}", path.display())),
            }
        }
        // a bold face for **bold** text (release notes), when the system has one
        let bold_ok = match system_font(BOLD_FONTS) {
            Some(bytes) => {
                defs.font_data
                    .insert("bold".into(), Arc::new(FontData::from_owned(bytes)));
                let mut list = vec!["bold".to_string()];
                list.extend(
                    defs.families
                        .get(&FontFamily::Proportional)
                        .cloned()
                        .unwrap_or_default(),
                );
                defs.families.insert(FontFamily::Name("bold".into()), list);
                true
            }
            None => false,
        };
        BOLD.store(bold_ok, std::sync::atomic::Ordering::Relaxed);
        ctx.set_fonts(defs);
        if let Ok(mut w) = PANE_LOADED.write() {
            *w = loaded;
        }
        if let Ok(mut w) = FONTS_KEY.write() {
            *w = key;
        }
    }
    notes
}

/// Spacing factor for custom layouts.
#[allow(dead_code)]
pub fn density(t: &Theme) -> f32 {
    match t.layout.density {
        Density::Compact => 0.75,
        Density::Comfortable => 1.0,
        Density::Spacious => 1.3,
    }
}

/// Frame for dialogs (settings, palette, close): generous padding, panel radius, soft shadow.
pub fn modal_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(bg_alt())
        .corner_radius(panel_radius().max(10.0))
        .inner_margin(egui::Margin::same(m(28.0)))
        .shadow(egui::Shadow {
            offset: [0, 12],
            blur: 40,
            spread: 0,
            color: Color32::from_black_alpha(140),
        })
}

/// Where each system keeps a font with the symbols the interface uses (▸ ⋯ ✎ ■ …): the
/// first that exists is taken. `%WINDIR%` is filled in.
const SYMBOL_FONTS: &[&str] = &[
    "%WINDIR%\\Fonts\\seguisym.ttf",
    "/System/Library/Fonts/Apple Symbols.ttf",
    "/Library/Fonts/Arial Unicode.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
    "/usr/share/fonts/truetype/ancient-scripts/Symbola_hint.ttf",
];
/// Linux only: a common desktop font with symbols Noto Sans Symbols 2 has not.
const MORE_SYMBOL_FONTS: &[&str] = &["/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf"];
/// A bold face for **bold** text, per system.
const BOLD_FONTS: &[&str] = &[
    "%WINDIR%\\Fonts\\segoeuib.ttf",
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
];

/// A Windows font the built-in themes name (Segoe UI, Consolas…) asked for on Linux or macOS:
/// the built-in font is the right answer there, not an error.
fn windows_font_elsewhere(family: &str) -> bool {
    !cfg!(windows)
        && matches!(
            family.trim().to_lowercase().as_str(),
            "segoe ui"
                | "segoe ui variable"
                | "consolas"
                | "cascadia mono"
                | "cascadia code"
                | "lucida console"
                | "courier new"
        )
}

/// The first of `paths` that can be read.
fn system_font(paths: &[&str]) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    paths
        .iter()
        .filter(|p| cfg!(windows) == p.starts_with("%WINDIR%"))
        .find_map(|p| std::fs::read(p.replace("%WINDIR%", &windir)).ok())
}

/// Inside a menu (⋯, right-click, +, the gear…): egui's menu style pads items by 2 px, so text
/// touches its highlight and rows sit tight. Call first thing in a menu's contents.
pub fn roomy_menu(ui: &mut egui::Ui) {
    let s = ui.spacing_mut();
    s.button_padding = egui::vec2(12.0, 7.0);
    s.item_spacing.y = 3.0;
    ui.set_min_width(190.0);
}
