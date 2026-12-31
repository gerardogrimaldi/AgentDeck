//! A space's main area: its header, the Overview's cards, the board, the consoles shown and
//! the consoles in windows of their own.

use super::*;
use crate::console_state::{self, Fix};

impl App {
    /// The command line (or an agent through it) asked for a split.
    pub(crate) fn split_asked(
        &mut self,
        space: &str,
        columns: split::Layout,
        widths: &[f32],
        heights: &[Vec<f32>],
    ) {
        if self.cfg.space(space).is_none() {
            return;
        }
        self.split_zoom.remove(space);
        if columns.is_empty() {
            self.splits.remove(space);
            return;
        }
        for t in columns.iter().flatten() {
            if !self.sessions.contains_key(t) && !self.web.has(t) {
                self.start(t, false);
            }
            self.split_sizes.remove(t);
        }
        for (c, col) in columns.iter().enumerate() {
            if let Some(w) = widths.get(c) {
                split::set_col(&columns, &mut self.split_sizes, c, *w);
            }
            for (r, t) in col.iter().enumerate() {
                if let Some(h) = heights.get(c).and_then(|h| h.get(r)) {
                    split::set_row(&mut self.split_sizes, t, *h);
                }
            }
        }
        let Some(first) = columns.first().and_then(|c| c.first()).cloned() else {
            return;
        };
        self.splits.insert(space.to_string(), columns);
        self.board_open = false;
        self.show_console(&first);
    }

    /// What the Git view or the Git accounts box asked to change.
    fn apply_git_edit(&mut self, e: git_ui::GitEdit) {
        self.edit(|c| match e {
            git_ui::GitEdit::SetSpace(sid, id) => {
                if let Some(s) = c.spaces.iter_mut().find(|s| s.id == sid) {
                    s.git_identity = id.map(|i| i.for_space());
                }
            }
            git_ui::GitEdit::Account(change) => {
                agentdeck_core::logins::apply(c, &change, false);
            }
            git_ui::GitEdit::DeleteAccount(change) => {
                agentdeck_core::logins::apply(c, &change, true);
            }
        });
    }

    /// The Git accounts box, over whichever screen asked for it.
    pub(crate) fn git_accounts_box(&mut self, ctx: &egui::Context) {
        let cfg = self.cfg.clone();
        if let Some(e) = self.git.accounts_window(ctx, &cfg) {
            self.apply_git_edit(e);
        }
    }

