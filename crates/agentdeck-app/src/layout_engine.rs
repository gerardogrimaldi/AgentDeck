use super::*;
use agentdeck_core::layouts::{self, Package};
use egui::{vec2, Rect};
use rquickjs::{
    loader::{BuiltinLoader, BuiltinResolver},
    Context, Module, Runtime,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};

const KIT: &str = "export class View {} export const svg=picture,image=picture; export const div=()=>element('column');";
const BASE: &str = "export class ScrollHandle {static new(){return new ScrollHandle()} scroll_to_item(){}} export const h_flex=()=>element('row'), v_flex=()=>element('column');";
const HERDR: &str = r#"export const machines=()=>[], layout=()=>snapshot.layout, settings=()=>({dark:snapshot.dark}), checking=()=>false,
shared=k=>store.get(k),setShared=(k,v)=>store.set(k,v),openOverlay=()=>{},exec=undefined,hc=undefined,watchFolder=undefined;
export const spaces=()=>snapshot.spaces, panes=()=>snapshot.panes, theme=()=>({...snapshot.theme,foreground:snapshot.theme.text,dim:snapshot.theme.text_muted,muted:snapshot.theme.text_dim,chrome:snapshot.theme.bg}), props=()=>snapshot.props, window=()=>snapshot.window, run=(name,args)=>{action={name,args}};"#;

struct Script {
    ctx: Context,
    deadline: Arc<Mutex<Instant>>,
    tree: Value,
    unsupported: Vec<String>,
    last: Option<Instant>,
    click: i32,
}
impl Script {
    fn new(pkg: &Package, k: &str) -> Result<Self, String> {
        let rt = Runtime::new().map_err(|e| e.to_string())?;
        rt.set_memory_limit(8 * 1024 * 1024);
        rt.set_max_stack_size(256 * 1024);
        let deadline = Arc::new(Mutex::new(Instant::now() + Duration::from_millis(60)));
        let timer = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            Instant::now() >= *timer.lock().unwrap()
        })));
        let mut resolver = BuiltinResolver::default();
        let mut loader = BuiltinLoader::default();
        for (key, body) in [("gpui-kit", KIT), ("gpui-base", BASE), ("herdr", HERDR)]
            .into_iter()
            .chain(pkg.modules.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        {
            if key.contains('/') && !key.starts_with(&format!("{k}/")) {
                continue;
            }
            if !key.contains('/') && !matches!(key, "gpui-kit" | "gpui-base" | "herdr") {
                continue;
            }
            if key.ends_with(".svg") {
                continue;
            }
            resolver.add_module(key);
            loader.add_module(key, body.as_bytes().to_vec());
        }
        rt.set_loader(resolver, loader);
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        ctx.with(|c|{
 c.eval::<(),_>(include_str!("layout-kit.js")).map_err(|e|e.to_string())?;
 let boot=format!("import C from '{k}/main.js'; globalThis.component = C.prototype?.render ? new C() : {{render:()=>C(snapshot)}};");
 Module::evaluate(c.clone(),"entry.js",boot).and_then(|p|p.result::<()>().unwrap_or(Err(rquickjs::Error::WouldBlock))).map_err(|e|format!("{e}: {:?}",c.catch()))
 })?;
        Ok(Self {
            ctx,
            deadline,
            tree: Value::Null,
            unsupported: Vec::new(),
            last: None,
            click: -1,
        })
    }
    fn update(&mut self, data: Value) -> Result<Value, String> {
        *self.deadline.lock().unwrap() = Instant::now() + Duration::from_millis(15);
        let raw = self.ctx.with(|c| {
            let f: rquickjs::Function = c
                .globals()
                .get("renderComponent")
                .map_err(|e: rquickjs::Error| e.to_string())?;
            f.call::<_, String>((data.to_string(), self.click))
                .map_err(|e| format!("{e}: {:?}", c.catch()))
        })?;
        if raw.len() > 131072 {
            return Err("component output too large".into());
        }
        let mut result: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        self.unsupported = serde_json::from_value(result["unsupported"].take()).unwrap_or_default();
        self.tree = result["tree"].take();
        self.last = Some(Instant::now());
        let clicked = self.click >= 0;
        self.click = -1;
        Ok(if clicked {
            result["command"].take()
        } else {
            Value::Null
        })
    }
}

