//! The sidebar: the spaces, the slim rail, the footer with what runs and the gear menu.

use super::*;
use crate::space_view::{pane_reflection, pane_surface};

impl App {
    pub(crate) fn sidebar(&mut self, ui: &mut egui::Ui) {
        // its left + right margins
        self.sidebar_w = ui.max_rect().width() + (theme::m(18.0) + theme::m(12.0)) as f32;
        // footer: running count, version / update, settings
        egui::Panel::bottom("sidebar-footer")
            .show_separator_line(false)
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                left: 2,
                right: 0,
                top: 6,
                bottom: 0,
            }))
            .show(ui, |ui| self.sidebar_footer(ui));
        // the selected space's agents, servers and skills, above the footer
        if self.cfg.settings.sidebar_tools {
            self.tools_below(ui);
        }
        ui.add_space(6.0);
        let mut new_space = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Spaces").color(theme::muted()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if chrome::plus_by_text(ui, "New space").clicked() {
                    new_space = true;
                }
                if chrome::machines_button(ui).clicked() {
                    self.open_machines();
                }
            });
        });
        ui.add_space(2.0);
        let q = self.search.to_lowercase();
        let mut clicked = None;
        let mut edit_space: Option<String> = None;
        // drag a row by its grip (or anywhere on it) to reorder; only when not searching
        let can_drag = q.is_empty();
        let row_h = theme::sidebar_row();
        let dragging = self.drag_space.clone().filter(|_| can_drag);
        let (ptr, down) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
        let mut drag_start: Option<String> = None;
        let mut drop: Option<(String, usize)> = None;
        // the space the dragged one lands before (None: at the end)
        let mut drop_before: Option<String> = None;
        let mut float: Option<(egui::Rect, String)> = None;
        let mut new_task_for: Option<String> = None;
        let mut toggle_tasks: Option<String> = None;
        let mut task_act: Option<(String, TaskAct)> = None;
        self.tasks.refresh(&self.cfg);
        self.repos
            .refresh(self.selected.as_deref().and_then(|s| self.cfg.space(s)));
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let pitch = row_h + ui.spacing().item_spacing.y;
                let top = ui.cursor().top();
                // each space, then its tasks under it (while dragging a space, no tasks)
                let mut ordered: Vec<&Space> = Vec::new();
                for s in self.cfg.spaces.iter().filter(|s| {
                    s.parent().is_none_or(|p| self.cfg.space(p).is_none())
                }) {
                    ordered.push(s);
                    if dragging.is_none() && !self.tasks_hidden.contains(&s.id) {
                        ordered.extend(
                            self.cfg
                                .spaces
                                .iter()
                                .filter(|t| t.parent() == Some(s.id.as_str())),
                        );
                    }
                }
                let visible: Vec<&Space> = ordered
                    .into_iter()
                    .filter(|s| {
                        q.is_empty() || {
                            let hay = format!("{} {} {}", s.id, s.display_name(), s.tags.join(" "))
                                .to_lowercase();
                            palette::fuzzy(&q, &hay)
                        }
                    })
                    .collect();
                let others: Vec<&Space> = visible
                    .iter()
                    .filter(|s| dragging.as_deref() != Some(s.id.as_str()))
                    .copied()
                    .collect();
                // where the dragged space would land, from the pointer
                let target = dragging.as_ref().map(|_| {
                    ptr.map(|p| ((p.y - self.drag_off - top) / pitch).round().max(0.0) as usize)
                        .unwrap_or(0)
                        .min(others.len())
                });
                let mut slots: Vec<Option<&Space>> = others.iter().map(|s| Some(*s)).collect();
                if let Some(t) = target {
                    slots.insert(t, None); // the empty spot
                }
                if dragging.is_none() {
                    slots = visible.iter().map(|s| Some(*s)).collect();
                }
                // a task's row holds two lines (name, branch and changes)
                let task_h = row_h.max((theme::fs(14.0) + theme::fs(11.5)) * 1.35 + 12.0);
                for slot in slots {
                    let h = match slot {
                        Some(s) if s.task.is_some() => task_h,
                        _ => row_h,
                    };
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
                    let Some(s) = slot else {
                        // dotted outline where the space will drop
                        let id = dragging.clone().unwrap_or_default();
                        ui.interact(rect, egui::Id::unique(("space-row", &id)), Sense::drag());
                        chrome::dotted_rect(ui.painter(), rect.shrink(1.0), theme::radius(), theme::accent());
                        float = Some((rect, id));
                        continue;
                    };
                    let rid = egui::Id::unique(("space-row", &s.id));
                    let is_task = s.task.is_some();
                    let resp = ui.interact(
                        rect,
                        rid,
                        if can_drag && !is_task {
                            Sense::click_and_drag()
                        } else {
                            Sense::click()
                        },
                    );
                    let row_name = s.display_name().to_string();
                    let row_on = self.selected.as_deref() == Some(s.id.as_str());
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::ListItem, true, row_on, &row_name)
                    });
                    // right-click: a space makes tasks, a task has its own menu
                    let sid_menu = s.id.clone();
                    let n_tasks = self
                        .cfg
                        .spaces
                        .iter()
                        .filter(|t| t.parent() == Some(s.id.as_str()))
                        .count();
                    let hidden = self.tasks_hidden.contains(&s.id);
                    resp.context_menu(|ui| {
                        crate::theme::roomy_menu(ui);
                        // items as wide as the menu, their highlights lined up
                        ui.set_min_width(210.0);
                        ui.with_layout(
                            egui::Layout::top_down_justified(egui::Align::LEFT),
                            |ui| {
                        if is_task {
                            if let Some(a) = task_menu(ui) {
                                task_act = Some((sid_menu.clone(), a));
                            }
                        } else {
                            if ui.button("New task…").clicked() {
                                new_task_for = Some(sid_menu.clone());
                            }
                            if n_tasks > 0 {
                                let label = if hidden {
                                    format!("Show its tasks ({n_tasks})")
                                } else {
                                    format!("Hide its tasks ({n_tasks})")
                                };
                                if ui.button(label).clicked() {
                                    toggle_tasks = Some(sid_menu.clone());
                                }
                            }
                        }
                            },
                        );
                    });
                    // start only after a real move (a click must stay a click)
                    if resp.dragged() && self.drag_space.is_none() && drag_start.is_none() {
                        if let Some((o, now)) =
                            ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()))
                        {
                            if (now - o).length() > 6.0 {
                                drag_start = Some(s.id.clone());
                                self.drag_off = o.y - rect.top();
                            }
                        }
                    }
                    // rows slide to their new place (measured from the list's top, so
                    // scrolling moves them all at once, without a ripple)
                    let origin = ui.min_rect().top();
                    let y = origin
                        + ui.ctx().animate_value_with_time(
                            rid.with("y"),
                            rect.top() - origin,
                            0.14,
                        );
                    let draw = rect.translate(Vec2::new(0.0, y - rect.top()));
                    let live = s
                        .panes
                        .iter()
                        .filter(|p| self.program_runs(&format!("{}/{}", s.id, p.id)))
                        .count();
                    let selected = self.selected.as_deref() == Some(s.id.as_str());
                    // pointer anywhere over the row (its gear on top included), so the gear doesn't flicker
                    let hot = ui.rect_contains_pointer(rect) && dragging.is_none();
                    if is_task {
                        tasks_ui::paint_task_row(
                            ui,
                            ui.painter(),
                            draw,
                            s,
                            selected,
                            hot,
                            self.task_state(s),
                            self.tasks.changes(&s.id),
                            !self.cfg.spaces.iter().any(|o| {
                                o.parent() == s.parent()
                                    && self.cfg.spaces.iter().position(|x| x.id == o.id)
                                        > self.cfg.spaces.iter().position(|x| x.id == s.id)
                            }),
                        );
                        if resp.clicked() {
                            clicked = Some(s.id.clone());
                        }
                        if hot {
                            resp.on_hover_text(format!(
                                "{}\n{}",
                                s.task.as_ref().map(|t| t.branch.as_str()).unwrap_or(""),
                                s.folder.clone().unwrap_or_default()
                            ));
                        }
                        continue;
                    }
                    let folded = if self.tasks_hidden.contains(&s.id) { n_tasks } else { 0 };
                    let gear =
                        paint_space_row(ui, ui.painter(), draw, s, selected, hot, live, folded);
                    // a console in this space wants a look: a dot on the space's square
                    if self
                        .attention
                        .keys()
                        .any(|t| t.split_once('/').is_some_and(|(sp, _)| sp == s.id))
                    {
                        let c = draw.left_center() + Vec2::new(21.0, -5.0);
                        ui.painter().circle_filled(c, 4.5, theme::chrome());
                        ui.painter().circle_filled(c, 3.5, theme::attention());
                    } else if self
                        .link_down
                        .iter()
                        .any(|t| t.split_once('/').is_some_and(|(sp, _)| sp == s.id))
                    {
                        // a connection of this space is down: a ring until it is back
                        let c = draw.left_center() + Vec2::new(21.0, -5.0);
                        ui.painter().circle_filled(c, 4.5, theme::chrome());
                        ui.painter()
                            .circle_stroke(c, 3.0, egui::Stroke::new(1.5, theme::waiting()));
                    }
                    if hot && selected && dragging.is_none() {
                        let g = ui.interact(gear, rid.with("gear"), Sense::click());
                        chrome::paint_gear(ui.painter(), gear, g.hovered());
                        if g.on_hover_text("Edit space").clicked() {
                            edit_space = Some(s.id.clone());
                        }
                    }
                    if resp.clicked() {
                        clicked = Some(s.id.clone());
                    }
                    // double-click: show or hide its tasks
                    if resp.double_clicked() && n_tasks > 0 {
                        toggle_tasks = Some(s.id.clone());
                    }
                    if hot {
                        let tip = if n_tasks > 0 {
                            format!(
                                "\nDouble-click to {} its {n_tasks} task(s)",
                                if self.tasks_hidden.contains(&s.id) { "show" } else { "hide" }
                            )
                        } else {
                            String::new()
                        };
                        let git = match self.tasks.working(&s.id) {
                            Some((b, c)) if c.files > 0 => format!(
                                "\n{b} · {} changed (+{} −{})",
                                c.files, c.added, c.removed
                            ),
                            Some((b, _)) => format!("\n{b} · nothing to commit"),
                            None => String::new(),
                        };
                        // only when there is something the row does not say already
                        let body = format!("{}{git}{tip}", s.folder.clone().unwrap_or_default());
                        let body = body.trim();
                        if !body.is_empty() {
                            resp.on_hover_text(format!("{}\n{body}", s.display_name()));
                        }
                    }
                }
                if let (Some(id), Some(t)) = (dragging.clone(), target) {
                    if !down {
                        drop_before = others.get(t).map(|s| s.id.clone());
                        drop = Some((id, t));
                    }
                }
                if self.cfg.spaces.is_empty() {
                    ui.label(
                        RichText::new(
                            "No spaces yet. Create one with + above\n(or the CLI: agentdeck space add <id>)",
                        )
                        .color(theme::muted()),
                    );
                }
            });
        // the dragged space floats under the pointer, above everything
        if let (Some((slot, id)), Some(p)) = (float, ptr) {
            if let Some(s) = self.cfg.space(&id).cloned() {
                let r = egui::Rect::from_min_size(
                    egui::pos2(slot.left(), p.y - self.drag_off),
                    slot.size(),
                );
                let painter = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::unique("space-drag"),
                ));
                painter.add(
                    egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    }
                    .as_shape(r, theme::radius()),
                );
                painter.rect_filled(r, theme::radius(), theme::card());
                painter.rect_stroke(
                    r,
                    theme::radius(),
                    egui::Stroke::new(1.0, theme::accent()),
                    egui::StrokeKind::Inside,
                );
                let live = s
                    .panes
                    .iter()
                    .filter(|pn| self.program_runs(&format!("{}/{}", s.id, pn.id)))
                    .count();
                paint_space_row(ui, &painter, r, &s, false, false, live, 0);
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if let Some(c) = clicked {
            self.selected = Some(c);
        }
        if new_space {
            self.new_space();
        }
        if let Some(id) = new_task_for {
            self.open_new_task(&id);
        }
        if let Some(id) = toggle_tasks {
            if !self.tasks_hidden.remove(&id) {
                self.tasks_hidden.insert(id);
            }
            self.save_ui_state();
        }
        if let Some((id, a)) = task_act {
            self.task_action(&id, a);
        }
        if let Some(id) = edit_space {
            // the gear also switches to that space, so the editor matches what you see
            self.selected = Some(id.clone());
            if let Some(s) = self.cfg.space(&id) {
                self.editor = Some(editor::Editor::Space(Box::new(editor::SpaceDraft::edit(s))));
            }
        }
        if let Some(id) = drag_start {
            self.drag_space = Some(id);
        }
        if let Some((id, _)) = drop {
            self.drag_space = None;
            self.move_space_before(&id, drop_before.as_deref());
        } else if self.drag_space.is_some() && !down {
            self.drag_space = None;
        }
    }

    /// The fold-outs under the spaces. Their top line drags up and down (a double click puts it
    /// back); they are never taller than what is in them.
    fn tools_below(&mut self, ui: &mut egui::Ui) {
        const GRIP: f32 = 22.0;
        let room = ui.available_height();
        // the spaces always keep a couple of rows
        let most = (room - 90.0).max(GRIP);
        let limit = self
            .tools
            .limit
            .unwrap_or(room * 0.5)
            .clamp(GRIP + 24.0, most.max(34.0));
        // nothing to show (a space without agents): no panel, no line
        let wanted = if self.tools.height > 0.0 {
            // the grip, the gap under it and the content
            self.tools.height + GRIP + ui.spacing().item_spacing.y + 16.0
        } else {
            0.0
        };
        let tall = wanted.min(limit);
        let mut dragged = None;
        egui::Panel::bottom("sidebar-tools")
            .exact_size(tall)
            .show_separator_line(false)
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                if tall > 0.0 {
                    let (grip, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), GRIP),
                        egui::Sense::click_and_drag(),
                    );
                    let hot = resp.hovered() || resp.dragged();
                    let text = ui.painter().text(
                        grip.left_center() + egui::vec2(2.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        "In this space",
                        egui::FontId::proportional(theme::fs(12.0)),
                        if hot { theme::text() } else { theme::muted() },
                    );
                    let color = if hot {
                        theme::accent()
                    } else {
                        theme::muted().gamma_multiply(0.3)
                    };
                    // a small magnifier at the line's end opens the search box
                    let lens = egui::Rect::from_center_size(
                        egui::pos2(grip.right() - 10.0, grip.center().y),
                        egui::Vec2::splat(18.0),
                    );
                    let find = ui
                        .interact(lens, ui.scope_id().with("tools-find"), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Find a skill or server");
                    let ink = if find.hovered() || self.tools.search_open {
                        theme::text()
                    } else {
                        theme::muted().gamma_multiply(0.7)
                    };
                    let c = lens.center() - egui::vec2(1.0, 1.0);
                    ui.painter()
                        .circle_stroke(c, 3.6, egui::Stroke::new(1.2, ink));
                    ui.painter().line_segment(
                        [c + egui::vec2(2.6, 2.6), c + egui::vec2(5.6, 5.6)],
                        egui::Stroke::new(1.2, ink),
                    );
                    if find.clicked() {
                        self.tools.toggle_search();
                    }
                    ui.painter().hline(
                        egui::Rangef::new(text.right() + 10.0, lens.left() - 4.0),
                        grip.center().y,
                        egui::Stroke::new(1.0, color),
                    );
                    if hot {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    }
                    if resp.dragged() {
                        // from the height seen now, so it follows the pointer at once
                        dragged = Some(Some(tall - resp.drag_delta().y));
                    }
                    if resp.double_clicked() {
                        dragged = Some(None);
                    }
                    if resp.drag_stopped() || resp.double_clicked() {
                        self.tools.moved = true;
                    }
                }
                // a thin bar in a lane of its own, so it never covers a row (a floating one
                // swells over them when pointed at); none at all while everything fits
                let mut scroll = egui::style::ScrollStyle::solid();
                scroll.bar_width = 4.0;
                scroll.bar_inner_margin = 4.0;
                scroll.bar_outer_margin = 0.0;
                scroll.foreground_color = false;
                ui.spacing_mut().scroll = scroll;
                let bar = if wanted <= limit {
                    egui::scroll_area::ScrollBarVisibility::AlwaysHidden
                } else {
                    egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
                };
                let shown = egui::ScrollArea::vertical()
                    .scroll_bar_visibility(bar)
                    .id_salt("space-tools")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.space_tools(ui));
                let height = shown.content_size.y;
                if (height - self.tools.height).abs() > 0.5 {
                    self.tools.height = height;
                    ui.ctx().request_repaint();
                }
            });
        if let Some(to) = dragged {
            self.tools.limit = to.map(|h| h.clamp(GRIP + 24.0, most.max(34.0)));
            ui.ctx().request_repaint();
        }
        if std::mem::take(&mut self.tools.moved) {
            self.save_ui_state();
        }
    }

    /// Collapsed sidebar (like herdr): toggle, "+", then one colored square per space.
    pub(crate) fn sidebar_rail(&mut self, ui: &mut egui::Ui) {
        // bottom: what runs + the settings menu, like the full sidebar's footer
        let mut menu = None;
        egui::Panel::bottom("rail-footer")
            .show_separator_line(false)
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    // what runs, centred on the gear's column: a dot alone for none or one, else the
                    // dot and the number centred together (digits in the monospace font, each
                    // centred in its cell: a proportional "1" sits off its own middle)
                    let running = self.running_count();
                    let col = if running > 0 {
                        theme::running()
                    } else {
                        theme::muted()
                    };
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(26.0, 18.0), Sense::hover());
                    let p = ui.painter();
                    let c = r.center();
                    // none: a grey dot; one: a green dot; more: the dot and how many
                    if running <= 1 {
                        p.circle_filled(c, 3.5, col);
                    } else {
                        let size = theme::fs(13.0);
                        let g = p.layout_no_wrap(
                            running.to_string(),
                            egui::FontId::monospace(size),
                            col,
                        );
                        let (dot, gap) = (5.6, 3.5);
                        let left = c.x - (dot + gap + g.size().x) / 2.0;
                        p.circle_filled(egui::pos2(left + dot / 2.0, c.y), dot / 2.0, col);
                        // the digits sit high in their line (room below for descenders): moved
                        // down so their middle is level with the dot
                        let y = c.y - g.size().y / 2.0 + size * 0.25;
                        p.galley(egui::pos2(left + dot + gap, y), g, col);
                    }
                    resp.on_hover_text(format!("{running} running"));
                    ui.add_space(6.0);
                    menu = self.gear_menu(ui);
                    // beside the strip, level with its bottom
                    let r = ui.min_rect();
                    self.update_popover(ui.ctx(), egui::pos2(r.right() + 10.0, r.bottom()));
                });
            });
        self.handle_menu(ui.ctx(), menu);
        // the expand button lives in the top bar; the strip starts with "+"
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            let (rect, plus) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
            crate::glass::icon(ui, rect, &plus, 6.0);
            let col = if plus.hovered() {
                theme::text()
            } else {
                theme::muted()
            };
            let c = rect.center();
            ui.painter().line_segment(
                [c - Vec2::new(7.0, 0.0), c + Vec2::new(7.0, 0.0)],
                egui::Stroke::new(1.6, col),
            );
            ui.painter().line_segment(
                [c - Vec2::new(0.0, 7.0), c + Vec2::new(0.0, 7.0)],
                egui::Stroke::new(1.6, col),
            );
            if plus.on_hover_text("New space").clicked() {
                self.new_space();
            }
            if chrome::machines_button(ui).clicked() {
                self.open_machines();
            }
            ui.add_space(6.0);
            let mut clicked = None;
            for s in &self.cfg.spaces {
                let live = s
                    .panes
                    .iter()
                    .any(|p| self.program_runs(&format!("{}/{}", s.id, p.id)));
                let selected = self.selected.as_deref() == Some(s.id.as_str());
                let color = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                if theme::pal().glass.enabled {
                    if selected {
                        ui.painter().rect_filled(
                            rect,
                            8.,
                            theme::pal().glass.tint(theme::selected(), 1.),
                        );
                    }
                    crate::glass::icon(ui, rect, &resp, 8.);
                } else if selected || resp.hovered() {
                    ui.painter().rect_filled(
                        rect.shrink(1.0),
                        8.0,
                        if selected {
                            theme::selected()
                        } else {
                            theme::hover()
                        },
                    );
                }
                let sq = egui::Rect::from_center_size(rect.center(), Vec2::splat(18.0));
                ui.painter().rect_filled(
                    sq,
                    4.0,
                    if selected || resp.hovered() {
                        color
                    } else {
                        color.gamma_multiply(0.8)
                    },
                );
                if live {
                    ui.painter().circle_filled(
                        sq.right_bottom() + Vec2::new(1.0, 1.0),
                        3.5,
                        theme::running(),
                    );
                }
                if resp.clicked() {
                    clicked = Some(s.id.clone());
                }
                resp.on_hover_text(s.display_name());
            }
            if let Some(c) = clicked {
                self.selected = Some(c);
            }
        });
    }

    /// Bottom of the sidebar: what runs, version / update, and the settings menu.
    pub(crate) fn sidebar_footer(&mut self, ui: &mut egui::Ui) {
        let running = self.running_count();
        if let Some((m, err, at)) = self.message.clone() {
            if at.elapsed() < Duration::from_secs(8) {
                ui.add(
                    egui::Label::new(RichText::new(m).small().color(if err {
                        theme::failed()
                    } else {
                        theme::muted()
                    }))
                    .wrap(),
                );
                ui.add_space(4.0);
            }
        }
        let mut menu: Option<MenuItem> = None;
        let row =
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("● {running} running")).small().color(
                    if running > 0 {
                        theme::running()
                    } else {
                        theme::muted()
                    },
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    menu = self.gear_menu(ui);
                    self.update_status(ui);
                });
            });
        self.update_popover(
            ui.ctx(),
            row.response.rect.left_top() + Vec2::new(0.0, -6.0),
        );
        self.handle_menu(ui.ctx(), menu);
    }

    /// The gear button and its menu; a dot on it while an update waits.
    pub(crate) fn gear_menu(&mut self, ui: &mut egui::Ui) -> Option<MenuItem> {
        let mut menu = None;
        let gear = chrome::gear_button(ui).on_hover_text("Settings and more");
        if self.update_pending() {
            ui.painter().circle_filled(
                gear.rect.right_top() + Vec2::new(-5.0, 5.0),
                3.5,
                theme::accent(),
            );
        }
        egui::Popup::menu(&gear).show(|ui| {
            crate::theme::roomy_menu(ui);
            for (key, label) in [
                (MenuItem::Discover, "Discover sessions"),
                (MenuItem::Theme, "Theme"),
                (MenuItem::Profiles, "Profiles"),
                (MenuItem::Settings, "Settings"),
                (MenuItem::Folder, "Open config folder"),
                (MenuItem::Update, "Check for updates"),
            ]
            .into_iter()
            // the Store version is updated by the Store
            .filter(|(k, _)| !(*k == MenuItem::Update && agentdeck_core::packaged::is_packaged()))
            .chain([
                (MenuItem::Agents, "Set up agents"),
                (MenuItem::Doctor, "Diagnostics"),
                (MenuItem::Logs, "Open logs"),
            ]) {
                if ui.button(label).clicked() {
                    menu = Some(key);
                    // also when picked by keyboard or a screen reader (no click to close it)
                    ui.close();
                }
            }
        });
        menu
    }

    pub(crate) fn handle_menu(&mut self, ctx: &egui::Context, menu: Option<MenuItem>) {
        match menu {
            Some(MenuItem::Discover) => self.open_discover(),
            Some(MenuItem::Theme) => self.open_theme_editor(),
            Some(MenuItem::Profiles) => {
                self.editor = Some(editor::Editor::Profiles(editor::ProfilesDraft::new(
                    &self.cfg,
                )))
            }
            Some(MenuItem::Settings) => {
                let st = self.cfg.settings.clone();
                self.settings.open(&st);
                self.settings
                    .set_accounts(agentdeck_core::accounts::list(&self.cfg));
            }
            Some(MenuItem::Folder) => self.open_folder(),
            Some(MenuItem::Update) => {
                self.update_dismissed = None;
                self.updater.check(ctx, false);
            }
            Some(MenuItem::Agents) => self.agent_setup.show_card(),
            Some(MenuItem::Doctor) => self.run_doctor(),
            Some(MenuItem::Logs) => self.open_logs(),
            None => {}
        }
    }
}