    pub(crate) fn space_view(&mut self, ui: &mut egui::Ui) {
        let Some(sid) = self.selected.clone() else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Select or create a space").color(theme::muted()))
            });
            return;
        };
        let Some(space) = self.cfg.space(&sid).cloned() else {
            return;
        };
        let color = theme::hex(space.color.as_deref()).unwrap_or(theme::accent());
        // a browser tab in front: its own bar is the header (the space's name, folder and
        // buttons say nothing about the page)
        if let Some(t) = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .filter(|t| self.web.has(t))
        {
            self.web.draw(ui, &t);
            return;
        }

        // header: name + folder on the left; start / stop / ⋯ on the right
        ui.add_space(4.0);
        let mut act: Option<SpaceAct> = None;
        // split view from the menu: (tab, Some(side)) = split with it, (tab, None) = take it out
        let mut split_act: Option<(String, Option<split::Side>)> = None;
        let cur_tab = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .filter(|t| self.sessions.contains_key(t));
        let in_split = cur_tab
            .as_ref()
            .is_some_and(|c| self.splits.get(&sid).is_some_and(|l| split::contains(l, c)));
        // other open consoles of this space, to split with
        let split_with: Vec<(String, String)> = self
            .sessions
            .keys()
            .filter(|t| t.starts_with(&format!("{sid}/")) && Some(*t) != cur_tab.as_ref())
            .map(|t| {
                let name = space
                    .pane(&t[sid.len() + 1..])
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(t));
                (t.clone(), name)
            })
            .collect();
        let mut auto = space.startup.autostart;
        // with a terminal tab open, the header names that pane and says how it is doing
        let pane_head: Option<(String, &str, Color32)> = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .filter(|t| self.sessions.contains_key(t))
            .map(|t| {
                let name = t
                    .split_once('/')
                    .and_then(|(_, p)| space.pane(p))
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(&t));
                let (status, col) = if self.sessions.get(&t).is_some_and(|s| s.exited()) {
                    ("ended", theme::stopped())
                } else if self.crash_seen.contains(&t) {
                    ("stopped with an error", theme::failed())
                } else if self.link_down.contains(&t) {
                    ("reconnecting", theme::waiting())
                } else if self.state_of(&t) == Some(State::Running) {
                    ("running", theme::running())
                } else {
                    ("starting", theme::waiting())
                };
                (name, status, col)
            });
        let acct = self.account_of(
            &sid,
            self.tabs
                .get(&sid)
                .cloned()
                .flatten()
                .filter(|t| self.sessions.contains_key(t))
                .and_then(|t| t.split_once('/').map(|(_, p)| p.to_string()))
                .as_deref(),
        );
        let head_color = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .and_then(|t| t.split_once('/').and_then(|(_, p)| space.pane(p)).cloned())
            .and_then(|p| theme::hex(p.color.as_deref()))
            .unwrap_or(color);
        // the colour square is drawn once the name is placed: centred on the name, not on the row
        let mut name_y: Option<f32> = None;
        let mut square: Option<egui::Rect> = None;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 32.0), Sense::hover());
            square = Some(r);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let keep = ui.visuals().widgets.clone();
                chrome::flat_buttons(ui);
                glass::button(ui, None, |ui| {
                    let side = ui.spacing().interact_size.y;
                    let dots = egui::Button::new("").min_size(Vec2::splat(side));
                    let (r, _) =
                        egui::containers::menu::MenuButton::from_button(dots).ui(ui, |ui| {
                            crate::theme::roomy_menu(ui);
                            // in a console tab the menu starts with that pane, then the space
                            if let Some((name, _, _)) = &pane_head {
                                if ui
                                    .button(format!("Edit pane \u{201c}{name}\u{201d}"))
                                    .clicked()
                                {
                                    act = Some(SpaceAct::EditPane);
                                }
                                if !split_with.is_empty() {
                                    for (label, side) in [
                                        ("Split right with", split::Side::Right),
                                        ("Split down with", split::Side::Bottom),
                                    ] {
                                        ui.menu_button(label, |ui| {
                                            crate::theme::roomy_menu(ui);
                                            for (t, name) in &split_with {
                                                if ui.button(name).clicked() {
                                                    split_act = Some((t.clone(), Some(side)));
                                                }
                                            }
                                        });
                                    }
                                }
                                if in_split && ui.button("Remove from split").clicked() {
                                    if let Some(c) = &cur_tab {
                                        split_act = Some((c.clone(), None));
                                    }
                                }
                                ui.separator();
                                ui.label(
                                    RichText::new(format!("Space: {}", space.display_name()))
                                        .small()
                                        .color(theme::muted()),
                                );
                            }
                            if ui.button("Start autostart panes only").clicked() {
                                act = Some(SpaceAct::StartAuto);
                            }
                            if ui.button("+ Add pane").clicked() {
                                act = Some(SpaceAct::NewPane);
                            }
                            if ui.button("New task…").clicked() {
                                act = Some(SpaceAct::NewTask);
                            }
                            if ui.button("Edit space").clicked() {
                                act = Some(SpaceAct::EditSpace);
                            }
                            ui.separator();
                            if ui
                                .checkbox(&mut auto, "Start when AgentDeck opens")
                                .changed()
                            {
                                act = Some(SpaceAct::Autostart);
                            }
                        });
                    paint_icon(ui, &r, CardIcon::More);
                    r
                });
                ui.visuals_mut().widgets = keep;
                // a task: what to do with its work, always in sight (right to left)
                let task_buttons = |ui: &mut egui::Ui, act: &mut Option<SpaceAct>| {
                    for (label, color, hint, what) in [
                        (
                            "Discard…",
                            theme::failed(),
                            "Delete its folder and branch",
                            None,
                        ),
                        (
                            "Merge…",
                            theme::accent(),
                            "Into the branch it started from",
                            Some(true),
                        ),
                        (
                            "Review",
                            theme::accent(),
                            "Its changes and commits",
                            Some(false),
                        ),
                    ] {
                        if glass::header_action(ui, label, color, false)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            *act = Some(match what {
                                None => SpaceAct::Task(TaskAct::Discard),
                                Some(true) => SpaceAct::Task(TaskAct::Merge),
                                Some(false) => SpaceAct::Review,
                            });
                        }
                    }
                };
                // a terminal tab is open: the button acts on that pane
                // (Stop while it runs, Restart once it ended); the tab's × closes it.
                let open_tab = self
                    .tabs
                    .get(&sid)
                    .cloned()
                    .flatten()
                    .filter(|t| self.sessions.contains_key(t));
                if let Some(t) = &open_tab {
                    // a failed program waiting for Enter has ended too
                    let ended = self.sessions.get(t).is_some_and(|s| s.exited())
                        || self.crash_seen.contains(t);
                    if ended {
                        if glass::header_action(ui, "↻ Restart", theme::accent(), true)
                            .on_hover_text("It ended. Run it again")
                            .clicked()
                        {
                            act = Some(SpaceAct::PaneRestart);
                        }
                    } else if glass::header_action(ui, "■ Stop", theme::failed(), false)
                        .on_hover_text("Stop this pane")
                        .clicked()
                    {
                        act = Some(SpaceAct::PaneStop);
                    }
                } else {
                    let any_running = space
                        .panes
                        .iter()
                        .any(|p| self.running.contains_key(&format!("{sid}/{}", p.id)));
                    if any_running {
                        if glass::header_action(ui, "■ Stop", theme::failed(), false)
                            .on_hover_text("Stop all its panes")
                            .clicked()
                        {
                            act = Some(SpaceAct::Stop);
                        }
                    } else if glass::header_action(ui, "▸ Start", theme::running(), true)
                        .on_hover_text("Start the whole space")
                        .clicked()
                    {
                        act = Some(SpaceAct::Start);
                    }
                }
                if space.task.is_some() {
                    task_buttons(ui, &mut act);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if let Some((name, status, col)) = &pane_head {
                        // the name gets what is left after the status; on a narrow header
                        // only the status dot stays
                        // cut, never drawn over the buttons
                        ui.set_clip_rect(ui.available_rect_before_wrap().intersect(ui.clip_rect()));
                        let room = ui.available_width();
                        let show_word = room > 220.0;
                        let status_w = if show_word { 90.0 } else { 22.0 };
                        ui.scope(|ui| {
                            ui.set_max_width((room - status_w).max(16.0));
                            let r = ui.add(
                                egui::Label::new(
                                    RichText::new(name).size(crate::theme::fs(15.0)).strong(),
                                )
                                .truncate(),
                            );
                            name_y = Some(r.rect.center().y);
                        });
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(
                            r.center() + Vec2::new(0.0, x_drop()),
                            4.0,
                            *col,
                        );
                        if show_word {
                            on_line(ui, status, *col);
                        } else {
                            resp.on_hover_text(*status);
                        }
                        // (a waiting restart shows however narrow)
                        let waiting = |l: &agentdeck_core::accounts::Label| l.login.is_none();
                        if let Some((l, _)) = acct
                            .as_ref()
                            .filter(|(l, _)| waiting(l) || (show_word && room > 420.0))
                        {
                            on_line(ui, &account_text(l), theme::muted())
                                .on_hover_text("The account its agents log in as");
                        }
                    } else {
                        // only the room left of the buttons: whatever does not fit is cut, never
                        // drawn over them; the name keeps at most 60% so the rest has some room
                        let room = ui.available_rect_before_wrap();
                        ui.set_clip_rect(room.intersect(ui.clip_rect()));
                        ui.scope(|ui| {
                            ui.set_max_width((room.width() * 0.6).max(90.0).min(room.width()));
                            let r = ui.add(
                                egui::Label::new(
                                    RichText::new(space.display_name())
                                        .size(crate::theme::fs(15.0))
                                        .strong(),
                                )
                                .truncate(),
                            );
                            name_y = Some(r.rect.center().y);
                        });
                        // the account it runs as, and a note when the repo is another account's
                        if let Some((l, mismatch)) = &acct {
                            on_line(ui, &account_text(l), theme::muted())
                                .on_hover_text("The account its agents log in as");
                            if let Some(m) = mismatch {
                                ui.label(
                                    RichText::new("⚠ other account's repo")
                                        .small()
                                        .color(theme::attention()),
                                )
                                .on_hover_text(m.as_str());
                            }
                        }
                        // a task: its branch, where it goes, and what it changed so far
                        if let Some(t) = &space.task {
                            let way = format!("{} → {}", t.branch, t.base);
                            on_line(ui, &way, theme::accent());
                            if let Some(c) = self.tasks.changes(&space.id) {
                                if c.added > 0 {
                                    on_line(ui, &format!("+{}", c.added), theme::running());
                                }
                                if c.removed > 0 {
                                    on_line(ui, &format!("−{}", c.removed), theme::failed());
                                }
                            }
                        }
                        // its repo: the branch, and the work not committed yet
                        if let Some((branch, c)) = self.tasks.working(&space.id) {
                            on_line(ui, &branch, theme::accent())
                                .on_hover_text("The branch checked out in this space's folder");
                            // the counts whole or not at all ("2…" says nothing)
                            if c.files > 0 && ui.available_width() > 150.0 {
                                let r =
                                    on_line(ui, &format!("{} changed", c.files), theme::muted());
                                if c.added > 0 {
                                    on_line(ui, &format!("+{}", c.added), theme::running());
                                }
                                if c.removed > 0 {
                                    on_line(ui, &format!("−{}", c.removed), theme::failed());
                                }
                                r.on_hover_text("Files changed or new, not committed yet");
                            }
                        }
                        let folder = space.folder.clone().unwrap_or_else(|| "~".into());
                        let font = egui::TextStyle::Small.resolve(ui.style());
                        let width = ui.available_width();
                        if width > 60.0 {
                            let shown = one_line(ui.painter(), &folder, &font, width);
                            let r = on_line(ui, &shown, theme::muted());
                            if shown != folder {
                                r.on_hover_text(folder);
                            }
                        }
                    }
                });
            });
        });
        if let Some(r) = square {
            let y = name_y.unwrap_or(r.center().y) + x_drop();
            ui.painter().rect_filled(
                egui::Rect::from_center_size(egui::pos2(r.center().x, y), Vec2::splat(10.0)),
                3.0,
                if pane_head.is_some() {
                    head_color
                } else {
                    color
                },
            );
        }
        if let (Some((t, side)), Some(cur)) = (split_act, cur_tab.clone()) {
            match side {
                Some(side) => {
                    let mut l = match self.splits.get(&sid) {
                        Some(l) if split::contains(l, &cur) => l.clone(),
                        _ => vec![vec![cur.clone()]],
                    };
                    if split::insert(&mut l, &cur, &t, side) {
                        self.split_sizes.remove(&t);
                        self.splits.insert(sid.clone(), l);
                    } else {
                        self.note(format!("A split shows up to {} consoles", split::MAX), true);
                    }
                }
                None => {
                    if let Some(l) = self.splits.get_mut(&sid) {
                        split::remove(l, &t);
                        // the header moves to a console still in the split
                        if let Some(next) = l.first().and_then(|c| c.first()).cloned() {
                            self.tabs.insert(sid.clone(), Some(next));
                        }
                    }
                }
            }
        }
        match act {
            Some(SpaceAct::Start) => self.start(&sid, false),
            Some(SpaceAct::StartAuto) => self.start(&sid, true),
            Some(SpaceAct::Stop) => self.stop(&sid),
            Some(SpaceAct::EditPane) => {
                if let Some(t) = self.tabs.get(&sid).cloned().flatten() {
                    if let Some(p) = t.split_once('/').and_then(|(_, p)| space.pane(p)) {
                        self.editor = Some(editor::Editor::Pane(Box::new(
                            editor::PaneDraft::edit(&space, p),
                        )));
                    }
                }
            }
            Some(SpaceAct::PaneStop) | Some(SpaceAct::PaneRestart) => {
                if let Some(t) = self.tabs.get(&sid).cloned().flatten() {
                    if matches!(act, Some(SpaceAct::PaneStop)) {
                        self.stop(&t);
                    } else {
                        self.restart_tab(&t);
                    }
                }
            }
            Some(SpaceAct::NewPane) => {
                self.editor = Some(editor::Editor::Pane(Box::new(editor::PaneDraft::new_pane(
                    &space,
                ))))
            }
            Some(SpaceAct::NewTask) => self.open_new_task(&sid),
            Some(SpaceAct::Task(a)) => self.task_action(&sid, a),
            Some(SpaceAct::Review) => {
                // its Overview, on the Git view
                self.tabs.insert(sid.clone(), None);
                self.panes_view = PanesView::Git;
                self.save_ui_state();
            }
            Some(SpaceAct::EditSpace) => {
                self.editor = Some(editor::Editor::Space(Box::new(editor::SpaceDraft::edit(
                    &space,
                ))))
            }
            Some(SpaceAct::Autostart) => {
                let id = sid.clone();
                self.edit(|c| {
                    if let Some(s) = c.space_mut(&id) {
                        s.startup.autostart = auto;
                    }
                });
            }
            _ => {}
        }
        ui.add_space(6.0);
        // which tab the top bar selected
        let tab = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .filter(|t| self.sessions.contains_key(t) || self.web.has(t));
        let dropped = self.split_drop.take();
        // split view: forget consoles that were closed, and a split left with one console
        if let Some(l) = self.splits.get_mut(&sid) {
            let gone: Vec<String> = l
                .concat()
                .into_iter()
                .filter(|t| !self.sessions.contains_key(t) && !self.web.has(t))
                .collect();
            for t in gone {
                split::remove(l, &t);
            }
            if split::count(l) < 2 {
                self.splits.remove(&sid);
            }
        }
        if let Some(t) = tab {
            let layout: split::Layout = match self.splits.get(&sid) {
                Some(l) if split::contains(l, &t) => l.clone(),
                _ => vec![vec![t.clone()]],
            };
            let split_on = split::count(&layout) > 1;
            let area = ui.available_rect_before_wrap();
            ui.allocate_rect(area, Sense::hover());
            // where consoles are (a drop elsewhere imports instead of typing a path)
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::unique("agentdeck-console-area"), area));
            let gap = theme::pal().layout.board_gap;
            let zoomed = split_on && self.split_zoom.contains(&sid);
            let col_w = split::col_weights(&layout, &self.split_sizes);
            let cols = split::spans(area.width(), &col_w, gap);
            let mut cells: Vec<(String, egui::Rect)> = Vec::new();
            // the dividers: (column, row below it or none for a column one, where to grab)
            let mut dividers: Vec<(usize, Option<usize>, egui::Rect)> = Vec::new();
            let grab = gap.max(8.0);
            for (ci, col) in layout.iter().enumerate() {
                let (x, w) = (area.left() + cols[ci].0, cols[ci].1);
                if ci > 0 {
                    let mid = egui::pos2(x - gap / 2.0, area.center().y);
                    let size = Vec2::new(grab, area.height());
                    dividers.push((ci - 1, None, egui::Rect::from_center_size(mid, size)));
                }
                let rows = split::row_weights(col, &self.split_sizes);
                for (ri, (t, (y, h))) in col
                    .iter()
                    .zip(split::spans(area.height(), &rows, gap))
                    .enumerate()
                {
                    let y = area.top() + y;
                    if ri > 0 {
                        let mid = egui::pos2(x + w / 2.0, y - gap / 2.0);
                        let size = Vec2::new(w, grab);
                        dividers.push((ci, Some(ri), egui::Rect::from_center_size(mid, size)));
                    }
                    cells.push((
                        t.clone(),
                        egui::Rect::from_min_size(egui::pos2(x, y), Vec2::new(w, h)),
                    ));
                }
            }
            if zoomed {
                cells = vec![(t.clone(), area)];
                dividers.clear();
            }
            let (ptr, pressed) =
                ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_pressed()));
            let desktop = split_on && self.theme.artwork.desktop;
            for (t, cell) in &cells {
                let mut body = *cell;
                if split_on {
                    body.min.y += SPLIT_HEAD;
                }
                let mut cui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(body)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                if self.web.has(t) {
                    self.web.draw(&mut cui, t);
                } else {
                    self.console(&mut cui, &space, t, color);
                }
                if split_on {
                    let pane = t.split_once('/').and_then(|(_, p)| space.pane(p));
                    let head = egui::Rect::from_min_max(cell.min, body.right_top());
                    let focused = Some(t) == self.tabs.get(&sid).and_then(|x| x.as_ref());
                    if desktop {
                        crate::artwork::draw(ui.painter(), head, 2, &self.theme.artwork);
                    }
                    let name = pane
                        .map(|p| p.display_name().to_string())
                        .unwrap_or_else(|| tab_fallback(t));
                    let mark = pane
                        .map(chrome::Glyph::mark)
                        .unwrap_or(chrome::Glyph::Shell);
                    let (max, bar) = split_head(ui, head, t, &name, mark, focused, zoomed);
                    // dragged by its bar: as its tab would be, onto a side of another
                    if bar.drag_started() {
                        if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                            let grab = o - cell.min;
                            self.drag_tab = Some(t.clone());
                            self.split_grab = Some((cell.size(), grab));
                            (self.drag_off, self.drag_off_y) = (grab.x, grab.y);
                        }
                    }
                    if max {
                        if !self.split_zoom.remove(&sid) {
                            self.split_zoom.insert(sid.clone());
                        }
                        self.tabs.insert(sid.clone(), Some(t.clone()));
                        if let Some(s) = self.sessions.get_mut(t) {
                            s.want_focus = true;
                        }
                    }
                    // clicking a console makes it the one the header and keys go to
                    // (not one on a menu or a dialog that happens to be over it)
                    let on_it = |p: egui::Pos2| {
                        cell.contains(p) && ui.ctx().layer_id_at(p) == Some(ui.layer_id())
                    };
                    if pressed && ptr.is_some_and(on_it) {
                        self.tabs.insert(sid.clone(), Some(t.clone()));
                    }
                }
            }
            // drag a divider to give one side more room; double-click evens them out
            // (after the consoles, so the divider gets the pointer)
            for (c, row, rect) in &dividers {
                let id = ui.scope_id().with(("split-divider", &sid, c, row));
                let resp = ui.interact(*rect, id, Sense::click_and_drag());
                if resp.hovered() || resp.dragged() {
                    ui.ctx().set_cursor_icon(match row {
                        None => egui::CursorIcon::ResizeHorizontal,
                        Some(_) => egui::CursorIcon::ResizeVertical,
                    });
                    let line = match row {
                        None => rect.shrink2(Vec2::new((rect.width() - 2.0) / 2.0, 0.0)),
                        Some(_) => rect.shrink2(Vec2::new(0.0, (rect.height() - 2.0) / 2.0)),
                    };
                    ui.painter().rect_filled(line, 1.0, theme::accent());
                }
                let weights = match row {
                    None => col_w.clone(),
                    Some(_) => split::row_weights(&layout[*c], &self.split_sizes),
                };
                let first = match row {
                    None => *c,
                    Some(r) => r - 1,
                };
                let (a, b) = (weights[first], weights[first + 1]);
                let moved = if resp.double_clicked() {
                    Some(split::shared(a, b, 0.5))
                } else {
                    resp.interact_pointer_pos()
                        .filter(|_| resp.dragged())
                        .map(|p| {
                            let total = match row {
                                None => area.width(),
                                Some(_) => area.height(),
                            };
                            let spans = split::spans(total, &weights, gap);
                            let (from, to) = (spans[first], spans[first + 1]);
                            let at = match row {
                                None => p.x - area.left(),
                                Some(_) => p.y - area.top(),
                            };
                            let share = (at - gap / 2.0 - from.0) / (from.1 + to.1).max(1.0);
                            split::shared(a, b, share)
                        })
                };
                let Some((a, b)) = moved else { continue };
                // two decimals: the sizes are written to disk as they change
                let (a, b) = ((a * 100.0).round() / 100.0, (b * 100.0).round() / 100.0);
                match row {
                    None => {
                        split::set_col(&layout, &mut self.split_sizes, *c, a);
                        split::set_col(&layout, &mut self.split_sizes, *c + 1, b);
                    }
                    Some(r) => {
                        split::set_row(&mut self.split_sizes, &layout[*c][r - 1], a);
                        split::set_row(&mut self.split_sizes, &layout[*c][*r], b);
                    }
                }
            }
            // a tab dragged over the consoles: light up where it would go
            let target = |p: egui::Pos2| {
                cells.iter().find(|(_, c)| c.contains(p)).map(|(t, c)| {
                    let side =
                        split::side_at((p.x - c.left()) / c.width(), (p.y - c.top()) / c.height());
                    (t.clone(), *c, side)
                })
            };
            if let (Some(dt), Some(p)) = (self.drag_tab.clone(), ptr) {
                if let Some((at, c, side)) = target(p) {
                    if at != dt {
                        let m = c.center();
                        let half = match side {
                            split::Side::Left => {
                                egui::Rect::from_min_max(c.min, egui::pos2(m.x, c.max.y))
                            }
                            split::Side::Right => {
                                egui::Rect::from_min_max(egui::pos2(m.x, c.min.y), c.max)
                            }
                            split::Side::Top => {
                                egui::Rect::from_min_max(c.min, egui::pos2(c.max.x, m.y))
                            }
                            split::Side::Bottom => {
                                egui::Rect::from_min_max(egui::pos2(c.min.x, m.y), c.max)
                            }
                        };
                        let a = theme::accent();
                        ui.painter().rect(
                            half.shrink(4.0),
                            theme::radius(),
                            Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 40),
                            egui::Stroke::new(2.0, a),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
            if let (Some(dt), Some(p)) = (dropped, ptr) {
                if let Some((at, _, side)) = target(p) {
                    let mut l = layout.clone();
                    if at != dt {
                        if split::insert(&mut l, &at, &dt, side) {
                            self.split_sizes.remove(&dt);
                            self.splits.insert(sid.clone(), l);
                            self.tabs.insert(sid.clone(), Some(dt.clone()));
                            if let Some(s) = self.sessions.get_mut(&dt) {
                                s.want_focus = true;
                            }
                        } else {
                            self.note(format!("A split shows up to {} consoles", split::MAX), true);
                        }
                    }
                }
            }
            return;
        }

        // how to see the panes: the cards (as always) or a board by state
        if !space.panes.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("View").small().color(theme::muted()));
                let before = self.panes_view;
                crate::kit::segmented_small(
                    ui,
                    &mut self.panes_view,
                    &[
                        (PanesView::Cards, "Cards"),
                        (PanesView::Board, "Board"),
                        (PanesView::Git, "Git"),
                    ],
                );
                if before != self.panes_view {
                    self.save_ui_state();
                }
            });
            ui.add_space(4.0);
        }
        if self.panes_view == PanesView::Board && !space.panes.is_empty() {
            self.space_board(ui, &space, color);
            return;
        }
        if self.panes_view == PanesView::Git && !space.panes.is_empty() {
            let cfg = self.cfg.clone();
            if let Some(e) = self.git.show(ui, &space, &cfg) {
                self.apply_git_edit(e);
            }
            if self.git.take_tab_changed() {
                self.save_ui_state();
            }
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // cards can be dragged by their grip; the others slide to make room
                let gap = theme::pal().layout.card_gap;
                let grip_w = 0.0;
                let dragging = self
                    .drag_pane
                    .clone()
                    .filter(|t| t.split_once('/').is_some_and(|(s, _)| s == sid));
                let (ptr, down) =
                    ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
                let heights: std::collections::HashMap<String, f32> = self.card_h.clone();
                let h_of = |p: &Pane| *heights.get(&format!("{sid}/{}", p.id)).unwrap_or(&90.0);
                let others: Vec<&Pane> = space
                    .panes
                    .iter()
                    .filter(|p| dragging.as_deref() != Some(format!("{sid}/{}", p.id).as_str()))
                    .collect();
                let top = ui.cursor().top();
                let target = dragging.as_ref().map(|_| {
                    // where the dragged card's middle is now
                    let dh = dragging
                        .as_ref()
                        .and_then(|d| heights.get(d).copied())
                        .unwrap_or(90.0);
                    let y = ptr.map(|p| p.y - self.drag_off + dh / 2.0).unwrap_or(top);
                    let mut acc = top;
                    let mut t = 0;
                    for p in &others {
                        let h = h_of(p);
                        if y > acc + h / 2.0 {
                            t += 1;
                        }
                        acc += h + gap;
                    }
                    t
                });
                let mut slots: Vec<Option<&Pane>> = others.iter().map(|p| Some(*p)).collect();
                if let Some(t) = target {
                    slots.insert(t, None);
                }
                if dragging.is_none() {
                    slots = space.panes.iter().map(Some).collect();
                }
                let mut float: Option<(egui::Rect, String)> = None;
                let mut drag_start: Option<String> = None;
                for slot in slots {
                    let w = ui.available_width();
                    let Some(pane) = slot else {
                        let id = dragging.clone().unwrap_or_default();
                        let h = *heights.get(&id).unwrap_or(&90.0);
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                        ui.interact(rect, egui::Id::unique(("pane-grip", &id)), Sense::drag());
                        chrome::dotted_rect(
                            ui.painter(),
                            rect.shrink(1.0),
                            theme::radius(),
                            theme::accent(),
                        );
                        float = Some((rect, id));
                        ui.add_space(gap);
                        continue;
                    };
                    let key = format!("{sid}/{}", pane.id);
                    let h = h_of(pane);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                    // cards slide to a new place when they move (measured from the list's
                    // top: scrolling moves them all at once, no wave)
                    let origin = ui.min_rect().top();
                    let y = origin
                        + ui.ctx().animate_value_with_time(
                            egui::Id::unique(("pane-y", &key)),
                            rect.top() - origin,
                            0.14,
                        );
                    // drag from the card, but not from its buttons on the right
                    let grip = egui::Rect::from_min_size(
                        egui::pos2(rect.left(), y),
                        Vec2::new((w - 150.0).max(40.0), h),
                    );
                    let g = ui.interact(grip, egui::Id::unique(("pane-grip", &key)), Sense::drag());
                    if g.dragged() && self.drag_pane.is_none() && drag_start.is_none() {
                        if let Some((o, now)) =
                            ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()))
                        {
                            if (now - o).length() > 8.0 {
                                drag_start = Some(key.clone());
                                self.drag_off = o.y - y;
                            }
                        }
                    }
                    let card_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + grip_w, y),
                        Vec2::new(w - grip_w, 10_000.0),
                    );
                    let used = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                            self.pane_card(ui, &space, pane, color);
                        })
                        .response
                        .rect
                        .height();
                    if (used - h).abs() > 0.5 {
                        self.card_h.insert(key.clone(), used);
                        ui.ctx().request_repaint();
                    }
                    if g.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    ui.add_space(gap);
                }
                if let Some(id) = drag_start {
                    self.drag_pane = Some(id);
                }
                if let (Some((slot, id)), Some(p)) = (float, ptr) {
                    let name = id
                        .split_once('/')
                        .and_then(|(_, pn)| space.pane(pn))
                        .map(|pn| pn.display_name().to_string())
                        .unwrap_or_default();
                    let r = egui::Rect::from_min_size(
                        egui::pos2(slot.left(), p.y - self.drag_off),
                        Vec2::new(slot.width(), slot.height().min(90.0)),
                    );
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        egui::Id::unique("pane-drag"),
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
                    painter.text(
                        egui::pos2(r.left() + 18.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        name,
                        egui::FontId::proportional(crate::theme::fs(15.0)),
                        theme::text(),
                    );
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if let (Some(id), Some(t)) = (dragging, target) {
                    if !down {
                        self.drag_pane = None;
                        if let Some((sp, pn)) = id.split_once('/') {
                            self.move_pane_to(sp, pn, t);
                        }
                    }
                } else if self.drag_pane.is_some() && !down {
                    self.drag_pane = None;
                }
                if space.panes.is_empty() {
                    if let Some(choice) = empty_space(ui, space.display_name()) {
                        let draft = match choice {
                            Some(kind) => editor::PaneDraft::preset(&space, kind),
                            None => editor::PaneDraft::new_pane(&space),
                        };
                        self.editor = Some(editor::Editor::Pane(Box::new(draft)));
                    }
                }
            });
    }

    pub(crate) fn pane_card(
        &mut self,
        ui: &mut egui::Ui,
        space: &Space,
        pane: &Pane,
        space_color: Color32,
    ) {
        let target = format!("{}/{}", space.id, pane.id);
        // a browser pane without a name of its own: its page's title
        let card_name = match (&pane.name, self.web.tabs.get(&target)) {
            (None, Some(w)) => w.label(),
            _ => pane.display_name().to_string(),
        };
        let color = theme::hex(pane.color.as_deref()).unwrap_or(space_color);
        let state = self.state_of(&target);
        let what = match (&pane.agent, &pane.command) {
            _ if pane.kind == PaneKind::Web => {
                // where its tab is now, else where it opens
                self.web
                    .tabs
                    .get(&target)
                    .map(|w| w.url.clone())
                    .or_else(|| pane.url.clone())
                    .unwrap_or_default()
            }
            _ if pane.forward.is_some() => {
                let f = pane.forward.as_ref().unwrap();
                format!("forward localhost:{} → {} {}", f.local, f.ssh, f.remote)
            }
            (Some(a), _) => {
                let mut s = match a.kind {
                    AgentKind::Claude => "Claude Code",
                    AgentKind::Codex => "Codex",
                    AgentKind::OllamaClaude => "Claude Code on Ollama",
                    AgentKind::Custom => "custom agent",
                }
                .to_string();
                if let Some(m) = &a.model {
                    s += &format!(" · {m}");
                }
                if let Some(r) = &a.resume {
                    s += &format!(" · resume {}", short(r));
                }
                s
            }
            (None, Some(c)) => c.join(" "),
            _ if pane.remote.is_some() => "shell".to_string(),
            _ => format!("shell ({})", self.cfg.settings.default_shell),
        };
        // where it runs, when not on this PC: "shell · ssh box"
        let what = match &pane.remote {
            Some(r) => format!("{what} · {}", r.label()),
            None => what,
        };
        let mut facts = Vec::new();
        if !pane.startup.depends_on.is_empty() {
            facts.push(format!("after {}", pane.startup.depends_on.join(", ")));
        }
        if pane.startup.restart != Restart::Never {
            facts.push(match pane.startup.restart {
                Restart::OnFailure => "restart on failure".to_string(),
                _ => "restart always".to_string(),
            });
        }
        if let Some(r) = &pane.startup.ready {
            if let Some(p) = r.port {
                facts.push(format!("ready :{p}"));
            } else if let Some(u) = &r.url {
                facts.push(format!("ready {u}"));
            }
        }
        if let Some(p) = &pane.profile {
            facts.push(format!("profile {p}"));
        }
        // the repo it works in: its name, branch and what is not committed yet
        let repo_line = self.repos.get(&space.id).and_then(|r| {
            let list: Vec<agentdeck_core::repos::Repo> =
                r.repos.iter().map(|(x, _)| x.clone()).collect();
            let i = agentdeck_core::repos::repo_of_pane(&list, space, pane)?;
            // the space's own repo is already at the top of the page
            let own = agentdeck_core::repos::repo_of_pane(&list, space, &Default::default());
            if own == Some(i) && self.tasks.working(&space.id).is_some() {
                return None;
            }
            let (repo, st) = &r.repos[i];
            st.clone().map(|st| (repo.name.clone(), st))
        });

        let mut act: Option<CardAct> = None;
        let has_tab = self.sessions.contains_key(&target);
        let running_info = self.running.get(&target).map(|l| {
            format!(
                "supervisor pid {} · programs {:?}",
                l.supervisor_pid, l.child_pids
            )
        });
        let reconnecting = self.link_down.contains(&target);
        let (dot, tip) = match state {
            Some(State::Running) if reconnecting => (
                theme::waiting(),
                "reconnecting: the connection dropped and AgentDeck is getting it back",
            ),
            Some(State::Running) => (theme::running(), "running"),
            Some(State::Waiting) => (
                theme::waiting(),
                "waiting (delay, dependencies, restart) or showing an error",
            ),
            None => (theme::stopped(), "stopped"),
        };
        // a double click on the card shows its console. The click area is made before the
        // card's buttons so they stay on top (it uses the card's size from the last frame)
        let card_id = ui.make_persistent_id(("pane-card", &target));
        let card_hit = ui
            .data(|d| d.get_temp::<egui::Rect>(card_id))
            .map(|r| ui.interact(r, card_id.with("hit"), Sense::click()));
        let hot = card_hit.as_ref().is_some_and(|r| r.contains_pointer());
        let strength = glass::hover(ui, card_id, hot);
        let surface = pane_surface(ui, hot);
        let card = surface
            .fill(surface.fill.blend(glass::wash(color, strength)))
            .inner_margin(egui::Margin::symmetric(theme::m(20.0), theme::m(16.0)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // buttons on the title row; only very narrow cards put them on their own row
                let wide = ui.available_width() > 380.0;
                let title = |ui: &mut egui::Ui| {
                    // one line for all: text of two sizes shares its bottom (near enough its
                    // baseline), and the square and the dot sit on the letters' middle, which is
                    // a little under the middle of their line
                    // a row only as tall as the title, so it sits level with the buttons
                    let big_line = ui
                        .painter()
                        .layout_no_wrap(
                            "Hg".into(),
                            egui::FontId::proportional(crate::theme::fs(15.0)),
                            theme::text(),
                        )
                        .size()
                        .y;
                    let row = Vec2::new(ui.available_width(), big_line);
                    let bottom = egui::Layout::left_to_right(egui::Align::Max);
                    ui.allocate_ui_with_layout(row, bottom, |ui| {
                        let line_h = |ui: &egui::Ui, f: egui::FontId| {
                            ui.painter()
                                .layout_no_wrap("Hg".into(), f, theme::text())
                                .size()
                                .y
                        };
                        let big = crate::theme::fs(15.0);
                        let small = ui
                            .style()
                            .text_styles
                            .get(&egui::TextStyle::Small)
                            .map_or(11.0, |f| f.size);
                        let h = line_h(ui, egui::FontId::proportional(big));
                        let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, h), Sense::hover());
                        if !crate::artwork::pane_icon(
                            ui.painter(),
                            r.center(),
                            chrome::Glyph::mark(pane),
                        ) {
                            let glyph = chrome::Glyph::mark(pane);
                            if glyph.agent().is_some() || chrome::Glyph::chosen(pane).is_some() {
                                chrome::paint_glyph(
                                    ui.painter(),
                                    r.center() + Vec2::new(0.0, big * 0.12),
                                    17.0,
                                    glyph,
                                );
                            } else {
                                ui.painter().rect_filled(
                                    egui::Rect::from_center_size(
                                        r.center() + Vec2::new(0.0, big * 0.12),
                                        Vec2::splat(10.0),
                                    ),
                                    3.0,
                                    color,
                                );
                            }
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(&card_name)
                                    .strong()
                                    .size(crate::theme::fs(15.0)),
                            )
                            .truncate(),
                        );
                        // what doesn't fit next to the buttons is left out, not drawn under them
                        fit_label(
                            ui,
                            RichText::new(match pane.kind {
                                PaneKind::Web => "browser".to_string(),
                                k => format!("{k:?}").to_lowercase(),
                            })
                            .small()
                            .color(theme::muted()),
                        );
                        if state.is_some() && ui.available_width() > 12.0 {
                            let sh = line_h(ui, egui::FontId::proportional(small));
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::new(12.0, sh), Sense::hover());
                            ui.painter().circle_filled(
                                r.center() + Vec2::new(0.0, small * 0.12),
                                3.5,
                                dot,
                            );
                            resp.on_hover_text(tip);
                            fit_label(
                                ui,
                                RichText::new(tip.split([' ', ':']).next().unwrap_or(tip))
                                    .small()
                                    .color(dot),
                            );
                        }
                    });
                };
                if wide {
                    // the buttons first: the title gets the room that is left, never more
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            card_controls(
                                ui,
                                state.is_some(),
                                pane.startup.autostart,
                                has_tab,
                                pane.remote.is_none() && pane.kind != PaneKind::Web,
                                pane.kind == PaneKind::Web,
                                &mut act,
                            );
                            ui.add_space(8.0);
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    let room = ui.max_rect().intersect(ui.clip_rect());
                                    ui.set_clip_rect(room);
                                    title(ui);
                                },
                            );
                        });
                    });
                } else {
                    ui.horizontal(title);
                }
                let font = egui::TextStyle::Monospace.resolve(ui.style());
                let shown = one_line(ui.painter(), &what, &font, ui.available_width());
                let cut = shown != what;
                let r = ui.label(RichText::new(shown).monospace().color(theme::text_dim()));
                if cut {
                    r.on_hover_text(what);
                }
                if let Some((name, st)) = &repo_line {
                    repos_ui::pane_line(ui, name, st);
                }
                if !facts.is_empty() {
                    ui.label(
                        RichText::new(facts.join("  ·  "))
                            .small()
                            .color(theme::muted()),
                    );
                }
                if let Some(info) = &running_info {
                    ui.label(RichText::new(info).small().color(theme::muted()));
                }
                if !wide {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            card_controls(
                                ui,
                                state.is_some(),
                                pane.startup.autostart,
                                has_tab,
                                pane.remote.is_none() && pane.kind != PaneKind::Web,
                                pane.kind == PaneKind::Web,
                                &mut act,
                            );
                        });
                    });
                }
            });
        pane_reflection(ui.painter(), card.response.rect, strength);
        ui.data_mut(|d| d.insert_temp(card_id, card.response.rect));
        if has_tab && act.is_none() && card_hit.is_some_and(|r| r.double_clicked()) {
            act = Some(CardAct::Open);
        }
        let (sid, pid) = (space.id.clone(), pane.id.clone());
        match act {
            Some(CardAct::Start) => self.start(&target, false),
            Some(CardAct::Stop) => self.stop(&target),
            Some(CardAct::Autostart(on)) => self.edit(|c| {
                if let Some(x) = c
                    .space_mut(&sid)
                    .and_then(|s| s.panes.iter_mut().find(|x| x.id == pid))
                {
                    x.startup.autostart = on;
                }
            }),
            Some(CardAct::Duplicate) => self.duplicate_pane(&space.id, &pane.id),
            Some(CardAct::Delete) => {
                self.delete_pane = Some((space.id.clone(), pane.id.clone()));
            }
            Some(CardAct::Open) => {
                self.tabs.insert(space.id.clone(), Some(target.clone()));
            }
            Some(CardAct::Folder) => self.open_pane_folder(&space.id, &pane.id),
            Some(CardAct::TempTerminal) => self.open_temp_console(&space.id, &pane.id),
            Some(CardAct::Edit) => {
                self.editor = Some(editor::Editor::Pane(Box::new(editor::PaneDraft::edit(
                    space, pane,
                ))))
            }
            None => {}
        }
    }

    /// One console filling `ui`: the theme's colors and the pane's font, framed in its color.
    pub(crate) fn console(&mut self, ui: &mut egui::Ui, space: &Space, t: &str, color: Color32) {
        // in its own window: here only a note, and a way back (the window shows it)
        if self.popped.contains(t) && ui.ctx().viewport_id() == egui::ViewportId::ROOT {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("This console is open in its own window.").color(theme::muted()),
                );
                ui.add_space(6.0);
                if crate::glass::action(ui, egui::Button::new("Bring it back to this tab"), None)
                    .clicked()
                {
                    self.popped.remove(t);
                }
            });
            return;
        }
        let mut colors = self.theme.colors.terminal.clone();
        // a terminal on the page color blends into the panel, without a box around it
        if colors
            .background
            .eq_ignore_ascii_case(&self.theme.colors.bg)
        {
            colors.background = theme::to_hex(theme::panel());
        }
        let pane = t.split_once('/').and_then(|(_, p)| space.pane(p)).cloned();
        let size = pane
            .as_ref()
            .and_then(|p| p.font_size)
            .or(space.font_size)
            // while the theme editor is open, its draft size previews live
            .unwrap_or(match &self.editor {
                Some(editor::Editor::Theme(d)) => d.draft.font.mono.size,
                _ => self.theme.font.mono.size,
            });
        // Ctrl+wheel over the console sizes its font (egui reports it as a zoom)
        if self.cfg.settings.ctrl_wheel_zoom && ui.rect_contains_pointer(ui.max_rect()) {
            let z = ui.input(|i| i.zoom_delta());
            if z != 1.0 {
                self.zoom_console(t, z);
            }
        }
        let size = (size * self.font_zoom.get(t).copied().unwrap_or(1.0) * 2.0).round() / 2.0;
        let pane_color = pane
            .as_ref()
            .and_then(|p| theme::hex(p.color.as_deref()))
            .unwrap_or(color);
        // typing into several consoles: say so above each of them
        let members: Vec<String> = self
            .broadcast
            .get(&space.id)
            .filter(|m| m.len() > 1 && m.contains(t))
            .map(|m| m.iter().filter(|o| *o != t).cloned().collect())
            .unwrap_or_default();
        if !members.is_empty() {
            let mut stop = false;
            // wraps: a narrow console of a split view must not be widened by it
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "⚠ What you type here also goes to {} other console{}",
                        members.len(),
                        if members.len() == 1 { "" } else { "s" }
                    ))
                    .color(theme::attention()),
                );
                stop = crate::kit::small_button(ui, "Stop").clicked();
            });
            if stop {
                self.broadcast.remove(&space.id);
            }
        }
        let closing = self.close_when_done.contains(t);
        let trouble = if closing { None } else { self.trouble(t) };
        let area = ui.available_rect_before_wrap();
        let mut close_now = false;
        let mut fix = None;
        if let Some(sess) = self.sessions.get_mut(t) {
            sess.files_in_editor = self.cfg.settings.open_files_in_vscode;
            if sess.editor != self.cfg.settings.editor {
                sess.editor = self.cfg.settings.editor.clone();
            }
            // relative paths in its output (for Ctrl+click) are from the pane's folder
            if sess.cwd.is_none() {
                if let Some(p) = pane.as_ref() {
                    sess.cwd = launch::resolve(&self.cfg, &space.id, &p.id)
                        .map(|s| s.cwd)
                        .ok()
                        .or_else(|| Some(Default::default()));
                }
            }
            let family = pane
                .as_ref()
                .and_then(|p| p.font.as_deref())
                .and_then(theme::pane_font_family)
                .unwrap_or(egui::FontFamily::Monospace);
            sess.held = trouble.as_ref().is_some_and(|w| !w.stopped);
            // a stopped console leaves room for the bar under its output; one that is only
            // away keeps its size (its program would redraw for the new one)
            let mut screen = area;
            let under = egui::Rect::from_min_max(
                egui::pos2(area.left(), area.bottom() - console_state::PANEL),
                area.max,
            );
            if trouble.as_ref().is_some_and(|w| w.stopped) {
                screen.max.y = under.top();
                console_state::inside(ui, screen, |ui| {
                    sess.ui(ui, &colors, size, family, pane_color)
                });
            } else {
                sess.ui(ui, &colors, size, family, pane_color);
            }
            if closing && closing_veil(ui, area) {
                close_now = true;
            }
            if let Some(what) = &trouble {
                console_state::veil(ui, screen, what);
                fix = console_state::panel(ui, under, what);
                if what.spin {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(200));
                }
            }
            let opened = sess.opened.take();
            let script = sess.script_click.take();
            let picture = sess.picture_click.take();
            let typed = sess.take_typed();
            if !typed.is_empty() {
                for o in &members {
                    if let Some(s) = self.sessions.get(o).filter(|s| !s.exited()) {
                        s.write(typed.clone());
                    }
                }
            }
            if let Some(m) = opened {
                self.note(m, false);
            }
            if let Some(f) = script {
                self.script_clicked(f);
            }
            if let Some(f) = picture {
                self.picture_clicked(f, space.id.clone());
            }
        }
        if close_now {
            self.close_now(t);
        }
        match fix {
            Some(Fix::Restart) => self.restart_tab(t),
            Some(Fix::Close) => self.close_like_tab(t),
            Some(Fix::Report) => {
                if let Some(f) = self.reports.get(t) {
                    let _ = agentdeck_core::util::open_path(f);
                }
            }
            None => {}
        }
    }

    /// The consoles that are in a window of their own, one OS window each (any monitor). Closing
    /// the window puts the console back in its tab.
    pub(crate) fn popout_windows(&mut self, ctx: &egui::Context) {
        // "Bring it back" in a web tab's place
        for t in std::mem::take(&mut self.web.back) {
            self.web.pop_in(&t, self.hwnd);
            self.popped.remove(&t);
            self.web_titles.remove(&t);
        }
        for t in self.popped.clone() {
            if self.web.has(&t) {
                self.web_popout(ctx, &t);
                continue;
            }
            let space = self.cfg.space_of(&t).cloned();
            let Some(space) = space.filter(|_| self.sessions.contains_key(&t)) else {
                self.popped.remove(&t);
                continue;
            };
            let pane = t.split_once('/').and_then(|(_, p)| space.pane(p)).cloned();
            let title = format!(
                "{} · {}",
                pane.as_ref()
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(&t)),
                space.display_name()
            );
            let color = pane
                .as_ref()
                .and_then(|p| theme::hex(p.color.as_deref()))
                .or_else(|| theme::hex(space.color.as_deref()))
                .unwrap_or(theme::accent());
            let builder = egui::ViewportBuilder::default()
                .with_title(title.clone())
                .with_inner_size([900.0, 600.0])
                .with_min_inner_size([360.0, 240.0]);
            let builder = self.popout_builder(&t, builder);
            let id = egui::ViewportId::from_hash_of(("agentdeck-popout", &t));
            let mut back = false;
            ctx.show_viewport_immediate(id, builder, |ctx, _class| {
                if ctx.input(|i| i.viewport().close_requested()) {
                    back = true;
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::panel()).inner_margin(8))
                    .show(ctx, |ui| {
                        self.console(ui, &space, &t, color);
                    });
            });
            self.popout_place(ctx, &t, &title);
            if back {
                self.popped.remove(&t);
                if let Some(s) = self.sessions.get_mut(&t) {
                    s.want_focus = true;
                }
            }
        }
    }

    /// A pop-out window dragged to a spot: on Windows made out of sight, then put there in screen
    /// pixels (`popout_place`); egui's own placing put it there and then, on its first
    /// frame, somewhere else on a scaled display (a sideways jump). Elsewhere egui places it.
    fn popout_builder(&mut self, t: &str, b: egui::ViewportBuilder) -> egui::ViewportBuilder {
        // made where it goes (on the same display, so Windows doesn't rescale it and move it);
        // on Windows then kept exactly there for its first frames (popout_place)
        match self.popped_at.get(t).copied() {
            Some(at) if cfg!(windows) => b.with_position(at),
            Some(_) => {
                let at = self.popped_at.remove(t).unwrap_or_default();
                b.with_position(at)
            }
            None => b,
        }
    }

    /// The pop-out window, once it exists: at the spot it was let go.
    fn popout_place(&mut self, ctx: &egui::Context, t: &str, title: &str) {
        // (only Windows moves the window itself: egui places it elsewhere)
        #[cfg_attr(not(windows), allow(unused_variables))]
        let Some(at) = self.popped_at.get(t).copied() else {
            return;
        };
        // put back in place for its first frames: settling in, the window can be nudged
        let n = self.popped_frames.entry(t.to_string()).or_insert(0);
        *n += 1;
        let done = *n >= 12;
        match crate::browser_ui::window_titled(title) {
            Some(_h) => {
                // the main window's scale: the spot was measured there
                #[cfg(windows)]
                {
                    let ppp = ctx.pixels_per_point();
                    crate::browser_ui::move_window(
                        _h,
                        (at.x * ppp).round() as i32,
                        (at.y * ppp).round() as i32,
                    );
                }
                if done {
                    self.popped_at.remove(t);
                    self.popped_frames.remove(t);
                } else {
                    ctx.request_repaint();
                }
            }
            None => ctx.request_repaint(),
        }
    }

    /// A web tab in a window of its own: a plain window the live page is moved into (no reload),
    /// sized to fill it; closing it puts the page back in its tab.
    fn web_popout(&mut self, ctx: &egui::Context, t: &str) {
        let Some(space) = self.cfg.space_of(t).cloned() else {
            self.popped.remove(t);
            return;
        };
        // the window's title is how it's found to move the page in: kept the same while open
        let title = self
            .web_titles
            .entry(t.to_string())
            .or_insert_with(|| {
                format!(
                    "{} · {} · AgentDeck",
                    self.web.title_of(t).unwrap_or_else(|| tab_fallback(t)),
                    space.display_name()
                )
            })
            .clone();
        let builder = egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([360.0, 240.0]);
        let builder = self.popout_builder(t, builder);
        let id = egui::ViewportId::from_hash_of(("agentdeck-web-popout", t));
        let mut back = false;
        let mut size = (0u32, 0u32);
        let out = self.web.is_out(t);
        ctx.show_viewport_immediate(id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                back = true;
            }
            let ppp = ctx.pixels_per_point();
            if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
                size = (
                    (r.width() * ppp).round() as u32,
                    (r.height() * ppp).round() as u32,
                );
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::panel()))
                .show(ctx, |ui| {
                    if !out {
                        ui.centered_and_justified(|ui| {
                            ui.label(RichText::new("Opening the page…").color(theme::muted()));
                        });
                    }
                });
        });
        self.popout_place(ctx, t, &title);
        if back {
            // the page goes back before its window closes (it would be closed with it)
            self.web.pop_in(t, self.hwnd);
            self.popped.remove(t);
            self.web_titles.remove(t);
            return;
        }
        if !out {
            match crate::browser_ui::window_titled(&title) {
                Some(h) if self.web.pop_out(t, h) => {}
                // the window isn't there yet (made this frame): next frame; no page to move
                // (no engine, or it failed): say so and close it
                Some(_) => {
                    self.popped.remove(t);
                    self.web_titles.remove(t);
                    self.note("this page can't be moved to a window of its own", true);
                }
                None => ctx.request_repaint(),
            }
        } else if size.0 > 0 {
            self.web.place_out(t, size);
        }
    }

    /// The board: every open console (agents, by default) as a card in the column of its state.
    pub(crate) fn board_view(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Board").size(theme::fs(20.0)).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::glass::action(ui, egui::Button::new("Back to the spaces"), None).clicked()
                {
                    self.board_open = false;
                }
                ui.checkbox(&mut self.board_agents_only, "Only agents")
                    .on_hover_text("Off: every console, servers and shells too");
            });
        });
        ui.label(
            RichText::new(
                "Every open console by what it needs from you. Click a card to go to it.",
            )
            .small()
            .color(theme::muted()),
        );
        ui.add_space(10.0);
        let items = self.inbox_items();
        let shown: Vec<&InboxItem> = items
            .iter()
            .filter(|i| !self.board_agents_only || i.agent)
            .collect();
        if shown.is_empty() {
            ui.add_space(30.0);
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new(if self.board_agents_only {
                        "No agent is open. Start one from a space, or turn off \"Only agents\"."
                    } else {
                        "No console is open."
                    })
                    .color(theme::muted()),
                );
            });
            return;
        }
        let repo_lines = self.repo_lines();
        if let Some(BoardPick::Open(t)) =
            board_columns(ui, &shown, &[], &repo_lines, &self.pane_marks())
        {
            self.board_open = false;
            self.show_console(&t);
        }
    }

    /// The panes of one space as a board: open consoles by state, the ones not running in the last column.
    pub(crate) fn space_board(&mut self, ui: &mut egui::Ui, space: &Space, space_color: Color32) {
        let prefix = format!("{}/", space.id);
        let mut items = self.inbox_items();
        items.retain(|i| i.target.starts_with(&prefix));
        // every card here is of this space: its name on each would only repeat
        items.iter_mut().for_each(|i| i.space.clear());
        let mine: Vec<&InboxItem> = items.iter().collect();
        let stopped: Vec<StoppedPane> = space
            .panes
            .iter()
            .filter(|p| !self.sessions.contains_key(&format!("{prefix}{}", p.id)))
            .map(|p| {
                let what = match (&p.forward, &p.agent, &p.command) {
                    (Some(f), _, _) => format!("forward localhost:{}", f.local),
                    (None, Some(a), _) => format!("{:?} agent", a.kind).to_lowercase(),
                    (None, None, Some(c)) => c.join(" "),
                    _ => "shell".into(),
                };
                StoppedPane {
                    target: format!("{prefix}{}", p.id),
                    name: p.display_name().to_string(),
                    what,
                    color: theme::hex(p.color.as_deref()).unwrap_or(space_color),
                }
            })
            .collect();
        let mut repo_lines = self.repo_lines();
        // as on the cards: not the repo the page's top already shows
        if self.tasks.working(&space.id).is_some() {
            if let Some(r) = self.repos.get(&space.id) {
                let list: Vec<agentdeck_core::repos::Repo> =
                    r.repos.iter().map(|(x, _)| x.clone()).collect();
                let of = |p| agentdeck_core::repos::repo_of_pane(&list, space, p);
                let none = Default::default();
                let own = of(&none);
                for pane in space.panes.iter().filter(|p| own.is_some() && of(p) == own) {
                    repo_lines.remove(&format!("{}/{}", space.id, pane.id));
                }
            }
        }
        match board_columns(ui, &mine, &stopped, &repo_lines, &self.pane_marks()) {
            Some(BoardPick::Open(t)) => self.show_console(&t),
            Some(BoardPick::Start(t)) => self.start(&t, false),
            None => {}
        }
    }
}

