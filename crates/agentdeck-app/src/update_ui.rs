//! Updates in the window: the popover that says one is there, installs it and restarts.

use super::*;

impl App {
    /// A key for the current update state worth telling about (None when there is nothing).
    pub(crate) fn update_key(&self) -> Option<String> {
        use updater::State as U;
        match self.updater.state() {
            U::Idle | U::UpToDate | U::Checking => None,
            U::Available(av) => Some(format!("available {}", av.version)),
            U::Installing(..) => Some("installing".into()),
            U::Ready(v) => Some(format!("ready {v}")),
            U::Failed(e) => Some(format!("failed {e}")),
        }
    }

    pub(crate) fn update_pending(&self) -> bool {
        self.update_key().is_some()
    }

    /// Footer text next to the gear: the version, or "Update" to bring the card back.
    pub(crate) fn update_status(&mut self, ui: &mut egui::Ui) {
        use updater::State as U;
        if matches!(self.updater.state(), U::Checking) {
            ui.label(RichText::new("checking…").small().color(theme::muted()));
            return;
        }
        let key = self.update_key();
        if key.is_some() && self.update_dismissed == key {
            let r = ui
                .add(
                    egui::Label::new(RichText::new("Update").small().color(theme::accent()))
                        .sense(Sense::click()),
                )
                .on_hover_text("Show the update");
            if r.clicked() {
                self.update_dismissed = None;
            }
        } else {
            let r = ui
                .add(
                    egui::Label::new(
                        RichText::new(format!("v{}", agentdeck_core::update::CURRENT))
                            .small()
                            .color(theme::muted()),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_text("What's new, and updates");
            if r.clicked() {
                self.whats_new.open = true;
            }
        }
    }

    /// Floating card over the footer while an update is available / installing / ready.
    /// A click anywhere else hides it (the footer then shows "Update" to bring it back).
    pub(crate) fn update_popover(&mut self, ctx: &egui::Context, anchor: egui::Pos2) {
        use updater::State as U;
        let Some(key) = self.update_key() else {
            self.update_dismissed = None;
            return;
        };
        if self.update_dismissed.as_ref() == Some(&key) {
            return;
        }
        let state = self.updater.state();
        let inside = self.sessions.values().filter(|s| !s.exited()).count();
        let mut action: Option<UpdateAct> = None;
        let area = egui::Area::new(egui::Id::unique("update-popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::card())
                    .corner_radius(theme::radius())
                    .inner_margin(egui::Margin::same(theme::m(16.0)))
                    .show(ui, |ui| {
                        ui.set_width(220.0);
                        match &state {
                            U::Available(av) => {
                                ui.label(RichText::new("Update available").strong());
                                ui.label(
                                    RichText::new(format!(
                                        "Version {} is ready to install. You have {}.",
                                        av.version,
                                        agentdeck_core::update::CURRENT
                                    ))
                                    .small()
                                    .color(theme::muted()),
                                );
                                ui.add_space(6.0);
                                if crate::glass::action(
ui,
egui::Button::new(
                                            RichText::new(format!("Install v{}", av.version)).strong(),
                                        ).fill(theme::darken(theme::accent())),
Some(crate::theme::accent()),
)
                                    .on_hover_text(format!("Release notes: {}", av.page))
                                    .clicked()
                                {
                                    action = Some(UpdateAct::Install);
                                }
                                if crate::kit::small_button(ui, "What's new").clicked() {
                                    action = Some(UpdateAct::WhatsNew);
                                }
                            }
                            U::Installing(done, total) => {
                                ui.label(RichText::new("Updating").strong());
                                let pct = if *total > 0 {
                                    *done as f32 / *total as f32
                                } else {
                                    0.0
                                };
                                ui.add(egui::ProgressBar::new(pct).show_percentage());
                            }
                            U::Ready(v) => {
                                ui.label(RichText::new(format!("Version {v} installed")).strong());
                                ui.label(
                                    RichText::new(if inside > 0 {
                                        format!(
                                            "Restart to use it. {inside} terminal(s) in the window will end."
                                        )
                                    } else {
                                        "Restart to use it.".to_string()
                                    })
                                    .small()
                                    .color(theme::muted()),
                                );
                                ui.add_space(6.0);
                                if crate::glass::action(
                                    ui,
                                    egui::Button::new(RichText::new("Restart to update").strong()).fill(theme::darken(theme::running())),
                                    Some(crate::theme::running()),
                                )
                                    .clicked()
                                {
                                    action = Some(UpdateAct::Restart);
                                }
                            }
                            U::Failed(e) => {
                                ui.label(RichText::new("Update failed").strong().color(theme::failed()));
                                ui.label(RichText::new(e).small().color(theme::muted()));
                                ui.add_space(6.0);
                                if crate::glass::action(ui, egui::Button::new("Retry"), None).clicked() {
                                    action = Some(UpdateAct::Retry);
                                }
                            }
                            _ => {}
                        }
                    });
            });
        // a press anywhere outside the card hides it
        let rect = area.response.rect;
        let outside = area.response.clicked_elsewhere()
            || ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p))
            });
        match action {
            Some(UpdateAct::Install) => self.updater.install(ctx),
            Some(UpdateAct::Restart) => {
                if self.sessions.values().any(|s| s.is_hosted() && !s.exited()) {
                    self.restart_dialog = true;
                } else {
                    self.allow_close = true;
                    updater::restart(ctx);
                }
            }
            Some(UpdateAct::Retry) => self.updater.check(ctx, false),
            Some(UpdateAct::WhatsNew) => self.whats_new.open = true,
            None => {
                if outside {
                    self.update_dismissed = Some(key);
                }
            }
        }
    }
}
