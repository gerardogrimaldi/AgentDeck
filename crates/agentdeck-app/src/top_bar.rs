//! The top bar: the search box, the tabs of the space in front (moving, closing, their menu)
//! and the inbox.

use super::*;

impl App {
    /// The top bar (our title bar): search + sidebar toggle | tabs of the space + "+" | drag | window buttons.
    pub(crate) fn top_bar(&mut self, ui: &mut egui::Ui) {
        let left_w = if self.rail_shown() {
            52.0
        } else if theme::pal().layout.sidebar_right {
            190.0
        } else {
            self.sidebar_w
        };
        let mut open_palette = false;
        let mut toggle = false;
        let mut act: Option<TabAct> = None;
        let mut add_pane = false;
        let mut jump: Option<String> = None; // picked in the inbox
                                             // the whole bar moves the window and double-click maximizes/restores; added first,
                                             // so the tabs and buttons drawn on top of it keep their own clicks
                                             // from the window's very top edge (the bar's margin included) down to the bar's end
        let inner = ui.max_rect();
        chrome::set_tab_floor(inner.bottom());
        let screen = ui.ctx().content_rect();
        let bar = egui::Rect::from_min_max(
            egui::pos2(screen.left(), screen.top()),
            egui::pos2(screen.right(), inner.bottom()),
        );
        // its own child ui: the bar's ui clips to inside its margin
        let mut under = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        under.set_clip_rect(bar);
        chrome::drag_area(&mut under, bar);
        ui.horizontal(|ui| {
            // left block, aligned with the sidebar
            ui.allocate_ui_with_layout(
                Vec2::new(left_w - theme::m(18.0) as f32, 30.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    // the whole width, so the tabs start at the same place after the sidebar
                    // whatever is in this block
                    ui.set_min_width(left_w - theme::m(18.0) as f32);
                    if self.rail_shown() {
                        // centered over the slim rail's icons, not after the bar's margin
                        let r = egui::Rect::from_center_size(
                            egui::pos2(screen.left() + 26.0, ui.max_rect().center().y),
                            Vec2::new(28.0, 24.0),
                        );
                        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
                        c.set_clip_rect(r);
                        toggle = sidebar_toggle(&mut c, true).clicked();
                    } else {
                        let w = (left_w - theme::m(18.0) as f32 - 46.0).max(60.0);
                        open_palette = chrome::search_button(ui, w).clicked();
                        toggle = sidebar_toggle(ui, false).clicked();
                    }
                },
            );
            ui.add_space(4.0);
            // tabs of the selected space
            if let Some(sid) = self.selected.clone() {
                let space = self.cfg.space(&sid).cloned();
                let current = self
                    .tabs
                    .get(&sid)
                    .cloned()
                    .flatten()
                    .filter(|t| self.sessions.contains_key(t) || self.web.has(t));
                // consoles shown together with the current one (split view)
                let shown_split: Vec<String> = match (&current, self.splits.get(&sid)) {
                    (Some(c), Some(l)) if split::contains(l, c) => l.concat(),
                    _ => Vec::new(),
                };
                // tabs scroll sideways instead of running into the window buttons
                // room for: +, inbox, keyboard, manual and the window buttons
                let tabs_w = (ui.available_width() - 294.0).max(80.0);
                // a window made narrower would leave the tab in front out of sight
                if (tabs_w - self.tabs_room).abs() > 0.5 {
                    self.tabs_room = tabs_w;
                    self.tab_shown = None;
                }
                let mut tab_list: Vec<(String, String, bool)> = Vec::new();
                let mut tab_drag: Option<Option<String>> = None;
                let mut tab_drop = false;
                // while a tab is dragged: the bar's top, the other tabs in order, where it lands
                let mut strip_y: Option<f32> = None;
                let mut tab_order: Vec<String> = Vec::new();
                let mut tab_target: Option<usize> = None;
                // a web tab let go on the bar: the console it goes in front of (None: the end)
                let mut web_target: Option<Option<String>> = None;
                let mut float_tab: Option<String> = None;
                let mut tab_menu: Option<(String, TabMenu)> = None;
                // "Move to space": the other spaces, and the pick (console, space)
                let move_to: Vec<(String, String)> = self
                    .cfg
                    .spaces
                    .iter()
                    .filter(|s| s.id != sid && s.task.is_none())
                    .map(|s| (s.id.clone(), s.display_name().to_string()))
                    .collect();
                let mut move_pick: Option<(String, String)> = None;
                // where each tab is, to count the ones scrolled out of sight
                let mut tab_rects: Vec<egui::Rect> = Vec::new();
                // the mouse wheel over the tabs scrolls them sideways
                if let Some(strip) = self.tab_strip {
                    if ui.rect_contains_pointer(strip) {
                        ui.ctx().input_mut(|i| {
                            let d = i.smooth_scroll_delta.y;
                            if d != 0.0 && i.smooth_scroll_delta.x == 0.0 {
                                i.smooth_scroll_delta.x = d;
                                i.smooth_scroll_delta.y = 0.0;
                            }
                        });
                    }
                }
                let mut strip_area = egui::ScrollArea::horizontal()
                    .id_salt("tabs")
                    .max_width(tabs_w)
                    .auto_shrink([true, true])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
                if let Some(x) = self.tab_scroll_to.take() {
                    strip_area = strip_area.horizontal_scroll_offset(x);
                }
                let tabs_out = strip_area.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // tabs start past the panel's rounded corner, a gap between them
                        ui.add_space(chrome::tab_inset());
                        ui.spacing_mut().item_spacing.x = chrome::tab_spacing();
                        let (over, _, over_resp) = chrome::tab(
                            ui,
                            egui::Id::unique(("tab", &sid)),
                            "Overview",
                            None,
                            None,
                            None,
                            current.is_none(),
                            false,
                        );
                        tab_rects.push(over_resp.rect);
                        if over {
                            act = Some(TabAct::Overview(sid.clone()));
                        }
                        // tabs follow the order of the panes (drag a tab to move it)
                        let order = |t: &str| {
                            space
                                .as_ref()
                                .and_then(|s| {
                                    s.panes.iter().position(|p| t == format!("{sid}/{}", p.id))
                                })
                                .unwrap_or(usize::MAX)
                        };
                        let mut consoles: Vec<String> = self
                            .sessions
                            .keys()
                            .filter(|t| t.starts_with(&format!("{sid}/")))
                            .cloned()
                            .collect();
                        consoles.sort_by_key(|t| order(t));
                        // browser tabs among them: each before the console it was dropped in
                        // front of (remembered here, not in the config), else at the end
                        let mut list: Vec<String> = consoles.clone();
                        for w in self.web.of_space(&sid) {
                            let at = self
                                .web_anchor
                                .get(&w.id)
                                .and_then(|a| list.iter().position(|t| t == a))
                                .unwrap_or(list.len());
                            list.insert(at, w.id.clone());
                        }
                        let is_web = |t: &str| self.web.has(t);
                        // dragging one of these tabs: it floats under the pointer and an
                        // empty slot opens where it will land (like the spaces in the sidebar)
                        let dragging = self
                            .drag_tab
                            .clone()
                            .filter(|d| list.iter().any(|t| t == d));
                        let strip_top = ui.cursor().top();
                        strip_y = Some(strip_top);
                        let ptr = ui.ctx().pointer_latest_pos();
                        // on the bar's own row only: above it the tab is pulled up and out
                        let over_strip = ptr.is_none_or(|p| {
                            p.y >= strip_top - 8.0 && p.y <= strip_top + chrome::TAB_H + 8.0
                        });
                        let look = |t: &str| {
                            if let Some(w) = self.web.tabs.get(t) {
                                let named = space
                                    .as_ref()
                                    .and_then(|s| s.pane(&t[sid.len() + 1..]))
                                    .and_then(|p| p.name.clone());
                                return (
                                    named.unwrap_or_else(|| w.label()),
                                    theme::hex(space.as_ref().and_then(|s| s.color.as_deref()))
                                        .unwrap_or(theme::accent()),
                                );
                            }
                            let pid = &t[sid.len() + 1..];
                            let pane = space.as_ref().and_then(|s| s.pane(pid));
                            let name = pane
                                .map(|p| p.display_name().to_string())
                                .unwrap_or_else(|| pane_fallback(pid));
                            let pipe = theme::hex(pane.and_then(|p| p.color.as_deref()))
                                .or_else(|| {
                                    theme::hex(space.as_ref().and_then(|s| s.color.as_deref()))
                                })
                                .unwrap_or(theme::accent());
                            (name, pipe)
                        };
                        let mut gap_at: Option<usize> = None;
                        let mut gap_w = 0.0;
                        if let Some(d) = &dragging {
                            gap_w = chrome::tab_width(ui, &look(d).0, true, true, true);
                            let others: Vec<&String> = list.iter().filter(|t| *t != d).collect();
                            let own = list.iter().position(|t| t == d).unwrap_or(0);
                            // on the bar, or above it (pulled up and out): the slot under the pointer
                            // stays put, so the other tabs don't slide away while it leaves
                            let above = ptr.is_some_and(|p| p.y < strip_top - 8.0);
                            gap_at = Some(match ptr.filter(|_| over_strip || above) {
                                // the slot whose middle the dragged tab's middle hasn't passed
                                Some(p) => {
                                    let mid = p.x - self.drag_off + gap_w / 2.0;
                                    let mut x = ui.cursor().left();
                                    let mut at = others.len();
                                    for (i, o) in others.iter().enumerate() {
                                        let w = chrome::tab_width(ui, &look(o).0, true, true, true);
                                        if mid < x + w / 2.0 {
                                            at = i;
                                            break;
                                        }
                                        x += w + chrome::tab_spacing();
                                    }
                                    at
                                }
                                // over the consoles: it keeps its own place
                                None => own,
                            });
                            // where it lands, counted among the consoles only (their order is the
                            // config's): the consoles before the slot; a web tab is put in front
                            // of the first console after it
                            let at = gap_at.unwrap_or(own);
                            tab_order = others
                                .iter()
                                .filter(|t| !is_web(t))
                                .map(|t| (*t).clone())
                                .collect();
                            tab_target = Some(
                                others[..at.min(others.len())]
                                    .iter()
                                    .filter(|t| !is_web(t))
                                    .count(),
                            );
                            web_target = Some(
                                others[at.min(others.len())..]
                                    .iter()
                                    .find(|t| !is_web(t))
                                    .map(|t| (*t).clone()),
                            );
                            float_tab = Some(d.clone());
                        }
                        // browser tabs take the space's color (a pane of theirs, its own)
                        let pipe = theme::hex(space.as_ref().and_then(|s| s.color.as_deref()))
                            .unwrap_or(theme::accent());
                        let mut shown = 0;
                        for t in &list {
                            if dragging.as_deref() == Some(t.as_str()) {
                                continue;
                            }
                            if gap_at == Some(shown) {
                                chrome::tab_gap(
                                    ui,
                                    egui::Id::unique(("tab", dragging.as_deref())),
                                    gap_w,
                                );
                            }
                            shown += 1;
                            // a browser tab
                            if let Some(w) = self.web.tabs.get(t.as_str()) {
                                // a browser pane named in its config says that name; else the page
                                let pane =
                                    space.as_ref().and_then(|s| s.pane(&w.id[sid.len() + 1..]));
                                let label = pane
                                    .and_then(|p| p.name.clone())
                                    .unwrap_or_else(|| w.label());
                                let pipe = theme::hex(pane.and_then(|p| p.color.as_deref()))
                                    .unwrap_or(pipe);
                                tab_list.push((
                                    w.id.clone(),
                                    label.clone(),
                                    current.as_deref() == Some(w.id.as_str()),
                                ));
                                let (clicked, close, resp) = chrome::tab(
                                    ui,
                                    egui::Id::unique(("tab", Some(w.id.as_str()))),
                                    &label,
                                    None,
                                    Some(pipe),
                                    Some(chrome::Glyph::Web),
                                    current.as_deref() == Some(w.id.as_str()),
                                    true,
                                );
                                tab_rects.push(resp.rect);
                                let came = current.as_deref() == Some(w.id.as_str())
                                    && self.tab_shown.as_ref().is_none_or(|(s, t)| {
                                        (s.as_str(), t.as_str()) != (sid.as_str(), w.id.as_str())
                                    });
                                if came {
                                    resp.scroll_to_me(Some(egui::Align::Center));
                                }
                                if resp.clicked() {
                                    resp.scroll_to_me(None);
                                }
                                // dragged out of the window: the page in a window of its own
                                if resp.drag_started() {
                                    tab_drag = Some(Some(w.id.clone()));
                                    if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                                        self.drag_off = o.x - resp.rect.left();
                                        self.drag_off_y = o.y - resp.rect.top();
                                    }
                                }
                                let url = w.url.clone();
                                resp.context_menu(|ui| {
                                    crate::theme::roomy_menu(ui);
                                    // a page can only be moved between windows on Windows
                                    if cfg!(windows)
                                        && ui.button("Open in its own window").clicked()
                                    {
                                        tab_menu = Some((w.id.clone(), TabMenu::PopOut));
                                        ui.close();
                                    }
                                    if ui.button("Open in your browser").clicked() {
                                        ui.ctx().open_url(egui::OpenUrl::new_tab(&url));
                                        ui.close();
                                    }
                                    ui.separator();
                                    if ui.button("Close").clicked() {
                                        act = Some(TabAct::Close(w.id.clone()));
                                        ui.close();
                                    }
                                });
                                if close {
                                    act = Some(TabAct::Close(w.id.clone()));
                                } else if clicked {
                                    act = Some(TabAct::Show(w.id.clone()));
                                }
                                if self.drag_tab.is_none() {
                                    resp.on_hover_text(format!("{}\n{}", w.title, w.url));
                                }
                                continue;
                            }
                            let Some(sess) = self.sessions.get(t.as_str()) else {
                                continue;
                            };
                            let pid = &t[sid.len() + 1..];
                            let pane = space.as_ref().and_then(|s| s.pane(pid));
                            let name = pane
                                .map(|p| p.display_name().to_string())
                                .unwrap_or_else(|| pane_fallback(pid));
                            let pipe = theme::hex(pane.and_then(|p| p.color.as_deref()))
                                .or_else(|| {
                                    theme::hex(space.as_ref().and_then(|s| s.color.as_deref()))
                                })
                                .unwrap_or(theme::accent());
                            let dot = if sess.exited() {
                                theme::stopped()
                            } else if self.state_of(t) == Some(State::Running)
                                && !self.link_down.contains(t)
                            {
                                theme::running()
                            } else {
                                theme::waiting()
                            };
                            tab_list.push((
                                t.clone(),
                                name.clone(),
                                current.as_deref() == Some(t.as_str()),
                            ));
                            let attention = self.attention.get(t.as_str());
                            // an agent at work spins, one that finished shows a check
                            let dot = match (self.work.get(t.as_str()), attention.is_some()) {
                                (Some(Work::Done(_)), true) => {
                                    chrome::Mark::Done(theme::attention())
                                }
                                (_, true) => chrome::Mark::Dot(theme::attention()),
                                (Some(Work::Busy), _) => chrome::Mark::Spin(theme::waiting()),
                                (Some(Work::Done(_)), _) => chrome::Mark::Done(theme::running()),
                                (None, _) => chrome::Mark::Dot(dot),
                            };
                            // away for a moment, or stopped: the tab says so from anywhere
                            let crashed = !sess.exited() && self.crash_seen.contains(t.as_str());
                            let dot = if sess.lost()
                                || self.restarting.contains_key(t.as_str())
                                || self.link_down.contains(t.as_str())
                            {
                                chrome::Mark::Wait(theme::waiting())
                            } else if crashed && !self.stopped_by_you.contains(t.as_str()) {
                                chrome::Mark::Gone(theme::failed())
                            } else if sess.exited() {
                                let ok = self.stopped_by_you.contains(t.as_str())
                                    || sess.activity.exit_code().is_none_or(|c| c == 0);
                                chrome::Mark::Gone(if !ok {
                                    theme::failed()
                                } else if attention.is_some() {
                                    // it ended and you haven't looked yet
                                    theme::attention()
                                } else {
                                    theme::stopped()
                                })
                            } else {
                                dot
                            };
                            // asked to stop, waiting for its program to end
                            let closing = self.close_when_done.contains(t);
                            let (dot, label) = if closing {
                                (
                                    chrome::Mark::Spin(theme::muted()),
                                    format!("{name} · closing…"),
                                )
                            } else {
                                (dot, name.clone())
                            };
                            let (clicked, close, resp) = chrome::tab(
                                ui,
                                egui::Id::unique(("tab", Some(t.as_str()))),
                                &label,
                                Some(dot),
                                Some(pipe),
                                Some(
                                    pane.map(chrome::Glyph::mark)
                                        .unwrap_or(chrome::Glyph::Shell),
                                ),
                                current.as_deref() == Some(t.as_str()) || shown_split.contains(t),
                                true,
                            );
                            tab_rects.push(resp.rect);
                            let came = current.as_deref() == Some(t.as_str())
                                && self.tab_shown.as_ref().is_none_or(|(s, x)| {
                                    (s.as_str(), x.as_str()) != (sid.as_str(), t.as_str())
                                });
                            if came {
                                resp.scroll_to_me(Some(egui::Align::Center));
                            }
                            if resp.drag_started() {
                                tab_drag = Some(Some(t.clone()));
                                // where the pointer grabbed it, from its left
                                if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                                    self.drag_off = o.x - resp.rect.left();
                                    self.drag_off_y = o.y - resp.rect.top();
                                }
                            }
                            if resp.drag_stopped() {
                                tab_drop = true;
                            }
                            if resp.clicked() {
                                resp.scroll_to_me(None);
                            }
                            if close {
                                act = Some(TabAct::Close(t.clone()));
                            } else if clicked {
                                act = Some(TabAct::Show(t.clone()));
                            }
                            // right click: find, save the output, broadcast typing
                            let members = self.broadcast.get(&sid);
                            let in_bc = members.is_some_and(|m| m.contains(t));
                            let any_bc = members.is_some_and(|m| !m.is_empty());
                            let phone_on = self.cfg.settings.phone.enabled;
                            let phone_muted = self.cfg.settings.phone.mute.iter().any(|m| m == t);
                            resp.context_menu(|ui| {
                                crate::theme::roomy_menu(ui);
                                // items as wide as the menu, their highlights lined up
                                ui.with_layout(
                                    egui::Layout::top_down_justified(egui::Align::LEFT),
                                    |ui| {
                                        let mut pick =
                                            |ui: &mut egui::Ui, label: &str, m: TabMenu| {
                                                if ui.button(label).clicked() {
                                                    tab_menu = Some((t.clone(), m));
                                                    ui.close();
                                                }
                                            };
                                        pick(ui, "Find…   Ctrl+Shift+F", TabMenu::Find);
                                        pick(ui, "Save output…", TabMenu::Save);
                                        ui.separator();
                                        pick(ui, "Rename…", TabMenu::Rename);
                                        pick(ui, "Restart", TabMenu::Restart);
                                        pick(ui, "Close other tabs", TabMenu::CloseOthers);
                                        ui.separator();
                                        pick(ui, "Open in its own window", TabMenu::PopOut);
                                        if phone_on {
                                            pick(
                                                ui,
                                                if phone_muted {
                                                    "Notify the phone again"
                                                } else {
                                                    "Mute on the phone"
                                                },
                                                TabMenu::PhoneMute,
                                            );
                                        }
                                        if !move_to.is_empty() {
                                            ui.menu_button("Move to space", |ui| {
                                                crate::theme::roomy_menu(ui);
                                                for (id, name) in &move_to {
                                                    if ui.button(name).clicked() {
                                                        move_pick = Some((t.clone(), id.clone()));
                                                        ui.close();
                                                    }
                                                }
                                            });
                                        }
                                        ui.separator();
                                        pick(
                                            ui,
                                            "Type into all consoles of this space",
                                            TabMenu::BroadcastAll,
                                        );
                                        pick(
                                            ui,
                                            if in_bc {
                                                "Stop typing into this console with the others"
                                            } else {
                                                "Type into this console with the others"
                                            },
                                            TabMenu::BroadcastToggle,
                                        );
                                        if any_bc {
                                            pick(
                                                ui,
                                                "Stop typing into several consoles",
                                                TabMenu::BroadcastStop,
                                            );
                                        }
                                    },
                                );
                            });
                            if self.drag_tab.is_none() {
                                // the program's own title, and what it wants from you
                                let tip = match (attention, sess.title()) {
                                    (Some(a), Some(t)) => Some(format!("{name} {a}\n{t}")),
                                    (Some(a), None) => Some(format!("{name} {a}")),
                                    (None, t) => t,
                                };
                                if let Some(tip) = tip {
                                    resp.on_hover_text(tip);
                                }
                            }
                        }
                        // the empty slot goes last
                        if gap_at == Some(shown) {
                            chrome::tab_gap(
                                ui,
                                egui::Id::unique(("tab", dragging.as_deref())),
                                gap_w,
                            );
                        }
                        // the strip ends a gap past the last tab: room for its curve, else cut off
                        ui.add_space(0.0);
                    });
                });
                if let Some(d) = tab_drag {
                    self.drag_tab = d;
                }
                let strip_bottom = strip_y.map_or(f32::MAX, |y| y + chrome::TAB_H + 8.0);
                let ptr = ui
                    .ctx()
                    .pointer_latest_pos()
                    .or(self.drag_ptr.filter(|_| self.drag_tab.is_some()));
                self.drag_ptr = ptr.filter(|_| self.drag_tab.is_some());
                let strip_top_y = strip_y.map_or(f32::MIN, |y| y - 8.0);
                let over_strip = ptr.is_none_or(|p| p.y >= strip_top_y && p.y <= strip_bottom);
                // above the bar (pulling it up, toward the top edge)
                let above_strip = ptr.is_some_and(|p| p.y < strip_top_y);
                // the dragged tab under the pointer: along the bar, or free over the consoles
                // dragged by a split's bar: the pane itself follows, small enough to see where
                // it would go
                if let (Some(dt), Some(p), Some((size, grab))) = (&float_tab, ptr, self.split_grab)
                {
                    let pane = space.as_ref().and_then(|s| s.pane(&dt[sid.len() + 1..]));
                    let name = pane
                        .map(|p| p.display_name().to_string())
                        .unwrap_or_else(|| pane_fallback(&dt[sid.len() + 1..]));
                    let glyph = pane
                        .map(chrome::Glyph::mark)
                        .unwrap_or(chrome::Glyph::Shell);
                    pane_float(ui.ctx(), p, size, grab, &name, glyph);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if let (Some(dt), Some(p), Some(_)) = (&float_tab, ptr, strip_y) {
                    let pid = &dt[sid.len() + 1..];
                    let pane = space.as_ref().and_then(|s| s.pane(pid));
                    // a browser tab says its page (or the name its pane gives it), as on the bar
                    let web = self.web.tabs.get(dt.as_str());
                    let name = match (pane.and_then(|p| p.name.clone()), web) {
                        (Some(n), _) => n,
                        (None, Some(w)) => w.label(),
                        (None, None) => pane
                            .map(|p| p.display_name().to_string())
                            .unwrap_or_else(|| pane_fallback(pid)),
                    };
                    let pipe = theme::hex(pane.and_then(|p| p.color.as_deref()))
                        .or_else(|| theme::hex(space.as_ref().and_then(|s| s.color.as_deref())))
                        .unwrap_or(theme::accent());
                    let glyph = if web.is_some() {
                        chrome::Glyph::Web
                    } else {
                        pane.map(chrome::Glyph::mark)
                            .unwrap_or(chrome::Glyph::Shell)
                    };
                    let dot = self
                        .attention
                        .contains_key(dt.as_str())
                        .then(theme::attention);
                    let dot = dot.or_else(|| {
                        self.sessions.get(dt).map(|s| {
                            if s.exited() {
                                theme::stopped()
                            } else if self.state_of(dt) == Some(State::Running) {
                                theme::running()
                            } else {
                                theme::waiting()
                            }
                        })
                    });
                    let w = chrome::tab_width(ui, &name, true, true, true);
                    // it follows the pointer everywhere (no snapping to the bar's row: pulling it
                    // up and out stays one smooth move); the bar shows where it would land
                    // where it was grabbed stays under the pointer (no jump when it starts)
                    let top = p.y - self.drag_off_y;
                    // on whole pixels: the picture that takes over lands on the very same ones
                    let ppp = ui.ctx().pixels_per_point();
                    let snap = |v: f32| (v * ppp).round() / ppp;
                    let r = egui::Rect::from_min_size(
                        egui::pos2(snap(p.x - self.drag_off), snap(top)),
                        Vec2::new(snap(w), snap(chrome::TAB_H)),
                    );
                    // painted here for the first frames, then a picture of it follows the pointer,
                    // also past the window's edge and over web pages (drag_ghost.rs)
                    #[cfg(windows)]
                    let here = {
                        let origin = ui
                            .ctx()
                            .input(|i| i.viewport().inner_rect)
                            .map_or(egui::Pos2::ZERO, |v| v.min);
                        self.drag_ghost
                            .frame(ui.ctx(), r, origin, chrome::tab_float_radius())
                    };
                    #[cfg(not(windows))]
                    let here = Some(r);
                    if let Some(r) = here {
                        chrome::tab_float(
                            ui.ctx(),
                            r,
                            &name,
                            dot.map(chrome::Mark::Dot),
                            Some(pipe),
                            Some(glyph),
                        );
                    }
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if tab_drop || (self.drag_tab.is_some() && !ui.input(|i| i.pointer.any_down())) {
                    // let go outside the window: the console opens in a window of its own there
                    let outside = ptr.is_some_and(|p| !ui.ctx().content_rect().contains(p));
                    if outside && self.drag_tab.is_some() {
                        if let (Some(dt), Some(p)) = (self.drag_tab.take(), ptr) {
                            let origin = ui
                                .ctx()
                                .input(|i| i.viewport().inner_rect)
                                .map_or(egui::Pos2::ZERO, |r| r.min);
                            let at =
                                origin + p.to_vec2() - Vec2::new(self.drag_off, self.drag_off_y);
                            self.popped_at.insert(dt.clone(), at);
                            if cfg!(windows) || !self.web.has(&dt) {
                                self.popped.insert(dt);
                            }
                        }
                    } else if self.drag_tab.as_ref().is_some_and(|d| self.web.has(d)) {
                        // a web tab let go on the bar: in front of the console after its slot
                        // (it has no place in the config's order, and no split)
                        if let (Some(dt), true) = (self.drag_tab.take(), over_strip) {
                            match web_target.flatten() {
                                Some(c) => {
                                    self.web_anchor.insert(dt, c);
                                }
                                None => {
                                    self.web_anchor.remove(&dt);
                                }
                            }
                        }
                    } else if above_strip {
                        // let go above the bar, still in the window: nothing changes
                        self.drag_tab = None;
                    } else if !over_strip {
                        // let go over the consoles: the space view splits with it
                        self.split_drop = self.drag_tab.take();
                    }
                    if let (Some(dt), Some(i)) = (self.drag_tab.take(), tab_target) {
                        let others: Vec<&String> = tab_order.iter().collect();
                        if let Some(space) = &space {
                            let pid = |t: &str| t[sid.len() + 1..].to_string();
                            let rest: Vec<&str> = space
                                .panes
                                .iter()
                                .map(|p| p.id.as_str())
                                .filter(|p| *p != pid(&dt))
                                .collect();
                            let to = match others.get(i) {
                                Some(o) => rest.iter().position(|p| *p == pid(o)),
                                None => others
                                    .last()
                                    .and_then(|o| rest.iter().position(|p| *p == pid(o)))
                                    .map(|n| n + 1),
                            };
                            if let Some(to) = to {
                                self.move_pane_to(&sid, &pid(&dt), to);
                            }
                        }
                    }
                }
                if let Some((t, to)) = move_pick {
                    self.move_console(&t, &to);
                }
                if let Some((t, m)) = tab_menu {
                    self.tab_menu(&sid, &t, m);
                    if m == TabMenu::Find {
                        act = Some(TabAct::Show(t));
                    }
                }
                // tabs out of sight fade out at the edge, with how many there are (a click
                // scrolls that way)
                let strip = tabs_out.inner_rect;
                self.tab_strip = Some(strip);
                self.tab_shown = current.as_ref().map(|t| (sid.clone(), t.clone()));
                // the tabs reach down into the panel: the fade covers them top to bottom
                // (top of the tabs to the bar's bottom edge, where they rest on the panel)
                let tabs_top = tab_rects
                    .iter()
                    .map(|r| r.top())
                    .fold(strip.top(), f32::min);
                let fade_strip =
                    egui::Rect::from_x_y_ranges(strip.x_range(), tabs_top..=inner.bottom());
                let row_mid = tab_rects.first().map_or(strip.center().y, |r| r.center().y);
                let off = tabs_out.state.clamped_offset().x;
                let max_off = (tabs_out.content_size.x - strip.width()).max(0.0);
                // a tab cut at all counts: the fade over it makes it hard to read
                let left_n = tab_rects
                    .iter()
                    .filter(|r| r.left() < strip.left() - 1.0)
                    .count();
                let right_n = tab_rects
                    .iter()
                    .filter(|r| r.right() > strip.right() + 1.0)
                    .count();
                let step = strip.width() * 0.7;
                if off > 0.5 && chrome::tab_fade(ui, fade_strip, row_mid, true, left_n) {
                    self.tab_scroll_to = Some((off - step).max(0.0));
                }
                if off < max_off - 0.5 && chrome::tab_fade(ui, fade_strip, row_mid, false, right_n)
                {
                    self.tab_scroll_to = Some((off + step).min(max_off));
                }
                // "+": something temporary, an agent, a machine, or a pane made with the form
                let plus = chrome::plus_button(ui, "New pane");
                let mut quick: Option<(agentdeck_core::model::QuickItem, String)> = None;
                let mut agent: Option<(&str, &str, &str)> = None;
                let (mut add_web, mut add_terminal) = (false, false);
                let mut own_copy: Option<agentdeck_core::setup::NewAgent> = None;
                // a click in the SSH box must not close the menu it is in
                let menu = egui::Popup::menu(&plus)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                menu.show(|ui| {
                    crate::theme::roomy_menu(ui);
                    if menu_item(ui, chrome::Glyph::Plus, "New pane…").clicked() {
                        add_pane = true;
                        ui.close();
                    }
                    ui.separator();
                    if menu_item(ui, chrome::Glyph::Shell, "Temporary terminal").clicked() {
                        add_terminal = true;
                        ui.close();
                    }
                    // a build without browser tabs (release-features.toml) doesn't offer them
                    if browser_ui::AVAILABLE
                        && menu_item(ui, chrome::Glyph::Web, "Temporary browser").clicked()
                    {
                        add_web = true;
                        ui.close();
                    }
                    ui.separator();
                    ui.label(RichText::new("New agent").small().color(theme::muted()));
                    // looked for when the menu opens, not on every frame of it
                    if self
                        .agents_here
                        .as_ref()
                        .is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(30))
                    {
                        let found = agentdeck_core::setup::installed_agents();
                        self.agents_here = Some((Instant::now(), found));
                    }
                    for (name, program, icon) in
                        self.agents_here.iter().flat_map(|(_, v)| v.iter().copied())
                    {
                        // a row of the menu's own height, the button inside it
                        let row = Vec2::new(MENU_WIDTH, 28.0);
                        let across = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(row, across, |ui| {
                            // as tall as the other rows of the menu
                            ui.spacing_mut().button_padding.y = 0.0;
                            ui.spacing_mut().interact_size.y = 24.0;
                            let w = MENU_WIDTH - 92.0 - ui.spacing().item_spacing.x;
                            let glyph = chrome::Glyph::named(icon);
                            if menu_item_wide(ui, glyph, name, w).clicked() {
                                agent = Some((name, program, icon));
                                ui.close();
                            }
                            let own = egui::Button::new(RichText::new("own copy").small())
                                .stroke(egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.5)))
                                .min_size(Vec2::new(92.0, 24.0));
                            if crate::glass::action(ui, own, None)
                                .on_hover_text(
                                    "Start it in a folder of its own, on a new branch (a task)",
                                )
                                .clicked()
                            {
                                own_copy = Some((name, program, icon));
                                ui.close();
                            }
                        });
                    }
                    ui.separator();
                    // the SSH box, then the entries of Settings → The + menu
                    let mine = self.cfg.settings.quick_add.clone();
                    for item in agentdeck_core::model::default_quick_items()
                        .into_iter()
                        .filter(|i| i.kind == QuickKind::AskSsh)
                        .chain(mine)
                    {
                        let glyph = chrome::Glyph::named(item.icon_name());
                        if item.kind == QuickKind::AskSsh {
                            // an icon, a box for user@host, and Connect
                            ui.horizontal(|ui| {
                                // the icon and the box where `menu_item` puts an icon and its words
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::new(28.0, 22.0), Sense::hover());
                                let at = r.left_center() + egui::vec2(14.0, 0.0);
                                chrome::paint_glyph(ui.painter(), at, 18.0, glyph);
                                let box_ = ui.add(
                                    egui::TextEdit::singleline(&mut self.quick_ssh)
                                        .hint_text(item.label.as_str())
                                        .desired_width(MENU_WIDTH - 130.0),
                                );
                                let ready = !self.quick_ssh.trim().is_empty();
                                let go = crate::glass::enabled_action(
                                    ui,
                                    ready,
                                    egui::Button::new("Connect"),
                                    None,
                                )
                                .clicked()
                                    || (box_.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        && ready);
                                if go {
                                    quick =
                                        Some((item.clone(), std::mem::take(&mut self.quick_ssh)));
                                    ui.close();
                                }
                            });
                        } else if menu_item(ui, glyph, &item.label).clicked() {
                            quick = Some((item.clone(), String::new()));
                            ui.close();
                        }
                    }
                });
                if let (Some(a), Some(space)) = (own_copy, &space) {
                    self.open_new_task_for(&space.id, Some(a));
                }
                if let (Some((item, host)), Some(space)) = (quick, &space) {
                    self.quick_pane(&space.id, &item, &host);
                }
                match agent {
                    // Claude Code and Codex have their own handling (resume, accounts, usage)
                    Some((_, program, _)) if matches!(program, "claude" | "codex") => {
                        let kind = if program == "claude" {
                            QuickKind::Claude
                        } else {
                            QuickKind::Codex
                        };
                        let item = agentdeck_core::model::QuickItem {
                            kind,
                            ..Default::default()
                        };
                        self.quick_pane(&sid, &item, "");
                    }
                    Some((name, program, icon)) => self.agent_pane(&sid, name, program, icon),
                    None => {}
                }
                if add_terminal {
                    self.open_space_terminal(&sid);
                }
                if add_web {
                    self.new_temp_web(&sid);
                }
            }
            // the rest: drag area + window buttons
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // close together, as one group
                ui.spacing_mut().item_spacing.x = 2.0;
                chrome::window_buttons(ui);
                // one help button: the manual and the keys
                let help = chrome::help_button(ui);
                let mut open_manual = false;
                egui::Popup::from_toggle_button_response(&help)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        if ui
                            .button(format!("Manual  ({})", crate::shortcuts::text("manual")))
                            .clicked()
                        {
                            open_manual = true;
                            ui.close();
                        }
                        ui.separator();
                        // never past the bottom of the window: a small one scrolls the list
                        let room = ui.ctx().content_rect().height() - 110.0;
                        egui::ScrollArea::vertical()
                            .max_height(room)
                            .min_scrolled_height(room)
                            .show(ui, |ui| shortcuts_card(ui, &self.cfg.settings.hotkey));
                    });
                if open_manual {
                    self.help.open_at("");
                }
                let items = self.inbox_items();
                let waiting = items.iter().filter(|i| i.group == Inbox::NeedsYou).count();
                // development builds only: AGENTDECK_DEV_WAITING=3 shows the badge, to look at it
                #[cfg(debug_assertions)]
                let waiting = std::env::var("AGENTDECK_DEV_WAITING")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(waiting);
                let inbox = chrome::inbox_button(ui, waiting);
                if self.cfg.settings.inbox_as_board {
                    // the button opens the board instead of the list
                    if inbox.clicked() {
                        self.toggle_board();
                    }
                } else {
                    egui::Popup::from_toggle_button_response(&inbox)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            let recent: Vec<(String, String, String)> = self
                                .history
                                .iter()
                                .map(|(t, n, w, at)| {
                                    (
                                        t.clone(),
                                        n.clone(),
                                        format!("{w} · {} ago", short_age(at.elapsed())),
                                    )
                                })
                                .collect();
                            if let Some(t) = inbox_card(ui, &items, &recent, &self.pane_marks()) {
                                jump = Some(t);
                                ui.close();
                            }
                        });
                }
            });
        });
        if toggle {
            self.toggle_sidebar();
        }
        if let Some(t) = jump {
            self.show_console(&t);
        }
        if open_palette {
            self.palette.open();
        }
        if add_pane {
            if let Some(space) = self
                .selected
                .as_ref()
                .and_then(|s| self.cfg.space(s))
                .cloned()
            {
                self.editor = Some(editor::Editor::Pane(Box::new(editor::PaneDraft::new_pane(
                    &space,
                ))));
            }
        }
        match act {
            Some(TabAct::Overview(sid)) => {
                self.tabs.insert(sid, None);
            }
            Some(TabAct::Show(t)) => {
                let sid = t.split('/').next().unwrap_or_default().to_string();
                self.tabs.insert(sid, Some(t.clone()));
                if let Some(s) = self.sessions.get_mut(&t) {
                    s.want_focus = true;
                }
            }
            Some(TabAct::Close(t)) if self.web.has(&t) => {
                self.remember_closed(&t);
                self.web.close(&t);
                let sid = t.split('/').next().unwrap_or_default().to_string();
                if self.tabs.get(&sid).cloned().flatten().as_deref() == Some(t.as_str()) {
                    self.tabs.insert(sid, None);
                }
                self.save_ui_state();
            }
            Some(TabAct::Close(t)) => {
                // × : a finished tab closes; a running one is stopped first (Ctrl+C, then force)
                self.remember_closed(&t);
                if self.temp_consoles.contains_key(&t)
                    || self.sessions.get(&t).is_some_and(|s| s.exited())
                {
                    self.close_tab(&t);
                } else {
                    self.stop(&t);
                    self.hurry_close(&t);
                    self.close_when_done.insert(t);
                }
            }
            None => {}
        }
    }

    /// A choice from a tab's right-click menu.
    pub(crate) fn tab_menu(&mut self, sid: &str, t: &str, m: TabMenu) {
        match m {
            TabMenu::PhoneMute => {
                let t = t.to_string();
                self.edit(|c| {
                    let mute = &mut c.settings.phone.mute;
                    if let Some(i) = mute.iter().position(|m| *m == t) {
                        mute.remove(i);
                    } else {
                        mute.push(t.clone());
                    }
                });
            }
            TabMenu::Find => {
                if let Some(s) = self.sessions.get_mut(t) {
                    s.open_find();
                }
            }
            TabMenu::PopOut => {
                self.popped.insert(t.to_string());
            }
            TabMenu::Save => {
                let Some(text) = self.sessions.get(t).map(|s| s.all_text()) else {
                    return;
                };
                let file = crate::pick::save(
                    "Save the console's output",
                    &format!("{}.txt", t.replace('/', "-")),
                    Some(("Text", &["txt", "log"])),
                );
                if let Some(f) = file {
                    match std::fs::write(&f, text) {
                        Ok(()) => self.note(format!("Saved {}", f.display()), false),
                        Err(e) => self.note(format!("Couldn't save {}: {e}", f.display()), true),
                    }
                }
            }
            TabMenu::Rename => {
                let name = self
                    .cfg
                    .pane_at(t)
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_default();
                self.renaming = Some((t.to_string(), name, true));
            }
            // end it right away and start it again in the same tab
            TabMenu::Restart => self.restart_tab(t),
            TabMenu::CloseOthers => {
                let others: Vec<String> = self
                    .sessions
                    .keys()
                    .filter(|k| k.starts_with(&format!("{sid}/")) && k.as_str() != t)
                    .cloned()
                    .collect();
                for o in others {
                    self.remember_closed(&o);
                    // as × does: a finished one closes, a running one is stopped first
                    if self.sessions.get(&o).is_some_and(|s| s.exited()) {
                        self.close_tab(&o);
                    } else {
                        self.stop(&o);
                        self.hurry_close(&o);
                        self.close_when_done.insert(o);
                    }
                }
                self.tabs.insert(sid.to_string(), Some(t.to_string()));
            }
            TabMenu::BroadcastAll => {
                let all: HashSet<String> = self
                    .sessions
                    .iter()
                    .filter(|(k, s)| k.starts_with(&format!("{sid}/")) && !s.exited())
                    .map(|(k, _)| k.clone())
                    .collect();
                self.broadcast.insert(sid.to_string(), all);
            }
            TabMenu::BroadcastToggle => {
                let m = self.broadcast.entry(sid.to_string()).or_default();
                if !m.remove(t) {
                    m.insert(t.to_string());
                }
            }
            TabMenu::BroadcastStop => {
                self.broadcast.remove(sid);
            }
        }
    }

    /// Move the shown tab of this space one place left (-1) or right (1) among the open ones.
    pub(crate) fn move_tab(&mut self, step: i32) {
        let Some(sid) = self.selected.clone() else {
            return;
        };
        let Some(cur) = self.tabs.get(&sid).cloned().flatten() else {
            return;
        };
        let Some(space) = self.cfg.space(&sid) else {
            return;
        };
        let open: Vec<usize> = space
            .panes
            .iter()
            .enumerate()
            .filter(|(_, p)| self.sessions.contains_key(&format!("{sid}/{}", p.id)))
            .map(|(i, _)| i)
            .collect();
        let pid = cur
            .split_once('/')
            .map(|x| x.1)
            .unwrap_or_default()
            .to_string();
        let Some(me) = space.panes.iter().position(|p| p.id == pid) else {
            return;
        };
        let Some(k) = open.iter().position(|i| *i == me) else {
            return;
        };
        let j = k as i32 + step;
        if j < 0 || j as usize >= open.len() {
            return;
        }
        self.move_pane_to(&sid, &pid, open[j as usize]);
    }

    pub(crate) fn cycle_tab(&mut self, step: i32) {
        let Some(sid) = self.selected.clone() else {
            return;
        };
        let Some(space) = self.cfg.space(&sid) else {
            return;
        };
        let mut order: Vec<Option<String>> = vec![None];
        for p in &space.panes {
            let t = format!("{sid}/{}", p.id);
            if self.sessions.contains_key(&t) {
                order.push(Some(t));
            }
        }
        // consoles of panes no longer in the config come last, like on the tab bar
        for t in self.sessions.keys() {
            if t.starts_with(&format!("{sid}/")) && !order.contains(&Some(t.clone())) {
                order.push(Some(t.clone()));
            }
        }
        // then the browser tabs, as on the tab bar
        for w in self.web.of_space(&sid) {
            order.push(Some(w.id.clone()));
        }
        let cur = self.tabs.get(&sid).cloned().flatten();
        let at = order.iter().position(|o| *o == cur).unwrap_or(0) as i32;
        let n = order.len() as i32;
        let next = order[((at + step).rem_euclid(n)) as usize].clone();
        if let Some(t) = &next {
            if let Some(s) = self.sessions.get_mut(t) {
                s.want_focus = true;
            }
        }
        self.tabs.insert(sid, next);
    }

    /// Every open console, for the inbox: the ones waiting for you first, then the ones
    /// printing, then quiet ones (longest quiet last), then the ended ones.
    pub(crate) fn session_items(&self) -> Vec<InboxItem> {
        let now = std::time::Instant::now();
        self.sessions
            .iter()
            .map(|(t, sess)| {
                let (sp, p) = t
                    .split_once('/')
                    .and_then(|(s, p)| self.cfg.space(s).map(|sp| (sp, sp.pane(p))))
                    .map(|(sp, p)| (Some(sp), p))
                    .unwrap_or((None, None));
                let name = p
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(t));
                let space = sp.map(|s| s.display_name().to_string()).unwrap_or_default();
                let color = p
                    .and_then(|p| p.color.as_deref())
                    .or(sp.and_then(|s| s.color.as_deref()))
                    .and_then(|c| theme::hex(Some(c)))
                    .unwrap_or_else(theme::muted);
                let act = &sess.activity;
                let quiet = act.idle_at(now);
                let (group, what) = if let Some(w) = self.attention.get(t) {
                    (Inbox::NeedsYou, w.trim_start_matches("· ").to_string())
                } else if !sess.exited() && self.crash_seen.contains(t) {
                    // it failed and its console waits for Enter
                    (Inbox::Ended, "stopped with an error".to_string())
                } else if sess.exited() {
                    let w = match act.exit_code() {
                        Some(0) | None => "finished".to_string(),
                        Some(c) => format!("stopped with an error ({c})"),
                    };
                    (Inbox::Ended, w)
                } else if quiet < Duration::from_secs(2) {
                    (Inbox::Working, "printing".to_string())
                } else {
                    (Inbox::Quiet, format!("quiet {}", short_age(quiet)))
                };
                InboxItem {
                    // an agent run as a plain command (agy, copilot…) counts too
                    agent: p.is_some_and(|p| {
                        p.agent.is_some()
                            || p.kind == agentdeck_core::model::PaneKind::Agent
                            || chrome::Glyph::of(p).agent().is_some()
                    }),
                    target: t.clone(),
                    name,
                    space,
                    color,
                    group,
                    what,
                    quiet,
                }
            })
            .collect()
    }

    pub(crate) fn inbox_items(&self) -> Vec<InboxItem> {
        let mut v = self.session_items();
        v.sort_by(|a, b| order((a.group, a.quiet, &a.target), (b.group, b.quiet, &b.target)));
        v
    }
}

