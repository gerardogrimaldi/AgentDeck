//! The window's dialogs: dropping files, the switcher, a new repository, deleting a pane,
//! diagnostics, closing, asking several agents, renaming, restarting for an update.

use super::*;

impl App {
    /// Files over the window but not over a console: say what a drop does; when dropped,
    /// offer what they would add (spaces, profiles, themes) in a dialog.
    pub(crate) fn drop_ui(&mut self, ctx: &egui::Context, hovering: bool, pos: Option<egui::Pos2>) {
        let taken = ctx.data(|d| d.get_temp::<bool>(chrome::drop_taken_id()).unwrap_or(false));
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() && !taken {
            let o = drop_import::offer(&self.cfg, &dropped);
            if o.is_empty() {
                self.note(o.notes.join("; "), true);
            } else {
                self.drop_offer = Some(o);
            }
        }
        // over a console the console lights up; elsewhere a hint covers the window
        let over_console = pos.is_some_and(|p| {
            ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("agentdeck-console-area")))
                .is_some_and(|r| r.contains(p))
        });
        if hovering {
            // no mouse moves arrive during a drag: look again soon to follow the pointer
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        if hovering && !over_console {
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("drop-hint"),
            ));
            let a = theme::accent();
            painter.rect(
                screen.shrink(6.0),
                theme::panel_radius(),
                Color32::from_black_alpha(140),
                egui::Stroke::new(2.0, a),
                egui::StrokeKind::Inside,
            );
            let lines = [
                ("Drop to add", 20.0, theme::text()),
                ("a folder → a new space for it", 14.0, theme::muted()),
                ("an AgentDeck config → its spaces", 14.0, theme::muted()),
                (
                    ".bat / .cmd / .ps1 launcher → imported as a space",
                    14.0,
                    theme::muted(),
                ),
                ("a theme file → installed", 14.0, theme::muted()),
                (
                    "(drop on a console instead to type the path)",
                    12.0,
                    theme::muted(),
                ),
            ];
            let mut y = screen.center().y - 80.0;
            for (t, size, col) in lines {
                let g = painter.layout_no_wrap(t.into(), egui::FontId::proportional(size), col);
                painter.galley(egui::pos2(screen.center().x - g.size().x / 2.0, y), g, col);
                y += size + 12.0;
            }
        }
        let Some(o) = &self.drop_offer else { return };
        let mut add = false;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("agentdeck-drop"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Add to AgentDeck")
                            .size(crate::theme::fs(18.0))
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if chrome::close_x(ui).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for s in &o.spaces {
                            let col = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
                            ui.horizontal(|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::new(12.0, 18.0), Sense::hover());
                                ui.painter().rect_filled(
                                    egui::Rect::from_center_size(r.center(), Vec2::splat(10.0)),
                                    3.0,
                                    col,
                                );
                                ui.label(
                                    RichText::new(format!("Space “{}”", s.display_name())).strong(),
                                );
                                let taken = self.cfg.space(&s.id).is_some();
                                let mut what = vec![match s.panes.len() {
                                    0 => "no panes yet".to_string(),
                                    1 => "1 pane".to_string(),
                                    n => format!("{n} panes"),
                                }];
                                if taken {
                                    what.push(format!("“{}” exists: added as a copy", s.id));
                                }
                                ui.label(
                                    RichText::new(what.join(" · "))
                                        .small()
                                        .color(theme::muted()),
                                );
                            });
                            if let Some(f) = &s.folder {
                                ui.label(RichText::new(f).small().color(theme::muted()));
                            }
                            ui.add_space(4.0);
                        }
                        for (k, _) in &o.profiles {
                            ui.label(format!("Profile “{k}”"));
                        }
                        for (name, _) in &o.themes {
                            ui.label(format!("Theme “{name}” (installed and switched to)"));
                        }
                        for n in &o.notes {
                            ui.label(
                                RichText::new(format!("• {n}"))
                                    .small()
                                    .color(theme::waiting()),
                            );
                        }
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Add").strong())
                            .fill(theme::darken(theme::accent())),
                        Some(crate::theme::accent()),
                    )
                    .clicked()
                    {
                        add = true;
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        close = true;
                    }
                });
            });
        if add {
            let Some(o) = self.drop_offer.take() else {
                return;
            };
            let mut added = Vec::new();
            if !o.spaces.is_empty() || !o.profiles.is_empty() {
                let mut ids = Vec::new();
                self.edit(|c| ids = drop_import::apply(c, &o));
                added.extend(ids.iter().map(|i| format!("space {i}")));
                if let Some(first) = ids.first() {
                    self.select(first);
                }
            }
            if let Some(h) = self.home.clone() {
                for (name, path) in &o.themes {
                    let dest = agentdeck_core::theme::file_path(h.shared_dir(), name);
                    let _ = std::fs::create_dir_all(agentdeck_core::theme::dir(h.shared_dir()));
                    match std::fs::copy(path, &dest) {
                        Ok(_) => {
                            let light = self.system_light;
                            self.edit(|c| c.settings.use_theme(name, light));
                            added.push(format!("theme {name}"));
                        }
                        Err(e) => self.note(format!("theme {name}: {e}"), true),
                    }
                }
            }
            if !added.is_empty() {
                self.note(format!("added {}", added.join(", ")), false);
            }
        } else if close {
            self.drop_offer = None;
        }
    }

    /// The space switcher in its own small window, in the middle of the screen the mouse
    /// is on, above everything.
    pub(crate) fn switcher_window(&mut self, ctx: &egui::Context) {
        // tall enough for the longer list: the spaces, or the biggest space's tabs
        let n = self
            .cfg
            .spaces
            .iter()
            .map(|s| s.panes.len() + 1)
            .chain(std::iter::once(self.cfg.spaces.len()))
            .max()
            .unwrap_or(1);
        let size = egui::vec2(480.0, self.switcher.height(n));
        let ppp = ctx.pixels_per_point().max(0.1);
        let pos = chrome::work_area_at_mouse().map(|[l, t, r, b]| {
            let (cx, cy) = ((l + r) as f32 / 2.0, (t + b) as f32 / 2.0);
            egui::pos2(cx / ppp - size.x / 2.0, cy / ppp - size.y / 2.0)
        });
        let mut builder = egui::ViewportBuilder::default()
            .with_title("AgentDeck")
            .with_inner_size(size)
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(true);
        if let Some(p) = pos {
            builder = builder.with_position(p);
        }
        let running = self.running.clone();
        let cfg = self.cfg.clone();
        let recent = self.recent_spaces.clone();
        // each space's tabs: Overview, then its panes (open / running / not started)
        let tab_rows: std::collections::HashMap<String, Vec<switcher::TabRow>> = cfg
            .spaces
            .iter()
            .map(|s| {
                let scol = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
                let mut v = vec![switcher::TabRow {
                    target: None,
                    name: "Overview".into(),
                    color: scol,
                    open: true,
                    running: false,
                    mark: None,
                }];
                for p in &s.panes {
                    let t = format!("{}/{}", s.id, p.id);
                    v.push(switcher::TabRow {
                        mark: Some(chrome::Glyph::mark(p)),
                        open: self.sessions.contains_key(&t),
                        running: running.contains_key(&t),
                        target: Some(t),
                        name: p.display_name().to_string(),
                        color: theme::hex(p.color.as_deref()).unwrap_or(scol),
                    });
                }
                (s.id.clone(), v)
            })
            .collect();
        let sw = &mut self.switcher;
        let first = sw.frames_shown() == 0;
        let picked = ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("agentdeck-switcher"),
            builder,
            |ctx, _class| {
                if first {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                let mut out = None;
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(theme::panel())
                            .stroke(egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.5)))
                            .inner_margin(16),
                    )
                    .show(ctx, |ui| {
                        out = sw.ui(
                            ui,
                            &cfg,
                            &recent,
                            |id| {
                                running
                                    .keys()
                                    .filter(|t| t.split_once('/').is_some_and(|(s, _)| s == id))
                                    .count()
                            },
                            |id| tab_rows.get(id).cloned().unwrap_or_default(),
                        );
                    });
                out
            },
        );
        match picked {
            Some(switcher::Picked::Space(id)) => {
                self.select(&id);
                if let Some(Some(t)) = self.tabs.get(&id) {
                    if let Some(s) = self.sessions.get_mut(t) {
                        s.want_focus = true;
                    }
                }
                notify::show_main();
                self.switcher_before = None;
            }
            Some(switcher::Picked::Tab {
                space,
                target,
                start,
            }) => {
                self.select(&space);
                match target {
                    None => {
                        self.tabs.insert(space, None);
                    }
                    Some(t) if start => self.start(&t, false),
                    Some(t) => {
                        self.tabs.insert(space, Some(t.clone()));
                        if let Some(s) = self.sessions.get_mut(&t) {
                            s.want_focus = true;
                        }
                    }
                }
                notify::show_main();
                self.switcher_before = None;
            }
            // Esc / clicked elsewhere: AgentDeck's window stays as it was
            Some(switcher::Picked::Dismissed) => self.switcher_before = None,
            None => {}
        }
    }

    /// "This space has no git repository: create one?" The question before `git init`.
    pub(crate) fn init_repo_ui(&mut self, ctx: &egui::Context) {
        let Some((sid, name)) = self.init_repo_ask.clone() else {
            return;
        };
        let folder = self
            .cfg
            .space(&sid)
            .and_then(agentdeck_core::task::init_folder);
        let (mut yes, mut cancel) = (false, false);
        let resp = egui::Modal::new(egui::Id::unique("init-repo"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    RichText::new("No git repository here")
                        .size(theme::fs(19.0))
                        .strong(),
                );
                ui.add_space(4.0);
                match &folder {
                    Some(f) => {
                        ui.label(
                            RichText::new(format!(
                                "{name} has no git repository, and a task is a git worktree: it needs one. Create one in this folder?"
                            ))
                            .color(theme::muted()),
                        );
                        ui.add_space(6.0);
                        ui.label(RichText::new(f.display().to_string()).monospace());
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("This runs git init and makes a first empty commit. Your files are not changed.")
                                .small()
                                .color(theme::muted()),
                        );
                    }
                    None => {
                        ui.label(
                            RichText::new(format!(
                                "{name} has no project folder to make one in (a repository in your home folder would take in everything). Give the space a folder in Edit space first."
                            ))
                            .color(theme::muted()),
                        );
                    }
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if folder.is_some()
                        && crate::glass::action(
                            ui,
                            egui::Button::new(RichText::new("Create repository").strong()).fill(theme::darken(theme::accent())),
                            Some(crate::theme::accent()),
                        )
                            .clicked()
                    {
                        yes = true;
                    }
                    if crate::kit::button(ui, if folder.is_some() { "Cancel" } else { "OK" }).clicked() {
                        cancel = true;
                    }
                });
            });
        if resp.should_close() {
            cancel = true;
        }
        if yes {
            self.init_repo_ask = None;
            if let Some(f) = folder {
                match agentdeck_core::task::init_repo(&f) {
                    Ok(()) => {
                        // on to the New task dialog, now that there is a repository
                        self.open_new_task_for(&sid, self.task_agent);
                    }
                    Err(e) => self.note(format!("{e:#}"), true),
                }
            }
        } else if cancel {
            self.init_repo_ask = None;
        }
    }

    /// The confirmation of "Delete pane…": what it removes, and Delete or Cancel.
    /// A script was Ctrl+clicked in a console: run it straight away when its folder is trusted or
    /// Settings says so, else do what Settings says (editor, folder), else ask in a box.
    pub(crate) fn script_clicked(&mut self, f: std::path::PathBuf) {
        use agentdeck_core::model::ScriptClick;
        if script_trusted(&self.cfg.settings.trusted_script_folders, &f) {
            let m = run_script(&f);
            self.note(m, false);
            return;
        }
        match self.cfg.settings.script_click {
            ScriptClick::Ask => {
                self.script_ask = Some(f);
                self.script_trust = false;
            }
            ScriptClick::Run => {
                let m = run_script(&f);
                self.note(m, false);
            }
            ScriptClick::Editor => {
                let m = script_in_editor(&self.cfg.settings.editor, &f);
                self.note(m, false);
            }
            ScriptClick::Folder => {
                let m = show_in_folder(&f);
                self.note(m, false);
            }
        }
    }

    /// A picture was Ctrl+clicked in a console of `space`: do what Settings says, or ask.
    pub(crate) fn picture_clicked(&mut self, f: std::path::PathBuf, space: String) {
        use agentdeck_core::model::PictureClick;
        match self.cfg.settings.picture_click {
            PictureClick::Ask => {
                self.picture_ask = Some((f, space));
                self.picture_always = false;
            }
            PictureClick::Tab => self.picture_in_tab(&f, &space),
            PictureClick::App => {
                let m = open_with_app(&f);
                self.note(m, false);
            }
            PictureClick::Folder => {
                let m = show_in_folder(&f);
                self.note(m, false);
            }
        }
    }

    /// Show a picture in a tab of `space`, inside AgentDeck (a viewer tab: gone when closed).
    fn picture_in_tab(&mut self, f: &std::path::Path, space: &str) {
        let (Some(home), Some(url)) = (
            self.home.as_ref().map(|h| h.dir.clone()),
            agentdeck_core::cdp::file_url(&f.to_string_lossy()),
        ) else {
            let m = open_with_app(f);
            self.note(m, false);
            return;
        };
        if self.cfg.space(space).is_none() {
            return;
        }
        let want = agentdeck_core::cdp::free_tab_id_as(&home, space, "view");
        let id = self.web.open(space, &url, Some(&want));
        self.tabs.insert(space.to_string(), Some(id.clone()));
        self.ensure_web_pane(&id);
        self.save_ui_state();
    }

    /// The box for a Ctrl+clicked picture: in a tab, with its app, or in its folder.
    pub(crate) fn picture_dialog(&mut self, ctx: &egui::Context) {
        use agentdeck_core::model::PictureClick;
        let Some((f, space)) = self.picture_ask.clone() else {
            return;
        };
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| f.display().to_string());
        let mut pick: Option<PictureClick> = None;
        let mut always = self.picture_always;
        let resp = egui::Modal::new(egui::Id::unique("picture-click"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(480.0);
                ui.label(RichText::new(&name).size(theme::fs(19.0)).strong());
                ui.label(
                    RichText::new(f.display().to_string())
                        .small()
                        .monospace()
                        .color(theme::muted()),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Open in a tab").strong()),
                        Some(theme::accent()),
                    )
                    .on_hover_text("Inside AgentDeck, in a tab of this space")
                    .clicked()
                    {
                        pick = Some(PictureClick::Tab);
                    }
                    if crate::glass::action(ui, egui::Button::new("Open with its app"), None)
                        .on_hover_text("The system's app for it (Photos, an image viewer…)")
                        .clicked()
                    {
                        pick = Some(PictureClick::App);
                    }
                    if crate::glass::action(ui, egui::Button::new("Show in folder"), None).clicked()
                    {
                        pick = Some(PictureClick::Folder);
                    }
                });
                ui.add_space(8.0);
                ui.checkbox(&mut always, "Always do this for pictures")
                    .on_hover_text("Change it in Settings → Consoles.");
            });
        self.picture_always = always;
        if resp.should_close() && pick.is_none() {
            self.picture_ask = None;
            return;
        }
        let Some(p) = pick else {
            return;
        };
        self.picture_ask = None;
        if always {
            self.edit(|c| c.settings.picture_click = p);
        }
        match p {
            PictureClick::Tab => self.picture_in_tab(&f, &space),
            PictureClick::App => {
                let m = open_with_app(&f);
                self.note(m, false);
            }
            _ => {
                let m = show_in_folder(&f);
                self.note(m, false);
            }
        }
    }

    /// The box for a Ctrl+clicked script: run it, open it in the editor, show it in its folder.
    pub(crate) fn script_dialog(&mut self, ctx: &egui::Context) {
        let Some(f) = self.script_ask.clone() else {
            return;
        };
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| f.display().to_string());
        let folder = f
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let mut pick: Option<u8> = None; // 0 run, 1 editor, 2 folder
        let mut trust = self.script_trust;
        let resp = egui::Modal::new(egui::Id::unique("script-click"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(480.0);
                ui.label(RichText::new(&name).size(theme::fs(19.0)).strong());
                ui.label(RichText::new(f.display().to_string()).small().monospace().color(theme::muted()));
                ui.add_space(6.0);
                ui.label(
                    RichText::new("A script runs commands on this PC. Run it only if you know what it does.")
                        .color(theme::attention()),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(ui, egui::Button::new(RichText::new("Run it").strong()), Some(theme::accent()))
                        .clicked()
                    {
                        pick = Some(0);
                    }
                    if crate::glass::action(ui, egui::Button::new("Open in editor"), None).clicked() {
                        pick = Some(1);
                    }
                    if crate::glass::action(ui, egui::Button::new("Show in folder"), None).clicked() {
                        pick = Some(2);
                    }
                });
                ui.add_space(8.0);
                ui.checkbox(&mut trust, "Don't ask again for scripts in this folder")
                    .on_hover_text(format!(
                        "Ctrl+click then runs scripts from {folder} (and its subfolders) straight away. Undo it in Settings → Consoles."
                    ));
            });
        self.script_trust = trust;
        if resp.should_close() && pick.is_none() {
            self.script_ask = None;
            return;
        }
        let Some(p) = pick else {
            return;
        };
        self.script_ask = None;
        let m = match p {
            0 => {
                if trust && !folder.is_empty() {
                    let dir = folder.clone();
                    self.edit(|c| {
                        if !c
                            .settings
                            .trusted_script_folders
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(&dir))
                        {
                            c.settings.trusted_script_folders.push(dir);
                        }
                    });
                }
                run_script(&f)
            }
            1 => script_in_editor(&self.cfg.settings.editor, &f),
            _ => show_in_folder(&f),
        };
        self.note(m, false);
    }

    pub(crate) fn delete_pane_ui(&mut self, ctx: &egui::Context) {
        let Some((sid, pid)) = self.delete_pane.clone() else {
            return;
        };
        let Some(space) = self.cfg.space(&sid).cloned() else {
            self.delete_pane = None;
            return;
        };
        let Some(pane) = space.pane(&pid).cloned() else {
            self.delete_pane = None;
            return;
        };
        let target = format!("{sid}/{pid}");
        let live = self.running.contains_key(&target)
            || self.sessions.get(&target).is_some_and(|s| !s.exited());
        let (mut yes, mut cancel) = (false, false);
        let resp = egui::Modal::new(egui::Id::unique("delete-pane"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(format!("Delete \u{201c}{}\u{201d}?", pane.display_name()))
                        .size(theme::fs(19.0))
                        .strong(),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "This removes the pane from {}. Its folder, its files and its git repo are not touched.",
                        space.display_name()
                    ))
                    .color(theme::muted()),
                );
                if live {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("It is running now: it is stopped and its tab closed.")
                            .color(theme::attention()),
                    );
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Delete pane").strong()).fill(theme::failed().gamma_multiply(0.55)),
                        Some(crate::theme::failed()),
                    )
                        .clicked()
                    {
                        yes = true;
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        cancel = true;
                    }
                });
            });
        if resp.should_close() {
            cancel = true;
        }
        if yes {
            self.delete_pane = None;
            if live {
                self.stop(&target);
            }
            if self.sessions.contains_key(&target) {
                if self.sessions.get(&target).is_some_and(|s| s.exited()) {
                    self.close_tab(&target);
                } else {
                    self.close_when_done.insert(target.clone());
                    self.hurry_close(&target);
                }
            }
            let mut c = self.cfg.clone();
            if c.remove_pane(&sid, &pid) && self.save_config(c).is_ok() {
                self.note(format!("deleted pane {}", pane.display_name()), false);
            }
        } else if cancel {
            self.delete_pane = None;
        }
    }

    pub(crate) fn doctor_ui(&mut self, ctx: &egui::Context) {
        use agentdeck_core::doctor::Level;
        let Some(checks) = self.doctor.clone() else {
            return;
        };
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-doctor"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(640.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Diagnostics")
                            .size(crate::theme::fs(18.0))
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if chrome::close_x(ui).clicked() {
                            close = true;
                        }
                    });
                });
                ui.label(
                    RichText::new(
                        "What AgentDeck needs on this PC. Send this to whoever helps you.",
                    )
                    .small()
                    .color(theme::muted()),
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(420.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for c in &checks {
                            let (mark, col) = match c.level {
                                Level::Ok => ("✓", theme::running()),
                                Level::Warn => ("!", theme::waiting()),
                                Level::Fail => ("✗", theme::failed()),
                            };
                            ui.horizontal_top(|ui| {
                                ui.label(RichText::new(mark).strong().color(col));
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&c.what).strong());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&c.detail)
                                                .small()
                                                .color(theme::text_dim()),
                                        )
                                        .wrap(),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(ui, egui::Button::new("Copy"), None).clicked() {
                        ui.ctx().copy_text(agentdeck_core::doctor::render(&checks));
                    }
                    if crate::glass::action(ui, egui::Button::new("Open logs"), None).clicked() {
                        self.open_logs();
                    }
                    if crate::glass::action(ui, egui::Button::new("Run again"), None).clicked() {
                        self.run_doctor();
                    }
                    if crate::glass::action(ui, egui::Button::new("Set up agents"), None).clicked()
                    {
                        close = true;
                        self.agent_setup.show_card();
                    }
                    if crate::glass::action(ui, egui::Button::new("Close"), None).clicked() {
                        close = true;
                    }
                });
            });
        if close || resp.should_close() {
            self.doctor = None;
        }
    }

    pub(crate) fn close_dialog_ui(&mut self, ctx: &egui::Context) {
        // this config's panes only: the scan sees every AgentDeck pane on the PC
        let n = self
            .running
            .values()
            .filter(|l| self.cfg.pane_at(&l.target).is_some())
            .count();
        let mut choice = 0;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-close"))
            .frame(crate::theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new("Close AgentDeck?")
                        .size(crate::theme::fs(17.0))
                        .strong(),
                );
                ui.label(format!("{n} pane(s) are running."));
                let inside = self
                    .sessions
                    .values()
                    .filter(|s| !s.exited() && !s.is_hosted())
                    .count();
                let kept = self
                    .sessions
                    .values()
                    .filter(|s| !s.exited() && s.is_hosted())
                    .count();
                if kept > 0 {
                    ui.label(format!(
                        "If you keep them running, the {kept} console(s) in tabs carry on \
                         in the background and come back in their tabs when AgentDeck opens \
                         again."
                    ));
                }
                if inside > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{inside} of them run inside this window and will end with it."
                        ))
                        .color(theme::waiting()),
                    );
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(ui, egui::Button::new("Keep them running"), None)
                        .clicked()
                    {
                        choice = 1;
                    }
                    if crate::glass::action(ui, egui::Button::new("Stop all and quit"), None)
                        .clicked()
                    {
                        choice = 2;
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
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
            self.keep_consoles = choice == 1;
        }
        if choice == 1 || choice == 2 {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if choice != 0 {
            self.close_dialog = false;
        }
    }

    pub(crate) fn ask_ui(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.ask.take() else {
            return;
        };
        let mut send = false;
        let mut cancel = false;
        let resp = egui::Modal::new(egui::Id::unique("ask-many"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.label(
                    RichText::new("Ask several agents")
                        .size(theme::fs(19.0))
                        .strong(),
                );
                ui.label(
                    RichText::new("The same prompt goes to each agent you tick; their answers show side by side.")
                        .color(theme::muted()),
                );
                ui.add_space(10.0);
                let r = ui.add(
                    egui::TextEdit::multiline(&mut d.prompt)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("What do you want to ask?"),
                );
                if std::mem::take(&mut d.focus) {
                    r.request_focus();
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Agents").color(theme::muted()));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    for (_, label, on) in d.rows.iter_mut() {
                        ui.checkbox(on, label.as_str());
                    }
                });
                let n = d.rows.iter().filter(|(_, _, on)| *on).count();
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let ok = n > 0 && !d.prompt.trim().is_empty();
                    if crate::glass::enabled_action(ui, ok, egui::Button::new(
                                RichText::new(format!("Send to {n} agent{}", if n == 1 { "" } else { "s" }))
                                    .strong(),
                            )
                            .fill(theme::darken(theme::accent())), Some(crate::theme::accent()))
                        .clicked()
                    {
                        send = true;
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        cancel = true;
                    }
                });
            });
        if resp.should_close() {
            cancel = true;
        }
        if send {
            self.send_ask(d);
        } else if !cancel {
            self.ask = Some(d);
        }
    }

    /// Open "Ask several agents": every running agent console, the ones of the space in front ticked.
    pub(crate) fn open_ask(&mut self) {
        let front = self.selected.clone().unwrap_or_default();
        let rows: Vec<(String, String, bool)> = self
            .sessions
            .iter()
            .filter(|(_, s)| !s.exited())
            .filter_map(|(t, _)| {
                let (sid, pid) = t.split_once('/')?;
                let space = self.cfg.space(sid)?;
                let pane = space.pane(pid)?;
                // (a pane of kind agent running its own command is one too)
                if pane.agent.is_none() && pane.kind != agentdeck_core::PaneKind::Agent {
                    return None;
                }
                Some((
                    t.clone(),
                    format!("{} · {}", space.display_name(), pane.display_name()),
                    sid == front,
                ))
            })
            .collect();
        if rows.is_empty() {
            self.note("No agent is running to ask: start some first", true);
            return;
        }
        self.ask = Some(AskDraft {
            prompt: String::new(),
            rows,
            focus: true,
        });
    }

    /// Type the prompt into every ticked agent (each as its own message, Enter included), and show
    /// them side by side when they are in one space (up to four).
    pub(crate) fn send_ask(&mut self, d: AskDraft) {
        let targets: Vec<String> = d
            .rows
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(t, _, _)| t.clone())
            .collect();
        let Some(home) = self.home.as_ref().map(|h| h.dir.clone()) else {
            return;
        };
        for t in &targets {
            let (home, t, text) = (home.clone(), t.clone(), d.prompt.clone());
            std::thread::spawn(move || {
                let _ = agentdeck_core::console::send(&home, &t, &text, true);
            });
        }
        // side by side when they are all in one space
        let space = targets
            .first()
            .and_then(|t| t.split_once('/').map(|(s, _)| s.to_string()));
        let same = space.as_ref().is_some_and(|s| {
            targets
                .iter()
                .all(|t| t.split_once('/').is_some_and(|(x, _)| x == s))
        });
        if let (Some(space), true) = (space, same) {
            let shown: Vec<String> = targets.iter().take(split::MAX).cloned().collect();
            if shown.len() >= 2 {
                let layout: split::Layout = if shown.len() == 2 {
                    shown.iter().map(|t| vec![t.clone()]).collect()
                } else {
                    shown.chunks(2).map(|c| c.to_vec()).collect()
                };
                self.splits.insert(space.clone(), layout);
            }
            self.selected = Some(space.clone());
            self.board_open = false;
            if let Some(first) = shown.first() {
                self.tabs.insert(space, Some(first.clone()));
            }
        }
        self.note(
            format!(
                "sent to {} agent{}{}",
                targets.len(),
                if targets.len() == 1 { "" } else { "s" },
                if targets.len() > split::MAX {
                    " (the split shows four)"
                } else {
                    ""
                }
            ),
            false,
        );
    }

    /// The small "Rename" box of a tab: the pane's name (empty = its id).
    pub(crate) fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some((t, mut name, focus)) = self.renaming.take() else {
            return;
        };
        let mut done: Option<bool> = None;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-rename"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(RichText::new("Rename tab").size(theme::fs(17.0)).strong());
                ui.add_space(8.0);
                let field = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .hint_text(t.split_once('/').map(|x| x.1).unwrap_or_default())
                        .desired_width(f32::INFINITY),
                );
                if focus {
                    field.request_focus();
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    done = Some(true);
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Rename").strong())
                            .fill(theme::darken(theme::accent())),
                        Some(crate::theme::accent()),
                    )
                    .clicked()
                    {
                        done = Some(true);
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        done = Some(false);
                    }
                });
            });
        if resp.should_close() && done.is_none() {
            done = Some(false);
        }
        match done {
            None => self.renaming = Some((t, name, false)),
            Some(false) => {}
            Some(true) => {
                if let Some((sid, pid)) = t.split_once('/') {
                    let (sid, pid) = (sid.to_string(), pid.to_string());
                    let name = name.trim().to_string();
                    self.edit(|c| {
                        if let Some(p) = c
                            .space_mut(&sid)
                            .and_then(|s| s.panes.iter_mut().find(|p| p.id == pid))
                        {
                            p.name = (!name.is_empty() && name != pid).then_some(name);
                        }
                    });
                }
            }
        }
    }

    /// Restart for an update while consoles run: keep them running or close them.
    pub(crate) fn restart_dialog_ui(&mut self, ctx: &egui::Context) {
        let n = self
            .sessions
            .values()
            .filter(|s| s.is_hosted() && !s.exited())
            .count();
        let mut choice: Option<bool> = None;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("agentdeck-restart"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    RichText::new("Restart to update")
                        .size(crate::theme::fs(18.0))
                        .strong(),
                );
                ui.add_space(6.0);
                ui.label(format!(
                    "{n} console(s) are running. Keep them running through the restart? \
                     They come back in their tabs when AgentDeck opens again."
                ));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Keep them running").strong())
                            .fill(theme::darken(theme::accent())),
                        Some(crate::theme::accent()),
                    )
                    .clicked()
                    {
                        choice = Some(true);
                    }
                    if crate::glass::action(ui, egui::Button::new("Close them"), None).clicked() {
                        choice = Some(false);
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        cancel = true;
                    }
                });
            });
        if let Some(keep) = choice {
            self.restart_dialog = false;
            self.keep_consoles = keep;
            self.allow_close = true;
            updater::restart(ctx);
        } else if cancel {
            self.restart_dialog = false;
        }
    }

    /// on_app_close: keep-running | stop-all | ask (only asks when something runs).
    pub(crate) fn handle_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.allow_close {
            return;
        }
        // × with "close to tray": hide instead (Quit in the tray menu really closes); not
        // without a tray icon (a desktop with no tray): nothing would bring the window back
        if self.cfg.settings.startup.close_to_tray && !self.quitting && notify::has_tray() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            notify::hide_to_tray();
            if !self.told_tray && !notify::paused() {
                self.told_tray = true;
                let ctx2 = ctx.clone();
                self.tray.toast(
                    &ctx2,
                    self.hwnd,
                    "",
                    "AgentDeck is still running",
                    "It's in the tray. Quit is in its menu.",
                );
            }
            return;
        }
        self.quitting = false;
        self.scan(true);
        match self.cfg.settings.startup.on_app_close {
            OnAppClose::KeepRunning => self.keep_consoles = true,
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
}

