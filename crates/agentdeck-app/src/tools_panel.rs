//! At the bottom of the sidebar, for the selected space: its agents and how each is doing, and
//! the MCP servers and skills they are set up with (see `agentdeck_core::tools`).

use crate::theme;
use crate::{App, Inbox};
use agentdeck_core::tools::{self, Item, Switch, Tools};
use agentdeck_core::tooluse::{self, Uses};
use eframe::egui::{self, RichText, Sense, Vec2};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct ToolsPanel {
    /// How tall what it drew was, so its place in the sidebar fits it.
    pub height: f32,
    /// How tall the person dragged it (None: never dragged).
    pub limit: Option<f32>,
    /// The line was let go of: remember where.
    pub moved: bool,
    /// The space last looked up, and when (its files are read off the UI thread).
    asked: Option<(String, Instant)>,
    found: Arc<Mutex<Option<(String, Tools)>>>,
    /// How often each was used, counted after the lists are up (the files are large).
    uses: Arc<Mutex<Option<(String, Uses)>>>,
    search: String,
    /// The search box is showing (the magnifier opens it), and wants the keyboard.
    pub search_open: bool,
    pub search_focus: bool,
    /// What the last action did, shown for a while (true: it failed).
    note: Option<(String, bool, Instant)>,
}

/// What a row was asked to do.
enum Act {
    /// Type this into the space's agent (not sent: the person presses Enter).
    Type(String),
    Switch(Switch, bool),
    Copy(PathBuf, PathBuf),
    Open(PathBuf),
}

/// This font's small letters sit under the middle of their line: rows draw their text this much
/// higher, so it reads as centred in the highlight.
const LIFT: f32 = 1.2;

/// From a row's left edge: the middle of the icon, and where the text starts.
const ICON_AT: f32 = 17.0;
const TEXT_AT: f32 = 34.0;

/// A row: a name, and on the right what it is doing.
fn row(
    ui: &mut egui::Ui,
    dot: egui::Color32,
    mark: crate::chrome::Glyph,
    name: &str,
    state: &str,
) -> egui::Response {
    let h = theme::fs(13.0) + 10.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 8.0, theme::card().gamma_multiply(0.8));
    }
    let p = ui.painter();
    let at = rect.left_center() + Vec2::new(ICON_AT, 0.0);
    if mark.agent().is_some() {
        crate::chrome::paint_glyph(p, at, 16.0, mark);
    } else {
        p.circle_filled(at, 3.5, dot);
    }
    let state_at = p.text(
        rect.right_center() - Vec2::new(10.0, LIFT),
        egui::Align2::RIGHT_CENTER,
        state,
        egui::FontId::proportional(theme::fs(11.5)),
        dot,
    );
    // the name stops before the state
    let room = egui::Rect::from_min_max(
        rect.min + Vec2::new(TEXT_AT, 0.0),
        egui::pos2(state_at.left() - 6.0, rect.bottom()),
    );
    p.with_clip_rect(room).text(
        room.left_center() - Vec2::new(0.0, LIFT),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(theme::fs(13.0)),
        theme::text(),
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The little picture before a fold-out's title.
#[derive(Clone, Copy)]
enum Icon {
    Agents,
    Servers,
    Skills,
}

/// Each drawn on a 24 × 24 board in white, so drawing it can give it any color.
fn drawing(what: Icon) -> &'static str {
    match what {
        // a robot: head, antenna, eyes and ears
        Icon::Agents => {
            r##"<rect x="4.5" y="8" width="15" height="12" rx="4"/>
                <path d="M12 8V5M2.2 13v3M21.8 13v3M9.5 16.8h5"/>
                <circle cx="12" cy="3.8" r="1.4" fill="#fff"/>
                <circle cx="9.2" cy="13" r="1.1" fill="#fff"/>
                <circle cx="14.8" cy="13" r="1.1" fill="#fff"/>"##
        }
        // two servers in a rack
        Icon::Servers => {
            r##"<rect x="3.5" y="3.5" width="17" height="7" rx="2.2"/>
                <rect x="3.5" y="13.5" width="17" height="7" rx="2.2"/>
                <path d="M11 7h6M11 17h6"/>
                <circle cx="7.3" cy="7" r="1.1" fill="#fff"/>
                <circle cx="7.3" cy="17" r="1.1" fill="#fff"/>"##
        }
        // sparkles
        Icon::Skills => {
            r##"<path fill="#fff" stroke-width="1" d="M10 4.5c.9 5.2 2.3 6.6 7.5 7.5-5.2.9-6.6 2.3-7.5 7.5-.9-5.2-2.3-6.6-7.5-7.5 5.2-.9 6.6-2.3 7.5-7.5Z"/>
                <path fill="#fff" stroke="none" d="M18.5 1.8c.4 2.4 1.1 3.1 3.5 3.5-2.4.4-3.1 1.1-3.5 3.5-.4-2.4-1.1-3.1-3.5-3.5 2.4-.4 3.1-1.1 3.5-3.5ZM18.5 15.5c.3 1.9.9 2.5 2.8 2.8-1.9.3-2.5.9-2.8 2.8-.3-1.9-.9-2.5-2.8-2.8 1.9-.3 2.5-.9 2.8-2.8Z"/>"##
        }
    }
}

