//! AgentDeck window (milestone 2): spaces sidebar, pane cards with live status,
//! start/stop, autostart toggles, Ctrl+K command palette, live reload of the config.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod editor;
mod palette;
mod settings;
mod theme;
mod theme_editor;

use agentdeck_core::launch;
use agentdeck_core::live::{Live, PaneLive, State};
use agentdeck_core::*;
use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

fn main() -> eframe::Result {
    // A see-through window has to be requested before it opens.
    let see_through = Home::locate()
        .ok()
        .and_then(|h| {
            let cfg = h.load().ok()?;
            agentdeck_core::theme::load(&h.dir, &cfg.settings.theme).ok()
        })
        .is_some_and(|t| t.window.opacity < 0.999);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("AgentDeck")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([640.0, 400.0])
            .with_transparent(see_through),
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
    editor: Option<editor::Editor>,

    settings: settings::SettingsWindow,
    /// When to run app-level autostart (after settings.startup.startup_delay).
    pending_autostart: Option<Instant>,
    /// What was running last time (read before the first scan overwrites it).
    restore_targets: Vec<String>,
    close_dialog: bool,
    allow_close: bool,

    ctx: egui::Context,
    theme: agentdeck_core::theme::Theme,
    theme_mtime: Option<SystemTime>,
}