/// Whether `f` is in one of the trusted folders (or below one), compared without case.
fn script_trusted(trusted: &[String], f: &std::path::Path) -> bool {
    let p = f.to_string_lossy().to_lowercase().replace('/', "\\");
    trusted.iter().any(|t| {
        let t = t.to_lowercase().replace('/', "\\");
        let t = t.trim_end_matches('\\');
        !t.is_empty() && p.starts_with(&format!("{t}\\"))
    })
}

/// Run a script as a double-click in Explorer would: in a window of its own, in its folder.
/// macOS: in Terminal. Linux: in the desktop's terminal (x-terminal-emulator), when there is one.
fn run_script(f: &std::path::Path) -> String {
    let name = f
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let dir = f.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.arg("/c").arg("start").arg("").arg("/D").arg(&dir).arg(f);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-a").arg("Terminal").arg(f);
        c
    } else {
        let Some(term) = agentdeck_core::launch::which("x-terminal-emulator", &dir) else {
            return format!("No terminal window to run {name} in: run it from a console");
        };
        let mut c = std::process::Command::new(term);
        c.arg("-e").arg(f).current_dir(&dir);
        c
    };
    match c.spawn() {
        Ok(_) => format!("Running {name}"),
        Err(e) => format!("Couldn't run {name}: {e}"),
    }
}

