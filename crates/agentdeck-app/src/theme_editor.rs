//! Theme editor: every token with a color picker / slider, previewed live on the whole window.

use crate::editor::Outcome;
use crate::kit::{GlassCombo, GlassUi};
use crate::theme;
use agentdeck_core::theme::{self as th, Density, Theme};
use eframe::egui::{self, RichText};
use std::path::PathBuf;

pub struct ThemeDraft {
    home: PathBuf,
    pub draft: Theme,
    save_name: String,
    applied: Option<Theme>,
    problems: Vec<String>,
    /// Settings: follow Windows' mode, and the dark and light themes ("" = the main theme).
    auto: bool,
    dark: String,
    light: String,
    /// Layouts: the installed ones and the one in use (the window fills these in), and what
    /// was chosen here (the window acts on it).
    pub layouts: Vec<String>,
    pub layout_now: String,
    pub layout_pick: Option<String>,
    pub layout_install: bool,
}

/// Monospaced fonts offered for consoles.
pub const MONO_FONTS: &[&str] = &[
    "Cascadia Mono",
    "Cascadia Code",
    "Consolas",
    "Lucida Console",
    "Courier New",
    "JetBrains Mono",
    "Fira Code",
];

const FONT_SUGGESTIONS: &[&str] = &[
    "Segoe UI Variable",
    "default",
    "Segoe UI",
    "Cascadia Code",
    "Cascadia Mono",
    "Consolas",
    "Arial",
    "Calibri",
    "Verdana",
    "Tahoma",
];

impl ThemeDraft {
    pub fn new(home: PathBuf, current: &Theme) -> ThemeDraft {
        let save_name =
            if th::is_builtin(&current.name) && !th::file_path(&home, &current.name).exists() {
                format!("{}-custom", current.name)
            } else {
                current.name.clone()
            };
        ThemeDraft {
            home,
            draft: current.clone(),
            save_name,
            applied: None,
            problems: vec![],
            auto: false,
            dark: String::new(),
            light: String::new(),
            layouts: Vec::new(),
            layout_now: String::new(),
            layout_pick: None,
            layout_install: false,
        }
    }

    /// The light/dark settings to show (from the config).
    pub fn with_modes(mut self, auto: bool, dark: String, light: String) -> Self {
        self.auto = auto;
        self.dark = dark;
        self.light = light;
        self
    }

    /// Follow Windows' light or dark mode, and which theme each mode uses. Changes apply at
    /// once (they are settings, not part of the theme being edited).
    fn modes_ui(&mut self, ui: &mut egui::Ui) -> Option<Outcome> {
        let before = (self.auto, self.dark.clone(), self.light.clone());
        ui.checkbox(
            &mut self.auto,
            if cfg!(windows) {
                if cfg!(windows) {
                    "Follow Windows light or dark mode"
                } else {
                    "Follow the desktop's light or dark mode"
                }
            } else {
                "Follow the system's light or dark mode"
            },
        )
        .on_hover_text("Switch between a dark and a light theme when the system changes mode (on Windows: Settings → Personalization → Colors).");
        if self.auto {
            let names = th::list(&self.home);
            egui::Grid::new("theme-modes").show(ui, |ui| {
                for (label, pick) in [
                    ("Dark mode", &mut self.dark),
                    ("Light mode", &mut self.light),
                ] {
                    ui.label(label);
                    let shown = if pick.is_empty() {
                        "the main theme".to_string()
                    } else {
                        pick.clone()
                    };
                    egui::ComboBox::from_id_salt(("theme-mode", label))
                        .selected_text(shown)
                        .show_glass(ui, |ui| {
                            if ui.pick(pick.is_empty(), "the main theme").clicked() {
                                pick.clear();
                            }
                            for (n, _) in &names {
                                if ui.pick(pick == n, n).clicked() {
                                    *pick = n.clone();
                                }
                            }
                        });
                    ui.end_row();
                }
            });
        }
        let now = (self.auto, self.dark.clone(), self.light.clone());
        (now != before).then_some(Outcome::ThemeModes(now.0, now.1, now.2))
    }