impl App {
    fn new(ctx: &egui::Context) -> App {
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
            editor: None,
            settings: settings::SettingsWindow::default(),
            pending_autostart: None,
            restore_targets: Vec::new(),
            close_dialog: false,
            allow_close: false,
            ctx: ctx.clone(),
            theme: agentdeck_core::theme::Theme::default(),
            theme_mtime: None,
        };
        if let Some(h) = &app.home {
            if let Err(e) = h.ensure() {
                app.load_error = Some(format!("{e:#}"));
            }
        }
        app.reload();
        app.load_theme();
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
        // `--edit <space>[/<pane>]` / `--edit new` / `--edit profiles`: open an editor right away.
        let args: Vec<String> = std::env::args().collect();
        if let Some(t) = args
            .iter()
            .position(|a| a == "--edit")
            .and_then(|i| args.get(i + 1))
        {
            app.open_editor_for(t);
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

    fn theme_file(&self) -> Option<PathBuf> {
        self.home
            .as_ref()
            .map(|h| agentdeck_core::theme::file_path(&h.dir, &self.cfg.settings.theme))
    }

    /// Load and apply the theme named in settings (file or built-in).
    fn load_theme(&mut self) {
        let Some(h) = self.home.clone() else { return };
        let name = self.cfg.settings.theme.clone();
        self.theme_mtime = self
            .theme_file()
            .and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        match agentdeck_core::theme::load(&h.dir, &name) {
            Ok(t) => self.theme = t,
            Err(e) => {
                self.note(format!("{e:#} — using the default theme"), true);
                self.theme = agentdeck_core::theme::Theme::default();
            }
        }
        let editing_theme = matches!(self.editor, Some(editor::Editor::Theme(_)));
        if !editing_theme {
            for n in theme::apply(&self.ctx, &self.theme) {
                self.note(n, true);
            }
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
            let old_theme = self.cfg.settings.theme.clone();
            self.reload();
            self.note("config reloaded", false);
            if self.cfg.settings.theme != old_theme {
                self.load_theme();
            }
        }
        let tm = self
            .theme_file()
            .and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        if tm != self.theme_mtime {
            self.load_theme();
            self.note("theme reloaded", false);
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

    /// Save a whole new config from an editor. Returns the problems if core rejects it.
    fn save_config(&mut self, c: Config) -> Result<(), Vec<String>> {
        let Some(h) = self.home.clone() else {
            return Err(vec!["no config folder".into()]);
        };
        match h.save(&c) {
            Ok(()) => {
                self.cfg = c;
                self.config_mtime = std::fs::metadata(h.config_path())
                    .and_then(|m| m.modified())
                    .ok();
                if self
                    .selected
                    .as_ref()
                    .is_none_or(|s| self.cfg.space(s).is_none())
                {
                    self.selected = self.cfg.spaces.first().map(|s| s.id.clone());
                }
                Ok(())
            }
            Err(e) => Err(match e.downcast_ref::<store::ProblemsError>() {
                Some(p) => p.0.iter().map(|p| p.to_string()).collect(),
                None => vec![format!("{e:#}")],
            }),
        }
    }

    fn move_space(&mut self, id: &str, delta: isize) {
        let id = id.to_string();
        self.edit(|c| {
            if let Some(i) = c.spaces.iter().position(|s| s.id == id) {
                let j = (i as isize + delta).clamp(0, c.spaces.len() as isize - 1) as usize;
                c.spaces.swap(i, j);
            }
        });
    }

    fn move_pane(&mut self, space: &str, pane: &str, delta: isize) {
        let (space, pane) = (space.to_string(), pane.to_string());
        self.edit(|c| {
            if let Some(s) = c.space_mut(&space) {
                if let Some(i) = s.panes.iter().position(|p| p.id == pane) {
                    let j = (i as isize + delta).clamp(0, s.panes.len() as isize - 1) as usize;
                    s.panes.swap(i, j);
                }
            }
        });
    }

    fn duplicate_pane(&mut self, space: &str, pane: &str) {
        let (space, pane) = (space.to_string(), pane.to_string());
        self.edit(|c| {
            if let Some(s) = c.space_mut(&space) {
                if let Some(i) = s.panes.iter().position(|p| p.id == pane) {
                    let mut copy = s.panes[i].clone();
                    let mut n = 2;
                    while s.panes.iter().any(|p| p.id == format!("{pane}-{n}")) {
                        n += 1;
                    }
                    copy.id = format!("{pane}-{n}");
                    copy.name = copy.name.map(|x| format!("{x} {n}"));
                    s.panes.insert(i + 1, copy);
                }
            }
        });
    }

    pub fn open_editor_for(&mut self, t: &str) {
        match t {
            "new" => self.new_space(),
            "theme" => self.open_theme_editor(),
            "profiles" => {
                self.editor = Some(editor::Editor::Profiles(editor::ProfilesDraft::new(
                    &self.cfg,
                )))
            }
            _ => {
                let (sid, pid) = t
                    .split_once('/')
                    .map(|(a, b)| (a, Some(b)))
                    .unwrap_or((t, None));
                if let Some(space) = self.cfg.space(sid).cloned() {
                    self.selected = Some(space.id.clone());
                    self.editor = Some(match pid.and_then(|p| space.pane(p)) {
                        Some(p) => {
                            editor::Editor::Pane(Box::new(editor::PaneDraft::edit(&space, p)))
                        }
                        None if pid == Some("new") => {
                            editor::Editor::Pane(Box::new(editor::PaneDraft::new_pane(&space)))
                        }
                        None => editor::Editor::Space(Box::new(editor::SpaceDraft::edit(&space))),
                    });
                }
            }
        }
    }

    pub fn open_theme_editor(&mut self) {
        if let Some(h) = &self.home {
            self.editor = Some(editor::Editor::Theme(Box::new(
                theme_editor::ThemeDraft::new(h.dir.clone(), &self.theme),
            )));
        }
    }

    pub fn new_space(&mut self) {
        self.editor = Some(editor::Editor::Space(Box::new(
            editor::SpaceDraft::new_space(&self.cfg),
        )));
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
        ui.label(
            RichText::new("AgentDeck")
                .size(theme::heading() * 0.85)
                .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button("Ctrl+K")
                .on_hover_text("Command palette")
                .clicked()
            {
                self.palette.open();
            }
            if ui
                .small_button("🎨 Theme")
                .on_hover_text("Colors, fonts, sizes")
                .clicked()
            {
                self.open_theme_editor();
            }
            if ui
                .small_button("Profiles")
                .on_hover_text("Named env sets")
                .clicked()
            {
                self.editor = Some(editor::Editor::Profiles(editor::ProfilesDraft::new(
                    &self.cfg,
                )));
            }
            if ui.small_button("⚙ Settings").clicked() {
                let st = self.cfg.settings.clone();
                self.settings.open(&st);
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("🔍 filter spaces…")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(8.0);
        ui.label(RichText::new("SPACES").small().color(theme::muted()));
        ui.add_space(2.0);

        let q = self.search.to_lowercase();
        let mut clicked = None;
        let mut menu: Option<(String, isize)> = None;
        let mut new_space = false;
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
                    let color = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
                    let (rect, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), theme::sidebar_row()), Sense::click());
                    if selected || resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            6.0,
                            if selected {
                                theme::selected()
                            } else {
                                theme::hover()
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
                        theme::text(),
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
                            theme::running()
                        } else {
                            theme::muted()
                        },
                    );
                    if resp.clicked() {
                        clicked = Some(s.id.clone());
                    }
                    resp.on_hover_text(s.folder.clone().unwrap_or_default()).context_menu(|ui| {
                        if ui.button("✎ Edit space").clicked() {
                            menu = Some((s.id.clone(), 0));
                        }
                        if ui.button("↑ Move up").clicked() {
                            menu = Some((s.id.clone(), -1));
                        }
                        if ui.button("↓ Move down").clicked() {
                            menu = Some((s.id.clone(), 1));
                        }
                    });
                }
                ui.add_space(6.0);
                if ui.button("+ New space").clicked() {
                    new_space = true;
                }
                if self.cfg.spaces.is_empty() {
                    ui.label(
                        RichText::new(
                            "No spaces yet. Create one with + New space\n(or the CLI: agentdeck space add <id>)",
                        )
                        .color(theme::muted()),
                    );
                }
            });
        if let Some(c) = clicked {
            self.selected = Some(c);
        }
        if new_space {
            self.new_space();
        }
        match menu {
            Some((id, 0)) => {
                if let Some(s) = self.cfg.space(&id) {
                    self.editor =
                        Some(editor::Editor::Space(Box::new(editor::SpaceDraft::edit(s))));
                }
            }
            Some((id, d)) => self.move_space(&id, d),
            None => {}
        }
    }

    fn space_view(&mut self, ui: &mut egui::Ui) {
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

        // header: title row, then a wrapping row of actions
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(6.0, 40.0), Sense::hover());
            ui.painter().rect_filled(r, 3.0, color);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(space.display_name())
                        .size(theme::heading())
                        .strong(),
                );
                ui.label(
                    RichText::new(space.folder.clone().unwrap_or_else(|| "~".into()))
                        .color(theme::muted())
                        .small(),
                );
            });
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("▸ Start space").strong())
                        .fill(theme::darken(color)),
                )
                .clicked()
            {
                self.start(&sid, false);
            }
            if ui
                .button("▸ Autostart panes")
                .on_hover_text("Start only panes marked autostart")
                .clicked()
            {
                self.start(&sid, true);
            }
            if ui.button("■ Stop all").clicked() {
                self.stop(&sid);
            }
            ui.separator();
            if ui.button("+ Pane").clicked() {
                self.editor = Some(editor::Editor::Pane(Box::new(editor::PaneDraft::new_pane(
                    &space,
                ))));
            }
            if ui.button("✎ Edit space").clicked() {
                self.editor = Some(editor::Editor::Space(Box::new(editor::SpaceDraft::edit(
                    &space,
                ))));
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
                            "No panes yet. Add one with + Pane (or: agentdeck pane add {sid} <id> --command \"…\")"
                        ))
                        .color(theme::muted()),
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

        let mut act: Option<CardAct> = None;
        let running_info = self.running.get(&target).map(|l| {
            format!(
                "supervisor pid {} · programs {:?}",
                l.supervisor_pid, l.child_pids
            )
        });
        let (dot, tip) = match state {
            Some(State::Running) => (theme::running(), "running"),
            Some(State::Waiting) => (
                theme::waiting(),
                "waiting (delay, dependencies, restart) or showing an error",
            ),
            None => (theme::stopped(), "stopped"),
        };
        egui::Frame::new()
            .fill(theme::card())
            .corner_radius(theme::radius())
            .inner_margin(egui::Margin::symmetric(12, 10))
            .stroke(egui::Stroke::new(
                theme::border_width(),
                if state.is_some() {
                    theme::darken(color)
                } else {
                    theme::border()
                },
            ))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // wide cards: buttons on the title row; narrow cards: buttons on their own row
                let wide = ui.available_width() > 560.0;
                let title = |ui: &mut egui::Ui| {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 5.0, dot);
                    resp.on_hover_text(tip);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(4.0, 18.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, color);
                    ui.add(
                        egui::Label::new(RichText::new(pane.display_name()).strong().size(15.0))
                            .truncate(),
                    );
                    ui.label(
                        RichText::new(format!("{:?}", pane.kind).to_lowercase())
                            .small()
                            .color(theme::muted()),
                    );
                };
                if wide {
                    ui.horizontal(|ui| {
                        title(ui);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            card_controls(ui, state.is_some(), pane.startup.autostart, &mut act);
                        });
                    });
                } else {
                    ui.horizontal(title);
                }
                ui.label(RichText::new(what).monospace().color(theme::text_dim()));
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
                    ui.horizontal_wrapped(|ui| {
                        card_controls(ui, state.is_some(), pane.startup.autostart, &mut act);
                    });
                }
            });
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
            Some(CardAct::Up) => self.move_pane(&space.id, &pane.id, -1),
            Some(CardAct::Down) => self.move_pane(&space.id, &pane.id, 1),
            Some(CardAct::Duplicate) => self.duplicate_pane(&space.id, &pane.id),
            Some(CardAct::Edit) => {
                self.editor = Some(editor::Editor::Pane(Box::new(editor::PaneDraft::edit(
                    space, pane,
                ))))
            }
            None => {}
        }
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
                    theme::running()
                } else {
                    theme::muted()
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
                        theme::failed()
                    } else {
                        theme::text_dim()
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
                    .fill(theme::bg_alt())
                    .inner_margin(egui::Margin::symmetric(10, 5)),
            )
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("spaces")
            .resizable(true)
            .default_size(theme::sidebar_width())
            .frame(
                egui::Frame::new()
                    .fill(theme::bg_alt())
                    .inner_margin(egui::Margin::symmetric(10, 4)),
            )
            .show(ui, |ui| self.sidebar(ui));
        if self.editor.is_some() {
            let mut outcome = editor::Outcome::Keep;
            egui::Panel::right("editor")
                .resizable(true)
                .default_size(theme::editor_width())
                .size_range(320.0..=900.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme::bg_alt())
                        .inner_margin(egui::Margin::symmetric(14, 4)),
                )
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_max_width(theme::editor_width() - 30.0);
                            let cfg = self.cfg.clone();
                            if let Some(ed) = &mut self.editor {
                                outcome = match ed {
                                    editor::Editor::Space(d) => d.ui(ui, &cfg),
                                    editor::Editor::Pane(d) => d.ui(ui, &cfg),
                                    editor::Editor::Profiles(d) => d.ui(ui, &cfg),
                                    editor::Editor::Theme(d) => d.ui(ui),
                                };
                            }
                        });
                });
            match outcome {
                editor::Outcome::Keep => {}
                editor::Outcome::Close => {
                    let was_theme = matches!(self.editor, Some(editor::Editor::Theme(_)));
                    self.editor = None;
                    if was_theme {
                        self.load_theme(); // drop the preview
                    }
                }
                editor::Outcome::SaveTheme(t) => {
                    if let Some(h) = self.home.clone() {
                        match agentdeck_core::theme::save(&h.dir, &t) {
                            Ok(_) => {
                                self.editor = None;
                                let name = t.name.clone();
                                self.edit(|c| c.settings.theme = name);
                                self.load_theme();
                                self.note(format!("theme '{}' saved and in use", t.name), false);
                            }
                            Err(e) => {
                                if let Some(ed) = &mut self.editor {
                                    ed.set_problems(vec![format!("{e:#}")]);
                                }
                            }
                        }
                    }
                }
                editor::Outcome::Save(c, msg) => {
                    let new_space = match &self.editor {
                        Some(editor::Editor::Space(_)) => c
                            .spaces
                            .iter()
                            .find(|s| self.cfg.space(&s.id).is_none())
                            .map(|s| s.id.clone()),
                        _ => None,
                    };
                    match self.save_config(c) {
                        Ok(()) => {
                            self.editor = None;
                            if let Some(id) = new_space {
                                self.selected = Some(id);
                            }
                            self.note(msg, false);
                        }
                        Err(problems) => {
                            if let Some(ed) = &mut self.editor {
                                ed.set_problems(problems);
                            }
                        }
                    }
                }
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::bg()).inner_margin(egui::Margin::symmetric(18, 4)))
            .show(ui, |ui| {
                if let Some(e) = self.load_error.clone() {
                    egui::Frame::new().fill(theme::darken(theme::failed())).corner_radius(6.0).inner_margin(10).show(ui, |ui| {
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

enum CardAct {
    Start,
    Stop,
    Autostart(bool),
    Up,
    Down,
    Duplicate,
    Edit,
}

/// The buttons of a pane card. In a right-to-left layout the menu ends up rightmost.
fn card_controls(ui: &mut egui::Ui, running: bool, autostart: bool, act: &mut Option<CardAct>) {
    ui.menu_button("⋯", |ui| {
        if ui.button("↑ Move up").clicked() {
            *act = Some(CardAct::Up);
        }
        if ui.button("↓ Move down").clicked() {
            *act = Some(CardAct::Down);
        }
        if ui.button("⧉ Duplicate").clicked() {
            *act = Some(CardAct::Duplicate);
        }
    });
    if ui.button("✎").on_hover_text("Edit pane").clicked() {
        *act = Some(CardAct::Edit);
    }
    if running {
        if ui
            .button("■")
            .on_hover_text("Stop (and its programs)")
            .clicked()
        {
            *act = Some(CardAct::Stop);
        }
    } else if ui
        .button("▸")
        .on_hover_text("Start (with what it depends on)")
        .clicked()
    {
        *act = Some(CardAct::Start);
    }
    let mut auto = autostart;
    if ui.checkbox(&mut auto, "autostart").changed() {
        *act = Some(CardAct::Autostart(auto));
    }
}