/// A console of a split being dragged by its bar: its shape, half size, held where it was
/// grabbed.
fn pane_float(
    ctx: &egui::Context,
    at: egui::Pos2,
    size: Vec2,
    grab: Vec2,
    name: &str,
    mark: chrome::Glyph,
) {
    const SCALE: f32 = 0.5;
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("agentdeck-pane-float"),
    ));
    let r = egui::Rect::from_min_size(at - grab * SCALE, size * SCALE);
    let radius = theme::radius();
    p.rect_filled(r, radius, theme::panel().gamma_multiply(0.85));
    p.rect_stroke(
        r,
        radius,
        egui::Stroke::new(2.0, theme::accent()),
        egui::StrokeKind::Inside,
    );
    let y = r.top() + 16.0;
    chrome::paint_glyph(&p, egui::pos2(r.left() + 18.0, y), 16.0, mark);
    let font = egui::FontId::proportional(theme::fs(12.5));
    let shown = one_line(&p, name, &font, (r.width() - 42.0).max(0.0));
    p.text(
        egui::pos2(r.left() + 32.0, y),
        egui::Align2::LEFT_CENTER,
        shown,
        font,
        theme::text(),
    );
    let under = y + 16.0;
    p.line_segment(
        [
            egui::pos2(r.left() + 1.0, under),
            egui::pos2(r.right() - 1.0, under),
        ],
        egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.5)),
    );
}