/// The icon as a picture of `px` pixels a side.
fn render(what: Icon, px: u32) -> Option<egui::ColorImage> {
    use resvg::{tiny_skia, usvg};
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"
             fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round"
             stroke-linejoin="round">{}</svg>"##,
        drawing(what)
    );
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &Default::default()).ok()?;
    let mut pm = tiny_skia::Pixmap::new(px, px)?;
    let scale = px as f32 / 24.0;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pm.as_mut(),
    );
    Some(egui::ColorImage::from_rgba_premultiplied(
        [px as usize, px as usize],
        pm.data(),
    ))
}

fn icon(ui: &egui::Ui, c: egui::Pos2, what: Icon, color: egui::Color32) {
    const SIDE: f32 = 17.0;
    let px = (SIDE * ui.ctx().pixels_per_point()).round().max(1.0) as u32;
    let id = egui::Id::unique(("tools-icon", what as u8, px));
    let made: Option<egui::TextureHandle> = ui.data(|d| d.get_temp(id));
    let Some(tex) = made.or_else(|| {
        let t = ui.ctx().load_texture(
            "tools-icon",
            render(what, px)?,
            egui::TextureOptions::LINEAR,
        );
        ui.data_mut(|d| d.insert_temp(id, t.clone()));
        Some(t)
    }) else {
        return;
    };
    ui.painter().image(
        tex.id(),
        egui::Rect::from_center_size(c, Vec2::splat(SIDE)),
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        color,
    );
}

#[allow(clippy::too_many_arguments)]
/// A fold-out: icon, title, how many, and a chevron at the right that turns as it opens.
fn section(
    ui: &mut egui::Ui,
    id: &str,
    what: Icon,
    title: &str,
    count: Option<usize>,
    open: bool,
    searching: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let id = ui.make_persistent_id(id);
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let h = theme::fs(14.0) + 18.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    if resp.clicked() {
        state.toggle(ui);
    }
    let openness = state.openness(ui.ctx());
    let hot = resp.hovered();
    if hot || openness > 0.0 {
        ui.painter().rect_filled(
            rect,
            8.0,
            theme::card().gamma_multiply(if hot { 1.0 } else { 0.55 }),
        );
    }
    let color = if openness > 0.5 {
        theme::accent()
    } else {
        theme::muted()
    };
    icon(
        ui,
        rect.left_center() + Vec2::new(ICON_AT, 0.0),
        what,
        color,
    );
    let p = ui.painter();
    let name = p.text(
        rect.left_center() + Vec2::new(TEXT_AT, -LIFT),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(theme::fs(14.0)),
        theme::text(),
    );
    // the count, in a small pill
    let n = p.layout_no_wrap(
        count.map_or("…".to_string(), |n| n.to_string()),
        egui::FontId::proportional(theme::fs(11.0)),
        theme::muted(),
    );
    let pill = egui::Rect::from_min_size(
        egui::pos2(
            name.right() + 8.0,
            rect.center().y - n.size().y / 2.0 - LIFT,
        ),
        Vec2::new(n.size().x + 12.0, n.size().y + 2.0),
    );
    p.rect_filled(
        pill,
        pill.height() / 2.0,
        theme::muted().gamma_multiply(0.18),
    );
    p.galley(pill.center() - n.size() / 2.0, n, theme::muted());
    // the chevron turns from right to down
    let c = rect.right_center() - Vec2::new(13.0, 0.0);
    let turn = egui::emath::Rot2::from_angle(openness * std::f32::consts::FRAC_PI_2);
    let line = [
        c + turn * Vec2::new(-2.0, -4.0),
        c + turn * Vec2::new(2.0, 0.0),
        c + turn * Vec2::new(-2.0, 4.0),
    ];
    p.add(egui::Shape::line(
        line.to_vec(),
        egui::Stroke::new(1.5, theme::muted()),
    ));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let body = |ui: &mut egui::Ui| {
        ui.add_space(2.0);
        body(ui);
        ui.add_space(4.0);
    };
    if searching {
        state.store(ui.ctx());
        body(ui);
    } else {
        state.show_body_unindented(ui, body);
    }
}

