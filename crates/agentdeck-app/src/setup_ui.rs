//! "Set up your agents": install a coding agent the way its maker documents and sign in, in a
//! console inside the card. After an install AgentDeck restarts.

use crate::kit::{GlassCombo, GlassUi};
use crate::{chrome, glass, terminal, theme, updater, App};
use agentdeck_core::setup::{self, Method, Setup, SignIn};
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
    /// Installed while something was being edited: the restart waits to be asked for.
    restart_held: bool,
    /// The way of installing picked for an agent (else its first).
    picked: std::collections::HashMap<&'static str, usize>,
}

struct Seen {
    agent: Setup,
    installed: bool,
    login: Option<String>,
    methods: Vec<Method>,
}

struct Run {
    agent: Setup,
    install: bool,
    hint: &'static str,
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
                installed: agent.installed().is_some(),
                login: agent.login(),
                methods: agent.methods(),
            })
            .collect();
    }
}

enum Act {
    Install(Setup, &'static str),
    SignIn(Setup, SignIn),
    Accounts,
    Stop,
    Restart,
    Later,
    Close,
}

/// One agent: logo, name and state, its buttons at the right, and what installing runs.
fn row(
    ui: &mut egui::Ui,
    s: &Seen,
    picked: &mut std::collections::HashMap<&'static str, usize>,
    busy: bool,
    act: &mut Option<Act>,
) {
    let agent = s.agent;
    ui.horizontal(|ui| {
        crate::logos::show(ui, agent, 30.0);
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(agent.name()).strong());
                let (text, color) = match (&s.login, s.installed) {
                    (_, false) => ("not installed".to_string(), theme::muted()),
                    (Some(who), _) => (format!("signed in as {who}"), theme::running()),
                    (None, _) if agent.knows_login() => {
                        ("installed, not signed in".to_string(), theme::waiting())
                    }
                    (None, _) => ("installed".to_string(), theme::running()),
                };
                ui.label(RichText::new(text).small().color(color));
            });
            ui.label(
                RichText::new(agent.about())
                    .small()
                    .color(theme::text_dim()),
            );
            // what Install would run, under its agent
            if !s.installed {
                let at = picked.get(agent.program()).copied().unwrap_or(0);
                if let Some(m) = s.methods.get(at).or(s.methods.first()) {
                    ui.label(
                        RichText::new(m.command)
                            .monospace()
                            .small()
                            .color(theme::muted()),
                    );
                }
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if s.installed {
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt(("sign-in", agent.program()))
                        .selected_text(match agent {
                            Setup::Ollama => "Use it",
                            _ if s.login.is_some() => "Account",
                            _ => "Sign in",
                        })
                        .width(150.0)
                        .show_glass(ui, |ui| {
                            for how in agent.sign_ins() {
                                if ui.pick(false, how.name).clicked() {
                                    *act = Some(Act::SignIn(agent, how));
                                }
                            }
                            // a work and a personal login side by side
                            if matches!(agent, Setup::Claude | Setup::Codex)
                                && ui.pick(false, "Add another account…").clicked()
                            {
                                *act = Some(Act::Accounts);
                            }
                        });
                });
                return;
            }
            let at = picked.get(agent.program()).copied().unwrap_or(0);
            let Some(method) = s.methods.get(at).or(s.methods.first()) else {
                if let Some(need) = agent.missing() {
                    ui.label(
                        RichText::new(format!("needs {need} first"))
                            .small()
                            .color(theme::waiting()),
                    );
                }
                return;
            };
            if glass::enabled_action(
                ui,
                !busy,
                egui::Button::new("Install"),
                Some(theme::accent()),
            )
            .clicked()
            {
                *act = Some(Act::Install(agent, method.command));
            }
            if s.methods.len() > 1 {
                egui::ComboBox::from_id_salt(("method", agent.program()))
                    .selected_text(method.name)
                    .width(150.0)
                    .show_glass(ui, |ui| {
                        for (i, m) in s.methods.iter().enumerate() {
                            if ui.pick(i == at, m.name).clicked() {
                                picked.insert(agent.program(), i);
                            }
                        }
                    });
            }
        });
    });
    ui.add_space(12.0);
}

