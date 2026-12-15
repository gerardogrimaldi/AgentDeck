//! AgentDeck window (milestone 2): spaces sidebar, pane cards with live status,
//! start/stop, autostart toggles, Ctrl+K command palette, live reload of the config.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod palette;
mod settings;
mod theme;

use agentdeck_core::launch;
use agentdeck_core::live::{Live, PaneLive, State};
use agentdeck_core::*;
use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("AgentDeck")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };
    eframe::run_native(
        "AgentDeck",
        options,
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))),
    )
}

pub struct App {
    home: Option<Home>,
    cfg: Config,
    load_error: Option<String>,
    config_mtime: Option<SystemTime>,
    last_file_check: Instant,

    live: Option<Live>,
    running: BTreeMap<String, PaneLive>,
    last_scan: Instant,

    selected: Option<String>,
    search: String,
    palette: palette::Palette,
    message: Option<(String, bool, Instant)>,
    cli: Option<PathBuf>,

    settings: settings::SettingsWindow,
    /// When to run app-level autostart (after settings.startup.startup_delay).
    pending_autostart: Option<Instant>,
    /// What was running last time (read before the first scan overwrites it).
    restore_targets: Vec<String>,
    close_dialog: bool,
    allow_close: bool,
}

impl App {
    fn new(ctx: &egui::Context) -> App {
        theme::apply(ctx);
        let (home, err) = match Home::locate() {
            Ok(h) => (Some(h), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let mut app = App {
            home,
            cfg: Config::default(),
            load_error: err,
            config_mtime: None,
            last_file_check: Instant::now() - Duration::from_secs(10),
            live: Live::new().ok(),
            running: BTreeMap::new(),
            last_scan: Instant::now() - Duration::from_secs(10),
            selected: None,
            search: String::new(),
            palette: palette::Palette::default(),
            message: None,
            cli: launch::cli_exe(),
            settings: settings::SettingsWindow::default(),
            pending_autostart: None,
            restore_targets: Vec::new(),
            close_dialog: false,
            allow_close: false,
        };
        if let Some(h) = &app.home {
            if let Err(e) = h.ensure() {
                app.load_error = Some(format!("{e:#}"));
            }
        }
        app.reload();
        if let Some(h) = &app.home {
            app.restore_targets = h.load_running();
        }
        let st = app.cfg.settings.startup.clone();
        let delay = util::parse_duration(&st.startup_delay).unwrap_or_default();
        app.pending_autostart = Some(Instant::now() + delay);
        if let Ok(exe) = std::env::current_exe() {
            if let Err(e) = autostart::sync_launch_with_windows(st.launch_with_windows, &exe) {
                app.note(format!("launch with Windows: {e:#}"), true);
            }
        }
        let from_login = std::env::args().any(|a| a == "--startup");
        if from_login && st.start_minimized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        app
    }

    /// App-level autostart, once, after the configured delay.
    fn run_autostart(&mut self) {
        match self.cfg.settings.startup.on_app_start {
            OnAppStart::Nothing => {}
            OnAppStart::Restore => {
                let targets = std::mem::take(&mut self.restore_targets);
                for t in &targets {
                    let exists = t
                        .split_once('/')
                        .is_some_and(|(s, p)| self.cfg.space(s).and_then(|s| s.pane(p)).is_some());
                    if exists {
                        self.start(t, false);
                    }
                }
                if !targets.is_empty() {
                    self.note(format!("restored {} pane(s)", targets.len()), false);
                }
            }
            OnAppStart::Autostart => {
                let mut skipped = Vec::new();
                for d in autostart::plan(&self.cfg) {
                    if d.start {
                        self.start(&d.space, true);
                    } else {
                        skipped.push(format!("{} ({})", d.space, d.reason));
                    }
                }
                if !skipped.is_empty() {
                    self.note(format!("not autostarted: {}", skipped.join(", ")), false);
                }
            }
        }
    }

    // ------------------------------------------------------------ data

    fn reload(&mut self) {
        let Some(h) = &self.home else { return };
        self.config_mtime = std::fs::metadata(h.config_path())
            .and_then(|m| m.modified())
            .ok();
        match h.load() {
            Ok(c) => {
                self.cfg = c;
                self.load_error = None;
            }
            Err(e) => self.load_error = Some(format!("{e:#}")),
        }
        if self
            .selected
            .as_ref()
            .is_none_or(|s| self.cfg.space(s).is_none())
        {
            self.selected = self.cfg.spaces.first().map(|s| s.id.clone());
        }
    }

    /// Reload when the file changed on disk (CLI, AI, editor) — checked once a second.
    fn watch_file(&mut self) {
        if self.last_file_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_file_check = Instant::now();
        let Some(h) = &self.home else { return };
        let m = std::fs::metadata(h.config_path())
            .and_then(|m| m.modified())
            .ok();
        if m != self.config_mtime {
            self.reload();
            self.note("config reloaded", false);
        }
    }

    fn scan(&mut self, force: bool) {
        if !force && self.last_scan.elapsed() < Duration::from_millis(1500) {
            return;
        }
        self.last_scan = Instant::now();
        if let Some(l) = &mut self.live {
            self.running = l.scan();
            // remember for on_app_start = "restore" (not before restore has run)
            if self.pending_autostart.is_none() {
                if let Some(h) = &self.home {
                    let keys: Vec<String> = self.running.keys().cloned().collect();
                    let _ = h.save_running(&keys);
                }
            }
        }
    }

    fn note(&mut self, msg: impl Into<String>, error: bool) {
        self.message = Some((msg.into(), error, Instant::now()));
    }

    /// Change the config and save it (validated + backed up by core).
    fn edit(&mut self, f: impl FnOnce(&mut Config)) {
        let Some(h) = self.home.clone() else { return };
        let mut c = self.cfg.clone();
        f(&mut c);
        match h.save(&c) {
            Ok(()) => {
                self.cfg = c;
                self.config_mtime = std::fs::metadata(h.config_path())
                    .and_then(|m| m.modified())
                    .ok();
            }
            Err(e) => self.note(format!("not saved: {e:#}"), true),
        }
    }

    pub fn start(&mut self, target: &str, autostart_only: bool) {
        let Ok(t) = target.parse::<Target>() else {
            return;
        };
        let Some(exe) = self.cli.clone() else {
            self.note(
                "agentdeck.exe (the CLI) was not found next to the app or on PATH",
                true,
            );
            return;
        };
        self.scan(true);
        let running: HashSet<String> = self.running.keys().cloned().collect();
        match launch::start(&self.cfg, &t, autostart_only, true, &running, &exe, false) {
            Ok(w) if w.is_empty() => self.note(format!("{target}: already running"), false),
            Ok(w) => {
                let n: usize = w.iter().map(|w| w.panes.len()).sum();
                self.note(format!("started {n} pane(s) of {target}"), false);
            }
            Err(e) => self.note(format!("{e:#}"), true),
        }
        self.last_scan = Instant::now() - Duration::from_millis(1000); // rescan soon
    }

    pub fn stop(&mut self, target: &str) {
        let n = match &mut self.live {
            Some(l) if target.contains('/') => l.stop(target),
            Some(l) => l.stop_space(Some(target)),
            None => 0,
        };
        self.note(format!("stopped {target} ({n} process(es))"), false);
        self.scan(true);
    }

    pub fn open_folder(&mut self) {
        if let Some(h) = &self.home {
            let _ = std::process::Command::new("explorer").arg(&h.dir).spawn();
        }
    }

    pub fn select(&mut self, space: &str) {
        self.selected = Some(space.to_string());
    }

    fn state_of(&self, target: &str) -> Option<State> {
        self.running.get(target).map(|l| l.state)
    }

    // ------------------------------------------------------------ ui

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("AgentDeck").size(18.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("⚙").on_hover_text("Settings").clicked() {
                    let st = self.cfg.settings.clone();
                    self.settings.open(&st);
                }
                if ui
                    .small_button("Ctrl+K")
                    .on_hover_text("Command palette (Ctrl+K)")
                    .clicked()
                {
                    self.palette.open();
                }
            });
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("🔍 filter spaces…")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(8.0);
        ui.label(RichText::new("SPACES").small().color(theme::MUTED));
        ui.add_space(2.0);

        let q = self.search.to_lowercase();
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for s in &self.cfg.spaces {
                    let hay = format!("{} {} {}", s.id, s.display_name(), s.tags.join(" "))
                        .to_lowercase();
                    if !q.is_empty() && !palette::fuzzy(&q, &hay) {
                        continue;
                    }
                    let live = s
                        .panes
                        .iter()
                        .filter(|p| self.running.contains_key(&format!("{}/{}", s.id, p.id)))
                        .count();
                    let selected = self.selected.as_deref() == Some(s.id.as_str());
                    let color = theme::hex(s.color.as_deref()).unwrap_or(theme::ACCENT);
                    let (rect, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
                    if selected || resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            6.0,
                            if selected {
                                theme::SELECTED
                            } else {
                                theme::HOVER
                            },
                        );
                    }
                    let p = ui.painter();
                    p.circle_filled(rect.left_center() + Vec2::new(14.0, 0.0), 5.0, color);
                    p.text(
                        rect.left_center() + Vec2::new(28.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        s.display_name(),
                        egui::FontId::proportional(14.0),
                        theme::TEXT,
                    );
                    let badge = if live > 0 {
                        format!("{live}/{}", s.panes.len())
                    } else {
                        s.panes.len().to_string()
                    };
                    p.text(
                        rect.right_center() - Vec2::new(10.0, 0.0),
                        egui::Align2::RIGHT_CENTER,
                        badge,
                        egui::FontId::proportional(12.0),
                        if live > 0 {
                            theme::RUNNING
                        } else {
                            theme::MUTED
                        },
                    );
                    if resp.clicked() {
                        clicked = Some(s.id.clone());
                    }
                    resp.on_hover_text(s.folder.clone().unwrap_or_default());
                }
                if self.cfg.spaces.is_empty() {
                    ui.label(
                        RichText::new(
                            "No spaces yet.\nAdd one with the CLI:\nagentdeck space add <id>",
                        )
                        .color(theme::MUTED),
                    );
                }
            });
        if let Some(c) = clicked {
            self.selected = Some(c);
        }
    }

    fn space_view(&mut self, ui: &mut egui::Ui) {
        let Some(sid) = self.selected.clone() else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Select or create a space").color(theme::MUTED))
            });
            return;
        };
        let Some(space) = self.cfg.space(&sid).cloned() else {
            return;
        };
        let color = theme::hex(space.color.as_deref()).unwrap_or(theme::ACCENT);

        // header
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(6.0, 40.0), Sense::hover());
            ui.painter().rect_filled(r, 3.0, color);
            ui.vertical(|ui| {
                ui.label(RichText::new(space.display_name()).size(22.0).strong());
                ui.label(
                    RichText::new(space.folder.clone().unwrap_or_else(|| "~".into()))
                        .color(theme::MUTED)
                        .small(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("■ Stop all").clicked() {
                    self.stop(&sid);
                }
                if ui
                    .button("▸ Autostart panes")
                    .on_hover_text("Start only panes marked autostart")
                    .clicked()
                {
                    self.start(&sid, true);
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("▸ Start space").strong())
                            .fill(theme::darken(color)),
                    )
                    .clicked()
                {
                    self.start(&sid, false);
                }
                let mut auto = space.startup.autostart;
                if ui
                    .checkbox(&mut auto, "autostart")
                    .on_hover_text("Start this space when AgentDeck starts")
                    .changed()
                {
                    let id = sid.clone();
                    self.edit(|c| {
                        if let Some(s) = c.space_mut(&id) {
                            s.startup.autostart = auto;
                        }
                    });
                }
            });
        });
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for pane in &space.panes {
                    self.pane_card(ui, &space, pane, color);
                    ui.add_space(8.0);
                }
                if space.panes.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "No panes. Add one: agentdeck pane add {sid} <id> --command \"…\""
                        ))
                        .color(theme::MUTED),
                    );
                }
            });
    }

    fn pane_card(&mut self, ui: &mut egui::Ui, space: &Space, pane: &Pane, space_color: Color32) {
        let target = format!("{}/{}", space.id, pane.id);
        let color = theme::hex(pane.color.as_deref()).unwrap_or(space_color);
        let state = self.state_of(&target);
        let what = match (&pane.agent, &pane.command) {
            (Some(a), _) => {
                let mut s = format!("{:?}", a.kind).to_lowercase();
                if let Some(m) = &a.model {
                    s += &format!(" · {m}");
                }
                if let Some(r) = &a.resume {
                    s += &format!(" · resume {}", short(r));
                }
                s
            }
            (None, Some(c)) => c.join(" "),
            _ => format!("shell ({})", self.cfg.settings.default_shell),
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

        egui::Frame::new()
            .fill(theme::CARD)
            .corner_radius(8.0)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .stroke(egui::Stroke::new(
                1.0,
                if state.is_some() {
                    theme::darken(color)
                } else {
                    theme::BORDER
                },
            ))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (dot, tip) = match state {
                        Some(State::Running) => (theme::RUNNING, "running"),
                        Some(State::Waiting) => (
                            theme::WAITING,
                            "waiting (delay, dependencies, restart) or showing an error",
                        ),
                        None => (theme::STOPPED, "stopped"),
                    };
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 5.0, dot);
                    resp.on_hover_text(tip);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(4.0, 18.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, color);
                    ui.label(RichText::new(pane.display_name()).strong().size(15.0));
                    ui.label(
                        RichText::new(format!("{:?}", pane.kind).to_lowercase())
                            .small()
                            .color(theme::MUTED),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if state.is_some() {
                            if ui
                                .button("■")
                                .on_hover_text("Stop (and its programs)")
                                .clicked()
                            {
                                self.stop(&target);
                            }
                        } else if ui
                            .button("▸")
                            .on_hover_text("Start (with what it depends on)")
                            .clicked()
                        {
                            self.start(&target, false);
                        }
                        let mut auto = pane.startup.autostart;
                        if ui.checkbox(&mut auto, "autostart").changed() {
                            let (s, p) = (space.id.clone(), pane.id.clone());
                            self.edit(|c| {
                                if let Some(x) = c
                                    .space_mut(&s)
                                    .and_then(|s| s.panes.iter_mut().find(|x| x.id == p))
                                {
                                    x.startup.autostart = auto;
                                }
                            });
                        }
                    });
                });
                ui.label(RichText::new(what).monospace().color(theme::TEXT_DIM));
                if !facts.is_empty() {
                    ui.label(
                        RichText::new(facts.join("  ·  "))
                            .small()
                            .color(theme::MUTED),
                    );
                }
                if let Some(l) = self.running.get(&target) {
                    ui.label(
                        RichText::new(format!(
                            "supervisor pid {} · programs {:?}",
                            l.supervisor_pid, l.child_pids
                        ))
                        .small()
                        .color(theme::MUTED),
                    );
                }
            });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let running = self
                .running
                .values()
                .filter(|l| l.state == State::Running)
                .count();
            ui.label(
                RichText::new(format!("● {running} running")).color(if running > 0 {
                    theme::RUNNING
                } else {
                    theme::MUTED
                }),
            );
            ui.separator();
            if let Some(h) = &self.home {
                let txt = h.config_path().display().to_string();
                if ui
                    .link(RichText::new(txt).small())
                    .on_hover_text("Open the config folder")
                    .clicked()
                {
                    self.open_folder();
                }
            }
            if let Some((m, err, at)) = &self.message {
                if at.elapsed() < Duration::from_secs(8) {
                    ui.separator();
                    ui.label(RichText::new(m).color(if *err {
                        theme::FAILED
                    } else {
                        theme::TEXT_DIM
                    }));
                }
            }
        });
    }
}