/// The icon of each pane's console, by its target.
pub(crate) type Marks = std::collections::HashMap<String, chrome::Glyph>;

impl App {
    pub(crate) fn pane_marks(&self) -> Marks {
        self.cfg
            .spaces
            .iter()
            .flat_map(|s| {
                s.panes
                    .iter()
                    // an agent's logo or a chosen icon; the others keep their state dot
                    .filter(|p| {
                        chrome::Glyph::chosen(p).is_some() || chrome::Glyph::of(p).agent().is_some()
                    })
                    .map(move |p| (format!("{}/{}", s.id, p.id), chrome::Glyph::mark(p)))
            })
            .collect()
    }
}

/// Height of the bar over each console of a split.
const SPLIT_HEAD: f32 = 28.0;

/// The bar over a console of a split: its logo and name, and the button that shows it alone
/// (or the split again). Returns true when that button is clicked.
fn split_head(
    ui: &mut egui::Ui,
    r: egui::Rect,
    target: &str,
    name: &str,
    mark: chrome::Glyph,
    focused: bool,
    zoomed: bool,
) -> (bool, egui::Response) {
    let button = egui::Rect::from_center_size(
        egui::pos2(r.right() - 16.0, r.center().y),
        Vec2::splat(22.0),
    );
    let bar = ui
        .interact(
            egui::Rect::from_min_max(r.min, egui::pos2(button.left() - 4.0, r.bottom())),
            ui.scope_id().with(("split-bar", target)),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::Grab);
    let id = ui.scope_id().with(("split-max", target));
    let resp = ui
        .interact(button, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if zoomed {
            "Show the split again"
        } else {
            "Show only this console"
        });
    crate::glass::icon(ui, button, &resp, 6.0);
    let p = ui.painter_at(r);
    let color = if focused {
        theme::text()
    } else {
        theme::muted()
    };
    let y = r.center().y;
    chrome::paint_glyph(&p, egui::pos2(r.left() + 16.0, y), 16.0, mark);
    let font = egui::FontId::proportional(crate::theme::fs(12.5));
    let shown = one_line(&p, name, &font, (button.left() - r.left() - 36.0).max(0.0));
    p.text(
        egui::pos2(r.left() + 30.0, y),
        egui::Align2::LEFT_CENTER,
        shown,
        font,
        color,
    );
    // four corners, pointing out to fill the space or in to go back
    let stroke = egui::Stroke::new(1.4, color);
    let (far, near) = (6.0, 2.5);
    for d in [
        Vec2::new(-1.0, -1.0),
        Vec2::new(1.0, -1.0),
        Vec2::new(-1.0, 1.0),
        Vec2::new(1.0, 1.0),
    ] {
        let (corner, arm) = if zoomed { (near, far) } else { (far, near) };
        let at = button.center() + d * corner;
        let step = (arm - corner).abs() * if arm > corner { 1.0 } else { -1.0 };
        p.line_segment([at, at + Vec2::new(d.x * step, 0.0)], stroke);
        p.line_segment([at, at + Vec2::new(0.0, d.y * step)], stroke);
    }
    (resp.clicked(), bar)
}