/// One space row of the sidebar painted at `r` (also used for the row being dragged).
/// Returns where the edit gear goes.
#[allow(clippy::too_many_arguments)]
fn paint_space_row(
    ui: &egui::Ui,
    p: &egui::Painter,
    r: egui::Rect,
    s: &Space,
    selected: bool,
    hot: bool,
    live: usize,
    folded: usize,
) -> egui::Rect {
    let color = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
    let glass = theme::pal().glass;
    if glass.enabled && (selected || hot) {
        let mut surface = pane_surface(ui, hot);
        if !selected {
            surface = surface.fill(glass.tint(theme::hover(), 0.8));
        }
        p.add(surface.paint(r));
        let strength = if selected {
            glass::hover(ui, ui.make_persistent_id(("space-hover", &s.id)), hot)
        } else {
            glass.hover_opacity
        };
        p.rect_filled(
            r,
            theme::panel_radius().min(12.0),
            glass::wash(color, strength),
        );
        pane_reflection(p, r, strength);
    } else if selected || hot {
        p.rect_filled(
            r,
            theme::radius(),
            if selected {
                theme::selected()
            } else {
                theme::hover()
            },
        );
    }
    if !crate::artwork::icon(p, r.left_center() + Vec2::new(16., 0.), 3) {
        p.rect_filled(
            egui::Rect::from_center_size(r.left_center() + Vec2::new(16.0, 0.0), Vec2::splat(10.0)),
            3.0,
            color,
        );
    }
    let badge = if live > 0 {
        format!("{live}")
    } else {
        String::new()
    };
    let badge_g = p.layout_no_wrap(
        badge,
        egui::FontId::proportional(crate::theme::fs(12.0)),
        theme::running(),
    );
    let badge_w = badge_g.size().x;
    // its tasks are hidden: say how many
    let fold_g = (folded > 0).then(|| {
        p.layout_no_wrap(
            format!("{folded} task{}", if folded == 1 { "" } else { "s" }),
            egui::FontId::proportional(crate::theme::fs(11.5)),
            theme::muted(),
        )
    });
    let fold_w = fold_g.as_ref().map_or(0.0, |g| g.size().x + 10.0);
    let gear_w = if hot && selected { 28.0 } else { 0.0 };
    let max_w = (r.width() - 32.0 - badge_w - gear_w - fold_w - 20.0).max(20.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        s.display_name().to_string(),
        egui::FontId::proportional(crate::theme::fs(14.0)),
        if selected {
            theme::text()
        } else {
            theme::text_dim()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let name_g = ui.ctx().fonts_mut(|f| f.layout_job(job));
    p.galley(
        r.left_center() + Vec2::new(32.0, -name_g.size().y / 2.0),
        name_g,
        theme::text(),
    );
    p.galley(
        r.right_center() - Vec2::new(10.0 + badge_w, badge_g.size().y / 2.0),
        badge_g,
        theme::running(),
    );
    if let Some(g) = fold_g {
        let gap = if badge_w > 0.0 { 10.0 } else { 0.0 };
        let x = r.right() - 10.0 - badge_w - gap - gear_w - g.size().x;
        p.galley(
            egui::pos2(x, r.center().y - g.size().y / 2.0),
            g,
            theme::muted(),
        );
    }
    egui::Rect::from_center_size(
        r.right_center() - Vec2::new(14.0 + badge_w + if badge_w > 0.0 { 12.0 } else { 0.0 }, 0.0),
        Vec2::splat(24.0),
    )
}

/// A task's right-click menu.
fn task_menu(ui: &mut egui::Ui) -> Option<TaskAct> {
    let mut a = None;
    if ui.button("Open in editor").clicked() {
        a = Some(TaskAct::Code);
    }
    if ui.button("Merge into its branch…").clicked() {
        a = Some(TaskAct::Merge);
    }
    if ui.button("Push and open a PR…").clicked() {
        a = Some(TaskAct::Pr);
    }
    ui.separator();
    if ui.button("New console in this task").clicked() {
        a = Some(TaskAct::Console);
    }
    if ui
        .button(RichText::new("Discard task…").color(theme::failed()))
        .clicked()
    {
        a = Some(TaskAct::Discard);
    }
    a
}
