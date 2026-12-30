//! The space switcher the hotkey opens, in its own small window in the middle of the
//! screen.
//!
//! Step 1, spaces: most recently used first (the one you were on is picked already, so
//! Enter goes back to it). Type to filter, arrows to move, 1-9 to jump, Enter to open.
//! → or Tab steps into the picked space's tabs.
//!
//! Step 2, tabs: Overview and the space's panes. Arrows to move, 1-9 to jump, Enter to open (a pane that isn't running is started). Esc / ←
//! goes back to the spaces. Esc on the spaces (or clicking elsewhere) closes it.

use crate::theme;
use agentdeck_core::Config;
use eframe::egui::{self, Color32, RichText, Sense, Vec2};

/// One tab of a space, for step 2.
#[derive(Clone)]
pub struct TabRow {
    /// None = the Overview.
    pub target: Option<String>,
    pub name: String,
    pub color: Color32,
    /// A console is open for it (else picking it starts the pane).
    pub open: bool,
    pub running: bool,
    /// The pane's icon.
    pub mark: Option<crate::chrome::Glyph>,
}

#[derive(Default)]
pub struct Switcher {
    pub open: bool,
    filter: String,
    sel: usize,
    focus: bool,
    /// Step 2: the space whose tabs are listed.
    in_space: Option<String>,
    /// Where the spaces list was, to come back to it.
    space_sel: usize,
    /// Its window had the keyboard (losing it afterwards = clicked elsewhere).
    had_focus: bool,
    /// Frames shown (the window needs a moment to come up and take the keyboard).
    frames: u32,
    /// What the title and the filter took, with the window's margins (0: not drawn yet).
    head: f32,
}

/// Rows shown before the list scrolls.
pub const MAX_ROWS: usize = 8;
const ROW: f32 = 42.0;

pub enum Picked {
    Space(String),
    /// A tab of a space: None = its Overview; `start` = the pane isn't running yet.
    Tab {
        space: String,
        target: Option<String>,
        start: bool,
    },
    /// Esc / clicked elsewhere: AgentDeck's window stays as it was.
    Dismissed,
}

/// A row of either list.
struct Row {
    label: String,
    color: Color32,
    note: String,
    note_color: Color32,
    indent: bool,
    mark: Option<crate::chrome::Glyph>,
}

impl Switcher {
    /// Height of the switcher window (the longest list it can show decides it).
    pub fn height(&self, rows: usize) -> f32 {
        // measured, as fonts and density change it; a guess for the first frame
        let head = if self.head > 0.0 { self.head } else { 140.0 };
        head + ROW * rows.clamp(1, MAX_ROWS) as f32
    }

    pub fn show_it(&mut self) {
        *self = Switcher {
            open: true,
            focus: true,
            ..Default::default()
        };
    }

    pub fn frames_shown(&self) -> u32 {
        self.frames
    }