/// One card of the board.
#[allow(clippy::too_many_arguments)]
fn board_card(
    ui: &mut egui::Ui,
    name: &str,
    space: &str,
    what: &str,
    what_color: Color32,
    color: Color32,
    dim: bool,
    hint: &str,
    repo: Option<&(String, agentdeck_core::repos::RepoStatus)>,
    mark: Option<chrome::Glyph>,
) -> egui::Response {
    let room = theme::room();
    let (name_f, what_f) = (theme::fs(14.0), theme::fs(12.0));
    let pad = 10.0 * room;
    // two more lines when the pane's repo is known
    let card_h = name_f
        + what_f
        + 10.0
        + 2.0 * pad
        + if repo.is_some() {
            2.0 * (what_f + 3.0)
        } else {
            0.0
        };
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width() - 8.0, card_h),
        Sense::click(),
    );
    // text never runs past the card
    let p = ui.painter().with_clip_rect(rect);
    glass::control(ui, rect, &resp, theme::radius().min(10.0), theme::card());
    // the pane's color down the left edge
    p.rect_filled(
        egui::Rect::from_min_size(rect.min, Vec2::new(4.0, rect.height())),
        theme::radius().min(10.0),
        color,
    );
    let inner = rect.shrink2(Vec2::new(pad + 4.0, pad));
    // the name gets what the space's name leaves, and is cut with "…" when longer
    let space_w = if space.is_empty() {
        0.0
    } else {
        p.layout_no_wrap(
            space.to_string(),
            egui::FontId::proportional(what_f),
            theme::muted(),
        )
        .size()
        .x + 10.0
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_string(),
        egui::FontId::proportional(name_f),
        if dim { theme::muted() } else { theme::text() },
    );
    // an agent's logo (or a chosen icon) before its name
    let mark_w = if mark.is_some() { name_f + 7.0 } else { 0.0 };
    job.wrap.max_width = (inner.width() - 4.0 - space_w - mark_w).max(20.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = p.layout_job(job);
    if let Some(m) = mark {
        let c = egui::pos2(
            inner.left() + 4.0 + name_f / 2.0,
            inner.top() + galley.size().y / 2.0,
        );
        chrome::paint_glyph(&p, c, name_f + 2.0, m);
    }
    p.galley(
        egui::pos2(inner.left() + 4.0 + mark_w, inner.top()),
        galley,
        theme::text(),
    );
    if !space.is_empty() {
        p.text(
            egui::pos2(inner.right(), inner.top() + 1.0),
            egui::Align2::RIGHT_TOP,
            space,
            egui::FontId::proportional(what_f),
            theme::muted(),
        );
    }
    let what = one_line(
        &p,
        what,
        &egui::FontId::proportional(what_f),
        inner.width() - 4.0,
    );
    match repo {
        Some((rname, st)) => {
            p.text(
                egui::pos2(inner.left() + 4.0, inner.top() + name_f + 6.0),
                egui::Align2::LEFT_TOP,
                &what,
                egui::FontId::proportional(what_f),
                what_color,
            );
            repos_ui::paint_two_lines(
                &p,
                egui::pos2(inner.left() + 4.0, inner.bottom()),
                what_f,
                rname,
                st,
            );
        }
        None => {
            p.text(
                egui::pos2(inner.left() + 4.0, inner.bottom()),
                egui::Align2::LEFT_BOTTOM,
                &what,
                egui::FontId::proportional(what_f),
                what_color,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
}

/// The board's columns: needs you, working, done (quiet and ended), and, when there are any, the
/// panes that are not running. Returns what was clicked.
fn board_columns(
    ui: &mut egui::Ui,
    items: &[&InboxItem],
    stopped: &[StoppedPane],
    repos: &RepoLines,
    marks: &Marks,
) -> Option<BoardPick> {
    let mut picked = None;
    let mut heads = vec![
        ("Needs you", theme::waiting()),
        ("Working", theme::running()),
        ("Done", theme::muted()),
    ];
    if !stopped.is_empty() {
        heads.push(("Not running", theme::stopped()));
    }
    let column = |g: Inbox| match g {
        Inbox::NeedsYou => 0,
        Inbox::Working => 1,
        Inbox::Quiet | Inbox::Ended => 2,
    };
    let room = theme::room();
    ui.columns(heads.len(), |cols| {
        for (i, ui) in cols.iter_mut().enumerate() {
            let (title, color) = heads[i];
            let mine: Vec<&&InboxItem> = items.iter().filter(|it| column(it.group) == i).collect();
            let count = if i == 3 { stopped.len() } else { mine.len() };
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong().color(color));
                crate::kit::status_pill(ui, &count.to_string(), color);
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt(("board-column", i))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0 * room;
                    if count == 0 {
                        ui.label(RichText::new("Nothing here").small().color(theme::muted()));
                    }
                    if i == 3 {
                        for s in stopped {
                            let r = board_card(
                                ui,
                                &s.name,
                                "",
                                &s.what,
                                theme::muted(),
                                s.color,
                                true,
                                "Click to start it",
                                repos.get(&s.target),
                                marks.get(&s.target).copied(),
                            );
                            if r.clicked() {
                                picked = Some(BoardPick::Start(s.target.clone()));
                            }
                        }
                        return;
                    }
                    for it in mine {
                        let what_color = if it.group == Inbox::NeedsYou {
                            theme::waiting()
                        } else if it.what.contains("error") {
                            theme::failed()
                        } else {
                            theme::muted()
                        };
                        let r = board_card(
                            ui,
                            &it.name,
                            &it.space,
                            &it.what,
                            what_color,
                            it.color,
                            false,
                            "Click to go to it",
                            repos.get(&it.target),
                            marks.get(&it.target).copied(),
                        );
                        if r.clicked() {
                            picked = Some(BoardPick::Open(it.target.clone()));
                        }
                    }
                });
        }
    });
    picked
}

