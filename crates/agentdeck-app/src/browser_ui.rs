//! Browser tabs: a web page beside a space's consoles, shown by WebView2 (the Edge engine that
//! comes with Windows). The page is a native window laid over AgentDeck's, so it is hidden while
//! a menu or a dialog of AgentDeck covers it.
//!
//! All tabs share one browser profile (`state/browsers/tabs`: sign in once) and one DevTools
//! port on this PC (127.0.0.1). `state/browsers.json` lists the tabs, so `agentdeck browser …`
//! and the MCP's browser tools drive them like a person would; each page carries its tab's name
//! (`window.__agentdeckTab`) to be told apart.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agentdeck_core::cdp;
use eframe::egui::{self, Color32, Painter, Rect, RichText, Stroke, Vec2};

use crate::theme;

/// What the page's handlers saw (they run on the window's thread, outside `ui`).
#[derive(Default)]
struct Seen {
    url: Option<String>,
    title: Option<String>,
    loading: Option<bool>,
    /// Pages it wanted to open in a new window: they open as new tabs.
    new_windows: Vec<String>,
}

pub struct WebTab {
    pub id: String,
    pub space: String,
    view: Option<engine::View>,
    seen: Arc<Mutex<Seen>>,
    pub url: String,
    pub title: String,
    loading: bool,
    /// The address bar's text, and whether it is being typed in.
    address: String,
    editing: bool,
    focus_address: bool,
    /// Where it was drawn this frame (none: not shown), and what the native view was last told
    /// (a page not shown is parked out of sight, not hidden: a hidden page stops drawing and
    /// ignores the mouse, and agents drive pages nobody looks at).
    rect: Option<Rect>,
    bounds: Option<(i32, i32, u32, u32)>,
    failed: Option<String>,
    /// In a window of its own: that window (its page lives there, not in the tab).
    out: Option<isize>,
}

impl WebTab {
    /// What its tab says: the page's title, else its host.
    pub fn label(&self) -> String {
        let t = self.title.trim();
        if !t.is_empty() && t != self.url {
            return t.chars().take(40).collect();
        }
        host_of(&self.url).unwrap_or_else(|| "New tab".into())
    }
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| host.to_string())
}

pub use cdp::address_of;

/// What kind of page a tab shows, for its site button.
#[derive(Clone, Copy, PartialEq)]
enum Site {
    Secure,
    Plain,
    Local,
    Blank,
}

fn site_kind(url: &str) -> Site {
    let host = host_of(url).unwrap_or_default();
    if url.starts_with("about:") || url.is_empty() {
        Site::Blank
    } else if url.starts_with("file:")
        || host.starts_with("localhost")
        || host.starts_with("127.")
        || host.starts_with("[::1]")
    {
        Site::Local
    } else if url.starts_with("https:") {
        Site::Secure
    } else {
        Site::Plain
    }
}

/// "https://host:port" of an address.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// A square or wide toolbar button: a quiet fill, the theme's hover, and what `draw` paints.
fn tool_button(
    ui: &egui::Ui,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    draw: impl FnOnce(&Painter, Rect, Color32),
) -> egui::Response {
    let resp = ui.interact(r, egui::Id::unique(id), egui::Sense::click());
    // drawn by hand: its name for screen readers and UI automation
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let radius = theme::radius().min(8.0);
    ui.painter()
        .rect_filled(r, radius, ui.visuals().widgets.inactive.weak_bg_fill);
    crate::glass::icon(ui, r, &resp, radius);
    let ink = if resp.hovered() {
        theme::text()
    } else {
        theme::muted()
    };
    draw(ui.painter(), r, ink);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn text_button(
    ui: &egui::Ui,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
) -> egui::Response {
    tool_button(ui, r, id, label, |p, r, c| {
        p.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(crate::theme::fs(14.0)),
            if c == theme::muted() {
                theme::text()
            } else {
                c
            },
        );
    })
}

/// â† or â†’: a shaft and a head.
fn arrow(p: &Painter, r: Rect, c: Color32, left: bool) {
    let m = r.center();
    let s = if left { -1.0 } else { 1.0 };
    let st = Stroke::new(1.8, c);
    p.line_segment(
        [m - Vec2::new(6.5 * s, 0.0), m + Vec2::new(6.5 * s, 0.0)],
        st,
    );
    p.line_segment(
        [m + Vec2::new(6.5 * s, 0.0), m + Vec2::new(1.5 * s, -5.0)],
        st,
    );
    p.line_segment(
        [m + Vec2::new(6.5 * s, 0.0), m + Vec2::new(1.5 * s, 5.0)],
        st,
    );
}

