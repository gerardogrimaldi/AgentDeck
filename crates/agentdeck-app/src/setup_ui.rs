//! "Set up your agents": install Claude Code or Codex with their makers' installers and sign
//! in, in a console inside the card. After an install AgentDeck restarts.

use crate::{chrome, glass, terminal, theme, updater, App};
use agentdeck_core::setup::{self, Setup};
use eframe::egui::{self, RichText, Vec2};
use std::time::{Duration, Instant};

/// Seconds to say "not now" before AgentDeck restarts.
const RESTART_IN: u64 = 5;

#[derive(Default)]
pub(crate) struct AgentSetup {
    pub open: bool,
    /// What each agent is, read when the card opens and when a console ends.
    seen: Vec<Seen>,
    run: Option<Run>,
    restart_at: Option<Instant>,
}

struct Seen {
    agent: Setup,
    installed: Option<std::path::PathBuf>,
    login: Option<String>,
}

struct Run {
    agent: Setup,
    install: bool,
    session: terminal::Session,
    /// The console's end has been looked at.
    done: bool,
}

impl AgentSetup {
    pub fn show_card(&mut self) {
        self.open = true;
        self.refresh();
    }

    fn refresh(&mut self) {
        setup::refresh_path();
        self.seen = setup::ALL
            .into_iter()
            .map(|agent| Seen {
                agent,
                installed: agent.installed(),
                login: agent.login(),
            })
            .collect();
    }
}

enum Act {
    Install(Setup),
    SignIn(Setup),
    Stop,
    Restart,
    Later,
    Close,
}

impl App {
    /// Start the installer (or the agent, to sign in) in the card's console.
    fn run_setup(&mut self, agent: Setup, install: bool) {
        let command = if install {
            Some(agent.installer())
        } else {
            agent.starter()
        };
        let Some((program, args)) = command else {
            return;
        };
        let home = setup::home_dir();
        let target = format!("setup/{}", agent.program());
        match terminal::Session::spawn(
            &self.ctx,
            &target,
            &program,
            &args,
            &home,
            Default::default(),
        ) {
            Ok(session) => {
                self.agent_setup.restart_at = None;
                self.agent_setup.run = Some(Run {
                    agent,
                    install,
                    session,
                    done: false,
                });
            }
            Err(e) => self.note(format!("could not start {}: {e:#}", agent.name()), true),
        }
    }