#[derive(Default)]
pub struct Engine {
    name: String,
    checked: Option<Instant>,
    modified: Option<std::time::SystemTime>,
    package: Option<Package>,
    wallpaper: Option<(String, Option<egui::TextureHandle>)>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    scripts: HashMap<String, Result<Script, String>>,
    error: Option<String>,
    pub(super) palette: Option<agentdeck_core::theme::Theme>,
    install_open: bool,
    source: String,
    install_name: String,
    report: String,
    installing: Option<std::sync::mpsc::Receiver<String>>,
}
impl Engine {
    pub fn poll(&mut self, home: &std::path::Path) {
        if self
            .checked
            .is_some_and(|t| t.elapsed() < Duration::from_millis(700))
        {
            return;
        }
        self.checked = Some(Instant::now());
        let name = layouts::active(home);
        if name == "default" || !layouts::valid(&name) {
            self.reset_view();
            self.error = (name != "default").then(|| "Invalid layout name".into());
            self.name = name;
            return;
        }
        let modified = home
            .join("layouts")
            .join(format!("{name}.json"))
            .metadata()
            .and_then(|m| m.modified())
            .ok();
        if name == self.name && modified == self.modified && self.package.is_some() {
            return;
        }
        self.reset_view();
        self.name = name;
        self.modified = modified;
        match layouts::load(home, &self.name) {
            Ok(package) => self.package = Some(package),
            Err(err) => self.error = Some(format!("{}: {err}", self.name)),
        }
    }
    fn reset_view(&mut self) {
        self.package = None;
        self.modified = None;
        self.error = None;
        self.wallpaper = None;
        self.icons.clear();
        self.scripts.clear();
    }
    pub fn enabled(&self) -> bool {
        self.package.is_some() || self.error.is_some()
    }
}