/// Reload: a circle open at the top right, its arrow head on the line, pointing on round.
fn reload_icon(p: &Painter, r: Rect, c: Color32) {
    let m = r.center();
    let rad = 6.0;
    // clockwise (screen angles grow clockwise) from just right of the top, 300 degrees round
    let (a0, sweep) = (-55f32.to_radians(), 290f32.to_radians());
    let pts: Vec<egui::Pos2> = (0..=32)
        .map(|i| {
            let a = a0 + sweep * i as f32 / 32.0;
            m + Vec2::new(a.cos(), a.sin()) * rad
        })
        .collect();
    let a1 = a0 + sweep;
    let end = m + Vec2::new(a1.cos(), a1.sin()) * rad;
    let along = Vec2::new(-a1.sin(), a1.cos()); // the way round, clockwise
    let out = Vec2::new(a1.cos(), a1.sin());
    p.add(egui::Shape::line(pts, Stroke::new(1.7, c)));
    p.add(egui::Shape::convex_polygon(
        vec![
            end + along * 4.0,
            end - along * 1.0 + out * 3.6,
            end - along * 1.0 - out * 3.6,
        ],
        c,
        Stroke::NONE,
    ));
}

fn cross(p: &Painter, r: Rect, c: Color32) {
    let m = r.center();
    let st = Stroke::new(1.8, c);
    p.line_segment([m + Vec2::new(-5.0, -5.0), m + Vec2::new(5.0, 5.0)], st);
    p.line_segment([m + Vec2::new(5.0, -5.0), m + Vec2::new(-5.0, 5.0)], st);
}

/// The site button: a padlock (secure), an open warning mark (not secure), a house-like
/// mark for this PC, an "i" for no page.
fn site_icon(p: &Painter, r: Rect, c: Color32, kind: Site) {
    let m = r.center();
    match kind {
        Site::Secure => {
            let body = Rect::from_center_size(m + Vec2::new(0.0, 2.5), Vec2::new(11.0, 8.5));
            p.rect_filled(body, 2.0, c);
            let arc: Vec<egui::Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
                    m + Vec2::new(0.0, -1.5) + Vec2::new(a.cos() * 3.5, a.sin() * 4.0)
                })
                .collect();
            p.add(egui::Shape::line(arc, Stroke::new(1.6, c)));
            p.line_segment(
                [m + Vec2::new(-3.5, -1.5), m + Vec2::new(-3.5, -2.0)],
                Stroke::new(1.6, c),
            );
            p.line_segment(
                [m + Vec2::new(3.5, -1.5), m + Vec2::new(3.5, -2.0)],
                Stroke::new(1.6, c),
            );
        }
        Site::Plain => {
            let warn = theme::waiting();
            let tri = vec![
                m + Vec2::new(0.0, -6.5),
                m + Vec2::new(7.0, 5.5),
                m + Vec2::new(-7.0, 5.5),
            ];
            p.add(egui::Shape::closed_line(tri, Stroke::new(1.6, warn)));
            p.line_segment(
                [m + Vec2::new(0.0, -2.5), m + Vec2::new(0.0, 1.5)],
                Stroke::new(1.6, warn),
            );
            p.circle_filled(m + Vec2::new(0.0, 3.6), 1.0, warn);
        }
        Site::Local | Site::Blank => {
            p.circle_stroke(m, 7.0, Stroke::new(1.5, c));
            p.line_segment(
                [m + Vec2::new(0.0, -0.5), m + Vec2::new(0.0, 4.0)],
                Stroke::new(1.7, c),
            );
            p.circle_filled(m + Vec2::new(0.0, -3.5), 1.1, c);
        }
    }
}

/// Whether this build has browser tabs (the `browser` feature: WebView2 through wry).
pub const AVAILABLE: bool = cfg!(feature = "browser");

/// The browser engine: WebView2 (wry) in builds with the `browser` feature, nothing without.
#[cfg(all(feature = "browser", target_os = "linux"))]
mod engine {
    pub type View = crate::linux_web::View;
    /// The profile lives on the GTK thread.
    pub struct Context;
    /// Put a page at (x, y), w × h physical pixels.
    pub fn place(v: &View, b: (i32, i32, u32, u32)) {
        v.place(b);
    }
    /// Pages can't be moved between windows here.
    pub fn reparent(_: &View, _: isize) -> bool {
        false
    }
}

#[cfg(all(feature = "browser", not(target_os = "linux")))]
mod engine {
    pub type View = wry::WebView;
    pub type Context = wry::WebContext;
    /// Put a page at (x, y), w × h physical pixels.
    pub fn place(v: &View, b: (i32, i32, u32, u32)) {
        let _ = v.set_bounds(wry::Rect {
            position: wry::dpi::PhysicalPosition::new(b.0, b.1).into(),
            size: wry::dpi::PhysicalSize::new(b.2, b.3).into(),
        });
    }
    /// Move the live page into another window (no reload: same page, same login).
    #[cfg(windows)]
    pub fn reparent(v: &View, hwnd: isize) -> bool {
        use wry::WebViewExtWindows;
        v.reparent(hwnd).is_ok()
    }
    #[cfg(not(windows))]
    pub fn reparent(_: &View, _: isize) -> bool {
        false
    }
}