    pub fn set_problems(&mut self, p: Vec<String>) {
        self.problems = p;
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) -> Outcome {
        crate::editor::pinned_title(ui, "Theme");
        ui.label(
            RichText::new("Every color, font and size of the window. Changes preview live; Save writes a file in the themes folder of AgentDeck's config folder.")
                .small()
                .color(theme::muted()),
        );
        ui.add_space(6.0);
        let modes = self.modes_ui(ui);
        ui.add_space(6.0);

        // start from another theme
        ui.horizontal(|ui| {
            crate::editor::form_label(ui, "Start from");
            egui::ComboBox::from_id_salt("theme-base")
                .selected_text(self.draft.name.clone())
                .show_glass(ui, |ui| {
                    for (n, builtin) in th::list(&self.home) {
                        let label = if builtin {
                            format!("{n}  (built-in)")
                        } else {
                            n.clone()
                        };
                        if ui.pick(self.draft.name == n, label).clicked() {
                            match th::load(&self.home, &n) {
                                Ok(t) => {
                                    self.save_name = if builtin {
                                        format!("{n}-custom")
                                    } else {
                                        n.clone()
                                    };
                                    self.draft = t;
                                }
                                Err(e) => self.problems = vec![format!("{e:#}")],
                            }
                        }
                    }
                });
        });
        // the whole interface: AgentDeck's own, or an installed layout package
        ui.horizontal(|ui| {
            crate::editor::form_label(ui, "Layout");
            let now = if self.layout_now.is_empty() {
                "default".to_string()
            } else {
                self.layout_now.clone()
            };
            egui::ComboBox::from_id_salt("theme-layout")
                .selected_text(&now)
                .show_glass(ui, |ui| {
                    for name in &self.layouts {
                        if ui.pick(*name == now, name).clicked() {
                            self.layout_pick = Some(name.clone());
                        }
                    }
                });
            if crate::kit::small_button(ui, "Install layout…").clicked() {
                self.layout_install = true;
            }
        })
        .response
        .on_hover_text("The whole interface: AgentDeck's own (default) or a layout package you installed. A layout applies right away.");
        ui.horizontal(|ui| {
            crate::editor::form_label(ui, "Save as");
            ui.add(egui::TextEdit::singleline(&mut self.save_name).desired_width(200.0));
        });

        section(ui, "Desktop and images", false, |ui| {
            let a = &mut self.draft.artwork;
            ui.checkbox(&mut a.desktop, "Desktop menu bar");
            ui.label("Local filenames in themes/artwork (PNG, JPG or SVG)");
            egui::Grid::new("art-controls").show(ui, |ui| {
                for (label, file) in [
                    ("Wallpaper", &mut a.wallpaper),
                    ("Sidebar", &mut a.sidebar),
                    ("Toolbar", &mut a.toolbar),
                    ("Folder icon", &mut a.folder),
                    ("Pane icon", &mut a.agent),
                    ("Claude", &mut a.claude),
                    ("Codex", &mut a.codex),
                    ("Shell", &mut a.shell),
                ] {
                    ui.label(label);
                    ui.text_edit_singleline(file);
                    ui.end_row();
                }
                slider(ui, "Desktop margin", &mut a.inset, 0.0..=64.0);
                slider(ui, "Opacity", &mut a.opacity, 0.0..=1.0);
                slider(ui, "Blur", &mut a.blur, 0.0..=16.0);
                slider(ui, "Zoom", &mut a.scale, 1.0..=4.0);
                slider(ui, "Horizontal", &mut a.x, 0.0..=1.0);
                slider(ui, "Vertical", &mut a.y, 0.0..=1.0);
            });
        });
        section(ui, "Workspace gallery", true, |ui| {
            ui.horizontal_wrapped(|ui| {
                for name in [
                    "desktop-98",
                    "outrun",
                    "mission-control",
                    "blueprint",
                    "soda-pop",
                    "lunar",
                    "midnight",
                ] {
                    let on = self.draft.name == name;
                    // each is a button (it loads that look), so each looks like one
                    let b = egui::Button::selectable(on, name);
                    crate::kit::wrap_before(ui, name);
                    if crate::kit::glassed(ui, on, |ui| ui.add(b)).clicked() {
                        match th::load(&self.home, name) {
                            Ok(t) => {
                                self.draft = t;
                                self.save_name = format!("{name}-custom");
                                self.problems.clear();
                            }
                            Err(e) => self.problems = vec![format!("{e:#}")],
                        }
                    }
                }
            });
            let l = &mut self.draft.layout;
            ui.add(egui::Slider::new(&mut l.terminal_opacity, 0.25..=1.).text("Terminal opacity"));
            ui.horizontal_wrapped(|ui| {
                ui.label("Spaces");
                ui.pick_value(&mut l.sidebar_right, false, "Left");
                ui.pick_value(&mut l.sidebar_right, true, "Right");
                ui.separator();
                ui.label("Editor");
                ui.pick_value(&mut l.editor_left, true, "Left");
                ui.pick_value(&mut l.editor_left, false, "Right");
            });
            ui.horizontal_wrapped(|ui| {
                use th::StatusPosition::*;
                ui.label("Status bar");
                for position in [Bottom, Top, Hidden] {
                    ui.pick_value(&mut l.status_position, position, format!("{position:?}"));
                }
            })
            .response
            .on_hover_text("Requires the Bottom bar option in Settings.");

            ui.checkbox(&mut l.comic_cards, "Bold cards with offset shadows");
            ui.horizontal_wrapped(|ui| {
                ui.label("Tabs");
                for style in [
                    th::TabStyle::Pill,
                    th::TabStyle::Underline,
                    th::TabStyle::Block,
                ] {
                    ui.pick_value(&mut l.tab_style, style, format!("{style:?}"));
                }
            });
            egui::Grid::new("workspace-settings").show(ui, |ui| {
                slider(ui, "Side padding", &mut l.workspace_padding, 0.0..=48.0);
                slider(ui, "Card gap", &mut l.card_gap, 0.0..=32.0);
                slider(ui, "Board gap", &mut l.board_gap, 0.0..=32.0);
            });
        });
        let d = &mut self.draft;
        section(ui, "Christmas season decorations", true, |ui| {
            use th::Decoration::*;
            let w = &mut d.window;
            if ui
                .checkbox(&mut w.christmas_lights, "Show decorations")
                .changed()
                && w.christmas_lights
            {
                w.glass = true;
            }
            let styles = [
                (Garland, "Rainbow garland"),
                (Icicles, "Warm icicles"),
                (Stars, "Golden stars"),
                (Baubles, "Vintage ornaments"),
                (Snowflakes, "Crystal snowflakes"),
                (Lanterns, "Brass lanterns"),
                (Bells, "Silver bells"),
            ];
            let name = styles
                .iter()
                .find(|(style, _)| *style == w.decoration)
                .map_or("Choose lights", |(_, name)| *name);
            egui::ComboBox::from_id_salt("decoration-style")
                .width(205.)
                .selected_text(name)
                .show_glass(ui, |ui| {
                    for (style, label) in styles {
                        if ui.pick_value(&mut w.decoration, style, label).clicked() {
                            w.glass = true;
                            w.christmas_lights = true;
                        }
                    }
                });
            ui.checkbox(&mut w.blink_lights, "Animate lights");
            egui::Grid::new("holiday-brightness").show(ui, |ui| {
                slider(ui, "Brightness %", &mut w.light_brightness, 0.0..=100.0);
            });
        });
        section(ui, "Glass panels", true, |ui| {
            let w = &mut d.window;
            if ui
                .checkbox(&mut w.glass, "Translucent panes and Spaces sidebar")
                .changed()
                && !w.glass
            {
                w.christmas_lights = false;
            }
            egui::Grid::new("glass_settings").show(ui, |ui| {
                slider(ui, "Glass opacity %", &mut w.glass_opacity, 0.0..=100.0);
                slider(ui, "Hover tint %", &mut w.hover_opacity, 0.0..=100.0);
                slider(ui, "Button tint %", &mut w.button_opacity, 0.0..=100.0);
                slider(ui, "Card shadow %", &mut w.card_shadow, 0.0..=100.0);
                slider(ui, "Button shadow %", &mut w.button_shadow, 0.0..=100.0);
                slider(ui, "Reflection %", &mut w.glass_reflection, 0.0..=100.0);
                slider(ui, "Card border %", &mut w.card_border, 0.0..=100.0);
                slider(ui, "Button border %", &mut w.button_border, 0.0..=100.0);
                slider(ui, "Card hover glow %", &mut w.card_glow, 0.0..=100.0);
                slider(ui, "Diffusion %", &mut w.diffusion, 0.0..=100.0);
            });
        });
        section(ui, "Colors", true, |ui| {
            egui::Grid::new("theme-colors")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    let k = &mut d.colors;
                    let items: [(&str, &mut String, bool); 18] = [
                        ("Frame (top bar, sidebar)", &mut k.bg, false),
                        ("Content panel", &mut k.bg_alt, false),
                        ("Cards", &mut k.surface, false),
                        ("Inputs", &mut k.input, false),
                        ("Borders", &mut k.border, false),
                        ("Hover", &mut k.hover, false),
                        ("Selected", &mut k.selected, false),
                        ("Accent", &mut k.accent, false),
                        ("Text", &mut k.text, false),
                        ("Text dim", &mut k.text_dim, false),
                        ("Text muted", &mut k.text_muted, false),
                        ("Text selection", &mut k.selection, true),
                        ("Buttons", &mut k.button, false),
                        ("Buttons hover", &mut k.button_hover, false),
                        ("Running", &mut k.running, false),
                        ("Waiting", &mut k.waiting, false),
                        ("Stopped", &mut k.stopped, false),
                        ("Failed", &mut k.failed, false),
                    ];
                    for (label, v, alpha) in items {
                        color_token(ui, label, v, alpha);
                        ui.end_row();
                    }
                });
        });
        section(ui, "Console colors", false, |ui| {
            ui.label(
                RichText::new("Used by terminals inside the window (milestone 5).")
                    .small()
                    .color(theme::muted()),
            );
            egui::Grid::new("theme-term")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    let t = &mut d.colors.terminal;
                    let items: [(&str, &mut String); 19] = [
                        ("Foreground", &mut t.foreground),
                        ("Background", &mut t.background),
                        ("Cursor", &mut t.cursor),
                        ("Black", &mut t.black),
                        ("Red", &mut t.red),
                        ("Green", &mut t.green),
                        ("Yellow", &mut t.yellow),
                        ("Blue", &mut t.blue),
                        ("Magenta", &mut t.magenta),
                        ("Cyan", &mut t.cyan),
                        ("White", &mut t.white),
                        ("Bright black", &mut t.bright_black),
                        ("Bright red", &mut t.bright_red),
                        ("Bright green", &mut t.bright_green),
                        ("Bright yellow", &mut t.bright_yellow),
                        ("Bright blue", &mut t.bright_blue),
                        ("Bright magenta", &mut t.bright_magenta),
                        ("Bright cyan", &mut t.bright_cyan),
                        ("Bright white", &mut t.bright_white),
                    ];
                    for (label, v) in items {
                        color_token(ui, label, v, false);
                        ui.end_row();
                    }
                });
        });
        section(ui, "Fonts", true, |ui| {
            egui::Grid::new("theme-fonts")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    font_row(ui, "Interface", "ui-font", &mut d.font.ui);
                });
        });
        section(ui, "Console", true, |ui| {
            egui::Grid::new("theme-console")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Font");
                    font_family(ui, "mono-font", &mut d.font.mono);
                    ui.end_row();
                    ui.label("Size");
                    ui.horizontal(|ui| {
                        if crate::glass::action(ui, egui::Button::new("−"), None)
                            .on_hover_text("Smaller")
                            .clicked()
                        {
                            d.font.mono.size = (d.font.mono.size - 1.0).max(8.0);
                        }
                        ui.add(
                            egui::DragValue::new(&mut d.font.mono.size)
                                .range(8.0..=40.0)
                                .suffix(" pt")
                                .speed(0.2),
                        );
                        if crate::glass::action(ui, egui::Button::new("+"), None)
                            .on_hover_text("Bigger")
                            .clicked()
                        {
                            d.font.mono.size = (d.font.mono.size + 1.0).min(40.0);
                        }
                    });
                    ui.end_row();
                });
            ui.label(
                RichText::new(
                    "Every console uses this size unless its space sets its own (space editor).",
                )
                .small()
                .color(theme::muted()),
            );
        });
        section(ui, "Shape", false, |ui| {
            egui::Grid::new("theme-shape")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    slider(ui, "Window corners", &mut d.shape.radius_window, 0.0..=40.0);
                    slider(ui, "Card corners", &mut d.shape.radius_panel, 0.0..=40.0);
                    slider(ui, "Button corners", &mut d.shape.radius_button, 0.0..=40.0);
                    slider(ui, "Border width", &mut d.shape.border_width, 0.0..=6.0);
                    slider(ui, "Shadow blur", &mut d.shape.shadow.blur, 0.0..=80.0);
                    ui.label("Shadow color");
                    color_button(ui, &mut d.shape.shadow.color, true);
                    ui.end_row();
                });
        });
        section(ui, "Layout", false, |ui| {
            egui::Grid::new("theme-layout")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Density");
                    ui.horizontal(|ui| {
                        ui.pick_value(&mut d.layout.density, Density::Compact, "compact");
                        ui.pick_value(&mut d.layout.density, Density::Comfortable, "comfortable");
                        ui.pick_value(&mut d.layout.density, Density::Spacious, "spacious");
                    });
                    ui.end_row();
                    slider(ui, "Spacing", &mut d.layout.spacing, 0.0..=32.0);
                    slider(
                        ui,
                        "Sidebar width",
                        &mut d.layout.sidebar_width,
                        160.0..=600.0,
                    );
                    slider(
                        ui,
                        "Sidebar row height",
                        &mut d.layout.sidebar_row,
                        20.0..=80.0,
                    );
                    slider(
                        ui,
                        "Editor width",
                        &mut d.layout.editor_width,
                        320.0..=900.0,
                    );
                });
        });
        section(ui, "Window", false, |ui| {
            egui::Grid::new("theme-window")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Opacity")
                        .on_hover_text("See-through window. Applies after restarting AgentDeck.");
                    ui.add(egui::Slider::new(&mut d.window.opacity, 0.6..=1.0));
                    ui.end_row();
                });
        });

        // live preview
        if self.applied.as_ref() != Some(&self.draft) {
            let notes = theme::apply(ui.ctx(), &self.draft);
            self.problems = notes;
            self.applied = Some(self.draft.clone());
        }

        ui.add_space(20.0);
        for p in &self.problems {
            ui.label(
                RichText::new(format!("• {p}"))
                    .small()
                    .color(theme::failed()),
            );
        }
        let mut out = Outcome::Keep;
        ui.horizontal(|ui| {
            if crate::glass::action(
                ui,
                egui::Button::new(RichText::new("Save & use").strong())
                    .fill(theme::accent().gamma_multiply(0.5)),
                Some(crate::theme::accent()),
            )
            .clicked()
            {
                let name = self.save_name.trim().to_string();
                if th::is_builtin(&name) && !th::file_path(&self.home, &name).exists() {
                    self.problems =
                        vec![format!("'{name}' is a built-in theme; pick another name")];
                } else {
                    let mut t = self.draft.clone();
                    t.name = name;
                    let errs = th::validate(&t);
                    if errs.is_empty() {
                        out = Outcome::SaveTheme(Box::new(t));
                    } else {
                        self.problems = errs;
                    }
                }
            }
            if crate::glass::action(ui, egui::Button::new("Cancel"), None)
                .on_hover_text("Go back to the theme in use")
                .clicked()
            {
                out = Outcome::Close;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(16.0); // clear of the scrollbar
                if crate::glass::action(ui, egui::Button::new("Reset to default"), None)
                    .on_hover_text(
                        "Use the default theme (midnight) again. Your saved themes are kept.",
                    )
                    .clicked()
                {
                    out = Outcome::UseTheme("midnight".into());
                }
            });
        });
        if let Some(m) = modes {
            out = m;
        }
        out
    }
}

