use super::*;
use crate::kit::GlassUi;
use agentdeck_core::layouts::{self, Package};
use agentdeck_core::{model::Config, telemetry};
use egui::{vec2, Rect};
use rquickjs::{
    loader::{BuiltinLoader, BuiltinResolver},
    Context, Module, Runtime,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};

const KIT: &str = "export class View {} export const svg=picture,image=picture; \
                   export const div=()=>element('column');";
const BASE: &str = "export const Input=TextField,InputState=TextState; \
    export const Popup={new:(id,trigger)=>(trigger??element('column')).id(String(id)).relative()}; \
    export class ScrollHandle {static new(){return new ScrollHandle()} scroll_to_item(i){this.index=i}} \
    export const h_flex=()=>element('row'), v_flex=()=>element('column');";
/// The `herdr` module. Paths (`home`, `appHome`) and command execution (`exec`,
/// `watchFolder`) are intentionally not given to packages.
const HERDR: &str = r#"
export const home = () => null, appHome = () => null, exec = undefined, watchFolder = undefined;
export const notify = n => postNotice(n), setBadge = v => setBadgeText(v);
export const knownAgents = options =>
    options?.on && options.on !== "@local"
        ? Promise.reject(new Error("Agents on other machines are not listed"))
        : Promise.resolve((snapshot.known_agents ?? []).map(a => ({...a})));
export const agents = () => snapshot.panes.slice(), terminals = () => snapshot.panes.slice();
export const focused = () => {
    const p = snapshot.panes.find(p => p.focused);
    return {agent: p?.address, terminal: p?.address, space: p?.space, tab: p?.tab, pane: p?.id};
};
export const keys = () => snapshot.shortcuts ?? [], layoutOptions = () => snapshot.options ?? {};
export const setAgentOrder = ids => store.set("order", ids), closeOverlay = dismissOverlay;
export const machines = () => snapshot.machines ?? [], layout = () => snapshot.layout;
export const settings = () => ({dark: snapshot.dark}), checking = () => false;
export const shared = k => store.get(k), setShared = setValue, openOverlay = makeOverlay, hc = requestHost;
export const spaces = () => snapshot.spaces, panes = () => snapshot.panes, props = () => snapshot.props;
export const window = () => snapshot.window, run = dispatch;
// AgentDeck's tokens under Herdr's names too: ansi0..15 are the terminal colors, and
// accent_foreground is black or white, whichever reads better on the accent
const ANSI = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
const lum = hex => {
    const m = /^#?([0-9a-f]{6})/i.exec(hex ?? "");
    if (!m) return 0;
    const n = parseInt(m[1], 16), c = v => { v /= 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * c(n >> 16 & 255) + 0.7152 * c(n >> 8 & 255) + 0.0722 * c(n & 255);
};
export const theme = () => {
    const t = snapshot.theme ?? {}, term = t.terminal ?? {};
    const ansi = {};
    ANSI.forEach((name, i) => { ansi["ansi" + i] = term[name]; ansi["ansi" + (i + 8)] = term["bright_" + name]; });
    return {...t, ...ansi, foreground: t.text, background: t.bg, dim: t.text_muted, muted: t.text_dim,
        canvas: t.bg_alt, chrome: t.bg, raised: t.surface, popover: t.surface, unknown: t.text_muted,
        working: t.running, blocked: t.failed, idle: t.text_muted, done: t.accent,
        accent_foreground: lum(t.accent) > 0.35 ? '#000000' : '#ffffff'};
};
"#;
/// No file access: the functions exist so a package that imports them loads, and fail when called.
const FS: &str = "const no = () => Promise.reject(new Error('No file access')); \
                  export const readFile = no, writeFile = no; export default {readFile, writeFile};";
/// Longest a package may keep asking for renders with cx.notify(): about 20 a second.
const NOTIFY_GAP: Duration = Duration::from_millis(50);

struct Script {
    ctx: Context,
    deadline: Arc<Mutex<Instant>>,
    tree: Value,
    popup: Value,
    writes: Value,
    edit: Value,
    drag: Option<(String, String)>,
    unsupported: Vec<String>,
    last: Option<Instant>,
    click: i32,
    /// The script asked for a render (cx.notify()) or has promise jobs waiting.
    dirty: bool,
    /// notify() calls since the last render: {id, title, body, level}.
    notices: Vec<Value>,
    /// setBadge() since the last render: Some(None) clears it.
    badge: Option<Option<String>>,
    /// The whole localStorage when the script changed it in the last render.
    storage: Option<Value>,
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
        let builtin = [
            ("gpui-kit", KIT),
            ("gpui-base", BASE),
            ("herdr", HERDR),
            ("fs/promises", FS),
        ];
        for (key, body) in builtin
            .into_iter()
            .chain(pkg.modules.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        {
            let builtin = matches!(key, "gpui-kit" | "gpui-base" | "herdr" | "fs/promises");
            if !builtin && key.contains('/') && !key.starts_with(&format!("{k}/")) {
                continue;
            }
            if !builtin && !key.contains('/') {
                continue;
            }
            if key.ends_with(".svg") || key.ends_with(".png") {
                continue;
            }
            resolver.add_module(key);
            loader.add_module(key, body.as_bytes().to_vec());
        }
        rt.set_loader(resolver, loader);
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        ctx.with(|c| {
            c.eval::<(), _>(include_str!("layout-kit.js"))
                .map_err(|e| e.to_string())?;
            // a class with render() becomes the component; a plain function renders the snapshot
            let boot = format!(
                "import C from '{k}/main.js'; globalThis.component = \
                 C.prototype?.render ? new C() : {{render:()=>C(snapshot)}};"
            );
            Module::evaluate(c.clone(), "entry.js", boot)
                .and_then(|p| p.result::<()>().unwrap_or(Err(rquickjs::Error::WouldBlock)))
                .map_err(|e| format!("{e}: {:?}", c.catch()))
        })?;
        Ok(Self {
            ctx,
            deadline,
            tree: Value::Null,
            popup: Value::Null,
            writes: Value::Null,
            edit: Value::Null,
            drag: None,
            unsupported: Vec::new(),
            last: None,
            click: -1,
            dirty: false,
            notices: Vec::new(),
            badge: None,
            storage: None,
        })
    }
    /// Give the script its saved localStorage (a JSON object of strings).
    fn load_storage(&mut self, json: &str) {
        self.ctx.with(|c| {
            if let Ok(f) = c.globals().get::<_, rquickjs::Function>("loadStorage") {
                let _ = f.call::<_, ()>((json,));
            }
        });
    }
    fn update(&mut self, data: impl std::borrow::Borrow<Value>) -> Result<Value, String> {
        let data = data.borrow();
        *self.deadline.lock().unwrap() = Instant::now() + Duration::from_millis(15);
        // promise jobs queued since the last render (async work, .then callbacks), with a
        // budget of their own
        self.ctx.with(run_jobs);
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
        self.writes = result["writes"].take();
        self.edit = Value::Null;
        self.popup = result["popup"].take();
        self.tree = result["tree"].take();
        self.notices = serde_json::from_value(result["notices"].take()).unwrap_or_default();
        self.badge = result["badge"]
            .as_object()
            .map(|b| b.get("text").and_then(Value::as_str).map(clean_text));
        self.dirty = result["dirty"] == true || self.ctx.runtime().is_job_pending();
        self.storage = Some(result["storage"].take()).filter(Value::is_object);
        self.last = Some(Instant::now());
        let clicked = self.click >= 0 || self.drag.is_some() || !data["edit"].is_null();
        self.drag = None;
        self.click = -1;
        Ok(if clicked {
            result["command"].take()
        } else {
            Value::Null
        })
    }
}

/// Run the queued promise jobs: waiting on a promise that never settles drives the queue until
/// it is empty. A job that throws stops one round; the interrupt deadline bounds the whole.
fn run_jobs(c: rquickjs::Ctx<'_>) {
    let Ok(never) = c.eval::<rquickjs::Promise, _>("new Promise(() => {})") else {
        return;
    };
    for _ in 0..8 {
        match never.finish::<()>() {
            Err(rquickjs::Error::Exception) => {
                let _ = c.catch();
            }
            _ => break,
        }
    }
}
/// The agents AgentDeck can start on this PC, in Herdr's Program shape plus `run` and
/// `installed`.
fn known_agents() -> Value {
    let here = std::path::Path::new(".");
    let agents = [
        ("claude", "Claude Code", vec!["claude"]),
        ("codex", "Codex", vec!["codex"]),
        (
            "ollama-claude",
            "Claude Code on Ollama",
            vec!["ollama", "launch", "claude"],
        ),
    ];
    agents
        .into_iter()
        .map(|(key, name, run)| {
            let installed = agentdeck_core::launch::which(run[0], here).is_some();
            json!({
                "key": key, "name": name, "icon": null, "tint": false, "tile": null,
                "color": null, "shell": false, "agent": true, "run": run, "installed": installed,
            })
        })
        .collect()
}
/// Where a block's localStorage is kept: per layout and block, on this PC (not synced).
/// None for names that are not plain (they are never turned into paths).
fn storage_path(home: &std::path::Path, layout: &str, block: &str) -> Option<std::path::PathBuf> {
    let plain = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    (plain(layout) && plain(block)).then(|| {
        home.join("state")
            .join("layout-storage")
            .join(layout)
            .join(format!("{block}.json"))
    })
}
/// Most a block may keep in localStorage.
const STORAGE_LIMIT: usize = 512 * 1024;
fn save_storage(path: &std::path::Path, data: &Value) -> std::io::Result<()> {
    let text = data.to_string();
    if text.len() > STORAGE_LIMIT {
        return Err(std::io::Error::other("layout storage over 512 KB"));
    }
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}
/// Herdr's names for AgentDeck actions, for packages that look them up in keys().
const HERDR_ACTIONS: &[(&str, &str)] = &[("palette", "app.palette")];
/// A key combination in Herdr's spelling: "Ctrl+Shift+P" becomes "ctrl-shift-p".
fn herdr_keys(text: &str) -> String {
    text.split('+')
        .filter(|p| !p.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join("-")
        + if text.ends_with('+') { "-+" } else { "" }
}
/// Text from a package for AgentDeck's own UI: one line, no control characters, short.
fn clean_text(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(200)
        .collect::<String>()
        .trim()
        .to_string()
}
#[derive(Clone)]
struct Preview {
    target: String,
    text: String,
    /// The block whose script asked, and its request number (to answer it).
    block: String,
    request: Option<u64>,
}
#[derive(Default)]
pub struct Engine {
    name: String,
    checked: Option<Instant>,
    modified: Option<std::time::SystemTime>,
    package: Option<Package>,
    wallpaper: Option<(String, Option<egui::TextureHandle>)>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    shared: serde_json::Map<String, Value>,
    dialog: Option<Value>,
    changes: Vec<Value>,
    machines_open: bool,
    /// Text a script asked to type into a terminal, waiting for the person to review it.
    preview: Option<Preview>,
    /// Answers for scripts' host requests, by block id: {request, code, stderr}.
    host_results: HashMap<String, Vec<Value>>,
    scripts: HashMap<String, Result<Script, String>>,
    error: Option<String>,
    pub(super) palette: Option<agentdeck_core::theme::Theme>,
    install_open: bool,
    /// The package's badge (setBadge), shown on the Layouts menu.
    badge: Option<String>,
    /// When a package notification was last shown (at most one every few seconds).
    noticed: Option<Instant>,
    /// Package notifications waiting to be shown as the window's message: (text, error).
    outbox: Vec<(String, bool)>,
    /// Agents this PC can run, for knownAgents() (looked up once).
    known_agents: Option<Value>,
    source: String,
    install_name: String,
    report: String,
    installing: Option<std::sync::mpsc::Receiver<String>>,
}
fn apply_layout_change(node: &mut Value, change: &Value) {
    if node["id"] == change["args"]["id"] {
        match change["name"].as_str() {
            Some("layout.show") => node["hidden"] = json!(false),
            Some("layout.hide") => node["hidden"] = json!(true),
            Some("layout.resize") => {
                if let Some(px) = change["args"]["px"].as_f64() {
                    let lo = number(&node["min"], 16384.);
                    let hi = node["max"].as_f64().unwrap_or(16384.) as f32;
                    node["size"] = json!({"px":(px as f32).clamp(lo,hi.max(lo))});
                }
            }
            _ => (),
        }
    } else if let Some(kids) = node.get_mut("children").and_then(Value::as_array_mut) {
        for child in kids {
            apply_layout_change(child, change);
        }
    }
}
impl App {
    fn machine_controls(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.engine.preview.clone() {
            let mut open = true;
            let mut answer = None;
            egui::Window::new("Review terminal input")
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label(format!("Send to {} and press Enter?", p.target));
                    ui.monospace(&p.text);
                    if ui.button("Send and press Enter").clicked() {
                        answer = Some(match self.sessions.get(&p.target) {
                            Some(session) => {
                                session.write(format!("{}\r", p.text).into_bytes());
                                (0, "")
                            }
                            None => (1, "The terminal is gone"),
                        });
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some((1, "Cancelled"));
                    }
                });
            if !open {
                answer = Some((1, "Cancelled"));
            }
            if let Some((code, why)) = answer {
                self.engine.preview = None;
                self.engine.answer(&p.block, p.request, code, why);
            }
        }
        if !self.engine.machines_open {
            return;
        }
        let mut open = true;
        let mut action = None;
        let labels = machine_labels(&self.cfg);
        egui::Window::new("Machines")
            .open(&mut open)
            .resizable(true)
            .default_width(380.)
            // below the layout's button bar, not over it
            .default_pos(egui::pos2(24., 80.))
            .show(ctx, |ui| {
                ui.label("This computer");
                ui.label(self.monitor.label("@local"));
                ui.label("Manage SSH, WSL and Docker panes in your spaces.");
                if let Some(sid) = &self.selected {
                    if ui.button("Add pane in selected space").clicked() {
                        action = Some(("edit", format!("{sid}/new")));
                    }
                }
                // room for a few machines with their buttons; the list scrolls past that
                let room = (ctx.content_rect().height() - 320.).clamp(120., 380.);
                egui::ScrollArea::vertical()
                    .min_scrolled_height(room)
                    .show(ui, |ui| {
                        for s in &self.cfg.spaces {
                            for p in &s.panes {
                                let Some(r) = &p.remote else { continue };
                                let target = format!("{}/{}", s.id, p.id);
                                let running = self.running.contains_key(&target);
                                let id = telemetry::machine_id(r);
                                ui.separator();
                                ui.label(format!("{} / {}", s.display_name(), p.display_name()));
                                if let Some(home) = &self.home {
                                    let kind = match telemetry::transport(r) {
                                        "docker" => "Docker container",
                                        "wsl" => "WSL",
                                        _ => "SSH",
                                    };
                                    let name = labels.get(&id).cloned().unwrap_or_default();
                                    ui.small(format!("{kind} {name}"));
                                    let mut on = telemetry::enabled(&home.dir, &id);
                                    if ui
                                        .checkbox(
                                            &mut on,
                                            "Collect CPU, memory and disk every 5 seconds",
                                        )
                                        .changed()
                                    {
                                        if let Err(e) =
                                            telemetry::configure(&home.dir, &self.cfg, &id, on)
                                        {
                                            ui.label(e.to_string());
                                        }
                                    }
                                    if on {
                                        ui.label(self.monitor.label(&id));
                                    }
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Edit").clicked() {
                                        action = Some(("edit", target.clone()));
                                    }
                                    if ui.button(if running { "Stop" } else { "Start" }).clicked() {
                                        action = Some((
                                            if running { "stop" } else { "start" },
                                            target.clone(),
                                        ));
                                    }
                                    if self.sessions.contains_key(&target)
                                        && ui.button("Focus").clicked()
                                    {
                                        action = Some(("focus", target.clone()));
                                    }
                                });
                            }
                        }
                    });
            });
        self.engine.machines_open = open;
        if let Some((op, target)) = action {
            match op {
                "edit" => {
                    self.engine.machines_open = false;
                    self.open_editor_for(&target);
                }
                "start" => self.start(&target, false),
                "stop" => self.stop(&target),
                _ => {
                    if let Some((s, _)) = target.split_once('/') {
                        self.tabs.insert(s.to_owned(), Some(target.clone()));
                        self.go_to_space(s);
                        self.engine.machines_open = false;
                    }
                }
            }
        }
    }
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
        self.shared.clear();
        self.dialog = None;
        self.preview = None;
        self.host_results.clear();
        self.changes.clear();
        self.badge = None;
    }
    /// Answer a script's host request (it resolves the promise the script waits on).
    fn answer(&mut self, block: &str, request: Option<u64>, code: i32, why: &str) {
        if let Some(request) = request {
            let list = self.host_results.entry(block.to_owned()).or_default();
            if list.len() < 32 {
                list.push(json!({"request": request, "code": code, "stderr": why}));
            }
        }
    }
    pub fn enabled(&self) -> bool {
        self.package.is_some() || self.error.is_some()
    }
}