#[cfg(not(feature = "browser"))]
mod engine {
    /// Never made: tabs say the build has no browser.
    pub struct View;
    pub struct Context;
    impl View {
        pub fn evaluate_script(&self, _: &str) -> Result<(), ()> {
            Ok(())
        }
        pub fn load_url(&self, _: &str) -> Result<(), ()> {
            Ok(())
        }
        pub fn focus(&self) -> Result<(), ()> {
            Ok(())
        }
        pub fn focus_parent(&self) -> Result<(), ()> {
            Ok(())
        }
        pub fn open_devtools(&self) {}
    }
    pub fn place(_: &View, _: (i32, i32, u32, u32)) {}
    pub fn reparent(_: &View, _: isize) -> bool {
        false
    }
}

/// The top-level window with exactly this title (a pop-out window, to move a page into).
#[cfg(windows)]
pub fn window_titled(title: &str) -> Option<isize> {
    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    }
    let w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated title; a plain lookup.
    let h = unsafe { FindWindowW(std::ptr::null(), w.as_ptr()) };
    (h != 0).then_some(h)
}
#[cfg(not(windows))]
pub fn window_titled(_: &str) -> Option<isize> {
    None
}

/// Put a window's top-left corner at (x, y) screen pixels, its size and stacking kept.
#[cfg(windows)]
pub fn move_window(hwnd: isize, x: i32, y: i32) {
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowPos(h: isize, after: isize, x: i32, y: i32, w: i32, hh: i32, f: u32) -> i32;
    }
    const SWP_NOSIZE: u32 = 0x1;
    const SWP_NOZORDER: u32 = 0x4;
    const SWP_NOACTIVATE: u32 = 0x10;
    // SAFETY: a window of this process; a plain move.
    unsafe {
        SetWindowPos(
            hwnd,
            0,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Where a page not shown is put: far out of the window, which clips it.
const PARK: i32 = -32000;

/// What a tab's toolbar asked for.
pub enum Ask {
    /// Open this page in the person's own browser.
    External(String),
    /// An address was typed into tab `0`: a browser pane keeps it as its page (config).
    Typed(String, String),
}

pub struct Browsers {
    home: Option<PathBuf>,
    pub tabs: BTreeMap<String, WebTab>,
    /// The DevTools port of the tabs' browser, once it runs.
    port: Option<u16>,
    // (on Linux the pages are on the GTK thread)
    #[cfg_attr(any(not(feature = "browser"), target_os = "linux"), allow(dead_code))]
    ctx: Option<engine::Context>,
    /// WebView2 isn't there (or failed): why, said once.
    pub broken: Option<String>,
    dirty: bool,
    /// Tabs or their pages changed since the window last saved them (ui.json).
    changed: bool,
    /// Tabs opened from a page (a link to a new window): the window shows them.
    pub opened: Vec<String>,
    asks: Vec<Ask>,
    /// The pointer was pressed on AgentDeck this frame (the keyboard leaves the page).
    pressed: bool,
    /// To draw again when a tab is opened from outside a frame (an agent's request).
    egui: Option<egui::Context>,
    /// The config's panes, see `set_panes`.
    panes: std::collections::HashSet<String>,
    /// Pages whose "Bring it back" was clicked (the window takes them back).
    pub back: Vec<String>,
}

impl Browsers {
    pub fn new(home: Option<PathBuf>) -> Self {
        let b = Browsers {
            home,
            tabs: BTreeMap::new(),
            port: None,
            ctx: None,
            broken: None,
            dirty: true,
            changed: false,
            opened: Vec::new(),
            asks: Vec::new(),
            pressed: false,
            egui: None,
            panes: Default::default(),
            back: Vec::new(),
        };
        // tabs of an earlier run are gone
        b.write_registry();
        b
    }

    pub fn has(&self, t: &str) -> bool {
        self.tabs.contains_key(t)
    }

    pub fn of_space<'a>(&'a self, space: &'a str) -> impl Iterator<Item = &'a WebTab> + 'a {
        self.tabs.values().filter(move |w| w.space == space)
    }

    /// A free name for a temporary tab of `space`: "space/page-N" (browser panes are
    /// "space/<pane id>").
    pub fn free_id(&self, space: &str) -> String {
        (1..)
            .map(|n| format!("{space}/page-{n}"))
            .find(|id| !self.tabs.contains_key(id) && !self.panes.contains(id))
            .unwrap_or_default()
    }

    /// The name for the tab that `opener`'s page opens: what a temporary tab (from "+", or an
    /// agent's) opens is temporary too. None: a tab like any other.
    #[cfg_attr(not(feature = "browser"), allow(dead_code))]
    fn popup_id(&self, space: &str, opener: &str) -> Option<String> {
        agentdeck_core::cdp::is_viewer(opener).then(|| self.free_temp_id(space))
    }

    /// A free name for a browser that is not saved: "space/tmpweb-N".
    pub fn free_temp_id(&self, space: &str) -> String {
        (1..)
            .map(|n| format!("{space}/tmpweb-{n}"))
            .find(|id| !self.tabs.contains_key(id) && !self.panes.contains(id))
            .unwrap_or_default()
    }

    /// The config's panes ("space/pane"): a new tab's name must not be one of them (a browser
    /// pane whose tab is closed would be taken over).
    pub fn set_panes(&mut self, panes: std::collections::HashSet<String>) {
        self.panes = panes;
    }

    /// A new tab at `url` (shown once the window draws it; it loads at once anyway). `id` is
    /// the name asked for (an agent's), when free.
    pub fn open(&mut self, space: &str, url: &str, id: Option<&str>) -> String {
        let id = id
            .filter(|i| i.starts_with(&format!("{space}/")) && !self.tabs.contains_key(*i))
            .map(String::from)
            .unwrap_or_else(|| self.free_id(space));
        let url = address_of(url);
        let blank = url == "about:blank";
        self.tabs.insert(
            id.clone(),
            WebTab {
                id: id.clone(),
                space: space.to_string(),
                view: None,
                seen: Arc::default(),
                url: url.clone(),
                title: String::new(),
                loading: !blank,
                address: if blank { String::new() } else { url },
                editing: false,
                focus_address: blank,
                rect: None,
                bounds: None,
                failed: None,
                out: None,
            },
        );
        self.dirty = true;
        // its page is made in the next frame
        if let Some(c) = &self.egui {
            c.request_repaint();
        }
        id
    }

    pub fn close(&mut self, t: &str) {
        if self.tabs.remove(t).is_some() {
            self.dirty = true;
        }
    }

    /// The tabs to open again after a restart: (name, space, address).
    pub fn saved(&self) -> Vec<serde_json::Value> {
        self.tabs
            .values()
            // viewer tabs (show_image) don't come back at the next start
            .filter(|w| !agentdeck_core::cdp::is_viewer(&w.id))
            // "pane": its pane was in the config, so if it is gone by the next start it was
            // deleted (without this, a tab from before browser panes: it becomes one)
            .map(|w| {
                let pane = self.panes.contains(&w.id);
                serde_json::json!({ "id": w.id, "space": w.space, "url": w.url, "pane": pane })
            })
            .collect()
    }

    /// Whether the tabs or their pages changed (to save them for the next start).
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// The page is in a window of its own.
    pub fn is_out(&self, t: &str) -> bool {
        self.tabs.get(t).is_some_and(|w| w.out.is_some())
    }

    /// Move the tab's live page into the window `hwnd` (a pop-out). False when it has no page
    /// yet or the engine can't.
    pub fn pop_out(&mut self, t: &str, hwnd: isize) -> bool {
        let Some(w) = self.tabs.get_mut(t) else {
            return false;
        };
        let Some(v) = &w.view else { return false };
        if !engine::reparent(v, hwnd) {
            return false;
        }
        w.out = Some(hwnd);
        w.bounds = None;
        true
    }

    /// Fill the pop-out window with the page: w × h physical pixels.
    pub fn place_out(&mut self, t: &str, size: (u32, u32)) {
        let Some(w) = self.tabs.get_mut(t).filter(|w| w.out.is_some()) else {
            return;
        };
        let b = (0, 0, size.0.max(1), size.1.max(1));
        if let Some(v) = &w.view {
            if w.bounds != Some(b) {
                engine::place(v, b);
                w.bounds = Some(b);
            }
        }
    }

    /// The page back into AgentDeck's window `main` (before its pop-out window closes: the page
    /// would go with it).
    pub fn pop_in(&mut self, t: &str, main: isize) {
        let Some(w) = self.tabs.get_mut(t) else {
            return;
        };
        if w.out.take().is_some() {
            if let Some(v) = &w.view {
                engine::reparent(v, main);
            }
            w.bounds = None;
        }
    }

    /// The tab's title for its window.
    pub fn title_of(&self, t: &str) -> Option<String> {
        self.tabs.get(t).map(|w| w.label())
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// Start of a frame: make the pages of new tabs, take in what pages said.
    pub fn frame_start(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        self.pressed = ctx.input(|i| i.pointer.any_pressed());
        if self.egui.is_none() {
            self.egui = Some(ctx.clone());
        }
        for w in self.tabs.values_mut() {
            w.rect = None;
        }
        let new: Vec<String> = self
            .tabs
            .iter()
            .filter(|(_, w)| w.view.is_none() && w.failed.is_none())
            .map(|(t, _)| t.clone())
            .collect();
        if self.broken.is_none() {
            for t in new {
                self.build(ctx, frame, &t);
            }
        }
        let mut popups: Vec<(String, String, String)> = Vec::new();
        for w in self.tabs.values_mut() {
            let Ok(mut s) = w.seen.lock() else { continue };
            if let Some(u) = s.url.take() {
                if u != w.url {
                    w.url = u;
                    self.dirty = true;
                }
                if !w.editing {
                    w.address = if w.url == "about:blank" {
                        String::new()
                    } else {
                        w.url.clone()
                    };
                }
            }
            if let Some(t) = s.title.take() {
                if t != w.title {
                    w.title = t;
                    self.dirty = true;
                }
            }
            if let Some(l) = s.loading.take() {
                w.loading = l;
            }
            for u in s.new_windows.drain(..) {
                popups.push((w.space.clone(), u, w.id.clone()));
            }
        }
        for (space, u, opener) in popups {
            let want = self.popup_id(&space, &opener);
            let id = self.open(&space, &u, want.as_deref());
            self.opened.push(id);
        }
    }

    /// This build has no browser engine (built without the `browser` feature): the tab says so.
    #[cfg(not(feature = "browser"))]
    fn build(&mut self, _ctx: &egui::Context, _frame: &eframe::Frame, t: &str) {
        if let Some(w) = self.tabs.get_mut(t) {
            w.failed = Some(
                if cfg!(windows) {
                    "This AgentDeck was built without browser tabs. Agents can still use a headless browser."
                } else {
                    "Browser tabs aren't available on this system yet."
                }
                .into(),
            );
        }
    }

    #[cfg(all(feature = "browser", target_os = "linux"))]
    fn build(&mut self, ctx: &egui::Context, frame: &eframe::Frame, t: &str) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Some(home) = self.home.clone() else {
            return;
        };
        let Some(w) = self.tabs.get_mut(t) else {
            return;
        };
        let parent = match frame.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Xlib(h)) => h.window,
            _ => {
                w.failed = Some("Browser tabs need an X11 window (X11 or XWayland).".into());
                return;
            }
        };
        let data = home.join("state").join("browsers").join("tabs");
        let _ = std::fs::create_dir_all(&data);
        let seen = w.seen.clone();
        let ctx = ctx.clone();
        let told = move || {
            let (s1, s2, s3) = (seen.clone(), seen.clone(), seen);
            let (c1, c2, c3) = (ctx.clone(), ctx.clone(), ctx);
            crate::linux_web::Told {
                title: Box::new(move |title| {
                    if let Ok(mut s) = s1.lock() {
                        s.title = Some(title);
                    }
                    c1.request_repaint();
                }),
                load: Box::new(move |loading, url| {
                    if let Ok(mut s) = s2.lock() {
                        s.url = Some(url);
                        s.loading = Some(loading);
                    }
                    c2.request_repaint();
                }),
                new_window: Box::new(move |url| {
                    if let Ok(mut s) = s3.lock() {
                        s.new_windows.push(url);
                    }
                    c3.request_repaint();
                }),
            }
        };
        // listed with a port, as on Windows (there is nothing listening on it here)
        self.port.get_or_insert(0);
        match crate::linux_web::open(parent, data, w.url.clone(), cdp::tab_init_js(t), told) {
            Ok(v) => {
                w.view = Some(v);
                self.dirty = true;
            }
            Err(e) => w.failed = Some(e),
        }
    }

    #[cfg(all(feature = "browser", not(target_os = "linux")))]
    fn build(&mut self, ctx: &egui::Context, frame: &eframe::Frame, t: &str) {
        let Some(home) = self.home.clone() else {
            return;
        };
        let port = *self.port.get_or_insert_with(|| {
            std::net::TcpListener::bind("127.0.0.1:0")
                .ok()
                .and_then(|l| l.local_addr().ok())
                .map(|a| a.port())
                .unwrap_or(9333)
        });
        let wctx = self.ctx.get_or_insert_with(|| {
            let data = home.join("state").join("browsers").join("tabs");
            let _ = std::fs::create_dir_all(&data);
            wry::WebContext::new(Some(data))
        });
        let Some(w) = self.tabs.get_mut(t) else {
            return;
        };
        let seen = w.seen.clone();
        let (s1, s2, s3) = (seen.clone(), seen.clone(), seen);
        let (c1, c2, c3) = (ctx.clone(), ctx.clone(), ctx.clone());
        use wry::WebViewBuilderExtWindows;
        let built = wry::WebViewBuilder::new_with_web_context(wctx)
            .with_url(&w.url)
            .with_bounds(wry::Rect {
                position: wry::dpi::PhysicalPosition::new(PARK, PARK).into(),
                size: wry::dpi::PhysicalSize::new(1280u32, 900u32).into(),
            })
            .with_devtools(true)
            // a page made hidden (an agent's, one of the last run) must not take the keyboard
            // from the console being typed in
            .with_focused(false)
            .with_initialization_script_for_main_only(cdp::tab_init_js(t), true)
            .with_additional_browser_args(format!(
                "--remote-debugging-port={port} --remote-debugging-address=127.0.0.1"
            ))
            .with_document_title_changed_handler(move |title| {
                if let Ok(mut s) = s1.lock() {
                    s.title = Some(title);
                }
                c1.request_repaint();
            })
            .with_on_page_load_handler(move |ev, url| {
                if let Ok(mut s) = s2.lock() {
                    s.url = Some(url);
                    s.loading = Some(matches!(ev, wry::PageLoadEvent::Started));
                }
                c2.request_repaint();
            })
            .with_new_window_req_handler(move |url, _| {
                if let Ok(mut s) = s3.lock() {
                    s.new_windows.push(url);
                }
                c3.request_repaint();
                wry::NewWindowResponse::Deny
            })
            .build_as_child(frame);
        match built {
            Ok(v) => {
                w.view = Some(v);
                self.dirty = true;
            }
            Err(e) => {
                let needs = if cfg!(windows) {
                    "WebView2 (the Edge engine that comes with Windows)"
                } else {
                    "WebKitGTK (libwebkit2gtk-4.1)"
                };
                let msg = format!("Browser tabs need {needs}: {e}");
                w.failed = Some(msg.clone());
                self.broken = Some(msg);
            }
        }
    }

    /// Draw a tab: its toolbar, and the room its page is laid over.
    pub fn draw(&mut self, ui: &mut egui::Ui, t: &str) {
        let port = self.port;
        let Some(w) = self.tabs.get_mut(t) else {
            return;
        };
        let given = ui.available_rect_before_wrap();
        // in a window of its own: here only a note, and a way back
        if w.out.is_some() {
            ui.scope_builder(egui::UiBuilder::new().max_rect(given), |ui| {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("This page is open in its own window.").color(theme::muted()),
                    );
                    ui.add_space(6.0);
                    if crate::glass::action(
                        ui,
                        egui::Button::new("Bring it back to this tab"),
                        None,
                    )
                    .clicked()
                    {
                        self.back.push(t.to_string());
                    }
                });
            });
            return;
        }
        ui.allocate_rect(given, egui::Sense::hover());
        // the same room on all four sides: the panel's own margins are 22 at the sides, 14 at
        // the top and 18 at the bottom (main.rs, the space view's frame)
        let pad = crate::theme::m(14.0) as f32;
        let side = crate::theme::m(22.0) as f32 - pad;
        let below = crate::theme::m(18.0) as f32 - pad;
        let full = Rect::from_min_max(
            egui::pos2(given.left() - side, given.top()),
            egui::pos2(given.right() + side, given.bottom() + below),
        );
        let bar_h = 36.0;
        let gap = 10.0;
        let bar = Rect::from_min_size(full.min, Vec2::new(full.width(), bar_h));
        let page = Rect::from_min_max(egui::pos2(full.left(), bar.bottom() + gap), full.max);
        let view = w.view.as_ref();
        let script = |js: &str| {
            if let Some(v) = view {
                let _ = v.evaluate_script(js);
            }
        };
        // no hover cards here: they'd open under the page, which hides them
        let mut x = bar.left();
        let mut slot = |width: f32| {
            let r = Rect::from_min_size(egui::pos2(x, bar.top()), Vec2::new(width, bar_h));
            x += width + 8.0;
            r
        };
        let (b_back, b_fwd, b_load) = (slot(bar_h), slot(bar_h), slot(bar_h));
        if tool_button(ui, b_back, ("web-back", t), "Back", |p, r, c| {
            arrow(p, r, c, true)
        })
        .clicked()
        {
            script("history.back()");
        }
        if tool_button(ui, b_fwd, ("web-fwd", t), "Forward", |p, r, c| {
            arrow(p, r, c, false)
        })
        .clicked()
        {
            script("history.forward()");
        }
        let loading = w.loading;
        let reload = tool_button(
            ui,
            b_load,
            ("web-load", t),
            if loading { "Stop" } else { "Reload" },
            |p, r, c| {
                if loading {
                    cross(p, r, c)
                } else {
                    reload_icon(p, r, c)
                }
            },
        );
        if reload.clicked() {
            script(if loading {
                "window.stop()"
            } else {
                "location.reload()"
            });
        }
        // right: DevTools, Open in browser
        let font = egui::FontId::proportional(crate::theme::fs(14.0));
        let text_w = |s: &str| {
            ui.painter()
                .layout_no_wrap(s.into(), font.clone(), theme::text())
                .size()
                .x
                + 28.0
        };
        let (w_open, w_dev) = (text_w("Open in browser"), text_w("DevTools"));
        let r_open = Rect::from_min_size(
            egui::pos2(bar.right() - w_open, bar.top()),
            Vec2::new(w_open, bar_h),
        );
        let r_dev = Rect::from_min_size(
            egui::pos2(r_open.left() - 8.0 - w_dev, bar.top()),
            Vec2::new(w_dev, bar_h),
        );
        if text_button(ui, r_dev, ("web-dev", t), "DevTools").clicked() {
            if let Some(v) = &w.view {
                v.open_devtools();
            }
        }
        if text_button(ui, r_open, ("web-open", t), "Open in browser").clicked()
            && w.url.starts_with("http")
        {
            self.asks.push(Ask::External(w.url.clone()));
        }
        // the address box: the site's button, then the address
        let field_box = Rect::from_min_max(
            egui::pos2(x, bar.top()),
            egui::pos2(r_dev.left() - 12.0, bar.bottom()),
        );
        ui.painter().rect_filled(
            field_box,
            theme::radius().min(8.0),
            ui.visuals().extreme_bg_color,
        );
        let info = Rect::from_min_size(
            field_box.min + Vec2::new(4.0, 4.0),
            Vec2::splat(bar_h - 8.0),
        );
        let kind = site_kind(&w.url);
        let info_resp = tool_button(ui, info, ("web-info", t), "Site information", |p, r, c| {
            site_icon(p, r, c, kind)
        });
        egui::Popup::menu(&info_resp)
            .id(egui::Id::unique(("web-info-pop", t)))
            .show(|ui| {
                crate::theme::roomy_menu(ui);
                ui.set_min_width(300.0);
                let host = host_of(&w.url).unwrap_or_else(|| w.url.clone());
                ui.label(RichText::new(host).strong().size(crate::theme::fs(15.0)));
                ui.add_space(4.0);
                let (say, col) = match kind {
                    Site::Secure => ("Connection is secure", theme::running()),
                    Site::Plain => (
                        "Not secure: what you send to this site can be read on the way",
                        theme::waiting(),
                    ),
                    Site::Local => ("A page on this PC", theme::muted()),
                    Site::Blank => ("No page", theme::muted()),
                };
                ui.label(RichText::new(say).color(col));
                if !w.title.is_empty() {
                    ui.label(RichText::new(&w.title).color(theme::muted()));
                }
                ui.label(RichText::new(&w.url).small().color(theme::muted()));
                ui.separator();
                if ui.button("Copy address").clicked() {
                    ui.ctx().copy_text(w.url.clone());
                    ui.close();
                }
                if kind != Site::Blank && ui.button("Clear this site's cookies and data").clicked()
                {
                    if let (Some(port), Some(origin)) = (port, origin_of(&w.url)) {
                        let b = cdp::Browser {
                            id: w.id.clone(),
                            kind: cdp::BrowserKind::Tab,
                            port,
                            ..cdp::Browser::default()
                        };
                        // off the window's thread: it talks to the page's DevTools
                        std::thread::spawn(move || {
                            if let Ok(mut p) = cdp::Page::of(&b) {
                                let _ = p.call(
                                    "Storage.clearDataForOrigin",
                                    serde_json::json!({ "origin": origin, "storageTypes": "all" }),
                                );
                                let _ = p.eval("location.reload()");
                            }
                        });
                    }
                    ui.close();
                }
                if ui.button("Page DevTools").clicked() {
                    if let Some(v) = &w.view {
                        v.open_devtools();
                    }
                    ui.close();
                }
            });
        let text_rect = Rect::from_min_max(
            egui::pos2(info.right() + 6.0, field_box.top()),
            egui::pos2(field_box.right() - 8.0, field_box.bottom()),
        );
        let mut fui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let field = fui.add(
            egui::TextEdit::singleline(&mut w.address)
                .hint_text("Type an address or search")
                .frame(egui::Frame::NONE)
                .font(font.clone())
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(text_rect.width())
                .id(egui::Id::unique(("web-address", t))),
        );
        if w.focus_address {
            field.request_focus();
            w.focus_address = false;
        }
        w.editing = field.has_focus();
        if field.has_focus() {
            ui.painter().rect_stroke(
                field_box,
                theme::radius().min(8.0),
                egui::Stroke::new(1.0, theme::accent()),
                egui::StrokeKind::Inside,
            );
        }
        if field.lost_focus() && fui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let url = address_of(&w.address);
            w.address = url.clone();
            if let Some(v) = &w.view {
                let _ = v.load_url(&url);
                let _ = v.focus();
            }
            self.asks.push(Ask::Typed(w.id.clone(), url.clone()));
            w.url = url;
            w.loading = true;
            self.dirty = true;
        }
        // under the page (seen while it loads, or when a menu hides it)
        ui.painter()
            .rect_filled(page, theme::radius(), theme::panel());
        let mut open_err = None;
        if let Some(msg) = &w.failed {
            ui.painter().text(
                page.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(14.0),
                theme::muted(),
            );
            // no browser engine in this build (Linux and macOS for now): the page in yours
            if cfg!(not(feature = "browser")) && !w.url.trim().is_empty() {
                let b = egui::Rect::from_center_size(
                    page.center() + egui::vec2(0.0, 36.0),
                    egui::vec2(220.0, 30.0),
                );
                if crate::kit::glassed(ui, false, |ui| {
                    ui.put(b, egui::Button::new("Open in your browser"))
                })
                .clicked()
                {
                    open_err = agentdeck_core::util::open_path(std::path::Path::new(&w.url))
                        .err()
                        .map(|e| format!("No browser to open it in: {e}"));
                }
            }
        } else if w.loading {
            ui.painter().text(
                page.center(),
                egui::Align2::CENTER_CENTER,
                "Loading…",
                egui::FontId::proportional(14.0),
                theme::muted(),
            );
        }
        if open_err.is_some() {
            w.failed = open_err;
        }
        w.rect = Some(page);
    }

    /// End of a frame: lay each page over where its tab was drawn, hide the others and the ones
    /// a menu or a dialog covers, and keep the browsers file true.
    pub fn frame_end(&mut self, ctx: &egui::Context) {
        let ppp = ctx.pixels_per_point();
        let over: Vec<Rect> = ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                // menus, dialogs, popups; not hover cards (pointing at a button mustn't hide
                // the page)
                .filter(|l| !matches!(l.order, egui::Order::Background | egui::Order::Tooltip))
                .filter_map(|l| m.area_rect(l.id))
                .collect()
        });
        let pressed = self.pressed;
        // the window reports no keyboard focus while a page has it, a hidden one too
        let away = !ctx.input(|i| i.focused);
        for w in self.tabs.values_mut() {
            let Some(v) = &w.view else { continue };
            // in a window of its own: placed by that window (pop_out / place_out)
            if w.out.is_some() {
                continue;
            }
            let show = w.rect.filter(|r| !over.iter().any(|o| o.intersects(*r)));
            let b = match show {
                Some(r) => (
                    (r.left() * ppp).round() as i32,
                    (r.top() * ppp).round() as i32,
                    (r.width() * ppp).round().max(1.0) as u32,
                    (r.height() * ppp).round().max(1.0) as u32,
                ),
                // out of sight, its size kept (pictures and clicks stay as they were)
                None => {
                    let (_, _, bw, bh) = w.bounds.unwrap_or((0, 0, 1280, 900));
                    (PARK, PARK, bw, bh)
                }
            };
            if w.bounds != Some(b) {
                engine::place(v, b);
                w.bounds = Some(b);
            }
            // a click on AgentDeck takes the keyboard back from the page
            if pressed && (show.is_some() || away) {
                let _ = v.focus_parent();
            }
        }
        if self.dirty {
            self.dirty = false;
            self.changed = true;
            self.write_registry();
        }
    }

    /// `state/browsers.json`: the headless browsers as they were, and the tabs as they are.
    fn write_registry(&self) {
        let Some(home) = &self.home else { return };
        // as listed, not checked: this runs on the window's thread whenever a page changes
        let mut list: Vec<cdp::Browser> = cdp::browsers_listed(home)
            .into_iter()
            .filter(|b| b.kind != cdp::BrowserKind::Tab)
            .collect();
        if let Some(port) = self.port {
            for w in self.tabs.values().filter(|w| w.view.is_some()) {
                list.push(cdp::Browser {
                    id: w.id.clone(),
                    kind: cdp::BrowserKind::Tab,
                    port,
                    space: Some(w.space.clone()),
                    url: Some(w.url.clone()),
                    title: (!w.title.is_empty()).then(|| w.title.clone()),
                    ..cdp::Browser::default()
                });
            }
        }
        let _ = cdp::save_browsers(home, &list);
    }
}

