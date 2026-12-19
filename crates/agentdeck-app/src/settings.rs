//! Settings window: app startup and defaults.

use crate::theme;
use agentdeck_core::util::parse_duration;
use agentdeck_core::*;
use eframe::egui::{self, RichText};

#[derive(Default)]
pub struct SettingsWindow {
    pub open: bool,
    draft: Option<Settings>,
    error: Option<String>,
}

pub enum Outcome {
    None,
    Save(Settings),
}

impl SettingsWindow {
    pub fn open(&mut self, current: &Settings) {
        self.open = true;
        self.draft = Some(current.clone());
        self.error = None;
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let Some(d) = self.draft.as_mut() else {
            return Outcome::None;
        };
        let mut outcome = Outcome::None;
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-settings")).frame(crate::theme::modal_frame()).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").size(crate::theme::fs(18.0)).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::chrome::close_x(ui).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(8.0);

            ui.label(RichText::new("STARTUP").small().color(theme::muted()));
            ui.add_space(4.0);
            let st = &mut d.startup;
            if agentdeck_core::packaged::is_packaged() {
                ui.horizontal(|ui| {
                    ui.label("Launch AgentDeck when I log in to Windows:");
                    if ui.link("Windows Settings > Apps > Startup").clicked() {
                        let _ = std::process::Command::new("explorer.exe")
                            .arg("ms-settings:startupapps")
                            .spawn();
                    }
                });
            } else {
                ui.checkbox(
                    &mut st.launch_with_windows,
                    "Launch AgentDeck when I log in to Windows",
                );
            }
            ui.checkbox(&mut st.start_minimized, "Start minimized");
            ui.checkbox(
                &mut st.close_to_tray,
                "Closing the window hides AgentDeck to the tray (Quit is in the tray menu)",
            );
            egui::Grid::new("startup-grid")
                .num_columns(2)
                .spacing([20.0, 12.0])
                .show(ui, |ui| {
                    ui.label("When AgentDeck opens");
                    egui::ComboBox::from_id_salt("on-start")
                        .selected_text(match st.on_app_start {
                            OnAppStart::Nothing => "start nothing",
                            OnAppStart::Autostart => "start autostart spaces",
                            OnAppStart::Restore => "restore what was running",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut st.on_app_start,
                                OnAppStart::Nothing,
                                "start nothing",
                            );
                            ui.selectable_value(
                                &mut st.on_app_start,
                                OnAppStart::Autostart,
                                "start autostart spaces",
                            );
                            ui.selectable_value(
                                &mut st.on_app_start,
                                OnAppStart::Restore,
                                "restore what was running",
                            );
                        });
                    ui.end_row();

                    ui.label("When AgentDeck closes");
                    egui::ComboBox::from_id_salt("on-close")
                        .selected_text(match st.on_app_close {
                            OnAppClose::KeepRunning => "keep everything running",
                            OnAppClose::StopAll => "stop everything",
                            OnAppClose::Ask => "ask",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut st.on_app_close, OnAppClose::Ask, "ask");
                            ui.selectable_value(
                                &mut st.on_app_close,
                                OnAppClose::KeepRunning,
                                "keep everything running",
                            );
                            ui.selectable_value(
                                &mut st.on_app_close,
                                OnAppClose::StopAll,
                                "stop everything",
                            );
                        });
                    ui.end_row();