fn number(v: &Value, max: f32) -> f32 {
    v.as_f64().unwrap_or_default().clamp(0., max as f64) as f32
}
fn color(v: &Value) -> Option<Color32> {
    theme::hex(v.as_str())
}
struct Icons<'a> {
    pkg: &'a Package,
    cache: &'a mut HashMap<String, Option<egui::TextureHandle>>,
}
fn render_element(
    icons: &mut Icons<'_>,
    ui: &mut egui::Ui,
    v: &Value,
    click: &mut i32,
    depth: usize,
) {
    if depth > 20 {
        return;
    }
    if let Some(text) = v.as_str() {
        ui.label(text);
        return;
    }
    if !v.is_object() {
        return;
    }
    if let Some(src) = v["source"].as_str() {
        let path = src.strip_prefix("mods/").unwrap_or(src);
        let size = vec2(
            number(&v["width"], 256.).max(12.),
            number(&v["height"], 256.).max(12.),
        );
        if let Some(data) = icons
            .pkg
            .modules
            .get(path)
            .filter(|_| path.ends_with(".svg"))
        {
            if icons.cache.len() < 128 || icons.cache.contains_key(path) {
                let icon = icons.cache.entry(path.into()).or_insert_with(|| {
                    let pixels = artwork::decode(path, data.as_bytes().to_vec(), 0.)?;
                    if pixels.pixels().len() > 262144 {
                        return None;
                    }
                    Some(ui.ctx().load_texture(path, pixels, Default::default()))
                });
                if let Some(icon) = icon {
                    ui.image((icon.id(), size));
                    return;
                }
            }
        }
        if path.ends_with("plus.svg") {
            ui.label("+");
        }
        return;
    }
    let mut margin = egui::Margin::same(number(&v["padding"], 48.) as i8);
    for (side, field) in [
        (&mut margin.left, "left"),
        (&mut margin.right, "right"),
        (&mut margin.bottom, "bottom"),
    ] {
        if v[field].is_number() {
            *side = number(&v[field], 48.) as i8;
        }
    }
    let hover = ui
        .scope_id()
        .with(("hover", v["id"].as_str().unwrap_or_default(), depth));
    let hovered = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(hover).unwrap_or(false));
    if v["center"] == true && v["type"] != "row" {
        margin.top = ((number(&v["height"], 256.) - 20.) / 2.).max(0.) as i8;
    }
    let frame = egui::Frame::new()
        .corner_radius(number(&v["radius"], 32.) as u8)
        .inner_margin(margin)
        .fill(
            color(
                &v[if hovered && v["hover"].is_string() {
                    "hover"
                } else {
                    "background"
                }],
            )
            .unwrap_or(Color32::TRANSPARENT),
        );
    let r = frame
        .show(ui, |ui| {
            let available = ui.available_size();
            if v["maxWidth"].is_number() {
                ui.set_max_width(number(&v["maxWidth"], 4096.).min(available.x));
            }
            let mut min = vec2(
                number(&v["minWidth"], 4096.),
                number(&v["minHeight"], 4096.),
            );
            for axis in 0..2 {
                if available[axis].is_finite()
                    && available[axis] < 16384.
                    && (v["full"] == true
                        || v["grow"] == true && (axis == 0) == ui.layout().main_dir.is_horizontal())
                {
                    min[axis] = available[axis].max(0.);
                }
            }
            ui.set_min_size(min);
            if v["truncate"] == true || v["shrink"] == true {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            } else if v["shrink"] == false {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            }
            if v["height"].is_number() {
                ui.set_min_height((number(&v["height"], 256.) - margin.top as f32).max(0.));
            }
            if v["width"].is_number() {
                ui.set_min_width(number(&v["width"], 512.));
            }
            if v["hover"].is_string()
                || v["height"].is_number() && v["click"].is_number() && v["width"].is_null()
            {
                ui.set_min_width(ui.available_width());
            }
            if let Some(col) = color(&v["color"]) {
                ui.visuals_mut().override_text_color = Some(col);
            }
            if v["gap"].is_number() {
                ui.spacing_mut().item_spacing = Vec2::splat(number(&v["gap"], 40.));
            }
            if v["font"].is_number() {
                ui.style_mut().override_font_id =
                    Some(egui::FontId::proportional(number(&v["font"], 64.).max(8.)));
            }
            let mut body = |ui: &mut egui::Ui| {
                if let Some(text) = v["text"].as_str() {
                    ui.label(text);
                }
                if let Some(children) = v["children"].as_array() {
                    for (index, child) in children.iter().take(128).enumerate() {
                        if index > 0 && v["between"] == true {
                            ui.add_space((ui.available_width() - 46.).max(0.));
                        }
                        if let Some(text) = child.as_str().filter(|_| v["bold"] == true) {
                            ui.strong(text);
                        } else {
                            render_element(icons, ui, child, click, depth + 1);
                        }
                    }
                }
            };
            if v["type"] == "row" && v["alignCenter"] == true && v["height"].is_number() {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), number(&v["height"], 256.)),
                    egui::Layout::left_to_right(egui::Align::Center),
                    body,
                );
            } else if v["type"] == "row" {
                ui.horizontal(body);
            } else {
                body(ui);
            }
        })
        .response;
    if let Some(text) = v["tooltip"].as_str() {
        r.clone().on_hover_text(text);
    }
    if v["pointer"] == true {
        r.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    if let Some(n) = v["click"].as_i64() {
        let response = ui
            .interact(r.rect, r.id.with(n), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered() != hovered && v["hover"].is_string() {
            ui.ctx()
                .data_mut(|d| d.insert_temp(hover, response.hovered()));
            ui.ctx().request_repaint();
        }
        if response.clicked() {
            *click = n as i32;
        }
    }
}

fn split_rects(area: Rect, nodes: &[&Value], row: bool, gap: f32) -> Vec<Rect> {
    let axis = if row { 0 } else { 1 };
    let span = area.size()[axis].max(0.);
    let gap = gap.min(span / nodes.len().max(1) as f32);
    let usable = (span - gap * nodes.len().saturating_sub(1) as f32).max(0.);
    let mut weight = 0.;
    let mut fixed = 0.;
    let sizes: Vec<_> = nodes
        .iter()
        .map(|n| {
            let size = &n["size"];
            let base = number(&size["px"], 16384.).max(number(&n["min"], 16384.));
            let w = if size["px"].is_number() {
                0.
            } else {
                size["weight"].as_f64().unwrap_or(1.) as f32
            };
            weight += w;
            fixed += base;
            (base, w)
        })
        .collect();
    let mut cursor = area.min[axis];
    sizes
        .into_iter()
        .map(|(base, w)| {
            let len = if fixed > usable {
                base * usable / fixed
            } else {
                base + (usable - fixed) * w / weight.max(0.001)
            };
            let mut r = area;
            r.min[axis] = cursor;
            r.max[axis] = (cursor + len).min(area.max[axis]);
            cursor += len + gap;
            r
        })
        .collect()
}
// Activity changes the inbox ranking, never a tab's position.
fn order_panes(rows: &mut [InboxItem], configured: impl Iterator<Item = String>) {
    let ranks: HashMap<_, _> = configured.enumerate().map(|(i, id)| (id, i)).collect();
    let rank = |row: &InboxItem| ranks.get(&row.target).copied().unwrap_or(usize::MAX);
    rows.sort_unstable_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.target.cmp(&b.target)));
}