impl Drop for Browsers {
    /// The window is closing: its tabs go with it.
    fn drop(&mut self) {
        self.tabs.clear();
        self.write_registry();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_in_the_address_bar_becomes_an_address() {
        assert_eq!(address_of("example.com"), "https://example.com");
        assert_eq!(address_of("localhost:3000/x"), "http://localhost:3000/x");
        assert_eq!(address_of("127.0.0.1:8080"), "http://127.0.0.1:8080");
        assert_eq!(address_of("192.168.1.5:7878/"), "http://192.168.1.5:7878/");
        assert_eq!(address_of("10.0.0.2"), "http://10.0.0.2");
        assert_eq!(address_of("http://a.b/c"), "http://a.b/c");
        assert_eq!(address_of("data:text/html,<p>x"), "data:text/html,<p>x");
        assert_eq!(
            address_of("rust egui"),
            "https://duckduckgo.com/?q=rust+egui"
        );
        assert_eq!(address_of("a&b"), "https://duckduckgo.com/?q=a%26b");
        assert_eq!(address_of(""), "about:blank");
    }

    #[test]
    fn the_site_button_knows_secure_pages() {
        assert!(site_kind("https://example.com/") == Site::Secure);
        assert!(site_kind("http://example.com/") == Site::Plain);
        assert!(site_kind("http://localhost:3000/") == Site::Local);
        assert!(site_kind("about:blank") == Site::Blank);
        assert_eq!(
            origin_of("https://a.b:8443/x?y").as_deref(),
            Some("https://a.b:8443")
        );
    }

    #[test]
    fn what_a_temporary_tab_opens_is_temporary() {
        let b = Browsers::new(None);
        for opener in ["demo/tmpweb-1", "demo/view-2"] {
            assert_eq!(b.popup_id("demo", opener).as_deref(), Some("demo/tmpweb-1"));
        }
        assert_eq!(b.popup_id("demo", "demo/docs"), None);
    }

    #[test]
    fn tabs_say_their_page_or_its_host() {
        let mut b = Browsers::new(None);
        let id = b.open("demo", "https://example.com/a", None);
        assert_eq!(id, "demo/page-1");
        assert_eq!(b.tabs[&id].label(), "example.com");
        b.tabs.get_mut(&id).unwrap().title = "Example".into();
        assert_eq!(b.tabs[&id].label(), "Example");
        // a name asked for is used when free and in the space
        assert_eq!(b.open("demo", "x.org", Some("demo/docs")), "demo/docs");
        assert_eq!(b.open("demo", "x.org", Some("other/docs")), "demo/page-2");
        assert_eq!(b.open("demo", "", Some("demo/docs")), "demo/page-3");
        assert_eq!(b.tabs["demo/page-3"].label(), "New tab");
    }
}