fn short(s: &str) -> String {
    if s.len() > 12 {
        format!("{}…", &s[..8])
    } else {
        s.to_string()
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.watch_file();
        if self.pending_autostart.is_some_and(|t| Instant::now() >= t) {
            self.pending_autostart = None;
            self.run_autostart();
        }
        self.scan(false);
        ui.ctx().request_repaint_after(Duration::from_millis(1000));
        self.handle_close(ui.ctx());

        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K)) {
            self.palette.toggle();
        }

        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_ALT)
                    .inner_margin(egui::Margin::symmetric(10, 5)),
            )
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("spaces")
            .resizable(true)
            .default_size(250.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_ALT)
                    .inner_margin(egui::Margin::symmetric(10, 4)),
            )
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::symmetric(18, 4)))
            .show(ui, |ui| {
                if let Some(e) = self.load_error.clone() {
                    egui::Frame::new().fill(theme::darken(theme::FAILED)).corner_radius(6.0).inner_margin(10).show(ui, |ui| {
                        ui.label(RichText::new("The config file has a problem — showing the last good version.").strong());
                        ui.label(RichText::new(e).monospace().small());
                    });
                }
                self.space_view(ui);
            });

        if self.palette.is_open() {
            let actions = palette::actions(&self.cfg, &self.running);
            if let Some(a) = self.palette.show(ui.ctx(), &actions) {
                a.run(self);
            }
        }
        if self.settings.open {
            if let settings::Outcome::Save(new) = self.settings.show(ui.ctx()) {
                let changed_login = new.startup.launch_with_windows
                    != self.cfg.settings.startup.launch_with_windows;
                self.edit(|c| c.settings = new);
                if changed_login {
                    if let Ok(exe) = std::env::current_exe() {
                        match autostart::sync_launch_with_windows(
                            self.cfg.settings.startup.launch_with_windows,
                            &exe,
                        ) {
                            Ok(()) => self.note("settings saved", false),
                            Err(e) => self.note(format!("launch with Windows: {e:#}"), true),
                        }
                    }
                } else {
                    self.note("settings saved", false);
                }
            }
        }
        if self.close_dialog {
            self.close_dialog_ui(ui.ctx());
        }
    }
}

