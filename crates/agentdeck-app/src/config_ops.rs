//! Changing the config from the window: reloading it when the file changes, saving edits,
//! moving spaces and panes, browser panes, and forgetting what belonged to panes that are gone.

use super::*;

impl App {
    pub(crate) fn reload(&mut self) {
        let Some(h) = &self.home else { return };
        self.config_mtime = std::fs::metadata(h.config_path())
            .and_then(|m| m.modified())
            .ok();
        match h.load() {
            Ok(c) => {
                self.cfg = c;
                self.config_changed();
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

    pub(crate) fn theme_file(&self) -> Option<PathBuf> {
        self.home
            .as_ref()
            .map(|h| agentdeck_core::theme::file_path(h.shared_dir(), self.theme_name()))
    }

    /// The theme to show now: the light or dark one when following Windows' mode.
    pub(crate) fn theme_name(&self) -> &str {
        self.cfg.settings.active_theme(self.system_light)
    }

    /// Load and apply the theme named in settings (file or built-in).
    pub(crate) fn load_theme(&mut self) {
        let Some(h) = self.home.clone() else { return };
        let name = self.theme_name().to_owned();
        self.theme_mtime = self
            .theme_file()
            .and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        match agentdeck_core::theme::load(h.shared_dir(), &name) {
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
    pub(crate) fn watch_file(&mut self) {
        if self.last_file_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_file_check = Instant::now();
        let Some(h) = &self.home else { return };
        let m = std::fs::metadata(h.config_path())
            .and_then(|m| m.modified())
            .ok();
        // Windows' light or dark app mode (it changes while the app runs)
        let light = self
            .ctx
            .system_theme()
            .map(|t| t == egui::Theme::Light)
            .or_else(|| desktop_light(self.cfg.settings.theme_auto))
            .or(self.system_light);
        if light != self.system_light {
            let before = self.theme_name().to_owned();
            let first = self.system_light.is_none();
            self.system_light = light;
            if self.theme_name() != before {
                self.load_theme();
                if !first {
                    let mode = if light == Some(true) { "light" } else { "dark" };
                    let name = self.theme_name().to_owned();
                    self.note(
                        format!("The system is in {mode} mode: theme '{name}'"),
                        false,
                    );
                }
            }
        }
        if m != self.config_mtime {
            let old_theme = self.theme_name().to_owned();
            self.reload();
            self.note("config reloaded", false);
            if self.theme_name() != old_theme {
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

    /// Change the config and save it (validated + backed up by core).
    pub(crate) fn edit(&mut self, f: impl FnOnce(&mut Config)) {
        let Some(h) = self.home.clone() else { return };
        let _lock = match h.lock() {
            Ok(l) => l,
            Err(e) => return self.note(format!("not saved: {e:#}"), true),
        };
        // the file as it is now: something else may have changed it since the window read it
        let mut c = h.load().unwrap_or_else(|_| self.cfg.clone());
        f(&mut c);
        c.apply_machines();
        match h.save(&c) {
            Ok(()) => {
                self.cfg = c;
                self.config_changed();
                self.config_mtime = std::fs::metadata(h.config_path())
                    .and_then(|m| m.modified())
                    .ok();
            }
            Err(e) => self.note(format!("not saved: {e:#}"), true),
        }
    }

    /// Save a whole new config from an editor. Returns the problems if core rejects it.
    pub(crate) fn save_config(&mut self, mut c: Config) -> Result<(), Vec<String>> {
        c.apply_machines();
        let Some(h) = self.home.clone() else {
            return Err(vec!["no config folder".into()]);
        };
        let _lock = h.lock().map_err(|e| vec![format!("{e:#}")])?;
        match h.save(&c) {
            Ok(()) => {
                self.cfg = c;
                self.config_changed();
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

    /// Move a space so it ends up at index `to` (0 = first).
    /// Move a space before another (None: to the end); tasks stay right under their space.
    pub(crate) fn move_space_before(&mut self, id: &str, before: Option<&str>) {
        let (id, before) = (id.to_string(), before.map(String::from));
        self.edit(|c| {
            if let Some(i) = c.spaces.iter().position(|s| s.id == id) {
                let sp = c.spaces.remove(i);
                let at = before
                    .and_then(|b| c.spaces.iter().position(|s| s.id == b))
                    .unwrap_or(c.spaces.len());
                c.spaces.insert(at, sp);
            }
            // each space followed by its tasks
            let all = std::mem::take(&mut c.spaces);
            let ids: HashSet<String> = all.iter().map(|s| s.id.clone()).collect();
            let (tasks, tops): (Vec<Space>, Vec<Space>) = all
                .into_iter()
                .partition(|s| s.parent().is_some_and(|p| ids.contains(p)));
            for t in tops {
                let tid = t.id.clone();
                c.spaces.push(t);
                c.spaces.extend(
                    tasks
                        .iter()
                        .filter(|x| x.parent() == Some(tid.as_str()))
                        .cloned(),
                );
            }
        });
    }

    #[allow(dead_code)]
    pub(crate) fn move_space_to(&mut self, id: &str, to: usize) {
        let id = id.to_string();
        if self.cfg.spaces.iter().position(|s| s.id == id) == Some(to) {
            return;
        }
        self.edit(|c| {
            if let Some(i) = c.spaces.iter().position(|s| s.id == id) {
                let sp = c.spaces.remove(i);
                let to = to.min(c.spaces.len());
                c.spaces.insert(to, sp);
            }
        });
    }

    /// Move a pane so it ends up at index `to` within its space.
    pub(crate) fn move_pane_to(&mut self, space: &str, pane: &str, to: usize) {
        let (space, pane) = (space.to_string(), pane.to_string());
        self.edit(|c| {
            if let Some(s) = c.space_mut(&space) {
                if let Some(i) = s.panes.iter().position(|p| p.id == pane) {
                    if i != to {
                        let p = s.panes.remove(i);
                        let to = to.min(s.panes.len());
                        s.panes.insert(to, p);
                    }
                }
            }
        });
    }

    pub(crate) fn duplicate_pane(&mut self, space: &str, pane: &str) {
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

    /// Make a pane in a click and start it: a terminal, Claude Code, Codex, or an SSH connection
    /// to `host`.
    pub(crate) fn quick_pane(
        &mut self,
        space_id: &str,
        item: &agentdeck_core::model::QuickItem,
        host: &str,
    ) {
        let mut c = self.cfg.clone();
        let Some(space) = c.space_mut(space_id) else {
            return;
        };
        let id = space.add_quick_pane(item, host);
        if self.save_config(c).is_ok() {
            let target = format!("{space_id}/{id}");
            self.start(&target, false);
            self.select(space_id);
        }
    }

    /// + > an agent other than Claude Code and Codex: a pane that runs its program, started.
    pub(crate) fn agent_pane(&mut self, space_id: &str, name: &str, program: &str, icon: &str) {
        let mut c = self.cfg.clone();
        let Some(space) = c.space_mut(space_id) else {
            return;
        };
        let id = space.add_agent_pane(name, program, icon);
        if self.save_config(c).is_ok() {
            self.start(&format!("{space_id}/{id}"), false);
            self.select(space_id);
        }
    }

    /// + > Temporary browser: a tab of the space that is not saved.
    pub(crate) fn new_temp_web(&mut self, sid: &str) {
        let id = self.web.free_temp_id(sid);
        let id = self.web.open(sid, "", Some(&id));
        self.tabs.insert(sid.to_string(), Some(id));
        self.save_ui_state();
    }

    /// Every browser tab is a pane of its space: a tab opened another way (an agent, a link to a
    /// new window, an older AgentDeck) gets a browser pane named like the tab, at its page.
    pub(crate) fn ensure_web_pane(&mut self, target: &str) {
        let Some((sid, pid)) = target.split_once('/') else {
            return;
        };
        // a viewer tab (show_image) only shows something: not a pane
        if agentdeck_core::cdp::is_viewer(target) {
            return;
        }
        if self.cfg.space(sid).is_none_or(|s| s.pane(pid).is_some()) {
            return;
        }
        let url = self
            .web
            .tabs
            .get(target)
            .map(|w| w.url.clone())
            .unwrap_or_else(|| "about:blank".into());
        let (sid, pid) = (sid.to_string(), pid.to_string());
        self.edit(|c| {
            if let Some(s) = c.space_mut(&sid) {
                s.panes.push(agentdeck_core::Pane {
                    id: pid.clone(),
                    kind: PaneKind::Web,
                    url: Some(url.clone()),
                    ..agentdeck_core::Pane::default()
                });
            }
        });
    }

    /// The account a space (or one of its panes) runs as, when it has one of its own, and a note
    /// when the repo belongs to another GitHub account. Kept 20 seconds.
    /// The config was replaced: what was worked out from it (the account of a space or pane, the
    /// repo note) is looked at again.
    pub(crate) fn config_changed(&mut self) {
        self.acct_cache.clear();
        self.web.set_panes(
            self.cfg
                .spaces
                .iter()
                .flat_map(|s| s.panes.iter().map(move |p| format!("{}/{}", s.id, p.id)))
                .collect(),
        );
        if let Ok(mut n) = self.mismatch.lock() {
            n.clear();
        }
        // panes that are gone (deleted, renamed, moved, their space removed, by anyone): what
        // the window kept about them goes too, or a new pane with the same name inherits it
        let mut known: BTreeSet<String> = BTreeSet::new();
        known.extend(self.claude_ids.keys().cloned());
        known.extend(self.font_zoom.keys().cloned());
        known.extend(self.resume_next.keys().cloned());
        known.extend(self.card_h.keys().cloned());
        known.extend(self.attention.keys().cloned());
        known.extend(self.work.keys().cloned());
        known.extend(self.exit_seen.iter().cloned());
        known.extend(self.crash_seen.iter().cloned());
        let gone: Vec<String> = known
            .into_iter()
            .filter(|t| {
                self.cfg.pane_at(t).is_none() && !self.sessions.contains_key(t) && !self.web.has(t)
            })
            .collect();
        for t in gone {
            self.forget_pane(&t);
        }
    }

    /// A console's run ended (its tab closed): what the window noted about that run.
    pub(crate) fn forget_run(&mut self, t: &str) {
        self.attention.remove(t);
        self.agent_busy.remove(t);
        self.bell_busy.remove(t);
        self.agent_notified.remove(t);
        self.exit_seen.remove(t);
        self.ready_seen.remove(t);
        self.crash_seen.remove(t);
        self.ended_kept.remove(t);
        self.quiet_until.remove(t);
        self.work.remove(t);
        self.work_since.remove(t);
        self.ended_at.remove(t);
        self.link_down.remove(t);
        self.ready_marked.remove(t);
        self.console_started.remove(t);
        self.claude_watch.remove(t);
        self.codex_watch.remove(t);
        self.color_sync.remove(t);
        self.resumed.remove(t);
    }

    /// A pane is gone: its run, and what belonged to the pane (its Claude session to resume,
    /// its zoom, its card's height, where its own window was).
    pub(crate) fn forget_pane(&mut self, t: &str) {
        self.forget_run(t);
        self.resume_next.remove(t);
        self.font_zoom.remove(t);
        self.card_h.remove(t);
        self.popped_at.remove(t);
        if self.claude_ids.remove(t).is_some() {
            if let Some(h) = &self.home {
                write_state(
                    &h.dir,
                    "claude_sessions.json",
                    &serde_json::to_value(&self.claude_ids).unwrap_or_default(),
                );
            }
        }
    }
}

/// The desktop's light or dark mode where the window system doesn't tell (Linux): asked from
/// `gsettings` every few seconds, in the background, once a theme follows it.
#[cfg(target_os = "linux")]
fn desktop_light(wanted: bool) -> Option<bool> {
    use std::sync::atomic::{AtomicU8, Ordering};
    static MODE: AtomicU8 = AtomicU8::new(0); // 0 not known, 1 dark, 2 light
    static STARTED: std::sync::Once = std::sync::Once::new();
    if !wanted {
        return None;
    }
    STARTED.call_once(|| {
        std::thread::spawn(|| loop {
            let out = std::process::Command::new("gsettings")
                .args(["get", "org.gnome.desktop.interface", "color-scheme"])
                .output();
            if let Ok(o) = out {
                if o.status.success() {
                    let dark = String::from_utf8_lossy(&o.stdout).contains("dark");
                    MODE.store(if dark { 1 } else { 2 }, Ordering::Relaxed);
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
        });
    });
    match MODE.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

#[cfg(not(target_os = "linux"))]
fn desktop_light(_wanted: bool) -> Option<bool> {
    None
}