/// The order of the inbox and the board: by state, then the most recently quiet first. Consoles
/// that are printing keep a fixed order: each new line would otherwise move them.
fn order(a: (Inbox, Duration, &str), b: (Inbox, Duration, &str)) -> std::cmp::Ordering {
    a.0.cmp(&b.0)
        .then_with(|| match a.0 {
            Inbox::Working => std::cmp::Ordering::Equal,
            _ => a.1.cmp(&b.1),
        })
        .then_with(|| a.2.cmp(b.2))
}

/// The inbox card: every console by state. Returns the one clicked.
fn inbox_card(
    ui: &mut egui::Ui,
    items: &[InboxItem],
    recent: &[(String, String, String)],
    marks: &std::collections::HashMap<String, chrome::Glyph>,
) -> Option<String> {
    let room = theme::room();
    ui.set_width(380.0 * room.max(0.85));
    let mut picked = None;
    if items.is_empty() && recent.is_empty() {
        ui.label(RichText::new("No consoles open.").color(theme::muted()));
        return None;
    }
    let (name_f, what_f) = (theme::fs(14.0), theme::fs(12.0));
    let pad = 8.0 * room;
    let row_h = name_f + what_f + 6.0 + 2.0 * pad;
    let mut last = None;
    // a thin scrollbar that floats over the rows (no dark track), only when there is more to see
    ui.spacing_mut().scroll = egui::style::ScrollStyle::floating();
    egui::ScrollArea::vertical()
        .max_height(520.0)
        // without it the list opens a few rows tall
        .min_scrolled_height(520.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0 * room;
            for it in items {
                if last != Some(it.group) {
                    ui.add_space(if last.is_some() { 12.0 * room } else { 2.0 });
                    let (title, color) = match it.group {
                        Inbox::NeedsYou => ("Needs you", theme::waiting()),
                        Inbox::Working => ("Working", theme::running()),
                        Inbox::Quiet => ("Quiet", theme::muted()),
                        Inbox::Ended => ("Ended", theme::muted()),
                    };
                    ui.horizontal(|ui| {
                        ui.add_space(pad);
                        ui.label(RichText::new(title).small().strong().color(color));
                    });
                    ui.add_space(2.0 * room);
                    last = Some(it.group);
                }
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
                let p = ui.painter();
                crate::glass::icon(ui, rect, &resp, theme::radius().min(10.0));
                let inner = rect.shrink2(Vec2::new(pad + 2.0, pad));
                // on the middle of the name's line
                let line = p
                    .layout_no_wrap(
                        "Hg".into(),
                        egui::FontId::proportional(name_f),
                        theme::text(),
                    )
                    .size()
                    .y;
                let at = egui::pos2(inner.left() + 5.0, inner.top() + line / 2.0);
                match marks.get(&it.target) {
                    Some(m) => chrome::paint_glyph(p, at, name_f + 2.0, *m),
                    None => {
                        p.circle_filled(at, 5.0, it.color);
                    }
                }
                let x = inner.left() + 22.0;
                p.text(
                    egui::pos2(x, inner.top()),
                    egui::Align2::LEFT_TOP,
                    &it.name,
                    egui::FontId::proportional(name_f),
                    theme::text(),
                );
                // the space, as a small tag at the right of the name's line
                if !it.space.is_empty() {
                    let g = p.layout_no_wrap(
                        it.space.clone(),
                        egui::FontId::proportional(what_f - 1.0),
                        theme::muted(),
                    );
                    let w = g.size().x.min(inner.width() * 0.4);
                    let tag = egui::Rect::from_min_size(
                        egui::pos2(inner.right() - w - 10.0, inner.top() - 1.0),
                        Vec2::new(w + 10.0, g.size().y + 4.0),
                    );
                    p.rect_filled(tag, 8.0, theme::hover());
                    p.with_clip_rect(tag.shrink2(Vec2::new(5.0, 0.0))).galley(
                        egui::pos2(tag.left() + 5.0, tag.top() + 2.0),
                        g,
                        theme::muted(),
                    );
                }
                let what_color = if it.group == Inbox::NeedsYou {
                    theme::waiting()
                } else {
                    theme::muted()
                };
                p.text(
                    egui::pos2(x, inner.bottom()),
                    egui::Align2::LEFT_BOTTOM,
                    &it.what,
                    egui::FontId::proportional(what_f),
                    what_color,
                );
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    picked = Some(it.target.clone());
                }
            }
            // what consoles wanted lately, newest first (one line each)
            if !recent.is_empty() {
                ui.add_space(12.0 * room);
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.label(
                        RichText::new("Recent")
                            .small()
                            .strong()
                            .color(theme::muted()),
                    );
                });
                ui.add_space(2.0 * room);
                let line_h = name_f + 2.0 * pad * 0.6;
                for (t, name, what) in recent {
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), line_h),
                        Sense::click(),
                    );
                    let p = ui.painter();
                    crate::glass::icon(ui, rect, &resp, theme::radius().min(10.0));
                    let inner = rect.shrink2(Vec2::new(pad + 2.0, 0.0));
                    let g = p.layout_no_wrap(
                        name.clone(),
                        egui::FontId::proportional(what_f + 1.0),
                        theme::text(),
                    );
                    let name_w = g.size().x;
                    p.galley(
                        egui::pos2(inner.left(), inner.center().y - g.size().y / 2.0),
                        g,
                        theme::text(),
                    );
                    let clip = egui::Rect::from_min_max(
                        egui::pos2(inner.left() + name_w + 8.0, rect.top()),
                        rect.right_bottom(),
                    );
                    p.with_clip_rect(clip).text(
                        egui::pos2(inner.left() + name_w + 8.0, inner.center().y),
                        egui::Align2::LEFT_CENTER,
                        what,
                        egui::FontId::proportional(what_f),
                        theme::muted(),
                    );
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        picked = Some(t.clone());
                    }
                }
            }
        });
    picked
}