/// What one list needs beside its items.
struct List<'a> {
    uses: Option<&'a std::collections::HashMap<String, u32>>,
    /// The other Claude logins, to copy a skill to.
    logins: &'a [(String, PathBuf)],
    search: &'a str,
}

/// An item's row: its name, on the right how often it was used (or what is up with it), a click
/// to use it and a right click for the rest.
fn item_row(ui: &mut egui::Ui, i: &Item, used: u32, l: &List, act: &mut Option<Act>) {
    let h = theme::fs(13.0) + 7.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 8.0, theme::card().gamma_multiply(0.8));
    }
    let (note, color) = if i.off {
        ("off".to_string(), theme::muted())
    } else if i.needs_sign_in {
        ("sign in".to_string(), theme::waiting())
    } else if used > 0 {
        (format!("{used}×"), theme::muted())
    } else {
        (String::new(), theme::muted())
    };
    let p = ui.painter();
    let right = p.text(
        rect.right_center() - Vec2::new(10.0, LIFT),
        egui::Align2::RIGHT_CENTER,
        note,
        egui::FontId::proportional(theme::fs(11.0)),
        color,
    );
    let room = egui::Rect::from_min_max(
        rect.min + Vec2::new(TEXT_AT, 0.0),
        egui::pos2(right.left() - 6.0, rect.bottom()),
    );
    let mut job = egui::text::LayoutJob::simple_singleline(
        i.name.clone(),
        egui::FontId::proportional(theme::fs(13.0)),
        if i.off { theme::muted() } else { theme::text() },
    );
    if i.off {
        job.sections[0].format.strikethrough = egui::Stroke::new(1.0, theme::muted());
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.width());
    let name = p.layout_job(job);
    p.galley(
        egui::pos2(room.left(), room.center().y - name.size().y / 2.0 - LIFT),
        name,
        theme::text(),
    );

    let mut about = i.about.clone();
    let hint = if i.off {
        "Switched off for this project. Right-click to switch it on."
    } else if i.needs_sign_in {
        "Waiting for a login. Click to open Claude's /mcp screen."
    } else if !i.invoke.is_empty() {
        "Click to type it in the agent. Right-click for more."
    } else {
        "Right-click for more."
    };
    if !about.is_empty() {
        about.push_str("\n\n");
    }
    about.push_str(hint);
    let resp = resp.on_hover_text(about);
    let resp = if !i.off && (i.needs_sign_in || !i.invoke.is_empty()) {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    if resp.clicked() && !i.off {
        if i.needs_sign_in {
            *act = Some(Act::Type("/mcp".into()));
        } else if !i.invoke.is_empty() {
            *act = Some(Act::Type(format!("{} ", i.invoke)));
        }
    }
    resp.context_menu(|ui| {
        theme::roomy_menu(ui);
        if !i.invoke.is_empty() && !i.off && ui.button("Use it").clicked() {
            *act = Some(Act::Type(format!("{} ", i.invoke)));
            ui.close();
        }
        let what = match &i.switch {
            Switch::No => None,
            Switch::Skill(_) => Some("this skill"),
            Switch::Plugin(_) => Some("its whole plugin"),
            Switch::ProjectServer(_) => Some("this server"),
            Switch::Connectors => Some("all claude.ai connectors"),
        };
        if let Some(what) = what {
            let label = if i.off {
                format!("Switch on {what}")
            } else {
                format!("Switch off {what} here")
            };
            if ui
                .button(label)
                .on_hover_text("Written to .claude/settings.local.json in the project's folder: every agent started there follows it")
                .clicked()
            {
                *act = Some(Act::Switch(i.switch.clone(), !i.off));
                ui.close();
            }
        }
        if i.invoke.is_empty() && i.about.is_empty() && ui.button("Manage in Claude (/mcp)").clicked()
        {
            *act = Some(Act::Type("/mcp".into()));
            ui.close();
        }
        if let Some(path) = &i.path {
            for (name, login) in l.logins {
                if !path.starts_with(login) && ui.button(format!("Copy to {name}")).clicked() {
                    *act = Some(Act::Copy(path.clone(), login.clone()));
                    ui.close();
                }
            }
            if ui.button("Open its folder").clicked() {
                *act = Some(Act::Open(path.clone()));
                ui.close();
            }
        }
    });
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    let h = theme::fs(10.0) + 6.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    ui.painter().with_clip_rect(rect).text(
        rect.left_center() + Vec2::new(TEXT_AT, 0.0),
        egui::Align2::LEFT_CENTER,
        text.to_uppercase(),
        egui::FontId::proportional(theme::fs(10.0)),
        theme::muted().gamma_multiply(0.8),
    );
}