impl App {
    fn layout_panes(&self) -> Vec<InboxItem> {
        let mut rows = self.session_items();
        order_panes(
            &mut rows,
            self.cfg
                .spaces
                .iter()
                .flat_map(|s| s.panes.iter().map(move |p| format!("{}/{}", s.id, p.id))),
        );
        rows
    }

    pub fn layout_menu(&mut self, ui: &mut egui::Ui) {
        let Some(h) = self.home.as_ref().map(|h| h.shared_dir().to_owned()) else {
            return;
        };
        ui.menu_button("Layouts", |ui| {
            for (id, script) in &self.engine.scripts {
                if let Ok(script) = script {
                    if !script.unsupported.is_empty() {
                        ui.small(format!(
                            "{id} | Unsupported: {}",
                            script.unsupported.join(", ")
                        ));
                    }
                }
            }
            for name in layouts::list(&h) {
                if ui
                    .selectable_label(name == self.engine.name, &name)
                    .clicked()
                {
                    if let Err(e) = layouts::select(&h, &name) {
                        self.note(e.to_string(), true);
                    }
                    self.engine.checked = None;
                    ui.close();
                }
            }
            if ui.button("Install layout...").clicked() {
                self.engine.install_open = true;
                ui.close();
            }
        });
    }
    pub fn layout_view(&mut self, ui: &mut egui::Ui, shown: &agentdeck_core::theme::Theme) {
        let ctx = ui.ctx().clone();
        // Include both vertical margins in the panel height, even at larger text scales.
        let control_h = (ui.text_style_height(&egui::TextStyle::Button) + 8.).max(26.);
        egui::Panel::top("package-bar")
            .exact_size(control_h + 12.)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::chrome())
                    .inner_margin(egui::Margin::symmetric(12, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().button_padding = vec2(9., 3.);
                    ui.spacing_mut().interact_size.y = control_h;
                    ui.spacing_mut().item_spacing.x = 6.;
                    self.layout_menu(ui);
                    if ui.button("Theme").clicked() {
                        self.open_theme_editor();
                    }
                    if ui.button("Search").clicked() {
                        self.palette.toggle();
                    }
                    let drag = ui.add_sized(
                        [(ui.available_width() - 118.).max(0.), control_h],
                        egui::Label::new(RichText::new(&self.engine.name).color(theme::muted()))
                            .truncate()
                            .sense(Sense::drag()),
                    );
                    if drag.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("×").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if ui.button("□").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
                                !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
                            ));
                        }
                        if ui.button("−").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    });
                });
            });
        if let Some(e) = &self.engine.error {
            ui.colored_label(theme::failed(), e);
        }
        let Some(package) = self.engine.package.take() else {
            return;
        };
        if let Some(h) = &self.home {
            artwork::sync(&ctx, h.shared_dir(), &shown.artwork);
        }
        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 0., theme::chrome());
        if self.engine.name == "nightglass-phone" && self.phone.desktop {
            self.standard_view(ui, shown);
        } else if self.engine.name == "nightglass-phone" {
            self.phone_view(ui);
        } else {
            self.layout_node(ui, &package, &package.layout, area);
        }
        self.engine.package = Some(package);
    }
    fn layout_node(&mut self, ui: &mut egui::Ui, pkg: &Package, v: &Value, rect: Rect) {
        if !rect.is_positive() || v["hidden"] == true {
            return;
        }
        let id = v["id"].as_str().unwrap_or_default();
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id)
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.shrink_clip_rect(rect);
        let ui = &mut child;
        if let Some(c) = color(&v["background"]) {
            ui.painter()
                .rect_filled(rect, number(&v["radius"], 48.) as u8, c);
        }
        if v["type"] == "column" && v["background"] == "chrome" {
            ui.painter().vline(
                rect.right() - 1.,
                rect.y_range(),
                egui::Stroke::new(1., theme::pal().border),
            );
        }
        let pad = &v["padding"];
        let margin = if pad.is_array() {
            vec2(number(&pad[1], 128.), number(&pad[0], 128.))
        } else {
            Vec2::splat(number(pad, 128.))
        };
        let inset = match layouts::kind(v) {
            "fellowship" | "agents" | "spaces" | "workspace-chrome" => vec2(10., 2.),
            "status" | "fellowship-status" => vec2(14., 0.),
            "tabs" | "terminals-bar" => vec2(8., ((rect.height() - 34.) * 0.5).max(0.)),
            _ => Vec2::ZERO,
        };
        let area = rect.shrink2(margin + inset);
        if !area.is_positive() {
            return;
        }
        if v["type"] != "block" {
            let Some(nodes) = v["children"].as_array() else {
                return;
            };
            let nodes: Vec<_> = nodes.iter().filter(|x| x["hidden"] != true).collect();
            if v["type"] == "stack" {
                for n in nodes {
                    self.layout_node(ui, pkg, n, area);
                }
                return;
            }
            let rects = split_rects(area, &nodes, v["type"] == "row", number(&v["gap"], 256.));
            for (n, r) in nodes.into_iter().zip(rects) {
                self.layout_node(ui, pkg, n, r);
            }
            return;
        }
        let mut block = ui.new_child(egui::UiBuilder::new().max_rect(area));
        block.shrink_clip_rect(area);
        let ui = &mut block;
        let k = layouts::kind(v);
        match k {
            "workspace" | "terminal" => {
                if area.width() < 140. || area.height() < 100. {
                    ui.label("Expand workspace");
                    return;
                }
                if let Some((key, encoded)) = pkg.background(theme::is_dark(&self.theme)) {
                    if self.engine.wallpaper.as_ref().is_none_or(|(k, _)| k != key) {
                        let texture = Package::decode_background(encoded)
                            .and_then(|data| artwork::decode(key, data, 0.))
                            .map(|im| ui.ctx().load_texture(key, im, Default::default()));
                        self.engine.wallpaper = Some((key.into(), texture));
                    }
                    if let Some((_, Some(tex))) = &self.engine.wallpaper {
                        let ratio = area.size() / tex.resolution_vec2();
                        let uv = Rect::from_center_size(
                            egui::pos2(0.5, 0.5),
                            ratio / ratio.x.max(ratio.y),
                        );
                        ui.painter().image(tex.id(), area, uv, Color32::WHITE);
                    }
                } else {
                    artwork::draw(ui.painter(), area, 0, &self.theme.artwork);
                }
                self.space_view(ui);
            }
            "spaces" => {
                ui.strong("Spaces");
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut pick = None;
                    for sp in &self.cfg.spaces {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
                            if !quest::crest(ui.painter(), r.center(), &sp.id) {
                                ui.painter().circle_filled(r.center(), 4., theme::accent());
                            }
                            if ui
                                .selectable_label(
                                    self.selected.as_ref() == Some(&sp.id),
                                    sp.display_name(),
                                )
                                .clicked()
                            {
                                pick = Some(sp.id.clone());
                            }
                        });
                    }
                    if let Some(s) = pick {
                        self.go_to_space(&s);
                    }
                });
            }
            "agents" | "fellowship" => {
                if k == "fellowship" || self.theme.layout.quest_roster {
                    self.quest_roster(ui)
                } else {
                    self.desktop_sessions(ui)
                }
            }
            "tabs" | "terminals-bar" => {
                ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
                ui.spacing_mut().button_padding.y = 3.;
                ui.spacing_mut().interact_size.y = area.height().min(28.);
                if let Some(sid) = self.selected.clone() {
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let cur = self.tabs.get(&sid).cloned().flatten();
                            if ui.selectable_label(cur.is_none(), "Overview").clicked() {
                                self.tabs.insert(sid.clone(), None);
                            }
                            for row in self
                                .layout_panes()
                                .into_iter()
                                .filter(|i| i.target.split_once('/').is_some_and(|(s, _)| s == sid))
                            {
                                if ui
                                    .selectable_label(cur.as_ref() == Some(&row.target), row.name)
                                    .clicked()
                                {
                                    self.tabs.insert(sid.clone(), Some(row.target));
                                    self.go_to_space(&sid);
                                }
                            }
                        });
                    });
                }
            }
            "workspace-chrome" => {
                if v["content"]["props"]["footer"] == true {
                    ui.add_space(10.);
                    ui.separator();
                    ui.add_space(4.);
                    if ui
                        .add_sized(
                            [ui.available_width(), 30.],
                            egui::Button::new("+   New space"),
                        )
                        .clicked()
                    {
                        self.new_space();
                    }
                } else {
                    ui.horizontal_centered(|ui| {
                        ui.add_space(12.);
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.), Sense::hover());
                        for i in 0..3 {
                            let pos = rect.min + vec2(0., i as f32 * 6.);
                            ui.painter().rect_filled(
                                Rect::from_min_size(pos, vec2(16. - i as f32 * 3., 4.)),
                                1.,
                                theme::accent(),
                            );
                        }
                        ui.label(RichText::new("AgentDeck").strong().size(17.));
                    });
                }
            }
            "status" | "fellowship-status" => self.bottom_bar(ui),
            "files" | "changes" => {
                if ui
                    .button(if k == "files" { "Files" } else { "Changes" })
                    .clicked()
                {
                    if let Some(sid) = self.selected.clone() {
                        if k == "changes" {
                            self.panes_view = PanesView::Git;
                            self.tabs.insert(sid, None);
                        } else if let Some(pid) = self
                            .cfg
                            .space(&sid)
                            .and_then(|s| s.panes.first())
                            .map(|p| p.id.clone())
                        {
                            self.open_pane_folder(&sid, &pid);
                        }
                    }
                }
            }
            "nightglass-phone" => {
                if ui.button("Inbox").clicked() {
                    self.phone.desktop = false;
                }
            }
            _ => self.js_component(ui, pkg, v, id, k),
        }
    }
    fn js_component(&mut self, ui: &mut egui::Ui, pkg: &Package, v: &Value, id: &str, k: &str) {
        if !pkg.modules.contains_key(&format!("{k}/main.js")) {
            ui.colored_label(theme::failed(), format!("Missing: {k}"));
            return;
        }
        let panes:Vec<_>=self.layout_panes().into_iter().map(|i|json!({"id":i.target,"name":i.name,"space":i.space,"status":match i.group{Inbox::Working=>"working",Inbox::Quiet=>"idle",Inbox::NeedsYou=>"blocked",Inbox::Ended=>"done"}})).collect();
        let spaces:Vec<_>=self.cfg.spaces.iter().map(|s|json!({"id":s.id,"name":s.display_name(),"active":self.selected.as_ref()==Some(&s.id)})).collect();
        let slot = self
            .engine
            .scripts
            .entry(id.to_owned())
            .or_insert_with(|| Script::new(pkg, k));
        let mut cmd = Value::Null;
        if let Ok(script) = slot {
            if script.click >= 0
                || script
                    .last
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(500))
            {
                let data = json!({"layout":pkg.layout,"dark":theme::is_dark(&self.theme),"panes":panes,"spaces":spaces,"theme":self.theme.colors,"props":v["content"]["props"],"window":{"width":ui.available_width(),"height":ui.available_height()}});
                match script.update(data) {
                    Ok(c) => cmd = c,
                    Err(e) => *slot = Err(e),
                }
            }
        }
        match slot {
            Err(e) => {
                ui.colored_label(theme::failed(), format!("{k}: {e}"));
            }
            Ok(script) => {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    render_element(
                        &mut Icons {
                            pkg,
                            cache: &mut self.engine.icons,
                        },
                        ui,
                        &script.tree,
                        &mut script.click,
                        0,
                    )
                });
                ui.ctx()
                    .request_repaint_after(Duration::from_millis(if script.click >= 0 {
                        0
                    } else {
                        500
                    }));
            }
        }
        let arg = cmd["args"]["id"].as_str().unwrap_or_default();
        match cmd["name"].as_str() {
            Some("space.new") => self.new_space(),
            Some("space.focus" | "space.select") if self.cfg.space(arg).is_some() => {
                self.go_to_space(arg)
            }
            Some("pane.focus") if self.sessions.contains_key(arg) => {
                if let Some((s, _)) = arg.split_once('/') {
                    self.tabs.insert(s.to_owned(), Some(arg.to_owned()));
                    self.go_to_space(s);
                }
            }
            Some("app.palette") => self.palette.toggle(),
            _ => (),
        }
    }
}