/// The keyboard shortcuts, for the card behind the keyboard button in the top bar.
/// What an empty space shows: a friendly start, with the usual kinds of pane one click away.
/// Returns what was chosen: `Some(Some(kind))` for a tile, `Some(None)` for "something else".
fn empty_space(ui: &mut egui::Ui, space: &str) -> Option<Option<editor::PanePreset>> {
    use editor::PanePreset;
    let mut choice = None;
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new("Let's add your first pane")
                .size(theme::fs(21.0))
                .strong()
                .color(theme::text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "A pane is one program running in {space}: a coding agent, a dev server or a plain terminal."
            ))
            .color(theme::muted()),
        );
        ui.add_space(18.0);
        let tiles: [(PanePreset, chrome::Glyph, &str, &str); 4] = [
            (PanePreset::Claude, chrome::Glyph::Claude, "Claude Code", "an AI coding agent"),
            (PanePreset::Codex, chrome::Glyph::Codex, "Codex", "OpenAI's coding agent"),
            (PanePreset::Shell, chrome::Glyph::Shell, "Shell", "a plain terminal"),
            (PanePreset::Server, chrome::Glyph::Server, "Dev server", "like npm run dev"),
        ];
        let (w, h, gap) = (176.0, 88.0, 10.0);
        let per_row = if ui.available_width() >= 4.0 * w + 3.0 * gap { 4 } else { 2 };
        for row in tiles.chunks(per_row) {
            let row_w = row.len() as f32 * w + (row.len() as f32 - 1.0) * gap;
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - row_w) / 2.0).max(0.0));
                ui.spacing_mut().item_spacing.x = gap;
                for (preset, glyph, title, hint) in row {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
                    let hot = resp.hovered();
                    let p = ui.painter();
                    if theme::pal().glass.enabled {
                        glass::control(ui,rect,&resp,10.,theme::card());
                    } else {
                    p.rect_filled(rect, 10.0, if hot { theme::hover() } else { theme::card() });
                    p.rect_stroke(
                        rect,
                        10.0,
                        egui::Stroke::new(
                            1.0,
                            if hot { theme::accent() } else { theme::muted().gamma_multiply(0.3) },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    }
                    chrome::paint_glyph(p, rect.left_top() + egui::vec2(24.0, 26.0), 22.0, *glyph);
                    p.text(
                        rect.left_top() + egui::vec2(46.0, 26.0),
                        egui::Align2::LEFT_CENTER,
                        title,
                        egui::FontId::proportional(theme::fs(15.0)),
                        theme::text(),
                    );
                    p.text(
                        rect.left_top() + egui::vec2(14.0, 58.0),
                        egui::Align2::LEFT_CENTER,
                        hint,
                        egui::FontId::proportional(theme::fs(12.0)),
                        theme::muted(),
                    );
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        choice = Some(Some(*preset));
                    }
                }
            });
            ui.add_space(gap);
        }
        ui.add_space(6.0);
        if ui.link("Something else…").clicked() {
            choice = Some(None);
        }
        ui.add_space(10.0);
        ui.label(
            RichText::new("You can also add panes from the command line: agentdeck pane add <space> <id> --command \"…\"")
                .small()
                .color(theme::muted()),
        );
    });
    choice
}