/// The most used first, then the rest under where they come from.
fn list(ui: &mut egui::Ui, items: &[Item], l: &List, act: &mut Option<Act>) {
    ui.spacing_mut().item_spacing.y = 1.0;
    let used = |i: &Item| l.uses.and_then(|u| u.get(&i.key)).copied().unwrap_or(0);
    let shown: Vec<&Item> = items
        .iter()
        .filter(|i| l.search.is_empty() || crate::palette::fuzzy(l.search, &i.name.to_lowercase()))
        .collect();
    let mut top: Vec<&Item> = shown
        .iter()
        .copied()
        .filter(|i| used(i) > 0 && l.search.is_empty())
        .collect();
    top.sort_by_key(|i| std::cmp::Reverse(used(i)));
    top.truncate(5);
    if !top.is_empty() {
        heading(ui, "most used");
        for i in &top {
            item_row(ui, i, used(i), l, act);
        }
    }
    let rest: Vec<&Item> = shown
        .iter()
        .copied()
        .filter(|i| !top.iter().any(|t| t.name == i.name))
        .collect();
    let mut sources: Vec<&str> = Vec::new();
    for i in &rest {
        if !sources.contains(&i.from.as_str()) {
            sources.push(&i.from);
        }
    }
    // the closest first
    sources.sort_by_key(|s| match *s {
        "this project" => (0, ""),
        "this folder" => (1, ""),
        "yours" => (2, ""),
        "AgentDeck" => (3, ""),
        s => (4, s),
    });
    for source in sources {
        heading(ui, source);
        for i in rest.iter().filter(|i| i.from == source) {
            item_row(ui, i, used(i), l, act);
        }
    }
    if shown.is_empty() {
        heading(
            ui,
            if l.search.is_empty() {
                "none"
            } else {
                "no match"
            },
        );
    }
}

impl ToolsPanel {
    /// The magnifier: show the box ready to type in, or put it and what was typed away.
    pub fn toggle_search(&mut self) {
        self.search_open = !self.search_open;
        self.search_focus = self.search_open;
        self.search.clear();
    }
}