fn shortcuts_card(ui: &mut egui::Ui, hotkey: &str) {
    ui.set_width(330.0);
    ui.label(RichText::new("Keyboard shortcuts").strong());
    ui.add_space(6.0);
    let hk = if hotkey.trim().is_empty() {
        "(off in Settings)".to_string()
    } else {
        hotkey
            .split('+')
            .map(|p| {
                let p = p.trim();
                let mut c = p.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join("+")
    };
    let groups: [(&str, Vec<(String, &str)>); 3] = [
        (
            "Moving around",
            vec![
                (shortcuts::text("next_tab"), "next tab"),
                (shortcuts::text("prev_tab"), "previous tab"),
                (shortcuts::text("reopen_tab"), "reopen the last closed tab"),
                (
                    format!(
                        "{} / {}",
                        shortcuts::text("move_tab_left"),
                        shortcuts::text("move_tab_right")
                    ),
                    "move the tab left / right",
                ),
                (
                    format!(
                        "{} / {}",
                        shortcuts::text("next_space"),
                        shortcuts::text("prev_space")
                    ),
                    "next / previous space",
                ),
                (
                    // "Ctrl+1" stands for the keys 1 to 9
                    shortcuts::text("jump_space").replace("+1", "+1 … 9"),
                    "go to space 1 … 9",
                ),
                (shortcuts::text("last_space"), "back to the previous space"),
                (shortcuts::text("palette"), "search and run anything"),
                (shortcuts::text("board"), "the board: agents by state"),
                (shortcuts::text("sidebar"), "show or hide the sidebar"),
                (shortcuts::text("manual"), "the manual"),
            ],
        ),
        (
            "From anywhere",
            vec![(hk, "space switcher (Enter, → for tabs)")],
        ),
        (
            "Consoles",
            vec![
                ("Ctrl+C".into(), "copy the selection (else stop)"),
                ("Ctrl+V".into(), "paste (a picture too, for Claude)"),
                (
                    format!(
                        "{} / {} / {}",
                        shortcuts::text("font_bigger"),
                        shortcuts::text("font_smaller"),
                        shortcuts::text("font_reset")
                    ),
                    "bigger, smaller, normal text",
                ),
                ("Shift+drag".into(), "select while a program has the mouse"),
                ("Drop a file".into(), "type its path"),
                (
                    shortcuts::text("find"),
                    "find (Enter older, Shift+Enter newer)",
                ),
                ("Ctrl+click".into(), "open a link or file"),
                (
                    "Right-click a tab".into(),
                    "restart, close others, save output",
                ),
            ],
        ),
    ];
    // one table, so the descriptions line up across the sections
    // rows of text, not of buttons: the whole list fits an ordinary window
    ui.spacing_mut().interact_size.y = 18.0;
    egui::Grid::new("shortcuts")
        .num_columns(2)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            // no such group where there is no global hotkey
            for (title, rows) in groups
                .into_iter()
                .filter(|(t, _)| notify::hotkey_supported() || !t.starts_with("From anywhere"))
            {
                ui.label(RichText::new(title).small().color(theme::muted()));
                ui.end_row();
                for (k, what) in rows {
                    // the same font as what it does: another one sits higher in the row
                    ui.label(RichText::new(k).color(theme::accent()));
                    ui.label(what);
                    ui.end_row();
                }
            }
        });
}