impl Engine {
    pub(super) fn overlay(
        &self,
        base: &agentdeck_core::theme::Theme,
    ) -> agentdeck_core::theme::Theme {
        let mut t = base.clone();
        if self.name == "nightglass-phone" {
            t.layout.phone_inbox = true;
        }
        let Some(pkg) = &self.package else { return t };
        let layout = &pkg.layout;
        let mode = if theme::is_dark(base) {
            "dark"
        } else {
            "light"
        };
        let key = layout["theme"][mode]
            .as_str()
            .or_else(|| layout["theme"].as_str())
            .unwrap_or_default();
        let palette = pkg.palettes.get(key).unwrap_or(&Value::Null);
        let c = &mut t.colors;
        let pick = |s: &str| {
            layout["colors"][s]
                .as_str()
                .or_else(|| palette["colors"][s].as_str())
        };
        for (field, name) in [
            (&mut c.bg, "chrome"),
            (&mut c.bg_alt, "canvas"),
            (&mut c.surface, "surface"),
            (&mut c.accent, "accent"),
            (&mut c.border, "border"),
            (&mut c.text, "foreground"),
            (&mut c.text_dim, "muted"),
            (&mut c.text_muted, "dim"),
            (&mut c.hover, "hover"),
            (&mut c.selected, "selected"),
            (&mut c.input, "input"),
            (&mut c.button, "raised"),
            (&mut c.button_hover, "hover"),
            (&mut c.selection, "selection"),
            (&mut c.running, "working"),
            (&mut c.failed, "blocked"),
        ] {
            if let Some(col) = pick(name).filter(|v| theme::hex(Some(v)).is_some()) {
                *field = col.to_owned();
            }
        }
        for (field, name) in [
            (&mut c.terminal.background, "background"),
            (&mut c.terminal.foreground, "foreground"),
            (&mut c.terminal.cursor, "cursor"),
        ] {
            if let Some(col) = palette[name]
                .as_str()
                .filter(|v| theme::hex(Some(v)).is_some())
            {
                *field = col.to_owned();
            }
        }
        if let Some(alpha) = layout["terminal_opacity"].as_f64() {
            t.layout.terminal_opacity = alpha.clamp(0.25, 1.) as f32;
        }
        if self.name == "nightglass-phone" {
            t.artwork = Default::default();
            t.layout.quest_roster = false;
        }
        t
    }
}

