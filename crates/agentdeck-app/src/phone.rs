use super::*;

#[derive(Default)]
pub struct Phone {
    pub desktop: bool,
    pub target: Option<String>,
    query: String,
    search: bool,
    waiting: Option<bool>,
    drafts: std::collections::HashMap<String, String>,
    online_only: bool,
}

fn card(fill: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(14.)
        .inner_margin(10.)
        .stroke(egui::Stroke::new(1., theme::pal().border))
}

impl App {
    pub fn phone_view(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(9.).fill(theme::chrome()))
            .show(ui, |ui| {
                let ctx = ui.ctx().clone();
                ui.horizontal(|ui| {
                    let back = self.phone.target.is_some();
                    if back && ui.button("‹ Inbox").clicked() {
                        self.phone.target = None;
                    }
                    let title = if back { "Terminal" } else { "AgentDeck" };
                    let drag = ui.add(
                        egui::Label::new(RichText::new(title).strong().size(17.))
                            .sense(Sense::drag()),
                    );
                    if drag.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("×").on_hover_text("Close window").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.menu_button("+", |ui| {
                            crate::theme::roomy_menu(ui);
                            if ui.button("New space").clicked() {
                                self.new_space();
                                ui.close();
                            }
                            if ui.button("Theme").clicked() {
                                self.open_theme_editor();
                                ui.close();
                            }
                            if ui.button("Desktop view").clicked() {
                                self.phone.desktop = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                                    1050., 720.,
                                )));
                                ui.close();
                            }
                        });
                        if !back && ui.button("Search").clicked() {
                            self.phone.search = !self.phone.search;
                            self.phone.query.clear();
                        }
                    });
                });
                ui.add_space(8.);
                if let Some(t) = self.phone.target.clone() {
                    if let Some((sid, pid, space)) = t
                        .split_once('/')
                        .and_then(|(s, p)| self.cfg.space(s).cloned().map(|space| (s, p, space)))
                        .filter(|_| self.sessions.contains_key(&t))
                    {
                        ui.horizontal(|ui| {
                            if ui.button("Files").clicked() {
                                self.open_pane_folder(sid, pid);
                            }
                            if ui.button("Changes").clicked() {
                                self.phone.desktop = true;
                                self.select(sid);
                                self.tabs.insert(sid.to_owned(), None);
                                self.panes_view = PanesView::Git;
                                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                                    1050., 720.,
                                )));
                            }
                            ui.label(space.pane(pid).map(|p| p.display_name()).unwrap_or(pid));
                        });
                        egui::Panel::bottom("message")
                            .exact_size(46.)
                            .show(ui, |ui| {
                                ui.horizontal_centered(|ui| {
                                    let msg = self.phone.drafts.entry(t.clone()).or_default();
                                    ui.add(
                                        egui::TextEdit::singleline(msg)
                                            .hint_text("Message this terminal")
                                            .desired_width((ui.available_width() - 68.).max(80.)),
                                    );
                                    if ui
                                        .add_enabled(
                                            !msg.is_empty() && !self.sessions[&t].exited(),
                                            egui::Button::new("Send"),
                                        )
                                        .clicked()
                                    {
                                        self.sessions[&t].write(
                                            format!("{}\r", msg.replace(['\r', '\n'], " "))
                                                .into_bytes(),
                                        );
                                        msg.clear();
                                    }
                                });
                            });
                        self.console(ui, &space, &t, theme::accent());
                        return;
                    }
                    self.phone.target = None;
                }
                if self.phone.search {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.phone.query)
                            .hint_text("Find a pane or space")
                            .desired_width(f32::INFINITY),
                    );
                }
                let items = self.inbox_items();
                let pending = |i: &InboxItem| matches!(i.group, Inbox::NeedsYou | Inbox::Ended);
                let count = items.iter().filter(|i| pending(i)).count();
                let waiting = *self.phone.waiting.get_or_insert(count > 0);
                let online = items.iter().filter(|i| i.group != Inbox::Ended).count();
                ui.horizontal(|ui| {
                    for (local, label, detail) in [
                        (
                            false,
                            "This computer",
                            format!("{} panes · 1 local", items.len()),
                        ),
                        (true, "Running", format!("{online} online")),
                    ] {
                        let fill = if self.phone.online_only == local {
                            theme::selected()
                        } else {
                            theme::card()
                        };
                        let r = card(fill)
                            .show(ui, |ui| {
                                ui.set_width(122.);
                                ui.vertical(|ui| {
                                    ui.strong(label);
                                    ui.label(RichText::new(detail).color(theme::muted()).small());
                                });
                            })
                            .response;
                        if ui
                            .interact(r.rect, r.id.with("tile"), Sense::click())
                            .clicked()
                        {
                            self.phone.online_only = local;
                        }
                    }
                });
                ui.add_space(5.);
                ui.columns(2, |cols| {
                    for (col, (flag, label)) in cols.iter_mut().zip([
                        (true, format!("Needs you  {count}")),
                        (false, format!("All panes  {}", items.len())),
                    ]) {
                        if col
                            .add_sized(
                                [col.available_width(), 37.],
                                egui::Button::new(label).selected(waiting == flag),
                            )
                            .clicked()
                        {
                            self.phone.waiting = Some(flag);
                        }
                    }
                });
                ui.add_space(6.);
                let q = self.phone.query.to_lowercase();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut any = false;
                    for space in &self.cfg.spaces {
                        let rows: Vec<_> = items
                            .iter()
                            .filter(|i| {
                                i.target
                                    .split_once('/')
                                    .is_some_and(|(id, _)| id == space.id)
                                    && (!self.phone.online_only || i.group != Inbox::Ended)
                                    && (!waiting || pending(i))
                                    && format!("{} {}", i.name, i.space)
                                        .to_lowercase()
                                        .contains(&q)
                            })
                            .collect();
                        if rows.is_empty() {
                            continue;
                        }
                        any = true;
                        let tint = theme::hex(space.color.as_deref()).unwrap_or(theme::accent());
                        card(theme::card().lerp_to_gamma(tint, 0.1)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.colored_label(tint, "◆");
                                ui.strong(space.display_name());
                                ui.label(if rows.len() == 1 {
                                    "1 pane".to_owned()
                                } else {
                                    format!("{} panes", rows.len())
                                });
                            });
                            for item in rows {
                                let hot = pending(item);
                                let fill = if hot {
                                    theme::card().lerp_to_gamma(theme::failed(), 0.28)
                                } else {
                                    theme::card().lerp_to_gamma(tint, 0.17)
                                };
                                let r = card(fill)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.colored_label(
                                                if hot {
                                                    theme::failed()
                                                } else {
                                                    theme::running()
                                                },
                                                "●",
                                            );
                                            ui.strong(&item.name);
                                        });
                                        ui.add(
                                            egui::Label::new(RichText::new(&item.what).small())
                                                .truncate(),
                                        );
                                        if let Some(sess) =
                                            self.sessions.get(&item.target).filter(|_| hot)
                                        {
                                            ui.label(
                                                RichText::new(sess.recent_text(3))
                                                    .monospace()
                                                    .small(),
                                            );
                                        }
                                    })
                                    .response;
                                if ui
                                    .interact(r.rect, r.id.with(&item.target), Sense::click())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.phone.target = Some(item.target.clone());
                                    self.selected = Some(space.id.clone());
                                    self.tabs
                                        .insert(space.id.clone(), Some(item.target.clone()));
                                }
                            }
                        });
                        ui.add_space(6.);
                    }
                    if !any {
                        ui.label(if !q.is_empty() {
                            "No matches"
                        } else if waiting {
                            "Nothing needs you"
                        } else {
                            "No open panes. Use + for Desktop view."
                        });
                    }
                });
            });
    }
}