                    ui.label("Wait before starting");
                    ui.add(
                        egui::TextEdit::singleline(&mut st.startup_delay)
                            .desired_width(80.0)
                            .hint_text("0s"),
                    );
                    ui.end_row();
                });

            ui.add_space(20.0);
            ui.label(RichText::new("CONSOLES").small().color(theme::muted()));
            ui.add_space(4.0);
            ui.checkbox(
                &mut d.background_consoles,
                "Keep consoles in a background process (they outlive the window)",
            );
            ui.label(
                RichText::new("They keep running through an update, and when AgentDeck closes keeping them; after a restart of the PC they open again. Applies to consoles started after the change.")
                    .small()
                    .color(theme::muted()),
            );
            ui.checkbox(
                &mut d.ctrl_wheel_zoom,
                "Ctrl + mouse wheel makes a console's text bigger or smaller",
            );
            ui.checkbox(
                &mut d.bottom_bar,
                "Bottom bar: the tab in front (model, context, tokens, cost), git and this PC",
            );
            if d.bottom_bar {
                ui.indent("bar-parts", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let b = &mut d.bar;
                        ui.checkbox(&mut b.context, "context");
                        ui.checkbox(&mut b.tokens, "tokens");
                        ui.checkbox(&mut b.dollars, "dollars")
                            .on_hover_text("Off = tokens only (on a subscription there is nothing to pay per token)");
                        ui.checkbox(&mut b.plan, "plan use")
                            .on_hover_text("The plan limits the agent reports (Codex: 5 hours and week)");
                        ui.checkbox(&mut b.git, "git");
                        ui.checkbox(&mut b.waiting, "needs you");
                        ui.checkbox(&mut b.today, "today");
                        ui.checkbox(&mut b.load, "CPU / memory");
                    });
                });
            }
            ui.checkbox(
                &mut d.open_files_in_vscode,
                if crate::terminal::vscode().is_some() {
                    "Ctrl+click on a file opens it in VS Code, at its line"
                } else {
                    "Ctrl+click on a file opens it in VS Code, at its line (VS Code not found: the default app is used)"
                },
            );

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Show / hide from anywhere");
                ui.add(
                    egui::TextEdit::singleline(&mut d.hotkey)
                        .hint_text("none")
                        .desired_width(140.0),
                );
            })
            .response
            .on_hover_text("A key combination like ctrl+alt+space, ctrl+alt+a or win+shift+f5. Empty = none.");
            if !d.hotkey.trim().is_empty() && crate::notify::parse_hotkey(&d.hotkey).is_none() {
                ui.label(
                    RichText::new("Not a key combination (needs ctrl, alt, shift or win plus one key)")
                        .small()
                        .color(theme::failed()),
                );
            }
            ui.add_space(20.0);
            ui.label(RichText::new("UPDATES").small().color(theme::muted()));
            ui.add_space(4.0);
            if agentdeck_core::packaged::is_packaged() {
                ui.label(
                    RichText::new(format!(
                        "You have v{}. This copy comes from the Microsoft Store, which installs updates.",
                        agentdeck_core::update::CURRENT
                    ))
                    .small()
                    .color(theme::muted()),
                );
            } else {
            ui.checkbox(&mut d.updates.check_on_start, "Look for a new version when AgentDeck opens (once a day)");
            ui.checkbox(&mut d.updates.auto_install, "Install it automatically (used after the next restart)");
            ui.label(
                RichText::new(format!(
                    "You have v{}. Updates come from GitHub Releases and are verified (SHA-256) before installing.",
                    agentdeck_core::update::CURRENT
                ))
                .small()
                .color(theme::muted()),
            );
            }

            ui.add_space(20.0);
            ui.label(RichText::new("DEFAULTS").small().color(theme::muted()));
            ui.add_space(4.0);
            egui::Grid::new("defaults-grid")
                .num_columns(2)
                .spacing([20.0, 12.0])
                .show(ui, |ui| {
                    ui.label("Shell for console panes");
                    egui::ComboBox::from_id_salt("shell")
                        .selected_text(d.default_shell.clone())
                        .show_ui(ui, |ui| {
                            for s in ["powershell", "pwsh", "cmd", "bash"] {
                                ui.selectable_value(&mut d.default_shell, s.to_string(), s);
                            }
                        });
                    ui.end_row();
                });

            if let Some(e) = &self.error {
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(theme::failed()));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Save").strong())
                            .fill(crate::theme::accent().gamma_multiply(0.5)),
                    )
                    .clicked()
                {
                    match parse_duration(&d.startup.startup_delay) {
                        Ok(_) => {
                            outcome = Outcome::Save(d.clone());
                            close = true;
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if close || resp.should_close() {
            self.open = false;
            self.draft = None;
        }
        outcome
    }
}