/// Open a script in the editor (Settings → Editor) to read it, else show it in its folder.
fn script_in_editor(editor: &str, f: &std::path::Path) -> String {
    match agentdeck_core::editors::open(editor, None, Some(f), None) {
        Ok(said) => said,
        Err(_) => show_in_folder(f),
    }
}

/// Open a file with its app, as a double-click in Explorer (or Finder, or Files) would.
fn open_with_app(f: &std::path::Path) -> String {
    let name = f
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    match agentdeck_core::util::open_path(f) {
        Ok(()) => format!("Opening {name}…"),
        Err(e) => e.to_string(),
    }
}

/// Show a file selected in its folder.
fn show_in_folder(f: &std::path::Path) -> String {
    let name = f
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let _ = agentdeck_core::util::reveal(f);
    format!("Showing {name} in its folder")
}

#[cfg(test)]
mod script_tests {
    use super::script_trusted;
    use std::path::Path;

    #[test]
    fn trusted_folders_cover_their_subfolders_only() {
        let t = vec![r"C:\Games\RE2".to_string()];
        assert!(script_trusted(
            &t,
            Path::new(r"C:\Games\RE2\remote\play.bat")
        ));
        assert!(
            script_trusted(&t, Path::new(r"c:\games\re2\play.bat")),
            "any case"
        );
        assert!(
            !script_trusted(&t, Path::new(r"C:\Games\RE2-other\play.bat")),
            "not a sibling"
        );
        assert!(!script_trusted(&t, Path::new(r"C:\Games\play.bat")));
        assert!(!script_trusted(&[], Path::new(r"C:\Games\RE2\play.bat")));
    }
}
