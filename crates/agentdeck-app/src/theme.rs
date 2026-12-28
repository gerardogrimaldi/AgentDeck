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
        s.spacing.interact_size.y = (30.0 * d).max(20.0);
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
        // symbols (▸ ⋯ ✎ ■ …) come from Windows' symbol font, as a fallback after the
        // theme and built-in fonts; loading only this one keeps memory low
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        if let Ok(bytes) = std::fs::read(
            std::path::Path::new(&windir)
                .join("Fonts")
                .join("seguisym.ttf"),
        ) {
            defs.font_data
                .insert("symbols".into(), Arc::new(FontData::from_owned(bytes)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                defs.families.entry(fam).or_default().push("symbols".into());
            }
        }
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
            } else if spec.family != "default" || spec.file.is_some() {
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
        // a bold face for **bold** text (release notes), when Windows has Segoe UI Bold
        let bold_ok = match std::fs::read(
            std::path::Path::new(&windir)
                .join("Fonts")
                .join("segoeuib.ttf"),
        ) {
            Ok(bytes) => {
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
            Err(_) => false,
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

/// Static vector art underneath the workspace. Never requests extra repaints.
pub fn wallpaper(ui: &egui::Ui) {
    use agentdeck_core::theme::Pattern::*;
    use eframe::egui::{vec2, Stroke};
    let l = pal().layout;
    if l.pattern == Plain || l.pattern_strength <= 0. {
        return;
    }
    let rect = ui.max_rect();
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let (w, h) = (rect.width(), rect.height());
    if w < 10. || h < 10. {
        return;
    }
    let at = |x: f32, y: f32| rect.min + vec2(x, y);
    let ink = |v: f32| accent().gamma_multiply(v * l.pattern_strength);
    let line = |a, b, v| {
        p.line_segment([a, b], Stroke::new(1., ink(v)));
    };
    let s = l.pattern_scale.clamp(0.5, 3.);
    match l.pattern {
        Plain => (),
        Orbit => {
            let c = at(w * 0.76, h * 0.64);
            for i in 1..=12 {
                let r = i as f32 * 46. * s;
                p.circle_stroke(c, r, Stroke::new(1., ink(0.56)));
                let a = i as f32 * 2.4;
                p.circle_filled(
                    c + vec2(a.cos(), a.sin()) * r,
                    (3. + i as f32 % 5.) * s,
                    ink(1.),
                );
            }
        }
        Horizon => {
            let y = h * 0.65;
            let r = (h * 0.26 * s).min(w * 0.4);
            for i in 0..48 {
                let t = i as f32 / 48.;
                let dx = r * (1. - (2. * t - 1.).powi(2)).sqrt();
                let yy = y - 2. * r * (1. - t);
                p.line_segment(
                    [at(w * 0.65 - dx, yy), at(w * 0.65 + dx, yy)],
                    Stroke::new(r / 24. * (1. - 0.85 * t), ink(1. - 0.6 * t)),
                );
            }
            for i in -24..=24 {
                line(at(w * 0.65, y), at(w * 0.65 + i as f32 * 90. * s, h), 0.8);
            }
            for i in 0..14 {
                let v = y + (h - y) * (i as f32 / 14.).powi(2);
                line(at(0., v), at(w, v), 0.8);
            }
        }
        Blueprint => {
            let step = 32. * s;
            for i in 0..=(w.max(h) / step) as usize {
                let v = i as f32 * step;
                let a = if i % 5 == 0 { 0.72 } else { 0.26 };
                line(at(v, 0.), at(v, h), a);
                line(at(0., v), at(w, v), a);
            }
        }
        Circuit | Confetti => {
            let step = 86. * s;
            for i in 0..=(w / step) as usize {
                for j in 0..=(h / step) as usize {
                    let seed = ((i * 97 + j * 61 + i * j * 13) % 103) as f32 / 103.;
                    let c = at((i as f32 + seed) * step, (j as f32 + 0.5) * step);
                    if l.pattern == Circuit {
                        let bend = c + vec2(18., -18.) * s;
                        line(c, bend, 0.7);
                        line(bend, bend + vec2(32. * s, 0.), 0.7);
                        p.circle_stroke(c, 3. * s, Stroke::new(1.5, ink(1.)));
                    } else {
                        let col = [accent(), running(), waiting()][(i + j) % 3]
                            .gamma_multiply(l.pattern_strength);
                        let a = seed * std::f32::consts::TAU;
                        p.line_segment(
                            [c, c + vec2(a.sin(), a.cos()) * 10. * s],
                            Stroke::new(4. * s, col),
                        );
                    }
                }
            }
        }
    }
}

/// Fit illustration into empty sidebar space without growing the scroll range.
pub fn scene(ui: &egui::Ui) {
    use agentdeck_core::theme::Scene::*;
    use eframe::egui::{pos2, vec2, Rect, Stroke};
    let art = pal().layout.scene;
    let clip = ui.clip_rect();
    let size = ui
        .available_width()
        .min(clip.bottom() - ui.cursor().top() - 24.)
        .min(360.);
    if size < 104. || art == Off {
        return;
    }
    let k = size / 200.;
    let base = pos2(
        ui.max_rect().center().x - size / 2.,
        clip.bottom() - size - 12.,
    );
    let p = ui.painter_at(Rect::from_min_size(base, vec2(size, size)));
    let at = |x, y| base + vec2(x, y) * k;
    let rgb = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let dot = |x, y, r, c| {
        p.circle_filled(at(x, y), r * k, rgb(c));
    };
    let bar = |x, y, w, h, c| {
        p.rect_filled(Rect::from_min_size(at(x, y), vec2(w, h) * k), 0., rgb(c));
    };
    let line = |x, y, a, b, w, c| {
        p.line_segment([at(x, y), at(a, b)], Stroke::new(w * k, rgb(c)));
    };
    let tri = |x, y, w, h, c| {
        p.add(egui::Shape::convex_polygon(
            vec![at(x - w, y), at(x, y - h), at(x + w, y)],
            rgb(c),
            Stroke::NONE,
        ))
    };
    if matches!(art, Saturn | Skyline | Peaks) {
        for i in 0..45 {
            let x = (i * 79 % 186 + 7) as f32;
            let y = (i * 53 % 128 + 6) as f32;
            dot(x, y, if i % 6 == 0 { 1.4 } else { 0.6 }, 0xFFE3CE);
        }
    }
    match art {
        Skyline => {
            for i in 0..28 {
                let y = i as f32 * 4. - 54.;
                let dx = (3025. - y * y).sqrt();
                bar(
                    100. - dx,
                    88. + y,
                    2. * dx,
                    if i < 14 { 4.1 } else { 2. },
                    if i < 9 {
                        0xFFBB55
                    } else if i < 18 {
                        0xFF616D
                    } else {
                        0xFD2599
                    },
                );
            }
            for i in 0..15 {
                let x = i as f32 * 13.;
                let h = (i * 37 % 53 + 22) as f32;
                bar(x, 158. - h, 14., h, 0x502179);
                bar(x, 158. - h, 2., h, 0xFF4CAA);
            }
            for i in 0..10 {
                let x = i as f32 * 20.;
                let h = (i * 23 % 43 + 21) as f32;
                bar(x, 159. - h, 21., h, 0x180E36);
                for j in 0..4 {
                    bar(x + 3., 162. - h + j as f32 * 4., 9., 1., 0x51EFFB);
                }
            }
            for i in 0..10 {
                let x = i as f32 * 22.;
                line(100., 158., x, 200., 0.7, 0x913698);
            }
            for y in [158., 162., 169., 179., 194.] {
                line(0., y, 200., y, 1., 0xFF58CF);
            }
        }
        Saturn => {
            dot(100., 99., 59., 0x463183);
            dot(100., 99., 55., 0x9266FC);
            dot(91., 89., 43., 0xBC91FF);
            dot(79., 75., 21., 0xE1C6FF);
            for i in 0..3 {
                let r = 86. + i as f32 * 5.;
                let points = (0..=70)
                    .map(|j| {
                        let t = j as f32 / 70. * std::f32::consts::PI;
                        at(100. + r * t.cos(), 99. - 31. * t.cos() + 19. * t.sin())
                    })
                    .collect();
                p.add(egui::Shape::line(
                    points,
                    Stroke::new(k * 2., rgb(0xFFDBA3)),
                ));
            }
            dot(163., 162., 12., 0xFB929F);
            dot(159., 158., 6., 0xFFD68C);
        }
        Radar => {
            for r in [22., 44., 66., 88.] {
                p.circle_stroke(at(100., 100.), r * k, Stroke::new(k, rgb(0x258552)));
            }
            for i in 0..12 {
                let a = i as f32 * std::f32::consts::PI / 6.;
                line(
                    100.,
                    100.,
                    100. + 88. * a.cos(),
                    100. + 88. * a.sin(),
                    0.7,
                    0x258552,
                );
            }
            line(100., 100., 160., 36., 2., 0x61FF8B);
            for (x, y) in [(52., 79.), (128., 136.), (139., 62.)] {
                dot(x, y, 7., 0x206344);
                dot(x, y, 3., 0x8BFF96);
            }
        }
        Peaks | Beach => {
            let beach = art == Beach;
            dot(125., 77., 42., if beach { 0xFF8347 } else { 0xD2FCFF });
            for (x, y, w) in [(60., 66., 55.), (144., 94., 60.), (92., 45., 59.)] {
                tri(
                    x,
                    153.,
                    w,
                    153. - y,
                    if beach { 0xEE507B } else { 0x3879CD },
                );
                tri(
                    x,
                    y + 24.,
                    w * 24. / (153. - y),
                    24.,
                    if beach { 0xFFC3A8 } else { 0xE1F9FF },
                );
            }
            for i in 0..9 {
                let y = 153. + i as f32 * 5.;
                bar(0., y, 200., 5., if beach { 0x1FA9AB } else { 0x194987 });
                bar((i * 41 % 137) as f32, y, 48., 1.5, 0xA3F5ED);
            }
            if beach {
                line(29., 162., 47., 84., 6., 0x502449);
                for (x, y) in [
                    (2., 76.),
                    (11., 107.),
                    (33., 48.),
                    (75., 60.),
                    (87., 89.),
                    (63., 111.),
                ] {
                    line(47., 84., x, y, 7., 0x502449);
                }
            }
        }
        Arcade => {
            for (i, c) in [0xFC315F, 0xFF8E34, 0xFBDC4B, 0x3CA462, 0x2970DF, 0x8E4FE0]
                .into_iter()
                .enumerate()
            {
                for j in 0..19 {
                    bar(
                        5. + j as f32 * 10.,
                        90. + i as f32 * 8. - (j as f32 * 0.39).sin() * 14.,
                        10.,
                        8.,
                        c,
                    );
                }
            }
            for (y, row) in [
                "01100110", "11111111", "11111111", "11111111", "01111110", "00111100", "00011000",
            ]
            .iter()
            .enumerate()
            {
                for (x, v) in row.bytes().enumerate() {
                    if v == b'1' {
                        bar(
                            52. + x as f32 * 12.,
                            49. + y as f32 * 12.,
                            12.,
                            12.,
                            0x291955,
                        );
                        bar(
                            52. + x as f32 * 12.,
                            43. + y as f32 * 12.,
                            12.,
                            12.,
                            0xFF2873,
                        );
                    }
                }
            }
            bar(66., 58., 11., 13., 0xFFFFFF);
        }
        Off => (),
    }
}

/// Inside a menu (⋯, right-click, +, the gear…): egui's menu style pads items by 2 px, so text
/// touches its highlight and rows sit tight. Call first thing in a menu's contents.
pub fn roomy_menu(ui: &mut egui::Ui) {
    let s = ui.spacing_mut();
    s.button_padding = egui::vec2(12.0, 7.0);
    s.item_spacing.y = 3.0;
    ui.set_min_width(190.0);
}