impl App {
    /// Start the installer (or the agent, to sign in) in the card's console.
    fn run_setup(
        &mut self,
        agent: Setup,
        command: Option<(std::path::PathBuf, Vec<String>)>,
        install: bool,
        hint: &'static str,
    ) {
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
                self.agent_setup.restart_held = false;
                self.agent_setup.run = Some(Run {
                    agent,
                    install,
                    hint,
                    session,
                    done: false,
                });
            }
            Err(e) => self.note(format!("could not start {}: {e:#}", agent.name()), true),
        }
    }

    /// The command line (or an agent through it) asked to install an agent or to sign in.
    pub(crate) fn agent_setup_asked(
        &mut self,
        agent: &str,
        method: Option<&str>,
        sign_in: Option<usize>,
    ) {
        let Some(agent) = Setup::by_program(agent) else {
            return;
        };
        self.agent_setup.show_card();
        // one console at a time: what runs there is left alone
        if self
            .agent_setup
            .run
            .as_ref()
            .is_some_and(|r| !r.session.exited())
        {
            self.note(
                "finish what is running in the setup card first".into(),
                true,
            );
            return;
        }
        match sign_in {
            Some(i) => {
                if let Some(how) = agent.sign_ins().get(i).copied() {
                    self.run_setup(agent, agent.starter(&how), false, how.hint);
                }
            }
            None => {
                let methods = agent.methods();
                let found = match method {
                    Some(name) => methods.iter().find(|m| m.name == name),
                    None => methods.first(),
                };
                if let Some(m) = found {
                    self.run_setup(agent, Some(Setup::installer(m.command)), true, "");
                }
            }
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
            if install {
                // shown however it ended: a failure must not pass unnoticed
                self.agent_setup.open = true;
                if agent.installed().is_some() {
                    // a countdown would throw away what is being edited
                    let editing =
                        self.editor.is_some() || self.settings.open || self.machines.editing();
                    self.agent_setup.restart_held = editing;
                    self.agent_setup.restart_at =
                        (!editing).then(|| Instant::now() + Duration::from_secs(RESTART_IN));
                }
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
        let modal = egui::Modal::new(egui::Id::unique("agentdeck-setup"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(720.0);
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
                        "Each is installed the way its maker documents. You sign in yourself; \
                         AgentDeck never sees your password.",
                    )
                    .small()
                    .color(theme::muted()),
                );
                ui.add_space(10.0);
                let busy = state.run.as_ref().is_some_and(|r| !r.session.exited());
                // while a console runs, only its agent's row: the console needs the room
                let only = state.run.as_ref().map(|r| r.agent);
                let height = (ui.ctx().content_rect().height() - 220.0).max(200.0);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height)
                    .show(ui, |ui| {
                        for s in &state.seen {
                            if only.is_none_or(|a| a == s.agent) {
                                row(ui, s, &mut state.picked, busy, &mut act);
                            }
                        }
                    });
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
                if !run.hint.is_empty() {
                    ui.label(RichText::new(run.hint).color(theme::waiting()));
                }
                ui.add_space(8.0);
                if state.restart_at.is_some() || state.restart_held {
                    let left = state
                        .restart_at
                        .map(|at| at.saturating_duration_since(Instant::now()));
                    let mut text = match left {
                        Some(left) => format!(
                            "{} is installed. AgentDeck restarts in {} s; your consoles keep \
                             running.",
                            run.agent.name(),
                            left.as_secs_f32().ceil() as u64
                        ),
                        None => format!(
                            "{} is installed. Save what you are editing, then restart AgentDeck; \
                             your consoles keep running.",
                            run.agent.name()
                        ),
                    };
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
                            || left.is_some_and(|l| l.is_zero())
                        {
                            act = Some(Act::Restart);
                        }
                        if glass::action(ui, egui::Button::new("Not now"), None).clicked() {
                            act = Some(Act::Later);
                        }
                    });
                    if left.is_some() {
                        ui.ctx().request_repaint_after(Duration::from_millis(200));
                    }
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
        // (with a console in the card, Escape is that console's)
        if act.is_none() && self.agent_setup.run.is_none() && modal.should_close() {
            act = Some(Act::Close);
        }
        match act {
            Some(Act::Install(a, command)) => {
                self.run_setup(a, Some(Setup::installer(command)), true, "")
            }
            Some(Act::SignIn(a, how)) => self.run_setup(a, a.starter(&how), false, how.hint),
            Some(Act::Accounts) => {
                self.agent_setup.open = false;
                self.agent_setup.run = None;
                let st = self.cfg.settings.clone();
                self.settings.open(&st);
                self.settings
                    .set_accounts(agentdeck_core::accounts::list(&self.cfg));
            }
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
            Some(Act::Later) => {
                self.agent_setup.restart_at = None;
                self.agent_setup.restart_held = false;
            }
            // an install goes on with the card closed; its end opens it again
            Some(Act::Close) => {
                self.agent_setup.open = false;
                self.agent_setup.restart_at = None;
                self.agent_setup.restart_held = false;
                if self.agent_setup.run.as_ref().is_some_and(|r| !r.install) {
                    self.agent_setup.run = None;
                }
            }
            None => {}
        }
    }
}