fn section(ui: &mut egui::Ui, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    crate::kit::collapsing(ui, title, open, add);
}

fn slider(ui: &mut egui::Ui, label: &str, v: &mut f32, r: std::ops::RangeInclusive<f32>) {
    ui.label(label);
    ui.add(egui::Slider::new(v, r));
    ui.end_row();
}

fn color_button(ui: &mut egui::Ui, v: &mut String, alpha: bool) {
    let mut col = theme::hex(Some(v)).unwrap_or(eframe::egui::Color32::MAGENTA);
    let mode = if alpha {
        egui::color_picker::Alpha::OnlyBlend
    } else {
        egui::color_picker::Alpha::Opaque
    };
    if egui::color_picker::color_edit_button_srgba(ui, &mut col, mode).changed() {
        *v = theme::to_hex(col);
    }
}

fn color_token(ui: &mut egui::Ui, label: &str, v: &mut String, alpha: bool) {
    ui.label(label);
    ui.horizontal(|ui| {
        color_button(ui, v, alpha);
        ui.add(
            egui::TextEdit::singleline(v)
                // wide enough for #RRGGBBAA, in the usual font (the code one sits high)
                .desired_width(theme::fs(96.0)),
        );
    });
}

/// Font name field with a ▾ of common fonts (no size).
fn font_family(ui: &mut egui::Ui, id: &str, f: &mut th::FontSpec) {
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut f.family)
                .desired_width(160.0)
                .hint_text("font name"),
        )
        .on_hover_text(
            "Any font installed on this computer, e.g. \"Cascadia Mono\" or \"JetBrains Mono\".",
        );
        egui::ComboBox::from_id_salt(id)
            .selected_text("")
            .width(18.0)
            .show_glass(ui, |ui| {
                for s in FONT_SUGGESTIONS {
                    ui.pick_value(&mut f.family, s.to_string(), *s);
                }
            });
    });
}

fn font_row(ui: &mut egui::Ui, label: &str, id: &str, f: &mut th::FontSpec) {
    ui.label(label);
    ui.horizontal(|ui| {
        // any installed font by name; the ▾ offers common ones
        ui.add(
            egui::TextEdit::singleline(&mut f.family)
                .desired_width(150.0)
                .hint_text("font name"),
        )
        .on_hover_text(
            "Any font installed on this computer, e.g. \"JetBrains Mono\". \"default\" = built-in.",
        );
        egui::ComboBox::from_id_salt(id)
            .selected_text("")
            .width(18.0)
            .show_glass(ui, |ui| {
                for s in FONT_SUGGESTIONS {
                    ui.pick_value(&mut f.family, s.to_string(), *s);
                }
            });
        ui.add(
            egui::DragValue::new(&mut f.size)
                .range(8.0..=40.0)
                .suffix(" pt")
                .speed(0.2),
        );
    });
    ui.end_row();
}