    pub(crate) fn agent_setup_ui(&mut self, ctx: &egui::Context) {
        // an install that ended, whether or not the card is showing
        let ended = self
            .agent_setup
            .run
            .as_ref()
            .filter(|r| !r.done && r.session.exited())
            .map(|r| (r.agent, r.install));
        if let Some((agent, install)) = ended {
            if let Some(r) = &mut self.agent_setup.run {
                r.done = true;
            }
            self.agent_setup.refresh();
            if install && agent.installed().is_some() {
                self.agent_setup.open = true;
                self.agent_setup.restart_at =
                    Some(Instant::now() + Duration::from_secs(RESTART_IN));
            }
        }
        if !self.agent_setup.open {
            return;
        }
        let mut colors = self.theme.colors.terminal.clone();
        if colors
            .background
            .eq_ignore_ascii_case(&self.theme.colors.bg)
        {
            colors.background = theme::to_hex(theme::panel());
        }
        let size = self.theme.font.mono.size;
        let temporary = !self.temp_consoles.is_empty();
        let mut act = None;
        let state = &mut self.agent_setup;
        egui::Modal::new(egui::Id::unique("agentdeck-setup"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(if state.run.is_some() { 720.0 } else { 560.0 });
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Set up your agents")
                            .size(theme::fs(18.0))
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if chrome::close_x(ui).clicked() {
                            act = Some(Act::Close);
                        }
                    });
                });
                ui.label(
                    RichText::new(
                        "Each is installed with its maker's own installer. You sign in yourself, \
                         in your browser.",
                    )
                    .small()
                    .color(theme::muted()),
                );
                ui.add_space(10.0);
                let busy = state.run.as_ref().is_some_and(|r| !r.session.exited());
                for s in &state.seen {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(s.agent.name()).strong());
                        let (text, color) = match (&s.installed, &s.login) {
                            (None, _) => ("not installed".to_string(), theme::muted()),
                            (Some(_), None) => {
                                ("installed, not signed in".to_string(), theme::waiting())
                            }
                            (Some(_), Some(who)) => {
                                (format!("signed in as {who}"), theme::running())
                            }
                        };
                        ui.label(RichText::new(text).small().color(color));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let button = match (&s.installed, &s.login) {
                                (None, _) => Some(("Install", Act::Install(s.agent))),
                                (Some(_), None) => Some(("Sign in", Act::SignIn(s.agent))),
                                _ => None,
                            };
                            if let Some((label, what)) = button {
                                if glass::enabled_action(
                                    ui,
                                    !busy,
                                    egui::Button::new(label),
                                    Some(theme::accent()),
                                )
                                .clicked()
                                {
                                    act = Some(what);
                                }
                            }
                        });
                    });
                    ui.label(
                        RichText::new(s.agent.about())
                            .small()
                            .color(theme::text_dim()),
                    );
                    if s.installed.is_none() {
                        ui.label(RichText::new(s.agent.command()).monospace().small());
                    }
                    ui.add_space(10.0);
                }
                let Some(run) = &mut state.run else {
                    return;
                };
                ui.separator();
                ui.add_space(4.0);
                let area = Vec2::new(ui.available_width(), 300.0);
                ui.allocate_ui(area, |ui| {
                    ui.set_min_size(area);
                    run.session.ui(
                        ui,
                        &colors,
                        size,
                        egui::FontFamily::Monospace,
                        theme::accent(),
                    );
                });
                ui.add_space(8.0);
                if let Some(at) = state.restart_at {
                    let left = at.saturating_duration_since(Instant::now());
                    let mut text = format!(
                        "{} is installed. AgentDeck restarts in {} s; your consoles keep running.",
                        run.agent.name(),
                        left.as_secs_f32().ceil() as u64
                    );
                    if temporary {
                        text.push_str(" Temporary terminals close.");
                    }
                    ui.label(RichText::new(text).color(theme::running()));
                    ui.horizontal(|ui| {
                        if glass::action(
                            ui,
                            egui::Button::new("Restart now"),
                            Some(theme::accent()),
                        )
                        .clicked()
                            || left.is_zero()
                        {
                            act = Some(Act::Restart);
                        }
                        if glass::action(ui, egui::Button::new("Not now"), None).clicked() {
                            act = Some(Act::Later);
                        }
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                } else if run.session.exited() {
                    if run.install && run.agent.installed().is_none() {
                        ui.label(
                            RichText::new(format!(
                                "The installer ended and {} is still not found. Its messages \
                                 are above.",
                                run.agent.program()
                            ))
                            .color(theme::failed()),
                        );
                    }
                    if glass::action(ui, egui::Button::new("Clear"), None).clicked() {
                        act = Some(Act::Stop);
                    }
                } else {
                    let label = if run.install { "Stop" } else { "Done" };
                    if glass::action(ui, egui::Button::new(label), None).clicked() {
                        act = Some(Act::Stop);
                    }
                }
            });
        match act {
            Some(Act::Install(a)) => self.run_setup(a, true),
            Some(Act::SignIn(a)) => self.run_setup(a, false),
            Some(Act::Stop) => {
                self.agent_setup.run = None;
                self.agent_setup.refresh();
            }
            Some(Act::Restart) => {
                self.agent_setup.restart_at = None;
                self.keep_consoles = true;
                self.allow_close = true;
                updater::restart_with(ctx, &["--agent-setup"]);
            }
            Some(Act::Later) => self.agent_setup.restart_at = None,
            // an install goes on with the card closed; its end opens it again
            Some(Act::Close) => {
                self.agent_setup.open = false;
                self.agent_setup.restart_at = None;
                if self.agent_setup.run.as_ref().is_some_and(|r| !r.install) {
                    self.agent_setup.run = None;
                }
            }
            None => {}
        }
    }
}