    /// Draw it into its own window's `ui`. `recent`: space ids, most recently used first.
    /// `running(id)`: panes running in a space. `tabs(id)`: a space's tabs.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &Config,
        recent: &[String],
        running: impl Fn(&str) -> usize,
        tabs: impl Fn(&str) -> Vec<TabRow>,
    ) -> Option<Picked> {
        let ctx = ui.ctx().clone();
        self.frames += 1;
        // arrows move; → or Tab steps into a space's tabs, ← or Esc back out
        let (up, down, enter, esc, left, right, plain_tab) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::Tab) && !i.modifiers.ctrl,
            )
        });
        // a digit typed while nothing is filtered jumps to that row
        let digit = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Text(t) => t
                    .chars()
                    .next()
                    .and_then(|c| c.to_digit(10))
                    .filter(|d| (1..=9).contains(d)),
                _ => None,
            })
        });
        let q = self.filter.to_lowercase();
        let matches = |hay: &str| q.is_empty() || crate::palette::fuzzy(&q, &hay.to_lowercase());
        let mut picked: Option<Picked> = None;

        // ---- the list of this step
        let (title, rows, ids): (String, Vec<Row>, Vec<Picked>) = match &self.in_space {
            None => {
                // most recent first, then the rest in their sidebar order
                let mut order: Vec<&agentdeck_core::Space> =
                    recent.iter().filter_map(|id| cfg.space(id)).collect();
                for s in &cfg.spaces {
                    if !order.iter().any(|o| o.id == s.id) {
                        order.push(s);
                    }
                }
                let order: Vec<_> = order
                    .into_iter()
                    .filter(|s| matches(&format!("{} {}", s.display_name(), s.id)))
                    .collect();
                let rows = order
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let n = running(&s.id);
                        let last = i == 0 && q.is_empty() && !recent.is_empty();
                        Row {
                            mark: None,
                            label: s.display_name().to_string(),
                            color: theme::hex(s.color.as_deref()).unwrap_or(theme::accent()),
                            note: match (last, n) {
                                (true, 0) => "last".into(),
                                (true, n) => format!("last · {n} running"),
                                (false, 0) => String::new(),
                                (false, n) => format!("{n} running"),
                            },
                            note_color: if n > 0 {
                                theme::running()
                            } else {
                                theme::muted()
                            },
                            indent: false,
                        }
                    })
                    .collect();
                let ids = order.iter().map(|s| Picked::Space(s.id.clone())).collect();
                ("Go to space".to_string(), rows, ids)
            }
            Some(sp) => {
                let name = cfg
                    .space(sp)
                    .map(|s| s.display_name().to_string())
                    .unwrap_or_else(|| sp.clone());
                let list: Vec<TabRow> = tabs(sp).into_iter().filter(|t| matches(&t.name)).collect();
                let rows = list
                    .iter()
                    .map(|t| Row {
                        mark: t.mark,
                        label: t.name.clone(),
                        color: t.color,
                        note: match (t.target.is_none(), t.open, t.running) {
                            (true, ..) => String::new(),
                            (_, _, true) => "running".into(),
                            (_, true, false) => "open".into(),
                            _ => "start".into(),
                        },
                        note_color: if t.running {
                            theme::running()
                        } else {
                            theme::muted()
                        },
                        indent: t.target.is_some(),
                    })
                    .collect();
                let ids = list
                    .iter()
                    .map(|t| Picked::Tab {
                        space: sp.clone(),
                        target: t.target.clone(),
                        start: t.target.is_some() && !t.open,
                    })
                    .collect();
                (name, rows, ids)
            }
        };
        let n = rows.len();
        if self.sel >= n {
            self.sel = n.saturating_sub(1);
        }

        // ---- keys
        let in_tabs = self.in_space.is_some();
        if in_tabs {
            if down && self.sel + 1 < n {
                self.sel += 1;
            }
            if up {
                self.sel = self.sel.saturating_sub(1);
            }
            if esc || left {
                // back to the spaces, where we were
                self.in_space = None;
                self.filter.clear();
                self.sel = self.space_sel;
                self.focus = true;
                return None;
            }
        } else {
            if up {
                self.sel = self.sel.saturating_sub(1);
            }
            if down && self.sel + 1 < n {
                self.sel += 1;
            }
            if (plain_tab || right) && n > 0 {
                // into this space's tabs
                if let Some(Picked::Space(id)) = ids.get(self.sel) {
                    self.space_sel = self.sel;
                    self.in_space = Some(id.clone());
                    self.filter.clear();
                    self.sel = 0;
                    self.focus = true;
                    return None;
                }
            }
        }
        if self.filter.is_empty() {
            if let Some(d) = digit {
                if (d as usize) <= n {
                    picked = Some(clone_pick(&ids[d as usize - 1]));
                }
            }
        }
        if enter && n > 0 {
            picked = Some(clone_pick(&ids[self.sel]));
        }

        // ---- draw
        ui.horizontal(|ui| {
            if in_tabs {
                ui.label(
                    RichText::new("‹")
                        .size(crate::theme::fs(16.0))
                        .color(theme::muted()),
                );
            }
            ui.scope(|ui| {
                ui.set_max_width((ui.available_width() - 190.0).max(60.0));
                ui.add(
                    egui::Label::new(RichText::new(&title).size(crate::theme::fs(16.0)).strong())
                        .truncate(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(if in_tabs {
                        "Enter open · Esc back"
                    } else {
                        "→ its tabs · Enter open"
                    })
                    .small()
                    .color(theme::muted()),
                );
            });
        });
        ui.add_space(6.0);
        let te = ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(if in_tabs {
                    "Type to filter tabs · 1-9"
                } else {
                    "Type to filter spaces · ↑↓ · 1-9"
                })
                .desired_width(f32::INFINITY),
        );
        // always keep the keyboard here: egui would otherwise move it on Tab
        te.request_focus();
        self.focus = false;
        if picked.is_some() {
            self.filter.clear(); // a digit that jumped is not a filter
        }
        if te.changed() {
            self.sel = 0;
        }
        ui.add_space(6.0);
        // the margin around the window's content is the same below as at its sides
        self.head = (ui.cursor().top() + ui.max_rect().left()).ceil();
        // rows exactly ROW apart, which the window's height counts on
        ui.spacing_mut().item_spacing.y = 2.0;
        egui::ScrollArea::vertical()
            .max_height(ROW * MAX_ROWS as f32)
            .show(ui, |ui| {
                for (i, r) in rows.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), ROW - 2.0),
                        Sense::click(),
                    );
                    let selected = i == self.sel;
                    if theme::pal().glass.enabled {
                        if selected {
                            ui.painter().rect_filled(
                                rect,
                                8.,
                                theme::pal().glass.tint(theme::selected(), 1.),
                            );
                        }
                        if selected {
                            crate::glass::icon(ui, rect, &resp, 8.);
                        }
                    } else if selected {
                        // one lit row: moving the pointer selects, a resting one lights nothing
                        ui.painter()
                            .rect_filled(rect, theme::radius(), theme::selected());
                    }
                    if resp.hovered() && ui.input(|i| i.pointer.delta().length() > 0.0) {
                        self.sel = i;
                    }
                    let p = ui.painter();
                    let x0 = rect.left() + if r.indent { 18.0 } else { 0.0 };
                    if i < 9 {
                        p.text(
                            egui::pos2(rect.left() + 12.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            format!("{}", i + 1),
                            egui::FontId::monospace(12.0),
                            theme::muted(),
                        );
                    }
                    if let Some(m) = r.mark {
                        let at = egui::pos2(x0 + 38.0, rect.center().y);
                        crate::chrome::paint_glyph(p, at, 16.0, m);
                    } else if r.indent {
                        // a pane: the thin colored bar, like its tab
                        p.rect_filled(
                            egui::Rect::from_center_size(
                                egui::pos2(x0 + 38.0, rect.center().y),
                                Vec2::new(3.0, 14.0),
                            ),
                            1.5,
                            r.color,
                        );
                    } else {
                        p.rect_filled(
                            egui::Rect::from_center_size(
                                egui::pos2(x0 + 38.0, rect.center().y),
                                Vec2::splat(10.0),
                            ),
                            3.0,
                            r.color,
                        );
                    }
                    // the note first: the name gets what is left, and is shortened to it
                    let note = p.text(
                        rect.right_center() - Vec2::new(12.0, 0.0),
                        egui::Align2::RIGHT_CENTER,
                        &r.note,
                        egui::FontId::proportional(crate::theme::fs(12.0)),
                        r.note_color,
                    );
                    let font = egui::FontId::proportional(crate::theme::fs(15.0));
                    let at = egui::pos2(x0 + 54.0, rect.center().y);
                    // cut at the end, as the sidebar: the start of a name tells spaces apart
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        r.label.clone(),
                        font,
                        theme::text(),
                    );
                    job.wrap =
                        egui::text::TextWrapping::truncate_at_width(note.left() - 10.0 - at.x);
                    let name = p.layout_job(job);
                    let cut = name.elided;
                    p.galley(
                        at - Vec2::new(0.0, name.size().y / 2.0),
                        name,
                        theme::text(),
                    );
                    let resp = if cut {
                        resp.on_hover_text(&r.label)
                    } else {
                        resp
                    };
                    if resp.clicked() {
                        picked = Some(clone_pick(&ids[i]));
                    }
                    if selected && (up || down) {
                        resp.scroll_to_me(None);
                    }
                }
                if rows.is_empty() {
                    ui.label(RichText::new("Nothing matches").color(theme::muted()));
                }
            });

        // clicked somewhere else: its window lost the keyboard
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        if focused {
            self.had_focus = true;
        }
        let left_window = self.had_focus && !focused && self.frames > 3;
        if picked.is_none() && ((esc && !in_tabs) || left_window) {
            picked = Some(Picked::Dismissed);
        }
        if picked.is_some() {
            self.open = false;
        }
        picked
    }
}

fn clone_pick(p: &Picked) -> Picked {
    match p {
        Picked::Space(s) => Picked::Space(s.clone()),
        Picked::Tab {
            space,
            target,
            start,
        } => Picked::Tab {
            space: space.clone(),
            target: target.clone(),
            start: *start,
        },
        Picked::Dismissed => Picked::Dismissed,
    }
}