/// The buttons of a pane card: start/stop, its terminal, and a ⋯ menu for the rest.
/// In a right-to-left layout the menu ends up rightmost.
fn card_controls(
    ui: &mut egui::Ui,
    running: bool,
    autostart: bool,
    has_tab: bool,
    local: bool,
    web: bool,
    act: &mut Option<CardAct>,
) {
    chrome::flat_buttons(ui);
    ui.spacing_mut().button_padding = Vec2::new(9.0, 5.0);
    // the card's buttons are all squares of this side, their icons drawn in the middle
    let side = ui.spacing().interact_size.y;
    glass::button(ui, None, |ui| {
        let dots = egui::Button::new("").min_size(Vec2::splat(side));
        let (r, _) = egui::containers::menu::MenuButton::from_button(dots).ui(ui, |ui| {
            crate::theme::roomy_menu(ui);
            if ui.button("Edit pane").clicked() {
                *act = Some(CardAct::Edit);
            }
            let mut auto = autostart;
            if ui.checkbox(&mut auto, "Start with its space").changed() {
                *act = Some(CardAct::Autostart(auto));
            }
            ui.separator();
            if ui.button("Duplicate").clicked() {
                *act = Some(CardAct::Duplicate);
            }
            if ui
                .button(RichText::new("Delete pane…").color(theme::failed()))
                .clicked()
            {
                *act = Some(CardAct::Delete);
            }
        });
        paint_icon(ui, &r, CardIcon::More);
        r
    });
    // always there: shows the terminal, or starts the pane first when it has none
    let tip = match (has_tab, web) {
        (true, true) => "Show its page",
        (false, true) => "Open its page",
        (true, false) => "Show its terminal",
        (false, false) => "Start it and show its terminal",
    };
    let show = if web {
        CardIcon::Page
    } else {
        CardIcon::Terminal
    };
    if icon_button(ui, side, None, show)
        .on_hover_text(tip)
        .clicked()
    {
        *act = Some(if has_tab {
            CardAct::Open
        } else {
            CardAct::Start
        });
    }
    if local {
        // right to left: the folder ends up first, then the temporary terminal
        if icon_button(ui, side, None, CardIcon::NewTerminal)
            .on_hover_text("A temporary terminal in its folder (ends with its tab or the program)")
            .clicked()
        {
            *act = Some(CardAct::TempTerminal);
        }
        if icon_button(ui, side, None, CardIcon::Folder)
            .on_hover_text("Open its folder")
            .clicked()
        {
            *act = Some(CardAct::Folder);
        }
    }
    if running {
        if icon_button(ui, side, Some(theme::failed()), CardIcon::Stop)
            .on_hover_text("Stop (and its programs)")
            .clicked()
        {
            *act = Some(CardAct::Stop);
        }
    } else if icon_button(ui, side, Some(theme::running()), CardIcon::Play)
        .on_hover_text("Start (with what it depends on)")
        .clicked()
    {
        *act = Some(CardAct::Start);
    }
}