impl App {
    /// on_app_close: keep-running | stop-all | ask (only asks when something runs).
    fn handle_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.allow_close {
            return;
        }
        self.scan(true);
        match self.cfg.settings.startup.on_app_close {
            OnAppClose::KeepRunning => {}
            OnAppClose::StopAll => {
                if let Some(l) = &mut self.live {
                    l.stop_space(None);
                }
            }
            OnAppClose::Ask if self.running.is_empty() => {}
            OnAppClose::Ask => {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_dialog = true;
            }
        }
    }

    fn close_dialog_ui(&mut self, ctx: &egui::Context) {
        let n = self.running.len();
        let mut choice = 0;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-close")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new("Close AgentDeck?").size(17.0).strong());
            ui.label(format!("{n} pane(s) are running in Windows Terminal."));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Keep them running").clicked() {
                    choice = 1;
                }
                if ui.button("Stop all and quit").clicked() {
                    choice = 2;
                }
                if ui.button("Cancel").clicked() {
                    choice = 3;
                }
            });
        });
        if resp.should_close() && choice == 0 {
            choice = 3;
        }
        if choice == 2 {
            if let Some(l) = &mut self.live {
                l.stop_space(None);
            }
        }
        if choice == 1 || choice == 2 {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if choice != 0 {
            self.close_dialog = false;
        }
    }
}
