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
use eframe::egui::{self, Rect, Vec2};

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
    view: Option<wry::WebView>,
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

/// What was typed in the address bar, as an address: a search when it isn't one.
pub fn address_of(typed: &str) -> String {
    let t = typed.trim();
    if t.is_empty() {
        return "about:blank".into();
    }
    if t.contains("://") || t.starts_with("about:") || t.starts_with("file:") {
        return t.to_string();
    }
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let local = host.starts_with("localhost")
        || host.starts_with("127.")
        || host.starts_with("[::1]")
        || host.starts_with("0.0.0.0");
    if local {
        return format!("http://{t}");
    }
    if !t.contains(' ') && host.contains('.') {
        return format!("https://{t}");
    }
    let q: String = t
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".into(),
            b => format!("%{b:02X}"),
        })
        .collect();
    format!("https://duckduckgo.com/?q={q}")
}

/// Where a page not shown is put: far out of the window, which clips it.
const PARK: i32 = -32000;

/// What a tab's toolbar asked for.
pub enum Ask {
    /// Open this page in the person's own browser.
    External(String),
}

pub struct Browsers {
    home: Option<PathBuf>,
    pub tabs: BTreeMap<String, WebTab>,
    /// The DevTools port of the tabs' browser, once it runs.
    port: Option<u16>,
    ctx: Option<wry::WebContext>,
    /// WebView2 isn't there (or failed): why, said once.
    pub broken: Option<String>,
    dirty: bool,
    /// Tabs opened from a page (a link to a new window): the window shows them.
    pub opened: Vec<String>,
    asks: Vec<Ask>,
    /// The pointer was pressed on AgentDeck this frame (the keyboard leaves the page).
    pressed: bool,
    /// To draw again when a tab is opened from outside a frame (an agent's request).
    egui: Option<egui::Context>,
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
            opened: Vec::new(),
            asks: Vec::new(),
            pressed: false,
            egui: None,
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

