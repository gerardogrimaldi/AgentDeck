//! At the bottom of the sidebar, for the selected space: its agents and how each is doing, and
//! the MCP servers and skills they are set up with (see `agentdeck_core::tools`).

use crate::theme;
use crate::{App, Inbox};
use agentdeck_core::tools::{self, Item, Tools};
use eframe::egui::{self, RichText, Sense, Vec2};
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
}

/// From a row's left edge: the middle of the icon, and where the text starts.
const ICON_AT: f32 = 17.0;
const TEXT_AT: f32 = 34.0;

/// A row: a name, and on the right what it is doing.
fn row(ui: &mut egui::Ui, dot: egui::Color32, name: &str, state: &str) -> egui::Response {
    let h = theme::fs(13.0) + 10.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 8.0, theme::card().gamma_multiply(0.8));
    }
    let p = ui.painter();
    // (a touch low: small letters sit under the middle of their line)
    p.circle_filled(rect.left_center() + Vec2::new(ICON_AT, 1.0), 3.5, dot);
    let state_at = p.text(
        rect.right_center() - Vec2::new(10.0, 0.0),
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
        room.left_center(),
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

/// A fold-out: icon, title, how many, and a chevron at the right that turns as it opens.
fn section(
    ui: &mut egui::Ui,
    id: &str,
    what: Icon,
    title: &str,
    count: Option<usize>,
    open: bool,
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
        rect.left_center() + Vec2::new(TEXT_AT, 0.0),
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
        egui::pos2(name.right() + 8.0, rect.center().y - n.size().y / 2.0 - 1.0),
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
    state.show_body_unindented(ui, |ui| {
        ui.add_space(2.0);
        body(ui);
        ui.add_space(4.0);
    });
}

/// Names under where they come from.
fn list(ui: &mut egui::Ui, items: &[Item]) {
    let mut sources: Vec<&str> = Vec::new();
    for i in items {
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
    // a row of text is as tall as its text, not as tall as a button
    ui.spacing_mut().interact_size.y = theme::fs(13.0) + 4.0;
    // names and where they come from start under the title
    let indented = |ui: &mut egui::Ui, label: egui::Label| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(TEXT_AT);
            ui.add(label)
        })
        .inner
    };
    for source in sources {
        ui.add_space(4.0);
        let from = RichText::new(source.to_uppercase())
            .size(theme::fs(10.0))
            .color(theme::muted().gamma_multiply(0.8));
        indented(ui, egui::Label::new(from).truncate());
        for i in items.iter().filter(|i| i.from == source) {
            let name = RichText::new(&i.name).size(theme::fs(13.0));
            let r = indented(ui, egui::Label::new(name).truncate());
            if !i.about.is_empty() {
                r.on_hover_text(&i.about);
            }
        }
    }
    if items.is_empty() {
        let none = RichText::new("none").small().color(theme::muted());
        indented(ui, egui::Label::new(none));
    }
}

impl App {
    /// Draw the selected space's agents, servers and skills. Nothing for a space without agents.
    pub(crate) fn space_tools(&mut self, ui: &mut egui::Ui) {
        let Some(space) = self.selected.as_deref().and_then(|s| self.cfg.space(s)) else {
            return;
        };
        let space = space.clone();
        let agents: Vec<_> = space.panes.iter().filter(|p| p.agent.is_some()).collect();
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
            std::thread::spawn(move || {
                let t = tools::for_space(&cfg, &s);
                if let Ok(mut o) = out.lock() {
                    *o = Some((s.id.clone(), t));
                }
                ctx.request_repaint();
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
        let items = self.session_items();
        let mut show = None;
        section(
            ui,
            "tools-agents",
            Icon::Agents,
            "Agents",
            Some(agents.len()),
            true,
            |ui| {
                for p in &agents {
                    let target = format!("{}/{}", space.id, p.id);
                    let (color, state) = match items.iter().find(|i| i.target == target) {
                        Some(i) => match i.group {
                            Inbox::NeedsYou => (theme::waiting(), "needs you"),
                            Inbox::Working => (theme::running(), "working"),
                            Inbox::Quiet => (theme::muted(), "idle"),
                            Inbox::Ended => (theme::stopped(), "ended"),
                        },
                        None if self.program_runs(&target) => (theme::running(), "running"),
                        None => (theme::stopped(), "stopped"),
                    };
                    let r = row(ui, color, p.display_name(), state);
                    if r.clicked() && items.iter().any(|i| i.target == target) {
                        show = Some(target);
                    }
                }
            },
        );
        section(
            ui,
            "tools-mcp",
            Icon::Servers,
            "MCP servers",
            found.as_ref().map(|t| t.mcp.len()),
            false,
            |ui| list(ui, found.as_ref().map_or(&[], |t| &t.mcp)),
        );
        section(
            ui,
            "tools-skills",
            Icon::Skills,
            "Skills",
            found.as_ref().map(|t| t.skills.len()),
            false,
            |ui| list(ui, found.as_ref().map_or(&[], |t| &t.skills)),
        );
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
