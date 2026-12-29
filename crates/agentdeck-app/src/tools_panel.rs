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

/// A row: a name, and on the right what it is doing.
fn row(ui: &mut egui::Ui, dot: egui::Color32, name: &str, state: &str) -> egui::Response {
    let h = theme::fs(13.0) + 10.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 6.0, theme::card().gamma_multiply(0.8));
    }
    let p = ui.painter();
    p.circle_filled(rect.left_center() + Vec2::new(8.0, 0.0), 3.5, dot);
    let state_at = p.text(
        rect.right_center() - Vec2::new(4.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        state,
        egui::FontId::proportional(theme::fs(11.5)),
        dot,
    );
    // the name stops before the state
    let room = egui::Rect::from_min_max(
        rect.min + Vec2::new(18.0, 0.0),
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
    for source in sources {
        ui.label(RichText::new(source).small().color(theme::muted()));
        for i in items.iter().filter(|i| i.from == source) {
            let r =
                ui.add(egui::Label::new(RichText::new(&i.name).size(theme::fs(13.0))).truncate());
            if !i.about.is_empty() {
                r.on_hover_text(&i.about);
            }
        }
        ui.add_space(4.0);
    }
    if items.is_empty() {
        ui.label(RichText::new("none").small().color(theme::muted()));
    }
}

fn section(
    ui: &mut egui::Ui,
    id: &str,
    title: String,
    open: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::CollapsingHeader::new(RichText::new(title).color(theme::muted()))
        .id_salt(id)
        .default_open(open)
        .show(ui, body);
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
            format!("Agents  {}", agents.len()),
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
        let count = |n: Option<usize>| n.map_or("…".to_string(), |n| n.to_string());
        section(
            ui,
            "tools-mcp",
            format!(
                "MCP servers  {}",
                count(found.as_ref().map(|t| t.mcp.len()))
            ),
            false,
            |ui| list(ui, found.as_ref().map_or(&[], |t| &t.mcp)),
        );
        section(
            ui,
            "tools-skills",
            format!("Skills  {}", count(found.as_ref().map(|t| t.skills.len()))),
            false,
            |ui| list(ui, found.as_ref().map_or(&[], |t| &t.skills)),
        );
        if let Some(t) = show {
            self.show_console(&t);
        }
    }
}