impl App {
    pub fn layout_installer(&mut self, ctx: &egui::Context) {
        let Some(home) = self.home.as_ref().map(|h| h.shared_dir().to_owned()) else {
            return;
        };
        let e = &mut self.engine;
        if let Some(rx) = &e.installing {
            match rx.try_recv() {
                Ok(r) => {
                    e.report = r;
                    e.installing = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    e.report = "Installer stopped".into();
                    e.installing = None;
                }
                Err(_) => ctx.request_repaint_after(Duration::from_millis(200)),
            }
        }
        if !e.install_open {
            return;
        }
        egui::Window::new("Install layout").open(&mut e.install_open).default_width(410.).resizable(true).show(ctx,|ui|{
 ui.label("Paste a GitHub repository or tree URL, or choose a local package.");
 ui.add(egui::TextEdit::singleline(&mut e.source).desired_width(f32::INFINITY).hint_text("https://github.com/owner/repository"));
 ui.horizontal(|ui|{
 for folder in [true,false]{
 if ui.button(if folder{"Choose folder"}else{"ZIP or JSON"}).clicked(){
 let file=if folder{rfd::FileDialog::new().pick_folder()}else{rfd::FileDialog::new().add_filter("Packages",&["json","zip"]).pick_file()};
 if let Some(path)=file{
 e.install_name=path.file_stem().unwrap_or_default().to_string_lossy().to_string();e.source=path.to_string_lossy().to_string();
 }
 }
 }
 });
 ui.label("Layout name (the filename inside layouts, without .json)");
 ui.text_edit_singleline(&mut e.install_name);
 ui.label("Inspect the report before activating. Only enable JavaScript packages you trust.");
 if ui.add_enabled(e.installing.is_none()&&!e.source.is_empty()&&layouts::valid(&e.install_name),egui::Button::new("Install without activating")).clicked(){
 let (send,recv)=std::sync::mpsc::channel();
 let name=e.install_name.clone();let source=e.source.clone();e.installing=Some(recv);e.report="Checking package…".into();
 std::thread::spawn(move||{
 let message=match layouts::install(&home,&name,&source){
 Ok(v)=>format!("Installed {name}. Select it in Layouts.\n{}",serde_json::to_string_pretty(&v["report"]).unwrap_or_default()),
 Err(err)=>format!("{err:#}")
 };
 let _=send.send(message);
 });
 }
 egui::ScrollArea::vertical().max_height(200.).show(ui,|ui|{ui.monospace(&e.report);});
 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_load_clears_old_view_and_recovers() {
        let dir = std::env::temp_dir().join(format!(
            "deck-view-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        layouts::install(
            &dir,
            "pulse",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/pulse"),
        )
        .unwrap();
        let mut e = Engine::default();
        for name in ["pulse", "missing", "pulse", "invalid!", "pulse", "default"] {
            std::fs::write(dir.join("active-layout.txt"), name).unwrap();
            e.checked = None;
            e.poll(&dir);
            assert_eq!(e.package.is_some(), name == "pulse");
            assert_eq!(e.error.is_some(), matches!(name, "missing" | "invalid!"));
        }
        std::fs::remove_file(dir.join("active-layout.txt")).unwrap();
        std::fs::remove_file(dir.join("layouts/pulse.json")).unwrap();
        std::fs::remove_dir(dir.join("layouts")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn activity_never_moves_layout_tabs() {
        let item = |id: &str| InboxItem {
            agent: false,
            target: id.into(),
            name: id.into(),
            space: String::new(),
            color: Color32::WHITE,
            group: Inbox::Quiet,
            what: String::new(),
            quiet: Duration::ZERO,
        };
        let mut rows = ["a/z", "a/1", "a/x", "a/2"].map(item);
        for round in 0..4 {
            rows.rotate_left(1);
            rows[0].group = Inbox::Working;
            rows[1].group = Inbox::NeedsYou;
            rows[2].quiet = Duration::from_secs(round);
            order_panes(&mut rows, ["a/2", "a/1"].into_iter().map(String::from));
            assert_eq!(
                rows.each_ref().map(|r| r.target.as_str()),
                ["a/2", "a/1", "a/x", "a/z"]
            );
        }
    }
    #[test]
    fn nested_bounds() {
        let area = Rect::from_min_size(egui::Pos2::ZERO, vec2(820., 300.));
        let a = json!({"size":{"px":200}});
        let b = json!({"size":{"weight":1}});
        let c = json!({"size":{"weight":2}});
        let r = split_rects(area, &[&a, &b, &c], true, 10.);
        assert_eq!(
            [r[0].width(), r[1].width(), r[2].width()],
            [200., 200., 400.]
        );
        assert_eq!(r[2].right(), area.right());
        let r = split_rects(area, &[&a, &a], false, 0.);
        assert_eq!(r[1].height(), 150.);
    }
    fn module(code: &str) -> Package {
        serde_json::from_value(json!({"layout":{},"modules":{"custom/main.js":code}})).unwrap()
    }
    #[test]
    fn styling_and_diagnostics() {
        let p = module(
            r#"import {div} from "gpui-kit";
        export default ()=>div().min_w(90).min_h(24).max_w(160).truncate().tooltip("Details").relative().child("Hello");"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        script.update(json!({})).unwrap();
        assert_eq!(script.tree["minWidth"], 90);
        assert_eq!(script.tree["minHeight"], 24);
        assert_eq!(script.tree["maxWidth"], 160);
        assert_eq!(script.tree["truncate"], true);
        assert_eq!(script.tree["tooltip"], "Details");
        assert_eq!(script.unsupported, ["relative"]);
    }
    #[test]
    fn lifecycle_and_space_event() {
        let p = module(
            r#"import {View,div,image} from "gpui-kit";
          import {shared,setShared,spaces,run} from "herdr";
          export default class extends View {
            init(){setShared("key",spaces()[0].id)}
            render(){return div().on_mouse_down("left",()=>this.id=shared("key"))
              .on_mouse_up("left",()=>run("space.select",{id:this.id}))
              .child(image("mods/test.svg").size(22))}
          }"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        let data = json!({"spaces":[{"id":"garden"}]});
        script.update(data).unwrap();
        assert_eq!(script.tree["children"][0]["width"], 22);
        script.click = 0;
        assert_eq!(
            script.update(json!({"spaces":[]})).unwrap(),
            json!({"name":"space.select","args":{"id":"garden"}})
        );
    }
    #[test]
    fn render_and_dispatch_click() {
        let mut p = module(include_str!("../../../examples/pulse/mods/pulse/main.js"));
        p.modules.insert(
            "custom/colors.js".into(),
            include_str!("../../../examples/pulse/mods/pulse/colors.js").into(),
        );
        let mut script = Script::new(&p, "custom").unwrap();
        let data = json!({"panes":[{"id":"app/test","name":"Workshop","status":"idle","space":"Lab"}],"props":{"title":"Test"}});
        assert_eq!(script.update(data.clone()).unwrap(), Value::Null);
        assert!(script.tree.to_string().contains("Workshop"));
        script.click = 0;
        assert_eq!(
            script.update(data).unwrap(),
            json!({"name":"pane.focus","args":{"id":"app/test"}})
        );
    }
    #[test]
    fn reject_unavailable_modules_and_interrupt_runaway_code() {
        assert!(Script::new(
            &module("import {readFile} from 'fs'; export default () => readFile('foo');"),
            "custom"
        )
        .is_err());
        let mut script =
            Script::new(&module("export default () => {while(true){}}"), "custom").unwrap();
        assert!(script.update(json!({})).is_err());
    }
}