    /// A free name for a new tab of `space`: "space/web-N".
    pub fn free_id(&self, space: &str) -> String {
        (1..)
            .map(|n| format!("{space}/web-{n}"))
            .find(|id| !self.tabs.contains_key(id))
            .unwrap_or_default()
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
            .map(|w| serde_json::json!({ "id": w.id, "space": w.space, "url": w.url }))
            .collect()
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
        let mut popups: Vec<(String, String)> = Vec::new();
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
                popups.push((w.space.clone(), u));
            }
        }
        for (space, u) in popups {
            let id = self.open(&space, &u, None);
            self.opened.push(id);
        }
    }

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
                let msg = format!(
                    "Browser tabs need WebView2 (the Edge engine that comes with Windows): {e}"
                );
                w.failed = Some(msg.clone());
                self.broken = Some(msg);
            }
        }
    }

    /// Draw a tab: its toolbar, and the room its page is laid over.
    pub fn draw(&mut self, ui: &mut egui::Ui, t: &str) {
        let Some(w) = self.tabs.get_mut(t) else {
            return;
        };
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, egui::Sense::hover());
        let bar_h = 34.0;
        let bar = Rect::from_min_size(full.min, Vec2::new(full.width(), bar_h));
        let page = Rect::from_min_max(egui::pos2(full.left(), full.top() + bar_h + 6.0), full.max);
        let mut bui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let view = w.view.as_ref();
        let script = |js: &str| {
            if let Some(v) = view {
                let _ = v.evaluate_script(js);
            }
        };
        if crate::kit::small_button(&mut bui, "←")
            .on_hover_text("Back")
            .clicked()
        {
            script("history.back()");
        }
        if crate::kit::small_button(&mut bui, "→")
            .on_hover_text("Forward")
            .clicked()
        {
            script("history.forward()");
        }
        let (glyph, tip) = if w.loading {
            ("✕", "Stop loading")
        } else {
            ("⟳", "Reload")
        };
        if crate::kit::small_button(&mut bui, glyph)
            .on_hover_text(tip)
            .clicked()
        {
            script(if w.loading {
                "window.stop()"
            } else {
                "location.reload()"
            });
        }
        let right_w = 150.0;
        let field_w = (bui.available_width() - right_w).max(120.0);
        let field = bui.add(
            egui::TextEdit::singleline(&mut w.address)
                .hint_text("Type an address or search")
                .desired_width(field_w)
                .id(egui::Id::unique(("web-address", t))),
        );
        if w.focus_address {
            field.request_focus();
            w.focus_address = false;
        }
        w.editing = field.has_focus();
        if field.lost_focus() && bui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let url = address_of(&w.address);
            w.address = url.clone();
            if let Some(v) = &w.view {
                let _ = v.load_url(&url);
                let _ = v.focus();
            }
            w.url = url;
            w.loading = true;
            self.dirty = true;
        }
        if crate::kit::small_button(&mut bui, "DevTools")
            .on_hover_text("The page's DevTools (inspect, console, network)")
            .clicked()
        {
            if let Some(v) = &w.view {
                v.open_devtools();
            }
        }
        if crate::kit::small_button(&mut bui, "↗")
            .on_hover_text("Open in your browser")
            .clicked()
            && w.url.starts_with("http")
        {
            self.asks.push(Ask::External(w.url.clone()));
        }
        // under the page (seen while it loads, or when a menu hides it)
        ui.painter()
            .rect_filled(page, theme::radius(), theme::panel());
        if let Some(msg) = &w.failed {
            ui.painter().text(
                page.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(14.0),
                theme::muted(),
            );
        } else if w.loading {
            ui.painter().text(
                page.center(),
                egui::Align2::CENTER_CENTER,
                "Loading…",
                egui::FontId::proportional(14.0),
                theme::muted(),
            );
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
                .filter(|l| l.order != egui::Order::Background)
                .filter_map(|l| m.area_rect(l.id))
                .collect()
        });
        let pressed = self.pressed;
        for w in self.tabs.values_mut() {
            let Some(v) = &w.view else { continue };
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
                let _ = v.set_bounds(wry::Rect {
                    position: wry::dpi::PhysicalPosition::new(b.0, b.1).into(),
                    size: wry::dpi::PhysicalSize::new(b.2, b.3).into(),
                });
                w.bounds = Some(b);
            }
            // a click on AgentDeck takes the keyboard back from the page
            if show.is_some() && pressed {
                let _ = v.focus_parent();
            }
        }
        if self.dirty {
            self.dirty = false;
            self.write_registry();
        }
    }

    /// `state/browsers.json`: the headless browsers as they were, and the tabs as they are.
    fn write_registry(&self) {
        let Some(home) = &self.home else { return };
        let mut list: Vec<cdp::Browser> = cdp::browsers(home)
            .into_iter()
            .filter(|b| b.kind != "tab")
            .collect();
        if let Some(port) = self.port {
            for w in self.tabs.values().filter(|w| w.view.is_some()) {
                list.push(cdp::Browser {
                    id: w.id.clone(),
                    kind: "tab".into(),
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
        assert_eq!(address_of("http://a.b/c"), "http://a.b/c");
        assert_eq!(
            address_of("rust egui"),
            "https://duckduckgo.com/?q=rust+egui"
        );
        assert_eq!(address_of("a&b"), "https://duckduckgo.com/?q=a%26b");
        assert_eq!(address_of(""), "about:blank");
    }

    #[test]
    fn tabs_say_their_page_or_its_host() {
        let mut b = Browsers::new(None);
        let id = b.open("demo", "https://example.com/a", None);
        assert_eq!(id, "demo/web-1");
        assert_eq!(b.tabs[&id].label(), "example.com");
        b.tabs.get_mut(&id).unwrap().title = "Example".into();
        assert_eq!(b.tabs[&id].label(), "Example");
        // a name asked for is used when free and in the space
        assert_eq!(b.open("demo", "x.org", Some("demo/docs")), "demo/docs");
        assert_eq!(b.open("demo", "x.org", Some("other/docs")), "demo/web-2");
        assert_eq!(b.open("demo", "", Some("demo/docs")), "demo/web-3");
        assert_eq!(b.tabs["demo/web-3"].label(), "New tab");
    }
}