impl App {
    /// Every Claude login the config uses, by a short name ("personal"), the default included.
    fn claude_logins(&self) -> Vec<(String, PathBuf)> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for s in &self.cfg.spaces {
            for p in &s.panes {
                let set = p.env.get("CLAUDE_CONFIG_DIR").cloned().or_else(|| {
                    let name = p.profile.as_deref().or(s.profile.as_deref())?;
                    self.cfg
                        .profiles
                        .get(name)?
                        .get("CLAUDE_CONFIG_DIR")
                        .cloned()
                });
                if let Some(d) = set {
                    let d = PathBuf::from(agentdeck_core::util::expand(&d));
                    if !dirs.contains(&d) {
                        dirs.push(d);
                    }
                }
            }
        }
        let default = PathBuf::from(agentdeck_core::util::expand(
            &agentdeck_core::util::in_home(".claude"),
        ));
        if !dirs.contains(&default) {
            dirs.push(default);
        }
        dirs.into_iter()
            .map(|d| {
                let last = d.file_name().map(|n| n.to_string_lossy().to_string());
                let name = match last.as_deref() {
                    Some(".claude") => "the default login".to_string(),
                    Some(n) => n.strip_prefix(".claude-").unwrap_or(n).to_string(),
                    None => d.display().to_string(),
                };
                (name, d)
            })
            .collect()
    }

    fn tool_act(&mut self, space: &agentdeck_core::Space, act: Act, folders: &[PathBuf]) {
        let said = |text: String| Some((text, false, Instant::now()));
        let failed = |e: String| Some((e, true, Instant::now()));
        match act {
            Act::Type(text) => {
                // the Claude console in front, else the first one open
                let claude: Vec<String> = space
                    .panes
                    .iter()
                    .filter(|p| {
                        p.agent
                            .as_ref()
                            .is_some_and(|a| a.kind != agentdeck_core::model::AgentKind::Codex)
                    })
                    .map(|p| format!("{}/{}", space.id, p.id))
                    .filter(|t| self.sessions.get(t).is_some_and(|s| !s.exited()))
                    .collect();
                let front = self.tabs.get(&space.id).cloned().flatten();
                let target = front
                    .filter(|t| claude.contains(t))
                    .or_else(|| claude.first().cloned());
                let Some(target) = target else {
                    self.tools.note = failed("Start the agent first, then click again.".into());
                    return;
                };
                if let Some(s) = self.sessions.get(&target) {
                    // only the text, never Enter: nothing runs by itself
                    let text: String = text.chars().filter(|c| !c.is_control()).collect();
                    s.write(text.into_bytes());
                }
                self.show_console(&target);
            }
            Act::Switch(what, off) => match tools::set_off(folders, &what, off) {
                Ok(()) => {
                    self.tools.note = said(format!(
                        "Switched {}. Restart the agent to apply it.",
                        if off { "off" } else { "on" }
                    ));
                    self.tools.asked = None;
                }
                Err(e) => self.tools.note = failed(format!("{e:#}")),
            },
            Act::Copy(from, login) => match tools::copy_skill(&from, &login) {
                Ok(to) => {
                    self.tools.note = said(format!("Copied to {}", to.display()));
                    self.tools.asked = None;
                }
                Err(e) => self.tools.note = failed(format!("{e:#}")),
            },
            Act::Open(path) => {
                if let Err(e) = agentdeck_core::util::open_path(&path) {
                    self.tools.note = failed(e.to_string());
                }
            }
        }
    }

    /// Draw the selected space's agents, servers and skills. Nothing for a space without agents.
    pub(crate) fn space_tools(&mut self, ui: &mut egui::Ui) {
        let Some(space) = self.selected.as_deref().and_then(|s| self.cfg.space(s)) else {
            return;
        };
        let space = space.clone();
        // an agent run as a plain command (agy, copilot…) counts too
        let agents: Vec<_> = space
            .panes
            .iter()
            .filter(|p| p.agent.is_some() || crate::chrome::Glyph::of(p).agent().is_some())
            .collect();
        if agents.is_empty() {
            return;
        }
        let stale = self
            .tools
            .asked
            .as_ref()
            .is_none_or(|(s, at)| *s != space.id || at.elapsed() > Duration::from_secs(20));
        if stale {
            self.tools.asked = Some((space.id.clone(), Instant::now()));
            let (cfg, s, out, ctx) = (
                self.cfg.clone(),
                space.clone(),
                self.tools.found.clone(),
                ui.ctx().clone(),
            );
            let counted = self.tools.uses.clone();
            let cache = self
                .home
                .as_ref()
                .map(|h| h.dir.join("state").join("tool-use.json"));
            std::thread::spawn(move || {
                let t = tools::for_space(&cfg, &s);
                let logins = t.logins.clone();
                if let Ok(mut o) = out.lock() {
                    *o = Some((s.id.clone(), t));
                }
                ctx.request_repaint();
                if let Some(cache) = cache {
                    let uses = tooluse::of(&logins, &cache);
                    if let Ok(mut o) = counted.lock() {
                        *o = Some((s.id.clone(), uses));
                    }
                    ctx.request_repaint();
                }
            });
        }
        let found = self
            .tools
            .found
            .lock()
            .ok()
            .and_then(|f| f.clone())
            .filter(|(s, _)| *s == space.id)
            .map(|(_, t)| t);
        let uses = self
            .tools
            .uses
            .lock()
            .ok()
            .and_then(|u| u.clone())
            .filter(|(s, _)| *s == space.id)
            .map(|(_, u)| u);
        let items = self.session_items();
        let mut show = None;
        let mut act = None;
        let logins = self.claude_logins();
        if self.tools.search_open {
            let box_ = ui.add(
                egui::TextEdit::singleline(&mut self.tools.search)
                    .hint_text("Find a skill or server")
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut self.tools.search_focus) {
                box_.request_focus();
            }
            // Esc, or clicking away with nothing typed, puts it away
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if box_.lost_focus() && (esc || self.tools.search.is_empty()) {
                self.tools.search_open = false;
                self.tools.search.clear();
            }
            ui.add_space(2.0);
        }
        let search = self.tools.search.trim().to_lowercase();
        let searching = !search.is_empty();
        section(
            ui,
            "tools-agents",
            Icon::Agents,
            "Agents",
            Some(agents.len()),
            true,
            false,
            |ui| {
                for p in &agents {
                    let target = format!("{}/{}", space.id, p.id);
                    let away = self.link_down.contains(&target);
                    let (color, state) = match items.iter().find(|i| i.target == target) {
                        _ if away => (theme::waiting(), "reconnecting"),
                        Some(i) => match i.group {
                            Inbox::NeedsYou => (theme::waiting(), "needs you"),
                            Inbox::Working => (theme::running(), "working"),
                            Inbox::Quiet => (theme::muted(), "idle"),
                            Inbox::Ended => (theme::stopped(), "ended"),
                        },
                        None if self.program_runs(&target) => (theme::running(), "running"),
                        None => (theme::stopped(), "stopped"),
                    };
                    let mark = crate::chrome::Glyph::mark(p);
                    let r = row(ui, color, mark, p.display_name(), state);
                    if r.clicked() && items.iter().any(|i| i.target == target) {
                        show = Some(target);
                    }
                }
            },
        );
        let empty: &[Item] = &[];
        section(
            ui,
            "tools-mcp",
            Icon::Servers,
            "MCP servers",
            found.as_ref().map(|t| t.mcp.len()),
            false,
            searching,
            |ui| {
                let l = List {
                    uses: uses.as_ref().map(|u| &u.servers),
                    logins: &logins,
                    search: &search,
                };
                list(ui, found.as_ref().map_or(empty, |t| &t.mcp), &l, &mut act);
            },
        );
        section(
            ui,
            "tools-skills",
            Icon::Skills,
            "Skills",
            found.as_ref().map(|t| t.skills.len()),
            false,
            searching,
            |ui| {
                let l = List {
                    uses: uses.as_ref().map(|u| &u.skills),
                    logins: &logins,
                    search: &search,
                };
                list(
                    ui,
                    found.as_ref().map_or(empty, |t| &t.skills),
                    &l,
                    &mut act,
                );
            },
        );
        if let Some((text, failed, at)) = &self.tools.note {
            if at.elapsed() < Duration::from_secs(12) {
                let color = if *failed {
                    theme::failed()
                } else {
                    theme::running()
                };
                ui.add(egui::Label::new(RichText::new(text).small().color(color)).wrap());
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
        }
        if let Some(a) = act {
            let folders = found.map(|t| t.folders).unwrap_or_default();
            self.tool_act(&space, a, &folders);
        }
        if let Some(t) = show {
            self.show_console(&t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_draws() {
        for what in [Icon::Agents, Icon::Servers, Icon::Skills] {
            let im = render(what, 26).unwrap();
            assert!(im.pixels().iter().any(|p| p.a() > 0), "{}", what as u8);
        }
    }
}