/// Shared by Overview cards and the active space.
pub(crate) fn pane_surface(ui: &egui::Ui, hot: bool) -> egui::Frame {
    let glass = theme::pal().glass;
    let radius = theme::panel_radius().min(12.0);
    let mut frame = egui::Frame::new()
        .fill(glass.tint(theme::card(), 1.0))
        .corner_radius(radius);
    if glass.enabled {
        let opacity = (if ui.visuals().dark_mode { 156.0 } else { 76.0 }) * glass.card_shadow;
        let mut color = Color32::from_black_alpha(opacity as u8);
        if hot && glass.card_glow > 0.0 {
            color = color.lerp_to_gamma(theme::accent(), glass.card_glow);
        }
        if glass.card_border > 0.0 {
            frame = frame.stroke(egui::Stroke::new(
                1.,
                theme::text().gamma_multiply(glass.card_border),
            ));
        }
        frame = frame.shadow(egui::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color,
        });
    }
    if theme::pal().layout.comic_cards {
        let ink = if ui.visuals().dark_mode {
            theme::accent()
        } else {
            theme::text()
        };
        frame = frame
            .stroke(egui::Stroke::new(1.5, ink))
            .shadow(egui::Shadow {
                offset: [3, 3],
                blur: 0,
                spread: 0,
                color: ink.gamma_multiply(0.68),
            });
    }
    frame
}

