//! Themes: every visual of the window is a token. Files live in `<home>/themes/<name>.toml`;
//! built-in themes ship with the app. A theme can `extends` another one and only set what
//! differs. See docs/THEMING.md.

use crate::util::is_color;
use anyhow::{bail, Context, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- model

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub name: String,
    /// Inherit every token not set here from this theme (built-in or file).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    /// Not used any more: dark or light comes from `colors.bg`. Kept so theme files load.
    pub dark: bool,
    pub colors: Colors,
    pub font: Fonts,
    pub shape: Shape,
    pub layout: Layout,
    pub window: WindowOpts,
    pub artwork: Artwork,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Colors {
    /// Main background.
    pub bg: String,
    /// Sidebar, status bar, editor panel.
    pub bg_alt: String,
    /// Cards.
    pub surface: String,
    /// Text inputs.
    pub input: String,
    pub border: String,
    pub hover: String,
    pub selected: String,
    pub text: String,
    pub text_dim: String,
    pub text_muted: String,
    pub accent: String,
    /// Text selection (alpha allowed).
    pub selection: String,
    pub button: String,
    pub button_hover: String,
    pub running: String,
    #[serde(alias = "idle")]
    pub waiting: String,
    pub stopped: String,
    pub failed: String,
    pub terminal: TerminalColors,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Artwork {
    pub wallpaper: String,
    pub sidebar: String,
    pub toolbar: String,
    pub folder: String,
    pub agent: String,
    pub claude: String,
    pub codex: String,
    pub shell: String,
    pub opacity: f32,
    pub blur: f32,
    pub scale: f32,
    pub x: f32,
    pub y: f32,
    pub inset: f32,
    pub desktop: bool,
}
impl Default for Artwork {
    fn default() -> Self {
        Self {
            wallpaper: String::new(),
            sidebar: String::new(),
            toolbar: String::new(),
            folder: String::new(),
            agent: String::new(),
            claude: String::new(),
            codex: String::new(),
            shell: String::new(),
            opacity: 1.,
            blur: 0.,
            scale: 1.,
            x: 0.5,
            y: 0.5,
            inset: 0.,
            desktop: false,
        }
    }
}

/// Colors of embedded terminals (milestone 5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalColors {
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    pub black: String,
    pub red: String,
    pub green: String,
    pub yellow: String,
    pub blue: String,
    pub magenta: String,
    pub cyan: String,
    pub white: String,
    pub bright_black: String,
    pub bright_red: String,
    pub bright_green: String,
    pub bright_yellow: String,
    pub bright_blue: String,
    pub bright_magenta: String,
    pub bright_cyan: String,
    pub bright_white: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Fonts {
    pub ui: FontSpec,
    pub mono: FontSpec,
    pub ligatures: bool,
    /// Size of headings relative to ui.size.
    pub heading_scale: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FontSpec {
    /// "default" (built in), or an installed font name like "Segoe UI", "Cascadia Code", "Consolas".
    pub family: String,
    pub size: f32,
    /// Explicit .ttf/.otf path (wins over family).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Shape {
    pub radius_window: f32,
    pub radius_panel: f32,
    pub radius_button: f32,
    pub border_width: f32,
    pub shadow: ShadowSpec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ShadowSpec {
    pub blur: f32,
    pub offset: [f32; 2],
    pub color: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
    pub sidebar_width: f32,
    pub editor_width: f32,
    pub density: Density,
    /// Base gap between items (multiplied by density).
    pub spacing: f32,
    pub terminal_opacity: f32,
    pub sidebar_right: bool,
    pub editor_left: bool,
    pub status_position: StatusPosition,
    pub comic_cards: bool,
    pub workspace_padding: f32,
    pub card_gap: f32,
    pub board_gap: f32,
    /// Selected tab treatment.
    pub tab_style: TabStyle,
    /// Height of a space row in the sidebar.
    pub sidebar_row: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Density {
    Compact,
    #[default]
    Comfortable,
    Spacious,
}

impl Density {
    /// Text size against the theme's font sizes: compact is the older, smaller look.
    pub fn text(self) -> f32 {
        match self {
            Density::Compact => 0.875,
            Density::Comfortable => 1.0,
            Density::Spacious => 1.1,
        }
    }
    /// Room around the window's edges, the bars and the panel.
    pub fn room(self) -> f32 {
        match self {
            Density::Compact => 0.6,
            Density::Comfortable => 1.0,
            Density::Spacious => 1.35,
        }
    }
    pub fn factor(self) -> f32 {
        match self {
            Density::Compact => 0.75,
            Density::Comfortable => 1.0,
            Density::Spacious => 1.3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum StatusPosition {
    #[default]
    Bottom,
    Top,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TabStyle {
    #[default]
    Pill,
    Underline,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Decoration {
    #[default]
    Garland,
    Icicles,
    Stars,
    Baubles,
    Snowflakes,
    Lanterns,
    Bells,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct WindowOpts {
    /// 0.6 – 1.0. Below 1 the window is see-through (applies after restarting the app).
    pub opacity: f32,
    pub glass: bool,
    pub christmas_lights: bool,
    pub decoration: Decoration,
    pub blink_lights: bool,
    pub glass_opacity: f32,
    pub light_brightness: f32,
    pub hover_opacity: f32,
    pub button_opacity: f32,
    pub card_shadow: f32,
    pub button_shadow: f32,
    pub glass_reflection: f32,
    pub card_border: f32,
    pub button_border: f32,
    pub card_glow: f32,
    pub diffusion: f32,
    /// UI zoom (1.0 = 100%).
    pub zoom: f32,
}

// ---------------------------------------------------------------- defaults (= midnight)

fn s(x: &str) -> String {
    x.to_string()
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            name: s("midnight"),
            extends: None,
            dark: true,
            colors: Colors::default(),
            font: Fonts::default(),
            shape: Shape::default(),
            layout: Layout::default(),
            window: WindowOpts::default(),
            artwork: Artwork::default(),
        }
    }
}

impl Default for Colors {
    fn default() -> Self {
        Colors {
            bg: s("#0F1117"),
            bg_alt: s("#161925"),
            surface: s("#1C2030"),
            input: s("#0B0D12"),
            border: s("#2A2F45"),
            hover: s("#202436"),
            selected: s("#2A2F4A"),
            text: s("#E6E8F0"),
            text_dim: s("#B8BDD0"),
            text_muted: s("#8A90A8"),
            accent: s("#8B7CF6"),
            selection: s("#8B7CF673"),
            button: s("#252A3D"),
            button_hover: s("#303650"),
            running: s("#3DDC97"),
            waiting: s("#F5C04A"),
            stopped: s("#4A5068"),
            failed: s("#FF5C7A"),
            terminal: TerminalColors::default(),
        }
    }
}

impl Default for TerminalColors {
    fn default() -> Self {
        TerminalColors {
            foreground: s("#E6E8F0"),
            background: s("#0F1117"),
            cursor: s("#8B7CF6"),
            black: s("#1C2030"),
            red: s("#FF5C7A"),
            green: s("#3DDC97"),
            yellow: s("#F5C04A"),
            blue: s("#5AA9FF"),
            magenta: s("#C78BFF"),
            cyan: s("#4FD6E6"),
            white: s("#E6E8F0"),
            bright_black: s("#4A5068"),
            bright_red: s("#FF8099"),
            bright_green: s("#6BE8B0"),
            bright_yellow: s("#FFD47A"),
            bright_blue: s("#85C0FF"),
            bright_magenta: s("#DDB0FF"),
            bright_cyan: s("#7FE6F0"),
            bright_white: s("#FFFFFF"),
        }
    }
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts {
            ui: FontSpec {
                family: s("Segoe UI Variable"),
                size: 16.0,
                file: None,
            },
            mono: FontSpec {
                family: s("Consolas"),
                size: 17.0,
                file: None,
            },
            ligatures: false,
            heading_scale: 1.55,
        }
    }
}

impl Default for FontSpec {
    fn default() -> Self {
        FontSpec {
            family: s("default"),
            size: 14.0,
            file: None,
        }
    }
}

impl Default for Shape {
    fn default() -> Self {
        Shape {
            radius_window: 10.0,
            radius_panel: 8.0,
            radius_button: 6.0,
            border_width: 1.0,
            shadow: ShadowSpec::default(),
        }
    }
}

impl Default for ShadowSpec {
    fn default() -> Self {
        ShadowSpec {
            blur: 18.0,
            offset: [0.0, 6.0],
            color: s("#00000066"),
        }
    }
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            sidebar_width: 260.0,
            editor_width: 500.0,
            density: Density::Comfortable,
            spacing: 10.0,
            terminal_opacity: 1.,
            sidebar_right: false,
            editor_left: false,
            status_position: StatusPosition::Bottom,
            comic_cards: false,
            workspace_padding: 22.,
            card_gap: 8.,
            board_gap: 10.,
            tab_style: TabStyle::Pill,
            sidebar_row: 42.0,
        }
    }
}

impl Default for WindowOpts {
    fn default() -> Self {
        WindowOpts {
            opacity: 1.0,
            glass: false,
            christmas_lights: false,
            decoration: Decoration::default(),
            blink_lights: true,
            glass_opacity: 68.0,
            light_brightness: 80.0,
            hover_opacity: 16.0,
            button_opacity: 50.0,
            card_shadow: 50.0,
            button_shadow: 50.0,
            glass_reflection: 50.0,
            card_border: 0.0,
            button_border: 0.0,
            card_glow: 0.0,
            diffusion: 45.0,
            zoom: 1.0,
        }
    }
}

// ---------------------------------------------------------------- built-ins

pub const BUILTIN: &[(&str, &str)] = &[
    ("midnight", ""),
    ("desktop-98", include_str!("presets/desktop-98.toml")),
    ("outrun", include_str!("presets/outrun.toml")),
    (
        "mission-control",
        include_str!("presets/mission-control.toml"),
    ),
    ("blueprint", include_str!("presets/blueprint.toml")),
    ("soda-pop", include_str!("presets/soda-pop.toml")),
    ("lunar", include_str!("presets/lunar.toml")),
    (
        "daylight",
        r##"
dark = false
[colors]
bg = "#F6F7FB"
bg_alt = "#ECEEF5"
surface = "#FFFFFF"
input = "#FFFFFF"
border = "#D5D9E6"
hover = "#E3E6F0"
selected = "#DCD8FB"
text = "#1B1E2B"
text_dim = "#3A3F55"
text_muted = "#6B7189"
accent = "#6A55E8"
selection = "#6A55E84D"
button = "#E4E7F1"
button_hover = "#D6DAE8"
running = "#13A86B"
waiting = "#C98A00"
stopped = "#A3A9BD"
failed = "#D8344F"
[colors.terminal]
foreground = "#1B1E2B"
background = "#FFFFFF"
cursor = "#6A55E8"
# the default ones are pastels, made for a dark background; these are mid-tones, readable
# as text on white and behind dark text
black = "#1B1E2B"
red = "#D63A52"
green = "#128A57"
yellow = "#9A6B00"
blue = "#2F66DC"
magenta = "#9A45C4"
cyan = "#0E8296"
white = "#6B7189"
bright_black = "#565C74"
bright_red = "#B11E36"
bright_green = "#0B6B42"
bright_yellow = "#7A5300"
bright_blue = "#1B47AD"
bright_magenta = "#7A2AA0"
bright_cyan = "#095F6F"
bright_white = "#3A3F55"
[shape.shadow]
color = "#1B1E2B22"
"##,
    ),
    (
        "ember",
        r##"
[colors]
bg = "#15100E"
bg_alt = "#1D1612"
surface = "#261C17"
input = "#100C0A"
border = "#3A2B22"
hover = "#2E221C"
selected = "#3D2A1F"
text = "#F3E9E2"
text_dim = "#D6C4B8"
text_muted = "#A08C7E"
accent = "#FF7A1A"
selection = "#FF7A1A55"
button = "#30241D"
button_hover = "#3E2E25"
[colors.terminal]
background = "#15100E"
cursor = "#FF7A1A"
"##,
    ),
    (
        "forest",
        r##"
[colors]
bg = "#0D1411"
bg_alt = "#121C17"
surface = "#18251F"
input = "#09100D"
border = "#25382F"
hover = "#1C2B24"
selected = "#21382D"
text = "#E3EFE8"
text_dim = "#BCD2C5"
text_muted = "#86A193"
accent = "#4CC38A"
selection = "#4CC38A55"
button = "#1E2E26"
button_hover = "#283D32"
[colors.terminal]
background = "#0D1411"
cursor = "#4CC38A"
"##,
    ),
    (
        "neon",
        r##"
# 80s neon / synthwave: purple night, cyan borders and glow, lots of hot pink
[colors]
bg = "#0D0221"
bg_alt = "#140433"
surface = "#1C0B47"
input = "#090118"
border = "#2DE2E688"
hover = "#2E1160"
selected = "#FF2E9766"
text = "#FBF0FF"
text_dim = "#7AF2F5"
text_muted = "#B08BD6"
accent = "#FF2E97"
selection = "#FF2E9777"
button = "#4A1462"
button_hover = "#6B1A7E"
running = "#2DE2E6"
waiting = "#F9C80E"
stopped = "#5B4A8C"
failed = "#FF3864"
[colors.terminal]
foreground = "#FBF0FF"
background = "#0D0221"
cursor = "#FF2E97"
black = "#1C0B47"
red = "#FF3864"
green = "#39FF88"
yellow = "#F9C80E"
blue = "#4D7CFF"
magenta = "#FF2E97"
cyan = "#2DE2E6"
white = "#F8EBFF"
bright_black = "#6A55A8"
bright_red = "#FF6B8E"
bright_green = "#7DFFB0"
bright_yellow = "#FFE45C"
bright_blue = "#8AA8FF"
bright_magenta = "#FF7CC2"
bright_cyan = "#7AF7FA"
bright_white = "#FFFFFF"
[shape]
radius_window = 14.0
radius_panel = 12.0
radius_button = 10.0
border_width = 1.5
[shape.shadow]
blur = 32.0
offset = [0.0, 0.0]
color = "#2DE2E64D"
"##,
    ),
    (
        "high-contrast",
        r##"
[colors]
bg = "#000000"
bg_alt = "#0A0A0A"
surface = "#111111"
input = "#000000"
border = "#FFFFFF"
hover = "#222222"
selected = "#333333"
text = "#FFFFFF"
text_dim = "#FFFFFF"
text_muted = "#CCCCCC"
accent = "#FFD400"
selection = "#FFD40080"
button = "#1A1A1A"
button_hover = "#333333"
running = "#00FF7F"
waiting = "#FFD400"
stopped = "#888888"
failed = "#FF3B3B"
[shape]
border_width = 2.0
[font.ui]
size = 15.0
"##,
    ),
];

pub fn is_builtin(name: &str) -> bool {
    name == "default" || BUILTIN.iter().any(|(n, _)| *n == name)
}

fn builtin_toml(name: &str) -> Option<String> {
    let name = if name == "default" { "midnight" } else { name };
    BUILTIN
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, t)| t.to_string())
}

// ---------------------------------------------------------------- loading

/// Folder for theme files.
pub fn dir(home: &Path) -> PathBuf {
    home.join("themes")
}

pub fn file_path(home: &Path, name: &str) -> PathBuf {
    dir(home).join(format!("{name}.toml"))
}

/// Raw TOML table of a theme (file wins over built-in), without resolving `extends`.
fn raw(home: &Path, name: &str) -> Result<toml::Table> {
    let p = file_path(home, name);
    let text = if p.is_file() {
        std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?
    } else if let Some(t) = builtin_toml(name) {
        t
    } else {
        bail!(
            "no theme '{name}' (built-in: {})",
            names_builtin().join(", ")
        );
    };
    toml::from_str(&text).map_err(|e| anyhow::anyhow!("theme '{name}': {e}"))
}

fn merge(base: &mut toml::Table, over: toml::Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

/// Load a theme by name, resolving `extends` (max depth 8), and validate it.
pub fn load(home: &Path, name: &str) -> Result<Theme> {
    let mut chain = vec![raw(home, name)?];
    let mut seen = vec![name.to_string()];
    while let Some(parent) = chain
        .last()
        .and_then(|t| t.get("extends"))
        .and_then(|v| v.as_str())
        .map(String::from)
    {
        if seen.contains(&parent) || seen.len() > 8 {
            bail!(
                "theme '{name}': extends loop ({} → {parent})",
                seen.join(" → ")
            );
        }
        seen.push(parent.clone());
        chain.push(raw(home, &parent)?);
    }
    let mut merged = toml::Table::new();
    for t in chain.into_iter().rev() {
        merge(&mut merged, t);
    }
    merged.insert("name".into(), toml::Value::String(name.to_string()));
    let theme: Theme = merged
        .try_into()
        .map_err(|e| anyhow::anyhow!("theme '{name}': {e}"))?;
    let problems = validate(&theme);
    if !problems.is_empty() {
        bail!("theme '{name}':\n  - {}", problems.join("\n  - "));
    }
    Ok(theme)
}

fn names_builtin() -> Vec<String> {
    BUILTIN.iter().map(|(n, _)| n.to_string()).collect()
}

/// Built-in names plus theme files in the folder.
pub fn list(home: &Path) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = names_builtin().into_iter().map(|n| (n, true)).collect();
    if let Ok(rd) = std::fs::read_dir(dir(home)) {
        let mut files: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let p = e.path();
                (p.extension().and_then(|x| x.to_str()) == Some("toml"))
                    .then(|| p.file_stem()?.to_str().map(String::from))?
            })
            .collect();
        files.sort();
        for f in files {
            if let Some(e) = v.iter_mut().find(|(n, _)| *n == f) {
                e.1 = false; // a file overrides the built-in with the same name
            } else {
                v.push((f, false));
            }
        }
    }
    v
}

pub fn validate(t: &Theme) -> Vec<String> {
    let mut p = Vec::new();
    let c = &t.colors;
    let tc = &c.terminal;
    let colors: [(&str, &str); 37] = [
        ("bg", &c.bg),
        ("bg_alt", &c.bg_alt),
        ("surface", &c.surface),
        ("input", &c.input),
        ("border", &c.border),
        ("hover", &c.hover),
        ("selected", &c.selected),
        ("text", &c.text),
        ("text_dim", &c.text_dim),
        ("text_muted", &c.text_muted),
        ("accent", &c.accent),
        ("selection", &c.selection),
        ("button", &c.button),
        ("button_hover", &c.button_hover),
        ("running", &c.running),
        ("waiting", &c.waiting),
        ("stopped", &c.stopped),
        ("failed", &c.failed),
        ("terminal.foreground", &tc.foreground),
        ("terminal.background", &tc.background),
        ("terminal.cursor", &tc.cursor),
        ("terminal.black", &tc.black),
        ("terminal.red", &tc.red),
        ("terminal.green", &tc.green),
        ("terminal.yellow", &tc.yellow),
        ("terminal.blue", &tc.blue),
        ("terminal.magenta", &tc.magenta),
        ("terminal.cyan", &tc.cyan),
        ("terminal.white", &tc.white),
        ("terminal.bright_black", &tc.bright_black),
        ("terminal.bright_red", &tc.bright_red),
        ("terminal.bright_green", &tc.bright_green),
        ("terminal.bright_yellow", &tc.bright_yellow),
        ("terminal.bright_blue", &tc.bright_blue),
        ("terminal.bright_magenta", &tc.bright_magenta),
        ("terminal.bright_cyan", &tc.bright_cyan),
        ("shape.shadow.color", &t.shape.shadow.color),
    ];
    for (k, v) in colors {
        if !is_color(v) {
            p.push(format!("colors.{k}: '{v}' is not #RRGGBB or #RRGGBBAA"));
        }
    }
    if !is_color(&tc.bright_white) {
        p.push(format!(
            "colors.terminal.bright_white: '{}' is not a color",
            tc.bright_white
        ));
    }
    let range = |p: &mut Vec<String>, k: &str, v: f32, lo: f32, hi: f32| {
        if !(lo..=hi).contains(&v) {
            p.push(format!("{k}: {v} is outside {lo}–{hi}"));
        }
    };
    range(&mut p, "font.ui.size", t.font.ui.size, 8.0, 40.0);
    range(&mut p, "font.mono.size", t.font.mono.size, 8.0, 40.0);
    range(&mut p, "font.heading_scale", t.font.heading_scale, 1.0, 3.0);
    range(
        &mut p,
        "shape.radius_window",
        t.shape.radius_window,
        0.0,
        40.0,
    );
    range(
        &mut p,
        "shape.radius_panel",
        t.shape.radius_panel,
        0.0,
        40.0,
    );
    range(
        &mut p,
        "shape.radius_button",
        t.shape.radius_button,
        0.0,
        40.0,
    );
    range(&mut p, "shape.border_width", t.shape.border_width, 0.0, 6.0);
    range(&mut p, "shape.shadow.blur", t.shape.shadow.blur, 0.0, 80.0);
    range(
        &mut p,
        "layout.sidebar_width",
        t.layout.sidebar_width,
        160.0,
        600.0,
    );
    range(
        &mut p,
        "layout.editor_width",
        t.layout.editor_width,
        320.0,
        900.0,
    );
    range(&mut p, "layout.spacing", t.layout.spacing, 0.0, 32.0);
    range(
        &mut p,
        "layout.sidebar_row",
        t.layout.sidebar_row,
        20.0,
        80.0,
    );
    let a = &t.artwork;
    for file in [
        &a.wallpaper,
        &a.sidebar,
        &a.toolbar,
        &a.folder,
        &a.agent,
        &a.claude,
        &a.codex,
        &a.shell,
    ] {
        if !file.is_empty()
            && (!file
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                || !matches!(
                    file.rsplit_once('.'),
                    Some((_, "png" | "jpg" | "jpeg" | "svg"))
                ))
        {
            p.push("Artwork must be a PNG, JPEG or SVG filename in themes/artwork".into());
        }
    }
    for (key, value, min, max) in [
        (
            "layout.terminal_opacity",
            t.layout.terminal_opacity,
            0.25,
            1.,
        ),
        ("artwork.opacity", a.opacity, 0., 1.),
        ("artwork.blur", a.blur, 0., 16.),
        ("artwork.scale", a.scale, 1., 4.),
        ("artwork.x", a.x, 0., 1.),
        ("artwork.y", a.y, 0., 1.),
        ("artwork.inset", a.inset, 0., 64.),
        (
            "layout.workspace_padding",
            t.layout.workspace_padding,
            0.,
            48.,
        ),
        ("layout.card_gap", t.layout.card_gap, 0., 32.),
        ("layout.board_gap", t.layout.board_gap, 0., 32.),
    ] {
        range(&mut p, key, value, min, max);
    }
    for (key, value) in [
        ("window.glass_opacity", t.window.glass_opacity),
        ("window.light_brightness", t.window.light_brightness),
        ("window.hover_opacity", t.window.hover_opacity),
        ("window.button_opacity", t.window.button_opacity),
        ("window.card_shadow", t.window.card_shadow),
        ("window.button_shadow", t.window.button_shadow),
        ("window.glass_reflection", t.window.glass_reflection),
        ("window.card_border", t.window.card_border),
        ("window.button_border", t.window.button_border),
        ("window.card_glow", t.window.card_glow),
        ("window.diffusion", t.window.diffusion),
    ] {
        range(&mut p, key, value, 0.0, 100.0);
    }
    range(&mut p, "window.opacity", t.window.opacity, 0.6, 1.0);
    range(&mut p, "window.zoom", t.window.zoom, 0.5, 3.0);
    p
}

/// Write a theme file (full, so it stands alone). Refuses built-in names.
pub fn save(home: &Path, theme: &Theme) -> Result<PathBuf> {
    if !crate::util::is_slug(&theme.name) {
        bail!("theme names must be slugs (a-z 0-9 - _)");
    }
    let problems = validate(theme);
    if !problems.is_empty() {
        bail!("theme '{}':\n  - {}", theme.name, problems.join("\n  - "));
    }
    std::fs::create_dir_all(dir(home))?;
    let mut t = theme.clone();
    t.extends = None;
    // the window settings left at their default aren't written: an older AgentDeck (another
    // PC syncing the folder, a rollback) refuses window settings it doesn't know, and most of
    // them (glass, lights) are new
    let mut table = toml::Table::try_from(&t)?;
    let defaults = toml::Table::try_from(WindowOpts::default())?;
    if let Some(toml::Value::Table(w)) = table.get_mut("window") {
        w.retain(|k, v| k == "opacity" || k == "zoom" || defaults.get(k) != Some(v));
    }
    let body = toml::to_string_pretty(&table)?;
    let p = file_path(home, &theme.name);
    let tmp = p.with_extension("toml.tmp");
    std::fs::write(
        &tmp,
        format!("# AgentDeck theme — https://github.com/gerardogrimaldi/AgentDeck/blob/main/docs/THEMING.md\n\n{body}"),
    )?;
    std::fs::rename(&tmp, &p)?;
    Ok(p)
}

pub fn schema_json() -> String {
    serde_json::to_string_pretty(&schemars::schema_for!(Theme)).unwrap_or_default() + "\n"
}

/// Find an installed font file for a family name ("Segoe UI" → segoeui.ttf).
pub fn find_font(family: &str) -> Option<PathBuf> {
    let want = family.to_lowercase().replace([' ', '-', '_'], "");
    if want.is_empty() || want == "default" {
        return None;
    }
    let known: &[(&str, &[&str])] = &[
        ("segoeui", &["segoeui.ttf"]),
        ("segoeuivariable", &["SegUIVar.ttf"]),
        (
            "cascadiacode",
            &["CascadiaCode.ttf", "CascadiaCode-Regular.ttf"],
        ),
        (
            "cascadiamono",
            &["CascadiaMono.ttf", "CascadiaMono-Regular.ttf"],
        ),
        ("consolas", &["consola.ttf"]),
        ("arial", &["arial.ttf"]),
        ("calibri", &["calibri.ttf"]),
        ("couriernew", &["cour.ttf"]),
        ("verdana", &["verdana.ttf"]),
        ("tahoma", &["tahoma.ttf"]),
        ("lucidaconsole", &["lucon.ttf"]),
    ];
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        dirs.push(
            PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()))
                .join("Fonts"),
        );
        if let Some(l) = dirs::data_local_dir() {
            dirs.push(l.join("Microsoft").join("Windows").join("Fonts"));
        }
    } else {
        // Linux and macOS: the system's and the person's font folders, and the folders in them
        // (Linux keeps fonts one or two levels down: truetype/dejavu/…)
        let home = dirs::home_dir().unwrap_or_default();
        let roots = [
            home.join(".local/share/fonts"),
            home.join(".fonts"),
            home.join("Library/Fonts"),
            PathBuf::from("/usr/share/fonts"),
            PathBuf::from("/usr/local/share/fonts"),
            PathBuf::from("/Library/Fonts"),
            PathBuf::from("/System/Library/Fonts"),
            PathBuf::from("/System/Library/Fonts/Supplemental"),
        ];
        for r in roots {
            font_dirs(&r, 3, &mut dirs);
        }
    }
    for d in &dirs {
        if let Some((_, files)) = known.iter().find(|(k, _)| *k == want) {
            for f in *files {
                if d.join(f).is_file() {
                    return Some(d.join(f));
                }
            }
        }
        let Ok(rd) = std::fs::read_dir(d) else {
            continue;
        };
        let mut best: Option<PathBuf> = None;
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_lowercase();
            if ext != "ttf" && ext != "otf" {
                continue;
            }
            let stem = p
                .file_stem()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_lowercase()
                .replace([' ', '-', '_'], "");
            if stem == want || stem == format!("{want}regular") {
                return Some(p);
            }
            if best.is_none() && stem.starts_with(&want) {
                best = Some(p);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

/// `dir` and the folders in it, down to `depth` levels, that exist.
fn font_dirs(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    if !dir.is_dir() {
        return;
    }
    out.push(dir.to_path_buf());
    if depth == 0 {
        return;
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.filter_map(|e| e.ok()) {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                font_dirs(&e.path(), depth - 1, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_themes_leave_default_window_settings_out() {
        let d = std::env::temp_dir().join(format!("agentdeck-themesave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut t = Theme {
            name: "mine".into(),
            ..Theme::default()
        };
        let p = save(&d, &t).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        // an older AgentDeck reads it: only the settings it knows
        assert!(
            !text.contains("glass") && !text.contains("christmas"),
            "{text}"
        );
        assert!(text.contains("opacity") && text.contains("zoom"), "{text}");
        // a changed one is written
        t.window.glass = true;
        let text = std::fs::read_to_string(save(&d, &t).unwrap()).unwrap();
        assert!(text.contains("glass = true"), "{text}");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn home(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agentdeck-theme-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(dir(&d)).unwrap();
        d
    }

    #[test]
    fn gallery_presets_round_trip() {
        let h = home("gallery");
        for name in [
            "desktop-98",
            "outrun",
            "mission-control",
            "blueprint",
            "soda-pop",
            "lunar",
        ] {
            let t = load(&h, name).unwrap();
            assert!(validate(&t).is_empty());
            let saved = toml::to_string(&t).unwrap();
            assert_eq!(toml::from_str::<Theme>(&saved).unwrap(), t);
        }
        let mut t = Theme::default();
        t.layout.terminal_opacity = 1.1;
        assert!(!validate(&t).is_empty());
    }

    #[test]
    fn terminal_opacity_is_optional_and_bounded() {
        let mut t: Theme = toml::from_str("[layout]").unwrap();
        assert_eq!(t.layout.terminal_opacity, 1.);
        for opacity in [0.25, 0.5, 1.] {
            t.layout.terminal_opacity = opacity;
            assert!(validate(&t).is_empty());
            assert_eq!(
                toml::from_str::<Theme>(&toml::to_string(&t).unwrap()).unwrap(),
                t
            );
        }
        for opacity in [0., 1.1] {
            t.layout.terminal_opacity = opacity;
            assert!(!validate(&t).is_empty());
        }
    }

    #[test]
    fn builtins_load_and_validate() {
        let h = home("b");
        for (n, _) in BUILTIN {
            let t = load(&h, n).unwrap_or_else(|e| panic!("{n}: {e:#}"));
            assert_eq!(&t.name, n);
        }
        assert_eq!(load(&h, "default").unwrap().colors, Colors::default());
        assert!(!load(&h, "daylight").unwrap().dark);
    }

    #[test]
    fn extends_and_override() {
        let h = home("e");
        std::fs::write(
            file_path(&h, "mine"),
            "extends = \"ember\"\n[colors]\naccent = \"#00FF00\"\n",
        )
        .unwrap();
        let t = load(&h, "mine").unwrap();
        assert_eq!(t.colors.accent, "#00FF00");
        assert_eq!(t.colors.bg, "#15100E"); // from ember
        assert_eq!(t.colors.running, Colors::default().running); // from defaults
        assert!(list(&h).iter().any(|(n, b)| n == "mine" && !b));

        std::fs::write(file_path(&h, "loop1"), "extends = \"loop2\"").unwrap();
        std::fs::write(file_path(&h, "loop2"), "extends = \"loop1\"").unwrap();
        assert!(load(&h, "loop1").is_err());

        std::fs::write(file_path(&h, "bad"), "[colors]\nbg = \"blue\"").unwrap();
        assert!(load(&h, "bad")
            .unwrap_err()
            .to_string()
            .contains("colors.bg"));
    }

    #[test]
    fn glass_settings_are_validated_and_backwards_compatible() {
        let t: Theme = toml::from_str("[window]\nglass = true").unwrap();
        assert_eq!(t.window.button_border, 0.0);
        assert_eq!(t.window.card_glow, 0.0);
        for key in [
            "window.hover_opacity",
            "window.button_opacity",
            "window.card_shadow",
            "window.button_shadow",
            "window.glass_reflection",
            "window.card_border",
            "window.button_border",
            "window.card_glow",
        ] {
            for value in [-1, 0, 100, 101] {
                let op = crate::edit::parse_op(&format!("{key}={value}")).unwrap();
                let changed = crate::edit::apply(&t, &[op]).unwrap();
                assert_eq!(
                    validate(&changed).is_empty(),
                    (0..=100).contains(&value),
                    "{key}"
                );
            }
        }
    }

    #[test]
    fn save_roundtrip() {
        let h = home("s");
        let mut t = load(&h, "forest").unwrap();
        t.name = "forest-2".into();
        t.shape.radius_panel = 14.0;
        assert!(!t.window.glass && !t.window.christmas_lights);
        t.window.glass = true;
        t.window.christmas_lights = true;
        t.window.decoration = Decoration::Snowflakes;
        t.window.glass_opacity = 55.0;
        t.window.diffusion = 72.0;
        t.window.light_brightness = 92.0;
        save(&h, &t).unwrap();
        assert_eq!(load(&h, "forest-2").unwrap(), t);
    }
}