/// The "collapse / expand sidebar" button: a small panel icon drawn by hand
/// (a rounded rectangle with the sidebar part filled).
fn sidebar_toggle(ui: &mut egui::Ui, collapsed: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 24.0), Sense::click());
    let rect = rect.translate(Vec2::new(0.0, chrome::TOP_DROP));
    crate::glass::icon(ui, rect, &resp, 5.0);
    let col = if resp.hovered() {
        theme::text()
    } else {
        theme::muted()
    };
    let icon = egui::Rect::from_center_size(rect.center(), Vec2::new(16.0, 13.0));
    ui.painter().rect_stroke(
        icon,
        2.5,
        egui::Stroke::new(1.4, col),
        egui::StrokeKind::Inside,
    );
    let bar = egui::Rect::from_min_size(
        icon.min,
        Vec2::new(if collapsed { 5.0 } else { 7.0 }, icon.height()),
    );
    ui.painter().rect_filled(bar.shrink(2.0), 1.0, col);
    resp.on_hover_text(if collapsed {
        "Expand sidebar (Ctrl+B)"
    } else {
        "Collapse sidebar (Ctrl+B)"
    })
}

/// A menu entry with an icon at its left: the whole row is the button.
fn menu_item(ui: &mut egui::Ui, glyph: chrome::Glyph, label: &str) -> egui::Response {
    menu_item_wide(ui, glyph, label, MENU_WIDTH)
}