fn number(v: &Value, max: f32) -> f32 {
    v.as_f64().unwrap_or_default().clamp(0., max as f64) as f32
}
/// A position that may be negative (a layer hanging out of its parent).
fn offset(v: &Value, max: f32) -> Option<f32> {
    v.as_f64()
        .map(|n| n.clamp(-(max as f64), max as f64) as f32)
}
/// Where an absolute layer of size `size` goes in a parent of size `parent`: left/top, else
/// right/bottom measured from the far edge, else the start.
fn layer_position(child: &Value, size: egui::Vec2, parent: egui::Vec2) -> egui::Vec2 {
    let along = |start: &str, end: &str, size: f32, parent: f32| {
        offset(&child[start], 1024.)
            .or_else(|| offset(&child[end], 1024.).map(|e| parent - size - e))
            .unwrap_or(0.)
    };
    vec2(
        along("x", "rightOffset", size.x, parent.x),
        along("y", "bottomOffset", size.y, parent.y),
    )
}
fn color(v: &Value) -> Option<Color32> {
    theme::hex(v.as_str())
}
struct BlockDrag(egui::Id, String);
struct Icons<'a> {
    scope: egui::Id,
    drag: &'a mut Option<(String, String)>,
    edit: &'a mut Value,
    pkg: &'a Package,
    cache: &'a mut HashMap<String, Option<egui::TextureHandle>>,
}
fn opacity_at(f: &Value, time: f64) -> f32 {
    let period = number(&f["period"], 60000.);
    if period < 16. {
        return 1.;
    }
    let phase = ((time * 1000. / period as f64) % 1.) as f32;
    let t = 1. - (phase * 2. - 1.).abs();
    let a = f["from"].as_f64().unwrap_or(1.) as f32;
    let b = f["to"].as_f64().unwrap_or(1.) as f32;
    (a + (b - a) * t).clamp(0., 1.)
}
/// A font family name that means fixed-width text (JetBrains Mono, Fira Code, Consolas…).
fn is_monospace(family: &str) -> bool {
    let f = family.to_ascii_lowercase();
    ["mono", "code", "consol", "courier", "menlo"]
        .iter()
        .any(|m| f.contains(m))
}
/// The font a node's text uses: its own size and family, else what it inherits. Measuring
/// and drawing both use this, so a measured width is the drawn width.
fn node_font(node: &Value, inherited: &egui::FontId) -> egui::FontId {
    let size = if node["font"].is_number() {
        number(&node["font"], 64.).max(8.)
    } else {
        inherited.size
    };
    let mono = match node["family"].as_str() {
        Some(f) => is_monospace(f),
        None => inherited.family == egui::FontFamily::Monospace,
    };
    if mono {
        egui::FontId::monospace(size)
    } else {
        egui::FontId::proportional(size)
    }
}
fn natural_width(ui: &egui::Ui, node: &Value, font: &egui::FontId) -> f32 {
    if let Some(text) = node.as_str() {
        return 3.
            + ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
                .size()
                .x;
    }
    if node["width"].is_number() {
        return number(&node["width"], 512.);
    }
    let font = &node_font(node, font);
    let mut width = 0_f32;
    if let Some(kids) = node["children"].as_array() {
        for child in kids.iter().take(128) {
            if node["type"] == "row" {
                width += natural_width(ui, child, font) + number(&node["gap"], 40.);
            } else {
                width = width.max(natural_width(ui, child, font));
            }
        }
    }
    (width
        + number(&node["left"], 48.)
        + number(&node["right"], 48.)
        + 2. * number(&node["padding"], 48.))
    .max(number(&node["minWidth"], 512.))
}
/// The height a node needs: its own height, else its text line or children, plus padding
/// and border. Used to center children in a row.
fn natural_height(ui: &egui::Ui, node: &Value, font: &egui::FontId) -> f32 {
    if node.is_string() {
        return ui.fonts_mut(|f| f.row_height(font));
    }
    if node["height"].is_number() {
        return number(&node["height"], 4096.);
    }
    if node["full"] == true || node["fullHeight"] == true {
        return 0.;
    }
    let font = &node_font(node, font);
    let gap = number(&node["gap"], 40.);
    let kids: Vec<f32> = node["children"]
        .as_array()
        .into_iter()
        .flatten()
        .take(128)
        .filter(|c| c["absolute"] != true)
        .map(|c| natural_height(ui, c, font))
        .collect();
    let inner = if node["type"] == "row" {
        kids.iter().copied().fold(0., f32::max)
    } else {
        kids.iter().sum::<f32>() + gap * kids.len().saturating_sub(1) as f32
    };
    (inner
        + number(&node["padTop"], 48.)
        + number(&node["bottom"], 48.)
        + 2. * number(&node["padding"], 48.)
        + 2. * number(&node["border"], 8.))
    .max(number(&node["minHeight"], 4096.))
}
/// Icons of Herdr's own built-in mods (workspace-chrome…) that packages refer to without
/// shipping them: AgentDeck's own drawings, by file name. Shapes only; the package tints them.
fn builtin_icon(path: &str) -> Option<&'static str> {
    const OPEN: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"##;
    let body = match path.rsplit('/').next()? {
        "server.svg" => {
            r#"<rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M7 7.5h.01M7 16.5h.01"/>"#
        }
        "monitor.svg" => {
            r#"<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>"#
        }
        "plus.svg" => r#"<path d="M12 5v14M5 12h14"/>"#,
        "check.svg" => r#"<path d="M5 12.5l4.5 4.5L19 7"/>"#,
        "chevron-right.svg" => r#"<path d="M9 6l6 6-6 6"/>"#,
        "chevron-down.svg" => r#"<path d="M6 9l6 6 6-6"/>"#,
        "chevron-left.svg" => r#"<path d="M15 6l-6 6 6 6"/>"#,
        "pin.svg" => r#"<path d="M9 4h6l-1 6 3 3H7l3-3zM12 13v7"/>"#,
        "pin-off.svg" => r#"<path d="M9 4h6l-1 6 3 3H7l3-3zM12 13v7M4 4l16 16"/>"#,
        "branch.svg" => {
            r#"<circle cx="6" cy="5" r="2"/><circle cx="6" cy="19" r="2"/><circle cx="18" cy="8" r="2"/><path d="M6 7v10M18 10c0 4-6 3-12 7"/>"#
        }
        _ => return None,
    };
    // leaked once per name: a handful of tiny strings for the life of the app
    static CACHE: Mutex<Vec<(&'static str, &'static str)>> = Mutex::new(Vec::new());
    let mut cache = CACHE.lock().ok()?;
    if let Some((_, svg)) = cache.iter().find(|(b, _)| *b == body) {
        return Some(svg);
    }
    let svg: &'static str = Box::leak(format!("{OPEN}{body}</svg>").into_boxed_str());
    cache.push((body, svg));
    Some(svg)
}
struct PaneDrag(String);
fn host_icon(path: &str) -> bool {
    matches!(
        path.rsplit('/').next(),
        Some("herdr.png" | "herdr.svg" | "agentdeck.png")
    )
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
    if v["type"] == "input" {
        let mut text = v["value"].as_str().unwrap_or_default().to_owned();
        // the package draws the box: the field itself has no frame and centers its text
        let response = ui.add_sized(
            [ui.available_width(), number(&v["height"], 100.).max(20.)],
            egui::TextEdit::singleline(&mut text)
                .frame(egui::Frame::NONE)
                .align(egui::Align2::LEFT_CENTER)
                .char_limit(2048)
                .hint_text(v["placeholder"].as_str().unwrap_or_default()),
        );
        let submit = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if submit {
            // keep typing in the same field after sending, as a chat box does
            response.request_focus();
        }
        let event = if submit {
            Some("submit")
        } else if response.gained_focus() {
            Some("focus")
        } else if response.lost_focus() {
            Some("blur")
        } else if response.changed() {
            Some("change")
        } else {
            None
        };
        if let Some(event) = event {
            *icons.edit = json!({"id": v["input"], "text": text, "event": event});
        }
        return;
    }
    if let Some(src) = v["source"].as_str() {
        let path = src.strip_prefix("mods/").unwrap_or(src);
        let size = vec2(
            number(&v["width"], 256.).max(12.),
            number(&v["height"], 256.).max(12.),
        );
        if host_icon(path) {
            let icon = icons.cache.entry("@app-icon".into()).or_insert_with(|| {
                let pixels = artwork::decode(
                    "icon-256.png",
                    include_bytes!("../../../assets/icon-256.png").to_vec(),
                    0.,
                )?;
                Some(
                    ui.ctx()
                        .load_texture("AgentDeck", pixels, Default::default()),
                )
            });
            if let Some(icon) = icon {
                ui.image((icon.id(), size));
            }
            return;
        }
        let tint = color(&v["color"]).filter(|_| path.ends_with(".svg"));
        let cache_key = if tint.is_some() {
            format!("mask:{path}")
        } else {
            path.to_owned()
        };
        if let Some(data) = icons
            .pkg
            .modules
            .get(path)
            .or_else(|| icons.pkg.backgrounds.get(src))
            .map(String::as_str)
            .or_else(|| builtin_icon(path))
            .filter(|_| path.ends_with(".png") || path.ends_with(".svg"))
        {
            if icons.cache.len() < 128 || icons.cache.contains_key(&cache_key) {
                let icon = icons.cache.entry(cache_key).or_insert_with(|| {
                    let mut pixels = artwork::decode(
                        path,
                        if path.ends_with(".png") {
                            Package::decode_background(data)?
                        } else {
                            data.as_bytes().to_vec()
                        },
                        0.,
                    )?;
                    if pixels.pixels().len() > 262144 {
                        return None;
                    }
                    if tint.is_some() {
                        for px in pixels.pixels_mut() {
                            *px = Color32::from_white_alpha(px.a());
                        }
                    }
                    Some(ui.ctx().load_texture(path, pixels, Default::default()))
                });
                if let Some(icon) = icon {
                    let alpha = opacity_at(&v["fade"], ui.input(|i| i.time));
                    if v["fade"].is_object() {
                        ui.ctx().request_repaint_after(Duration::from_millis(50));
                    }
                    ui.add(
                        egui::Image::new((icon.id(), size))
                            .tint(tint.unwrap_or(Color32::WHITE).gamma_multiply(alpha)),
                    );
                    return;
                }
            }
        }
        if v["spin"].is_number() {
            ui.add(egui::Spinner::new().size(size.x));
        } else {
            let label = match path.rsplit('/').next().unwrap_or_default() {
                "plus.svg" => "+",
                "monitor.svg" => ">_",
                "server.svg" => "SSH",
                "check.svg" => "\u{2713}",
                "pin.svg" => "+",
                "pin-off.svg" => "-",
                "chevron-right.svg" => ">",
                "chevron-down.svg" => "v",
                "branch.svg" => "Y",
                _ => "\u{2261}",
            };
            ui.label(RichText::new(label).size(size.y));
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
    if v["padTop"].is_number() {
        margin.top = number(&v["padTop"], 48.) as i8;
    }
    let hover = ui
        .scope_id()
        .with(("hover", v["id"].as_str().unwrap_or_default(), depth));
    let hovered = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(hover).unwrap_or(false));
    if v["center"] == true
        && v["type"] != "row"
        && v["padTop"].is_null()
        && v["children"].as_array().is_some_and(|c| c.len() <= 1)
    {
        margin.top = ((number(&v["height"], 256.) - 20.) / 2.).max(0.) as i8;
    }
    let line = color(&v["line"]).unwrap_or(theme::pal().border);
    let frame = egui::Frame::new()
        .outer_margin(egui::Margin::symmetric(
            number(&v["mx"], 24.) as i8,
            number(&v["my"], 24.) as i8,
        ))
        .stroke(egui::Stroke::new(number(&v["border"], 4.), line))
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
            if v["opacity"].is_number() {
                let opacity = number(&v["opacity"], 1.);
                let ms = number(&v["transition"]["opacity"]["duration"], 3000.);
                let alpha = if ms > 0. {
                    ui.ctx().animate_value_with_time(
                        ui.scope_id().with("opacity"),
                        opacity,
                        ms / 1000.,
                    )
                } else {
                    opacity
                };
                ui.multiply_opacity(alpha);
            }
            if v["clip"] == true {
                ui.shrink_clip_rect(ui.max_rect());
            }
            if v["maxHeight"].is_number() {
                ui.set_max_height(number(&v["maxHeight"], 4096.));
            }
            let available = ui.available_size();
            if v["maxWidth"].is_number() {
                ui.set_max_width(number(&v["maxWidth"], 4096.).min(available.x));
            }
            let mut min = vec2(
                number(&v["minWidth"], 4096.),
                number(&v["minHeight"], 4096.),
            );
            for axis in 0..2 {
                if (v[if axis == 0 { "fullWidth" } else { "fullHeight" }] == true
                    || v["full"] == true)
                    && available[axis].is_finite()
                    && available[axis] < 16384.
                {
                    min[axis] = available[axis].max(0.);
                }
            }
            ui.set_min_size(min);
            if v["medium"] == true {
                ui.visuals_mut().override_text_color = Some(theme::muted());
            }
            if v["truncate"] == true || v["shrink"] == true {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            } else if v["shrink"] == false {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            }
            if v["height"].is_number() {
                ui.set_min_height(
                    (number(&v["height"], 256.)
                        - margin.top as f32
                        - margin.bottom as f32
                        - 2. * number(&v["border"], 4.))
                    .max(0.),
                );
            }
            if v["width"].is_number() {
                ui.set_width(
                    (number(&v["width"], 512.)
                        - margin.left as f32
                        - margin.right as f32
                        - 2. * number(&v["border"], 4.))
                    .max(0.),
                );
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
            if v["family"].is_string() || v["font"].is_number() {
                let inherited = ui
                    .style()
                    .override_font_id
                    .clone()
                    .unwrap_or_else(|| egui::FontId::proportional(14.));
                ui.style_mut().override_font_id = Some(node_font(v, &inherited));
            }
            let mut body = |ui: &mut egui::Ui| {
                if let Some(text) = v["text"].as_str() {
                    ui.label(text);
                }
                let Some(children) = v["children"].as_array() else {
                    return;
                };
                let origin = ui.next_widget_position();
                let row = v["type"] == "row";
                let gap = number(&v["gap"], 40.);
                let count = children.len().min(128);
                let width = ui.available_width().max(0.);
                // measured with the font the text is drawn in, or words wrap and get cut off
                let font = ui
                    .style()
                    .override_font_id
                    .clone()
                    .unwrap_or_else(|| egui::TextStyle::Body.resolve(ui.style()));
                let fixed = children
                    .iter()
                    .take(count)
                    .filter(|n| n["grow"] != true && n["absolute"] != true)
                    .map(|c| natural_width(ui, c, &font))
                    .sum::<f32>();
                let grow = children
                    .iter()
                    .take(count)
                    .filter(|n| n["grow"] == true)
                    .count();
                let remain = (width - fixed - gap * count.saturating_sub(1) as f32).max(0.);
                let mut x = if v["end"] == true {
                    remain
                } else if v["center"] == true && grow == 0 {
                    remain * 0.5
                } else {
                    0.
                };
                // the inner height: what is left inside padding and border (a 44 px box with a
                // 1 px border holds 42 px), so the box stays the height it asked for
                let height = if v["height"].is_number() {
                    (number(&v["height"], 256.)
                        - margin.top as f32
                        - margin.bottom as f32
                        - 2. * number(&v["border"], 4.))
                    .max(1.)
                } else if (v["full"] == true || v["fullHeight"] == true)
                    && ui.available_height().is_finite()
                {
                    ui.available_height().clamp(1., 256.)
                } else if row {
                    // as tall as its tallest child (a 40 px button in a row of text-high rows
                    // was clipped to one line)
                    children
                        .iter()
                        .take(count)
                        .filter(|c| c["absolute"] != true)
                        .map(|c| natural_height(ui, c, &font))
                        .fold(
                            ui.text_style_height(&egui::TextStyle::Body).max(15.),
                            f32::max,
                        )
                        .min(4096.)
                } else {
                    ui.text_style_height(&egui::TextStyle::Body).max(15.)
                };
                if row {
                    ui.set_min_height(height);
                }
                for (index, child) in children.iter().take(count).enumerate() {
                    let absolute = child["absolute"] == true;
                    if row || absolute {
                        let w = if child["fullWidth"] == true || child["full"] == true {
                            width
                        } else if child["grow"] == true {
                            remain / grow.max(1) as f32
                        } else {
                            natural_width(ui, child, &font)
                        };
                        let mut pos = origin + vec2(x, 0.);
                        let mut h = height;
                        if absolute {
                            if let Some(own) = child["height"].as_f64() {
                                h = (own as f32).clamp(1., 4096.);
                            }
                            pos = origin + layer_position(child, vec2(w, h), vec2(width, height));
                        }
                        let rect = Rect::from_min_size(pos, vec2(w.max(1.), h));
                        let mut slot = ui.new_child(
                            egui::UiBuilder::new()
                                .id_salt(index)
                                .max_rect(rect)
                                .layout(egui::Layout::top_down(egui::Align::Min)),
                        );
                        if row && v["alignCenter"] == true && !absolute {
                            let h = natural_height(ui, child, &font).min(height);
                            slot.add_space(((height - h) * 0.5).max(0.));
                        }
                        render_element(icons, &mut slot, child, click, depth + 1);
                        if !absolute {
                            x += w + gap;
                            if v["between"] == true && grow == 0 {
                                x += remain / count.saturating_sub(1).max(1) as f32;
                            }
                        }
                    } else if let Some(text) = child.as_str().filter(|_| v["bold"] == true) {
                        ui.strong(text);
                    } else {
                        let before = ui.next_widget_position();
                        render_element(icons, ui, child, click, depth + 1);
                        if v["track"].as_u64() == Some(index as u64) {
                            ui.scroll_to_rect(
                                Rect::from_two_pos(before, ui.next_widget_position()),
                                None,
                            );
                        }
                    }
                }
                if row {
                    ui.set_min_width((x - gap).clamp(0., width));
                }
            };
            if v["scrollX"] == true {
                egui::ScrollArea::horizontal()
                    .id_salt((depth, v["id"].as_str()))
                    .max_height(number(&v["height"], 1024.).max(32.))
                    .show(ui, body);
            } else if v["scroll"] == true {
                egui::ScrollArea::vertical()
                    .id_salt((depth, v["id"].as_str()))
                    .auto_shrink([false, false])
                    .show(ui, body);
            } else {
                body(ui);
            }
        })
        .response;
    for (key, edge) in [
        ("bt", [r.rect.left_top(), r.rect.right_top()]),
        ("bb", [r.rect.left_bottom(), r.rect.right_bottom()]),
        ("bl", [r.rect.left_top(), r.rect.left_bottom()]),
    ] {
        if v[key].is_number() {
            ui.painter()
                .line_segment(edge, egui::Stroke::new(number(&v[key], 4.), line));
        }
    }
    if let Some(text) = v["tooltip"].as_str() {
        r.clone().on_hover_text(text);
    }
    if v["pointer"] == true {
        r.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    if let Some(n) = v["click"].as_i64() {
        let draggable = v["drag"] == true;
        let response = ui
            .interact(
                r.rect,
                r.id.with(n),
                if draggable {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                },
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if draggable {
            if let Some(id) = v["id"].as_str() {
                response.dnd_set_drag_payload(BlockDrag(icons.scope, id.into()));
                if response
                    .dnd_hover_payload::<BlockDrag>()
                    .is_some_and(|d| d.0 == icons.scope)
                {
                    ui.painter().hline(
                        r.rect.x_range(),
                        r.rect.top(),
                        egui::Stroke::new(2., theme::accent()),
                    );
                }
                if let Some(source) = response
                    .dnd_release_payload::<BlockDrag>()
                    .filter(|d| d.0 == icons.scope && d.1 != id)
                {
                    *icons.drag = Some((source.1.clone(), id.into()));
                }
            }
        }
        if response.hovered() != hovered && v["hover"].is_string() {
            ui.ctx()
                .data_mut(|d| d.insert_temp(hover, response.hovered()));
            if let Some(event) = v[if response.hovered() { "enter" } else { "leave" }]
                .as_i64()
                .filter(|_| *click < 0)
            {
                *click = event as i32;
            }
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
    let mut lengths = Vec::new();
    let mut flexible = Vec::new();
    for (index, n) in nodes.iter().enumerate() {
        let max = n["max"].as_f64().unwrap_or(16384.) as f32;
        let base = number(&n["size"]["px"], 16384.)
            .max(number(&n["min"], 16384.))
            .min(max);
        lengths.push(base);
        if n["size"]["px"].is_null() {
            let weight = n["size"]["weight"].as_f64().unwrap_or(1.) as f32;
            if weight > 0. {
                flexible.push((index, weight, max));
            }
        }
    }
    let total: f32 = lengths.iter().sum();
    if total > usable {
        for length in &mut lengths {
            *length *= usable / total;
        }
    }
    let mut free = usable - total;
    while free > 0.001 && !flexible.is_empty() {
        let weight: f32 = flexible.iter().map(|x| x.1).sum();
        let round = free;
        let before = flexible.len();
        flexible.retain(|&(index, w, max)| {
            let added = (round * w / weight).min(max - lengths[index]);
            lengths[index] += added;
            free -= added;
            lengths[index] < max
        });
        if before == flexible.len() {
            break;
        }
    }
    let mut cursor = area.min[axis];
    lengths
        .into_iter()
        .map(|len| {
            let mut r = area;
            r.min[axis] = cursor;
            r.max[axis] = (cursor + len).min(area.max[axis]);
            cursor += len + gap;
            r
        })
        .collect()
}
/// A machine's readable name: the container, the WSL distro ("wsl" for the default one) or
/// the SSH host without the user, in plain characters.
fn machine_name(r: &agentdeck_core::model::Remote) -> String {
    let raw = if let Some(c) = &r.docker {
        c.as_str()
    } else if let Some(d) = &r.wsl {
        if d.is_empty() {
            "wsl"
        } else {
            d.as_str()
        }
    } else {
        let host = r.ssh.as_deref().unwrap_or("remote");
        host.rsplit_once('@').map_or(host, |(_, h)| h)
    };
    let name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    if name.is_empty() {
        "remote".into()
    } else {
        name
    }
}
/// Machine labels shown to packages and in the Machines window, by opaque id: the readable
/// name, with the start of the id added when two machines share a name.
fn machine_labels(cfg: &Config) -> BTreeMap<String, String> {
    let targets = telemetry::targets(cfg);
    let names: Vec<_> = targets.values().map(machine_name).collect();
    targets
        .keys()
        .zip(&names)
        .map(|(id, name)| {
            let shared = names.iter().filter(|n| *n == name).count() > 1;
            let label = if shared {
                format!("{name}-{}", &id[..6])
            } else {
                name.clone()
            };
            (id.clone(), label)
        })
        .collect()
}
/// Fresh samples by machine label (`@local` for this PC), as AgentDeck measures them (bytes,
/// percent, seconds). Stale and failed readings and machines no longer configured are left
/// out, so a package shows "unavailable" and never zeros.
fn machine_stats(
    data: &telemetry::Snapshot,
    labels: &BTreeMap<String, String>,
    now: u64,
) -> serde_json::Map<String, Value> {
    let mut stats = serde_json::Map::new();
    for (id, entry) in data {
        let Some(sample) = entry
            .sample
            .as_ref()
            .filter(|s| !s.stale(now) && !entry.failed)
        else {
            continue;
        };
        let key = if id == "@local" {
            id
        } else if let Some(label) = labels.get(id) {
            label
        } else {
            continue;
        };
        stats.insert(key.clone(), sample.to_json());
    }
    stats
}
/// The machine a space is on, for `spaces()`: that of its current tab, or of its first pane
/// when it has no current tab (a space that isn't selected still has one). Null for this PC.
fn space_machine(panes: &[Value], space: &str, current: Option<&str>) -> Value {
    let mut of_space = panes.iter().filter(|p| p["space"] == space);
    let pane = match current {
        Some(t) => of_space.find(|p| p["id"] == t),
        None => of_space.next(),
    };
    pane.map(|p| p["machine"].clone()).unwrap_or(Value::Null)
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

    /// The installed layouts and the one in use, for the Theme panel's Layout picker.
    pub fn layout_choices(&self) -> (Vec<String>, String) {
        let list = self
            .home
            .as_ref()
            .map(|h| layouts::list(h.shared_dir()))
            .unwrap_or_default();
        (list, self.engine.name.clone())
    }
    /// Switch to a layout (from the Theme panel).
    pub fn pick_layout(&mut self, name: &str) {
        let Some(h) = self.home.as_ref().map(|h| h.shared_dir().to_owned()) else {
            return;
        };
        if let Err(e) = layouts::select(&h, name) {
            self.note(e.to_string(), true);
        }
        self.engine.checked = None;
    }
    /// Open the window that installs a layout package.
    pub fn open_layout_installer(&mut self) {
        self.engine.install_open = true;
    }
    pub fn layout_menu(&mut self, ui: &mut egui::Ui) {
        let Some(h) = self.home.as_ref().map(|h| h.shared_dir().to_owned()) else {
            return;
        };
        let label = match &self.engine.badge {
            Some(b) => format!("Layouts · {b}"),
            None => "Layouts".to_string(),
        };
        ui.menu_button(label, |ui| {
            crate::theme::roomy_menu(ui);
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
                if ui.pick(name == self.engine.name, &name).clicked() {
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
                    if ui.button("Machines").clicked() {
                        self.engine.machines_open = true;
                    }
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
        // keep the layout off the window's bottom border (packages expect a framed window)
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 0., theme::chrome());
        let mut area = full;
        area.max.y = (area.max.y - 8.).max(area.min.y);
        let mut package = package;
        self.layout_node(ui, &package, &package.layout, area);
        if let Some(dialog) = self.engine.dialog.clone() {
            let mut open = true;
            let module = dialog["mod"].as_str().unwrap_or_default();
            let node = json!({"content":{"props":dialog["props"]}});
            egui::Window::new(module)
                .id(egui::Id::unique("external-package-dialog"))
                .open(&mut open)
                .default_size(vec2(
                    number(&dialog["width"], 720.).max(220.),
                    number(&dialog["height"], 600.).max(120.),
                ))
                .show(&ctx, |ui| {
                    self.js_component(ui, &package, &node, "@dialog", module)
                });
            if !open {
                self.engine.dialog = None;
                self.engine.scripts.remove("@dialog");
            }
        }
        for change in self.engine.changes.drain(..) {
            apply_layout_change(&mut package.layout, &change);
        }
        self.machine_controls(&ctx);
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
        let inset = if pkg.runs_script(layouts::kind(v)) {
            Vec2::ZERO
        } else {
            match layouts::kind(v) {
                "agents" | "spaces" | "workspace-chrome" => vec2(10., 2.),
                "status" | "fellowship-status" => vec2(14., 0.),
                "tabs" | "terminals-bar" => vec2(8., ((rect.height() - 34.) * 0.5).max(0.)),
                _ => Vec2::ZERO,
            }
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
        if pkg.runs_script(k) {
            self.js_component(ui, pkg, v, id, k);
            return;
        }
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
                if v["content"]["pane"]["lone"] == true {
                    if let Some((space, t)) = self
                        .selected
                        .as_deref()
                        .and_then(|id| {
                            Some((self.cfg.space(id)?.clone(), self.tabs.get(id)?.clone()?))
                        })
                        .filter(|(_, t)| self.sessions.contains_key(t))
                    {
                        self.console(ui, &space, &t, theme::accent());
                        return;
                    }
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
                            ui.painter().circle_filled(r.center(), 4., theme::accent());
                            if ui
                                .pick(self.selected.as_ref() == Some(&sp.id), sp.display_name())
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
            "agents" => self.desktop_sessions(ui),
            "tabs" | "terminals-bar" => {
                ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
                ui.spacing_mut().button_padding.y = 3.;
                ui.spacing_mut().interact_size.y = area.height().min(28.);
                if let Some(sid) = self.selected.clone() {
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let cur = self.tabs.get(&sid).cloned().flatten();
                            if ui.pick(cur.is_none(), "Overview").clicked() {
                                self.tabs.insert(sid.clone(), None);
                            }
                            for row in self
                                .layout_panes()
                                .into_iter()
                                .filter(|i| i.target.split_once('/').is_some_and(|(s, _)| s == sid))
                            {
                                let tab = ui.add(
                                    egui::Button::selectable(
                                        cur.as_ref() == Some(&row.target),
                                        row.name,
                                    )
                                    .sense(Sense::click_and_drag()),
                                );
                                tab.dnd_set_drag_payload(PaneDrag(row.target.clone()));
                                if tab.dnd_hover_payload::<PaneDrag>().is_some() {
                                    ui.painter().vline(
                                        tab.rect.left(),
                                        tab.rect.y_range(),
                                        egui::Stroke::new(2., theme::accent()),
                                    );
                                }
                                if let Some(source) = tab.dnd_release_payload::<PaneDrag>() {
                                    if let Some((s, pid)) =
                                        source.0.split_once('/').filter(|(s, _)| *s == sid)
                                    {
                                        if let Some(to) = self.cfg.space(s).and_then(|sp| {
                                            sp.panes
                                                .iter()
                                                .position(|p| row.target == format!("{s}/{}", p.id))
                                        }) {
                                            self.move_pane_to(s, pid, to);
                                        }
                                    }
                                }
                                if tab.clicked() {
                                    self.tabs.insert(sid.clone(), Some(row.target));
                                    self.go_to_space(&sid);
                                }
                            }
                            let browser: Vec<_> = self
                                .web
                                .of_space(&sid)
                                .map(|w| (w.id.clone(), w.label()))
                                .collect();
                            for (id, label) in browser {
                                if ui.pick(cur.as_ref() == Some(&id), label).clicked() {
                                    self.tabs.insert(sid.clone(), Some(id));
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

            _ => self.js_component(ui, pkg, v, id, k),
        }
    }
    /// What a package's script sees: panes, spaces, machines, theme, shortcuts and shared values.
    fn js_snapshot(&self, ui: &egui::Ui, pkg: &Package, v: &Value, k: &str) -> Value {
        let labels = machine_labels(&self.cfg);
        let stats = machine_stats(&self.monitor.data, &labels, telemetry::now());
        let shared = self.engine.shared.clone();
        // a pane id used in one space only is its own address; otherwise "space:pane"
        let mut uses = HashMap::new();
        for pid in self
            .sessions
            .keys()
            .filter_map(|t| t.split_once('/').map(|(_, p)| p))
        {
            *uses.entry(pid).or_insert(0) += 1;
        }
        let panes: Vec<_> = self
            .layout_panes()
            .into_iter()
            .map(|i| {
                let (space, pid) = i.target.split_once('/').unwrap_or_default();
                let remote = self
                    .cfg
                    .space(space)
                    .and_then(|s| s.pane(pid))
                    .and_then(|p| p.remote.as_ref());
                let machine = remote.and_then(|r| labels.get(&telemetry::machine_id(r)));
                let focused = self.selected.as_deref() == Some(space)
                    && self.tabs.get(space).and_then(|t| t.as_ref()) == Some(&i.target);
                let local = if uses.get(pid) == Some(&1) {
                    pid.to_string()
                } else {
                    format!("{space}:{pid}")
                };
                let address = machine.map(|m| format!("{m}/{local}")).unwrap_or(local);
                let status = match i.group {
                    Inbox::Working => "working",
                    Inbox::Quiet => "idle",
                    Inbox::NeedsYou => "blocked",
                    Inbox::Ended => "done",
                };
                json!({
                    "id": i.target,
                    "name": i.name,
                    "title": i.name,
                    "tab": i.target,
                    "address": address,
                    "pane": i.target,
                    "terminal": address,
                    "space": space,
                    "space_name": i.space,
                    "machine": machine,
                    "focused": focused,
                    "program": {"agent": i.agent, "name": i.name},
                    "state": "live",
                    "status": status,
                })
            })
            .collect();
        let spaces: Vec<_> = self
            .cfg
            .spaces
            .iter()
            .map(|s| {
                let tabs: Vec<_> = panes
                    .iter()
                    .filter(|p| p["space"] == s.id)
                    .map(|p| json!({"name": p["name"], "id": p["id"], "named": true}))
                    .collect();
                let current = self.tabs.get(&s.id).and_then(|t| t.as_deref());
                json!({
                    "id": s.id,
                    "name": s.display_name(),
                    "active": self.selected.as_ref() == Some(&s.id),
                    "tabs": tabs,
                    "machine": space_machine(&panes, &s.id, current),
                })
            })
            .collect();
        let machines: Vec<_> = labels
            .iter()
            .map(|(id, m)| {
                // a machine with an open session is reachable; others are just configured
                let open = panes.iter().any(|p| p["machine"] == m.as_str());
                json!({
                    "name": m,
                    "layout": "ready",
                    "state": if open { "connected" } else { "disconnected" },
                    "id": id,
                    "telemetry": stats.get(m),
                })
            })
            .collect();
        let mut shortcuts: Vec<_> = Vec::new();
        for a in agentdeck_core::shortcuts::ACTIONS {
            let text = crate::shortcuts::text(a.id);
            let keys = if text == "\u{2014}" { "" } else { &text };
            shortcuts.push(json!({"section": "global", "action": a.id, "keys": keys}));
            // the same binding under Herdr's name and spelling
            if let Some((_, herdr)) = HERDR_ACTIONS.iter().find(|(id, _)| *id == a.id) {
                let keys = herdr_keys(keys);
                shortcuts.push(json!({"section": "global", "action": herdr, "keys": keys}));
            }
        }
        json!({
            "shortcuts": shortcuts,
            "shared": shared,
            "module": k,
            "machines": machines,
            "layout": pkg.layout,
            "dark": theme::is_dark(&self.theme),
            "panes": panes,
            "spaces": spaces,
            "theme": self.theme.colors,
            "known_agents": self.engine.known_agents,
            "props": v["content"]["props"],
            "window": {
                "width": ui.available_width(),
                "height": ui.available_height(),
                "platform": std::env::consts::OS,
                "active": ui.input(|i| i.focused),
            },
        })
    }
    fn js_component(&mut self, ui: &mut egui::Ui, pkg: &Package, v: &Value, id: &str, k: &str) {
        for (text, error) in std::mem::take(&mut self.engine.outbox) {
            self.note(text, error);
        }
        if !pkg.modules.contains_key(&format!("{k}/main.js")) {
            ui.colored_label(theme::failed(), format!("Missing: {k}"));
            return;
        }
        let refresh = self.engine.scripts.get(id).is_none_or(|entry| {
            entry.as_ref().is_ok_and(|script| {
                !script.edit.is_null()
                    || script.drag.is_some()
                    || script.click >= 0
                    || script.dirty && script.last.is_none_or(|t| t.elapsed() >= NOTIFY_GAP)
                    || self.engine.host_results.contains_key(id)
                    || script
                        .last
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(500))
            })
        });
        if refresh && self.engine.known_agents.is_none() {
            self.engine.known_agents = Some(known_agents());
        }
        let mut snapshot = refresh.then(|| self.js_snapshot(ui, pkg, v, k));
        let slot = self.engine.scripts.entry(id.to_owned()).or_insert_with(|| {
            let mut script = Script::new(pkg, k)?;
            let saved = self
                .home
                .as_ref()
                .and_then(|h| storage_path(&h.dir, &self.engine.name, id))
                .and_then(|p| std::fs::read_to_string(p).ok());
            if let Some(json) = saved {
                script.load_storage(&json);
            }
            Ok(script)
        });
        let mut cmd = Value::Null;
        if let Ok(script) = slot {
            if let Some(data) = snapshot.as_mut() {
                data["drag"] = json!(script.drag);
                data["edit"] = script.edit.take();
                data["host_results"] =
                    json!(self.engine.host_results.remove(id).unwrap_or_default());
                match script.update(&*data) {
                    Ok(c) => {
                        cmd = c;
                        if let Some(data) = script.storage.take() {
                            let path = self
                                .home
                                .as_ref()
                                .and_then(|h| storage_path(&h.dir, &self.engine.name, id));
                            if let Some(path) = path {
                                if let Err(e) = save_storage(&path, &data) {
                                    let text = format!("{}: {e}", self.engine.name);
                                    self.engine.outbox.push((text, true));
                                }
                            }
                        }
                        if let Some(badge) = script.badge.take() {
                            self.engine.badge = badge.filter(|b| !b.is_empty());
                        }
                        // at most one package notification every 3 s, in the window's message line
                        for n in std::mem::take(&mut script.notices) {
                            if self
                                .engine
                                .noticed
                                .is_some_and(|t| t.elapsed() < Duration::from_secs(3))
                            {
                                break;
                            }
                            let title = clean_text(n["title"].as_str().unwrap_or_default());
                            let body = clean_text(n["body"].as_str().unwrap_or_default());
                            if title.is_empty() && body.is_empty() {
                                continue;
                            }
                            self.engine.noticed = Some(Instant::now());
                            let text = match (title.is_empty(), body.is_empty()) {
                                (false, false) => format!("{title}: {body}"),
                                (false, true) => title,
                                _ => body,
                            };
                            let error = matches!(n["level"].as_str(), Some("error" | "warning"));
                            let text = format!("{}: {text}", self.engine.name);
                            self.engine.outbox.push((text, error));
                        }
                        if script.dirty {
                            ui.ctx().request_repaint_after(NOTIFY_GAP);
                        }
                        if let Some(writes) = script.writes.as_object() {
                            for (key, value) in writes {
                                if value.is_null() {
                                    self.engine.shared.remove(key);
                                } else if self.engine.shared.len() < 128
                                    || self.engine.shared.contains_key(key)
                                {
                                    self.engine.shared.insert(key.clone(), value.clone());
                                }
                            }
                        }
                    }
                    Err(e) => *slot = Err(e),
                }
            }
        }
        match slot {
            Err(e) => {
                ui.colored_label(theme::failed(), format!("{k}: {e}"));
            }
            Ok(script) => {
                let mut render = |ui: &mut egui::Ui| {
                    render_element(
                        &mut Icons {
                            pkg,
                            cache: &mut self.engine.icons,
                            scope: egui::Id::unique(("component", id)),
                            drag: &mut script.drag,
                            edit: &mut script.edit,
                        },
                        ui,
                        &script.tree,
                        &mut script.click,
                        0,
                    )
                };
                if script.tree["full"] == true {
                    render(ui);
                } else {
                    egui::ScrollArea::vertical().show(ui, render);
                }
                if !script.popup.is_null() {
                    let mut open = true;
                    egui::Window::new(k)
                        .id(egui::Id::unique(("layout-popup", id)))
                        .open(&mut open)
                        .default_size(vec2(
                            number(&script.popup["width"], 600.).max(160.),
                            number(&script.popup["height"], 500.).max(80.),
                        ))
                        .show(ui.ctx(), |ui| {
                            render_element(
                                &mut Icons {
                                    pkg,
                                    cache: &mut self.engine.icons,
                                    scope: egui::Id::unique(("component", id)),
                                    drag: &mut script.drag,
                                    edit: &mut script.edit,
                                },
                                ui,
                                &script.popup["tree"],
                                &mut script.click,
                                0,
                            );
                        });
                    if !open {
                        script.click = script.popup["close"].as_i64().unwrap_or(-1) as i32;
                    }
                }
                ui.ctx().request_repaint_after(Duration::from_millis(
                    if !script.edit.is_null() || script.drag.is_some() || script.click >= 0 {
                        0
                    } else {
                        500
                    },
                ));
            }
        }
        let commands = cmd["commands"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(&cmd));
        for cmd in commands.iter().take(32) {
            let arg = ["id", "pane", "terminal"]
                .iter()
                .find_map(|key| cmd["args"][*key].as_str())
                .unwrap_or_default();
            let arg = snapshot
                .as_ref()
                .and_then(|s| s["panes"].as_array())
                .into_iter()
                .flatten()
                .find(|p| p["address"] == arg)
                .and_then(|p| p["id"].as_str())
                .unwrap_or(arg);
            match cmd["name"].as_str() {
                Some("layout.show" | "layout.hide" | "layout.resize") => {
                    self.engine.changes.push(cmd.clone());
                    ui.ctx().request_repaint();
                }
                Some("overlay.open")
                    if cmd["args"]["mod"]
                        .as_str()
                        .is_some_and(|m| pkg.runs_script(m)) =>
                {
                    self.engine.scripts.remove("@dialog");
                    self.engine.dialog = Some(cmd["args"].clone());
                }
                Some("overlay.close") => {
                    self.engine.dialog = None;
                    self.engine.scripts.remove("@dialog");
                }
                Some("compose.preview") => {
                    let request = cmd["args"]["request"].as_u64();
                    let text = cmd["args"]["text"].as_str().filter(|s| {
                        !s.is_empty() && s.len() <= 8192 && !s.chars().any(char::is_control)
                    });
                    match text {
                        _ if !self.sessions.contains_key(arg) => {
                            self.engine.answer(id, request, 1, "No such terminal")
                        }
                        None => self.engine.answer(id, request, 1, "Only one line of text"),
                        // one review at a time: a second request waits for no one
                        Some(_) if self.engine.preview.is_some() => {
                            self.engine
                                .answer(id, request, 1, "Another send is waiting")
                        }
                        Some(text) => {
                            self.engine.preview = Some(Preview {
                                target: arg.to_owned(),
                                text: text.to_owned(),
                                block: id.to_owned(),
                                request,
                            })
                        }
                    }
                }
                Some("space.move") if self.cfg.space(arg).is_some() => {
                    if let Some(to) = cmd["args"]["index"]
                        .as_u64()
                        .and_then(|v| v.checked_sub(1))
                        .filter(|v| *v < self.cfg.spaces.len() as u64)
                    {
                        self.move_space_to(arg, to as usize);
                    }
                }
                Some("space.new") => self.new_space(),
                Some("space.focus" | "space.select") if self.cfg.space(arg).is_some() => {
                    self.go_to_space(arg)
                }
                Some("pane.focus" | "terminal.peek" | "agent.focus" | "tab.select")
                    if self.sessions.contains_key(arg) =>
                {
                    if let Some((s, _)) = arg.split_once('/') {
                        self.tabs.insert(s.to_owned(), Some(arg.to_owned()));
                        self.go_to_space(s);
                    }
                }
                Some("app.palette") => self.palette.toggle(),
                Some("app.settings") => self.engine.machines_open = true,
                _ => (),
            }
        }
    }
}
impl Engine {
    pub(super) fn overlay(
        &self,
        base: &agentdeck_core::theme::Theme,
    ) -> agentdeck_core::theme::Theme {
        let mut t = base.clone();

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
        if pkg.layout["background"] == "canvas" {
            t.artwork = Default::default();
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
        egui::Window::new("Install layout")
            .open(&mut e.install_open)
            .default_width(410.)
            .resizable(true)
            .show(ctx, |ui| {
                ui.label("Paste a GitHub repository or tree URL, or choose a local package.");
                ui.add(
                    egui::TextEdit::singleline(&mut e.source)
                        .desired_width(f32::INFINITY)
                        .hint_text("https://github.com/owner/repository"),
                );
                ui.horizontal(|ui| {
                    for folder in [true, false] {
                        let label = if folder { "Choose folder" } else { "ZIP or JSON" };
                        if !ui.button(label).clicked() {
                            continue;
                        }
                        let file = if folder {
                            crate::pick::folder(None)
                        } else {
                            crate::pick::file(None, Some(("Packages", &["json", "zip"])))
                        };
                        if let Some(path) = file {
                            e.install_name =
                                path.file_stem().unwrap_or_default().to_string_lossy().into();
                            e.source = path.to_string_lossy().into();
                        }
                    }
                });
                ui.label("Layout name (the filename inside layouts, without .json)");
                ui.add(egui::TextEdit::singleline(&mut e.install_name).desired_width(f32::INFINITY));
                ui.label(
                    "Inspect the report before activating. Only enable JavaScript packages you trust.",
                );
                let ready = e.installing.is_none()
                    && !e.source.is_empty()
                    && layouts::valid(&e.install_name);
                if ui
                    .add_enabled(ready, egui::Button::new("Install without activating"))
                    .clicked()
                {
                    let (send, recv) = std::sync::mpsc::channel();
                    let name = e.install_name.clone();
                    let source = e.source.clone();
                    e.installing = Some(recv);
                    e.report = "Checking package…".into();
                    std::thread::spawn(move || {
                        let message = match layouts::install(&home, &name, &source) {
                            Ok(v) => format!(
                                "Installed {name}. Select it in Layouts.\n{}",
                                serde_json::to_string_pretty(&v["report"]).unwrap_or_default()
                            ),
                            Err(err) => format!("{err:#}"),
                        };
                        let _ = send.send(message);
                    });
                }
                egui::ScrollArea::vertical()
                    .max_height(200.)
                    .show(ui, |ui| ui.monospace(&e.report));
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(at: u64) -> telemetry::Sample {
        telemetry::Sample {
            at,
            cpu: Some(12.),
            memory_used: Some(1),
            memory_total: Some(4),
            disk_available: Some(3),
            disk_total: Some(4),
        }
    }
    #[test]
    fn only_fresh_samples_of_known_machines_reach_packages() {
        let entry = |at, failed| telemetry::Entry {
            sample: Some(sample(at)),
            failed,
        };
        let labels = BTreeMap::from([
            ("aaa".to_string(), "docker-aaa".to_string()),
            ("bbb".to_string(), "ssh-bbb".to_string()),
            ("ccc".to_string(), "wsl-ccc".to_string()),
        ]);
        let data = telemetry::Snapshot::from([
            ("@local".to_string(), entry(100, false)),
            ("aaa".to_string(), entry(100, false)),
            // reachable before, failing now: its last sample is kept but not shown
            ("bbb".to_string(), entry(100, true)),
            // two missed rounds
            (
                "ccc".to_string(),
                entry(100 - 2 * telemetry::INTERVAL, false),
            ),
            // a machine since removed from the config
            ("ddd".to_string(), entry(100, false)),
        ]);
        let stats = machine_stats(&data, &labels, 100);
        let keys: Vec<_> = stats.keys().map(String::as_str).collect();
        assert_eq!(keys, ["@local", "docker-aaa"]);
        assert!(stats["docker-aaa"]["memory_total"].is_number());
        // an unmeasured value stays missing, never zero
        let mut blank = sample(100);
        blank.cpu = None;
        let data = telemetry::Snapshot::from([(
            "@local".to_string(),
            telemetry::Entry {
                sample: Some(blank),
                failed: false,
            },
        )]);
        assert!(machine_stats(&data, &labels, 100)["@local"]["cpu"].is_null());
    }
    #[test]
    fn a_space_that_is_not_selected_still_reports_its_machine() {
        let panes = [
            json!({"id": "web/shell", "space": "web", "machine": null}),
            json!({"id": "web/box", "space": "web", "machine": "docker-aaa"}),
            json!({"id": "ops/vm", "space": "ops", "machine": "ssh-bbb"}),
        ];
        assert_eq!(space_machine(&panes, "web", Some("web/box")), "docker-aaa");
        assert!(space_machine(&panes, "web", Some("web/shell")).is_null());
        // never opened a tab there: its first pane
        assert_eq!(space_machine(&panes, "ops", None), "ssh-bbb");
        assert!(space_machine(&panes, "empty", None).is_null());
    }
    #[test]
    fn host_branding_and_layout_commands() {
        assert!(host_icon("nightglass/herdr.png"));
        assert!(!host_icon("other/avatar.png"));
        let mut tree =
            json!({"id":"root","children":[{"id":"detail","hidden":true,"min":32,"max":100}]});
        apply_layout_change(
            &mut tree,
            &json!({"name":"layout.show","args":{"id":"detail"}}),
        );
        assert_eq!(tree["children"][0]["hidden"], false);
        apply_layout_change(
            &mut tree,
            &json!({"name":"layout.resize","args":{"id":"detail","px":500}}),
        );
        assert_eq!(tree["children"][0]["size"]["px"], 100.);
    }
    #[test]
    fn separate_dialog_and_shared_values() {
        let mut pkg = module(
            r#"import {div} from "gpui-kit"; import {openOverlay,setShared} from "herdr"; export default ()=>div().on_click(()=>{setShared("item","sample");openOverlay({mod:"info",props:{label:"About"}})})"#,
        );
        pkg.modules.insert("info/main.js".into(),r#"import {div} from "gpui-kit"; import {props,shared,closeOverlay} from "herdr"; export default ()=>div().child(props().label).child(shared("item")).on_click(closeOverlay)"#.into());
        let mut parent = Script::new(&pkg, "custom").unwrap();
        parent.update(json!({"module":"custom"})).unwrap();
        parent.click = 0;
        let open = parent.update(json!({"module":"custom"})).unwrap();
        assert_eq!(open["name"], "overlay.open");
        let mut dialog = Script::new(&pkg, open["args"]["mod"].as_str().unwrap()).unwrap();
        let data = json!({"module":"info","props":open["args"]["props"],"shared":parent.writes});
        dialog.update(&data).unwrap();
        assert_eq!(dialog.tree["children"], json!(["About", "sample"]));
        dialog.click = 0;
        assert_eq!(dialog.update(data).unwrap()["name"], "overlay.close");
    }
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
    fn overlays_and_drag_handlers_are_package_independent() {
        let p = module(
            r#"import {div} from "gpui-kit"; import {run,openOverlay,closeOverlay,props} from "herdr";
            let from;
            export default ()=>props()?.menu?div().on_click(closeOverlay).child("Menu"):
                div().child(div().on_click(()=>openOverlay({mod:"custom",props:{menu:true}})))
                .children(["a","b"].map(id=>div().id(id).on_mouse_down("left",()=>from=id).on_mouse_move(()=>{}).on_mouse_up("left",()=>run("space.move",{id:from,to:id}))));"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        let data = json!({"module":"custom"});
        script.update(data.clone()).unwrap();
        script.click = 0;
        script.update(data.clone()).unwrap();
        assert_eq!(script.popup["tree"]["children"][0], "Menu");
        script.click = script.popup["close"].as_i64().unwrap() as i32;
        script.update(data).unwrap();
        assert!(script.popup.is_null());
        script.drag = Some(("a".into(), "b".into()));
        let cmd = script
            .update(json!({"module":"custom","drag":["a","b"]}))
            .unwrap();
        assert_eq!(cmd["args"], json!({"id":"a","to":"b"}));
    }
    #[test]
    fn animation_and_flex_bounds() {
        let fade = json!({"period":800,"from":7,"to":-6});
        assert_eq!(opacity_at(&fade, 0.), 1.);
        assert_eq!(opacity_at(&fade, 0.4), 0.);
        assert_eq!(opacity_at(&fade, 0.8), 1.);
        let a = json!({"max":100});
        let b = json!({});
        let rects = split_rects(
            Rect::from_min_size(egui::Pos2::ZERO, vec2(600., 100.)),
            &[&a, &b],
            true,
            0.,
        );
        assert_eq!(rects[0].width(), 100.);
        assert_eq!(rects[1].width(), 500.);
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
        export default ()=>div().min_w(90).min_h(24).max_w(160).truncate().tooltip("Details").relative().self_start().child("Hello");"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        script.update(json!({})).unwrap();
        assert_eq!(script.tree["minWidth"], 90);
        assert_eq!(script.tree["minHeight"], 24);
        assert_eq!(script.tree["maxWidth"], 160);
        assert_eq!(script.tree["truncate"], true);
        assert_eq!(script.tree["tooltip"], "Details");
        assert_eq!(script.tree["relative"], true);
        assert_eq!(script.unsupported, ["self_start"]);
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
    fn async_work_runs_and_asks_for_a_render() {
        // knownAgents() is awaited, cx.spawn runs, and both finish before the next render
        let p = module(
            r#"import {View,div} from "gpui-kit";
          import {knownAgents,notify,setBadge} from "herdr";
          export default class extends View {
            init(_p,cx){
              this.names="";
              cx.spawn(async cx=>{
                const list=await knownAgents();
                this.names=list.filter(a=>a.installed).map(a=>a.key).join(",");
                notify({title:"Ready",body:`${list.length} agents`,level:"success"});
                setBadge(String(list.length));
                cx.notify();
              });
            }
            render(){return div().child(this.names)}
          }"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        let data = json!({"known_agents":[
            {"key":"claude","installed":true},{"key":"codex","installed":false}]});
        script.update(&data).unwrap();
        // the spawned job was queued by init: it is waiting, so a render is asked for soon
        assert!(script.dirty);
        script.update(&data).unwrap();
        assert_eq!(script.tree["children"][0], "claude");
        assert_eq!(script.notices.len(), 1);
        assert_eq!(script.notices[0]["title"], "Ready");
        assert_eq!(script.notices[0]["body"], "2 agents");
        assert_eq!(script.badge, Some(Some("2".into())));
        // nothing new: no notice, no badge change
        script.update(&data).unwrap();
        assert!(script.notices.is_empty() && script.badge.is_none());
    }
    #[test]
    fn restricted_imports_load_and_refuse_when_used() {
        // a package importing paths and files still loads; the calls fail inside the package
        let p = module(
            r#"import {readFile} from "fs/promises";
          import {home,appHome,knownAgents} from "herdr";
          export default class {
            init(_p,cx){
              this.out=[String(home()),String(appHome())];
              cx.spawn(async()=>{
                try{await readFile("x")}catch(e){this.out.push(e.message)}
                try{await knownAgents({on:"ssh-abc"})}catch(e){this.out.push("remote refused")}
              });
            }
            render(){return {type:"column",children:[this.out.join("|")]}}
          }"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        script.update(json!({})).unwrap();
        script.update(json!({})).unwrap();
        assert_eq!(
            script.tree["children"][0],
            "null|null|No file access|remote refused"
        );
    }
    /// Every script of every package installed in a home renders, twice (so async work queued
    /// by init runs), with a realistic snapshot. Not run by default: it needs installed
    /// packages. `AGENTDECK_LAYOUT_HOME=<home> cargo test -p agentdeck-app installed_packages
    /// -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn installed_packages_render() {
        let home = std::path::PathBuf::from(
            std::env::var("AGENTDECK_LAYOUT_HOME").expect("AGENTDECK_LAYOUT_HOME"),
        );
        let theme = serde_json::to_value(agentdeck_core::theme::Theme::default().colors).unwrap();
        let pane = |id: &str, space: &str, agent: bool, status: &str, machine: Value| {
            json!({"id": id, "name": id, "title": id, "tab": id, "address": id, "pane": id,
                "terminal": id, "space": space, "space_name": space, "machine": machine,
                "focused": false, "program": {"agent": agent, "name": id}, "state": "live",
                "status": status})
        };
        let panes = json!([
            pane("web/claude", "web", true, "working", Value::Null),
            pane("web/shell", "web", false, "idle", Value::Null),
            pane(
                "ops/box",
                "ops",
                false,
                "blocked",
                json!("docker-0123456789")
            ),
        ]);
        let data = json!({
            "panes": panes, "theme": theme, "dark": true, "shortcuts": [], "shared": {},
            "machines": [{"name": "docker-0123456789", "id": "x", "layout": "ready",
                "state": "connected"}],
            "spaces": [
                {"id": "web", "name": "Web", "active": true, "tabs": [], "machine": null},
                {"id": "ops", "name": "Ops", "active": false, "tabs": [],
                 "machine": "docker-0123456789"}],
            "known_agents": known_agents(), "layout": {}, "props": {},
            "window": {"width": 900.0, "height": 600.0, "platform": "windows", "active": true},
        });
        let mut failed = Vec::new();
        for name in layouts::list(&home).into_iter().filter(|n| n != "default") {
            let pkg = match layouts::load(&home, &name) {
                Ok(p) => p,
                Err(e) => {
                    failed.push(format!("{name}: {e:#}"));
                    continue;
                }
            };
            for key in pkg
                .modules
                .keys()
                .filter_map(|k| k.strip_suffix("/main.js"))
            {
                let mut d = data.clone();
                d["module"] = json!(key);
                let result = Script::new(&pkg, key).and_then(|mut s| {
                    s.update(&d)?;
                    s.update(&d)?;
                    Ok(s.unsupported)
                });
                match result {
                    Ok(u) => println!("ok   {name}/{key} unsupported: {u:?}"),
                    Err(e) => failed.push(format!("{name}/{key}: {e}")),
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }
    #[test]
    fn an_unknown_style_call_is_reported_not_fatal() {
        let p = module(
            r#"import {div} from "gpui-kit";
          import {Popup} from "gpui-base";
          export default () => div().border_1().wobble(3).child(
            Popup.new("tip", div().size(0)).content(div().child("hi")))"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        script.update(json!({})).unwrap();
        assert_eq!(script.tree["border"], 1);
        assert_eq!(script.tree["children"][0]["children"][0]["absolute"], true);
        assert!(script.unsupported.contains(&"wobble".to_string()));
        assert!(script
            .unsupported
            .iter()
            .any(|u| u.starts_with("Popup.content")));
    }
    #[test]
    fn layers_can_hang_out_and_sit_at_the_far_edges() {
        let size = vec2(6., 6.);
        let parent = vec2(100., 40.);
        let at = |v: Value| layer_position(&v, size, parent);
        assert_eq!(at(json!({"x": -2, "y": 3})), vec2(-2., 3.));
        // right(-3).bottom(-2): a status dot over a corner
        assert_eq!(
            at(json!({"rightOffset": -3, "bottomOffset": -2})),
            vec2(97., 36.)
        );
        assert_eq!(at(json!({})), vec2(0., 0.));
    }
    #[test]
    fn only_fixed_width_families_draw_monospace() {
        let base = egui::FontId::proportional(14.);
        let mono = node_font(&json!({"family": "JetBrains Mono", "font": 10.5}), &base);
        assert_eq!(mono, egui::FontId::monospace(10.5));
        assert_eq!(
            node_font(&json!({"family": "Inter"}), &base),
            egui::FontId::proportional(14.)
        );
        // children inherit the family and size they don't set
        assert_eq!(node_font(&json!({}), &mono), mono);
        assert_eq!(
            node_font(&json!({"font": 12}), &mono),
            egui::FontId::monospace(12.)
        );
    }
    #[test]
    fn a_send_waits_for_the_person_and_tells_the_script() {
        // Enter in the field (submit) asks to send; the script hears the answer only after
        // the review window does
        let p = module(
            r#"import {div} from "gpui-kit";
          import {Input,InputState} from "gpui-base";
          import {hc} from "herdr";
          export default class {
            init(){
              this.st=InputState.new({});
              this.result="none";
              this.st.on("submit",()=>hc(["send","web/claude",this.st.value()])
                .then(r=>{this.result=r.code===0?"sent":"not sent: "+r.stderr}));
            }
            render(){return div().child(Input.new(this.st)).child(this.result)}
          }"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        script.update(json!({})).unwrap();
        let id = script.tree["children"][0]["input"].clone();
        let cmd = script
            .update(json!({"edit": {"id": id, "text": "run tests", "event": "submit"}}))
            .unwrap();
        assert_eq!(cmd["name"], "compose.preview");
        assert_eq!(cmd["args"]["text"], "run tests");
        let request = cmd["args"]["request"].clone();
        // nothing decided yet
        script.update(json!({})).unwrap();
        assert_eq!(script.tree["children"][1], "none");
        script
            .update(
                json!({"host_results": [{"request": request, "code": 1, "stderr": "Cancelled"}]}),
            )
            .unwrap();
        script.update(json!({})).unwrap();
        assert_eq!(script.tree["children"][1], "not sent: Cancelled");
        // a blur with the field's old (empty) text does not wipe a value the script set
        let p = module(
            r#"import {div} from "gpui-kit";
          import {Input,InputState} from "gpui-base";
          export default class {
            init(){this.st=InputState.new({});this.st.on("blur",()=>{})}
            render(){this.st.set_value(this.st.value()||"restored");return div().child(Input.new(this.st))}
          }"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        script.update(json!({})).unwrap();
        let id = script.tree["children"][0]["input"].clone();
        script
            .update(json!({"edit": {"id": id, "text": "", "event": "blur"}}))
            .unwrap();
        assert_eq!(script.tree["children"][0]["value"], "restored");
    }
    #[test]
    fn input_events_count_as_the_persons_actions() {
        let p = module(
            r#"import {div} from "gpui-kit";
          import {Input,InputState} from "gpui-base";
          import {run} from "herdr";
          export default class {
            init(){this.st=InputState.new({});this.st.on("change",()=>run("app.palette"))}
            render(){return div().child(Input.new(this.st))}
          }"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        script.update(json!({})).unwrap();
        let id = script.tree["children"][0]["input"].clone();
        // a change is the person's input, so its command counts (here: open the palette)
        let cmd = script
            .update(json!({"edit": {"id": id, "text": "x", "event": "change"}}))
            .unwrap();
        assert_eq!(cmd["name"], "app.palette");
        // a render with no input returns no command
        assert!(script.update(json!({})).unwrap().is_null());
    }
    #[test]
    fn local_storage_survives_a_restart() {
        let p = module(
            r#"export default class {
            init(){this.n=Number(localStorage.getItem("n")??0)+1;localStorage.setItem("n",String(this.n))}
            render(){return {type:"column",children:[String(this.n)]}}
          }"#,
        );
        let mut first = Script::new(&p, "custom").unwrap();
        first.update(json!({})).unwrap();
        let saved = first
            .storage
            .take()
            .expect("changed storage is handed over");
        assert_eq!(saved, json!({"n": "1"}));
        // an unchanged store is not handed over again
        first.update(json!({})).unwrap();
        assert!(first.storage.is_none());
        let mut second = Script::new(&p, "custom").unwrap();
        second.load_storage(&saved.to_string());
        second.update(json!({})).unwrap();
        assert_eq!(second.tree["children"][0], "2");
        // only plain names become paths
        let home = std::path::Path::new("h");
        assert!(storage_path(home, "middle-earth", "realms").is_some());
        assert!(storage_path(home, "..", "realms").is_none());
        assert!(storage_path(home, "x", "a/b").is_none());
    }
    #[test]
    fn herdr_names_and_spelling_for_shortcuts() {
        assert_eq!(herdr_keys("Ctrl+Shift+P"), "ctrl-shift-p");
        assert_eq!(herdr_keys("Ctrl+K"), "ctrl-k");
        assert_eq!(herdr_keys("Ctrl+-"), "ctrl--");
        assert_eq!(herdr_keys(""), "");
    }
    #[test]
    fn machines_have_readable_names() {
        use agentdeck_core::model::Remote;
        let docker = Remote {
            docker: Some("deck-demo-box".into()),
            ..Default::default()
        };
        assert_eq!(machine_name(&docker), "deck-demo-box");
        let ssh = Remote {
            ssh: Some("dev@build.acme.test".into()),
            ..Default::default()
        };
        assert_eq!(machine_name(&ssh), "build.acme.test");
        let wsl = Remote {
            wsl: Some(String::new()),
            ..Default::default()
        };
        assert_eq!(machine_name(&wsl), "wsl");
        let odd = Remote {
            docker: Some("a b/c".into()),
            ..Default::default()
        };
        assert_eq!(machine_name(&odd), "a-b-c");
    }
    #[test]
    fn herdr_builtin_icons_are_drawn_not_spelled() {
        let svg = builtin_icon("workspace-chrome/server.svg").unwrap();
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        // the same string every time
        assert!(std::ptr::eq(svg, builtin_icon("x/server.svg").unwrap()));
        assert!(artwork::decode("server.svg", svg.as_bytes().to_vec(), 0.).is_some());
        assert!(builtin_icon("mods/unknown.svg").is_none());
    }
    #[test]
    fn theme_speaks_herdr_names() {
        let p = module(
            r#"import {theme} from "herdr";
          export default () => { const t = theme();
            return {type:"column",children:[[t.ansi1,t.ansi9,t.background,t.popover,t.accent_foreground].join(" ")]} }"#,
        );
        let mut script = Script::new(&p, "custom").unwrap();
        let colors = json!({"bg": "#101010", "surface": "#202020", "accent": "#ffd700",
            "terminal": {"red": "#aa0000", "bright_red": "#ff5555"}});
        script.update(json!({"theme": colors})).unwrap();
        assert_eq!(
            script.tree["children"][0],
            "#aa0000 #ff5555 #101010 #202020 #000000"
        );
    }
    #[test]
    fn notice_text_is_one_short_line() {
        assert_eq!(clean_text(" a\nb\u{1b}[31m "), "a b [31m");
        assert_eq!(clean_text(&"x".repeat(500)).len(), 200);
    }
    #[test]
    fn shortcuts_follow_snapshot() {
        let mut script = Script::new(
            &module(
                r#"import {keys} from 'herdr';
        import {div} from 'gpui-kit';
        export default () => div().child(keys()[0]?.keys ?? "empty");"#,
            ),
            "custom",
        )
        .unwrap();
        for binding in ["Ctrl+K", "Alt+V"] {
            script
                .update(
                    json!({"shortcuts":[{"section":"global","action":"palette","keys":binding}]}),
                )
                .unwrap();
            assert!(script.tree.to_string().contains(binding));
        }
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