pub(crate) fn pane_reflection(p: &egui::Painter, r: egui::Rect, strength: f32) {
    if theme::pal().glass.enabled {
        // A tapered reflection along the upper edge leaves the sides open.
        p.add(glass::reflection(
            r,
            theme::panel_radius().min(12.0),
            strength,
        ));
    }
}

/// Over a console that is closing (its program was asked to stop): greyed out, a spinner
/// and "Closing…" in the middle, and clicks no longer reach it.
/// Over a console being closed: "Closing…" and a Close now button (true when clicked: close
/// it without waiting for it to end).
#[derive(Clone, Copy)]
enum CardIcon {
    Play,
    Stop,
    Folder,
    NewTerminal,
    Terminal,
    Page,
    More,
}

/// A square button of `side` with a drawn icon (drawn, not a character: fonts differ in where
/// they put one, and some have no 📁 at all).
fn icon_button(
    ui: &mut egui::Ui,
    side: f32,
    tint: Option<egui::Color32>,
    icon: CardIcon,
) -> egui::Response {
    let r = glass::button(ui, tint, |ui| {
        ui.add(egui::Button::new("").min_size(Vec2::splat(side)))
    });
    paint_icon(ui, &r, icon);
    r
}

/// `icon`, about 14 points across, in the middle of the button `r`.
fn paint_icon(ui: &egui::Ui, r: &egui::Response, icon: CardIcon) {
    let col = if r.hovered() {
        theme::text()
    } else {
        ui.visuals().widgets.inactive.fg_stroke.color
    };
    let p = ui.painter();
    let c = r.rect.center();
    let at = |x: f32, y: f32| c + egui::vec2(x, y);
    let stroke = egui::Stroke::new(1.4, col);
    let line = |v: &[egui::Pos2]| {
        p.add(egui::Shape::line(v.to_vec(), stroke));
    };
    match icon {
        CardIcon::Play => {
            let v = vec![at(-4.0, -6.0), at(6.0, 0.0), at(-4.0, 6.0)];
            p.add(egui::Shape::convex_polygon(v, col, egui::Stroke::NONE));
        }
        CardIcon::Stop => {
            let square = egui::Rect::from_center_size(c, Vec2::splat(10.0));
            p.rect_filled(square, 1.5, col);
        }
        CardIcon::Folder => {
            let body = egui::Rect::from_min_max(at(-7.0, -3.5), at(7.0, 6.0));
            p.rect_stroke(body, 1.5, stroke, egui::StrokeKind::Middle);
            line(&[
                at(-7.0, -3.5),
                at(-7.0, -6.0),
                at(-2.0, -6.0),
                at(-0.5, -3.5),
            ]);
        }
        CardIcon::NewTerminal => {
            line(&[at(-7.0, 0.0), at(1.0, 0.0)]);
            line(&[at(-3.0, -4.0), at(-3.0, 4.0)]);
            line(&[at(2.0, 5.0), at(7.0, 5.0)]);
        }
        CardIcon::Terminal => {
            line(&[at(-6.0, -5.0), at(-1.0, 0.0), at(-6.0, 5.0)]);
            line(&[at(1.0, 5.0), at(7.0, 5.0)]);
        }
        CardIcon::Page => {
            line(&[at(-5.0, 5.0), at(5.0, -5.0)]);
            line(&[at(-2.0, -5.0), at(5.0, -5.0), at(5.0, 2.0)]);
        }
        CardIcon::More => {
            for x in [-6.0, 0.0, 6.0] {
                p.circle_filled(at(x, 0.0), 1.6, col);
            }
        }
    }
}

/// The header's name is drawn at this size; its letters sit low in their line.
const NAME_SIZE: f32 = 15.0;

/// How far under the middle of the name's line the middle of its small letters is: where the
/// square and dots beside it go.
fn x_drop() -> f32 {
    theme::fs(NAME_SIZE) * 0.2
}

/// Small text beside the header's name, on the same baseline (centred, it would sit higher).
fn on_line(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let drop = (theme::fs(NAME_SIZE) - font.size).max(0.0) * 0.5;
    let room = ui.available_width();
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min + Vec2::new(0.0, drop), g, color);
    resp
}

fn closing_veil(ui: &mut egui::Ui, area: egui::Rect) -> bool {
    let _ = ui.interact(
        area,
        ui.scope_id().with("closing"),
        egui::Sense::click_and_drag(),
    );
    let p = ui.painter_at(area);
    console_state::gray(&p, area, 0.75);
    let c = area.center();
    let text = p.layout_no_wrap(
        "Closing…".to_string(),
        egui::FontId::proportional(16.0),
        theme::text(),
    );
    let w = 22.0 + 10.0 + text.size().x;
    let left = c.x - w / 2.0;
    ui.put(
        egui::Rect::from_center_size(egui::pos2(left + 11.0, c.y), egui::vec2(22.0, 22.0)),
        egui::Spinner::new().size(22.0).color(theme::text()),
    );
    p.galley(
        egui::pos2(left + 32.0, c.y - text.size().y / 2.0),
        text,
        theme::text(),
    );
    let b = egui::Rect::from_center_size(egui::pos2(c.x, c.y + 40.0), egui::vec2(110.0, 30.0));
    crate::kit::glassed(ui, false, |ui| ui.put(b, egui::Button::new("Close now")))
        .on_hover_text("Close it without waiting for the program to end")
        .clicked()
}