/// A fixed width: a menu is offered much more room than its entries need.
const MENU_WIDTH: f32 = 270.0;

fn menu_item_wide(ui: &mut egui::Ui, glyph: chrome::Glyph, label: &str, w: f32) -> egui::Response {
    let h = 28.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    // drawn by hand: its name for screen readers and UI automation
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MenuItem, true, label));
    crate::glass::icon(ui, rect, &resp, theme::radius().min(8.0));
    chrome::paint_glyph(
        ui.painter(),
        rect.left_center() + egui::vec2(14.0, 0.0),
        18.0,
        glyph,
    );
    ui.painter().text(
        rect.left_center() + egui::vec2(32.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(theme::fs(14.0)),
        theme::text(),
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod order_tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn printing_consoles_hold_their_place() {
        let s = Duration::from_secs;
        let working = Inbox::Working;
        // whichever printed last, the same one stays first
        assert_eq!(
            order((working, s(1), "a"), (working, s(0), "b")),
            Ordering::Less
        );
        assert_eq!(
            order((working, s(0), "a"), (working, s(1), "b")),
            Ordering::Less
        );
        // quiet ones: the one that went quiet last comes first
        let quiet = Inbox::Quiet;
        assert_eq!(
            order((quiet, s(9), "a"), (quiet, s(3), "b")),
            Ordering::Greater
        );
    }
}
