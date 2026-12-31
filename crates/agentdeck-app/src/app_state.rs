//! What the window remembers between runs (state/ui.json): its place, the space and tabs in
//! front, splits.

use super::*;

impl App {
    /// Open where the window was last time, and keep its place up to date in state/ui.json.
    pub(crate) fn remember_window(&mut self, ctx: &egui::Context) {
        if self.hwnd == 0 {
            return;
        }
        if !self.win_restored {
            self.win_restored = true;
            let saved = self
                .home
                .as_ref()
                .and_then(|h| std::fs::read_to_string(h.dir.join("state").join("ui.json")).ok())
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .map(|v| v["window"].clone());
            let view = self
                .home
                .as_ref()
                .and_then(|h| std::fs::read_to_string(h.dir.join("state").join("ui.json")).ok())
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .map(|v| v["view"].clone())
                .filter(|v| v.is_object());
            if let Some(v) = view {
                self.view_saved = v.clone();
                self.view_restore = Some(v);
                self.view_started = Instant::now();
            }
            if let Some(w) = saved.filter(|w| w.is_object()) {
                let n = |k: &str| w[k].as_i64().map(|v| v as i32);
                if let (Some(x), Some(y), Some(wd), Some(ht)) = (n("x"), n("y"), n("w"), n("h")) {
                    let r = [x, y, wd.max(400), ht.max(300)];
                    // only where a screen still is; else the default place stays
                    if chrome::on_a_screen(r) && chrome::place_window(r) {
                        self.win_rect = Some(r);
                    }
                    if w["maximized"].as_bool() == Some(true) && self.win_rect.is_some() {
                        self.win_max = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                    }
                }
            }
            return;
        }
        let maxed = chrome::maximized(ctx);
        let mut changed = self.restore_view(ctx);
        if maxed != self.win_max {
            self.win_max = maxed;
            changed = true;
        }
        // a maximized window keeps the rectangle it will go back to
        if !maxed {
            if let Some(r) = chrome::window_rect() {
                if self.win_rect != Some(r) {
                    self.win_rect = Some(r);
                    changed = true;
                }
            }
        }
        if changed {
            self.win_changed = Some(Instant::now());
        }
        if let Some(at) = self.win_changed {
            if at.elapsed() >= Duration::from_secs(1) {
                self.win_changed = None;
                self.save_ui_state();
            } else {
                ctx.request_repaint_after(Duration::from_millis(1100) - at.elapsed());
            }
        }
    }

    /// What is in front now, to be written to state/ui.json: the space, the tab of each space
    /// that has an open console, and the splits.
    pub(crate) fn view_now(&self) -> serde_json::Value {
        let tabs: std::collections::BTreeMap<&String, &String> = self
            .tabs
            .iter()
            .filter_map(|(s, t)| {
                t.as_ref()
                    .filter(|t| self.sessions.contains_key(*t) || self.web.has(t))
                    .map(|t| (s, t))
            })
            .collect();
        let splits: std::collections::BTreeMap<&String, &split::Layout> = self
            .splits
            .iter()
            .filter(|(_, l)| l.iter().flatten().all(|t| self.sessions.contains_key(t)))
            .collect();
        serde_json::json!({
            "selected": self.selected, "tabs": tabs, "splits": splits,
            "split_sizes": self.split_sizes,
        })
    }

    /// Put back the space, tabs and splits of last time as the consoles come back; then keep the
    /// current view written. Returns true when the saved view changed.
    pub(crate) fn restore_view(&mut self, ctx: &egui::Context) -> bool {
        let Some(saved) = self.view_restore.clone() else {
            let now = self.view_now();
            if now != self.view_saved {
                self.view_saved = now;
                return true;
            }
            return false;
        };
        // you took over: stop putting things back
        let touched = ctx.input(|i| {
            i.pointer.any_pressed()
                || i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
        });
        let mut waiting = false;
        if !self.view_applied.contains("selected") {
            self.view_applied.insert("selected".into());
            if let Some(s) = saved["selected"]
                .as_str()
                .filter(|s| self.cfg.space(s).is_some())
            {
                self.selected = Some(s.to_string());
            }
        }
        if let Some(tabs) = saved["tabs"].as_object() {
            for (space, t) in tabs {
                let key = format!("tab:{space}");
                let Some(t) = t.as_str() else { continue };
                if self.view_applied.contains(&key) {
                    continue;
                }
                if self.sessions.contains_key(t) || self.web.has(t) {
                    self.view_applied.insert(key);
                    if self.tabs.get(space).cloned().flatten().is_none() {
                        self.tabs.insert(space.clone(), Some(t.to_string()));
                        if self.selected.as_deref() == Some(space.as_str()) {
                            if let Some(s) = self.sessions.get_mut(t) {
                                s.want_focus = true;
                            }
                        }
                    }
                } else {
                    waiting = true;
                }
            }
        }
        if self.view_applied.insert("split_sizes".into()) {
            if let Ok(sizes) = serde_json::from_value(saved["split_sizes"].clone()) {
                self.split_sizes = sizes;
            }
        }
        if let Some(splits) = saved["splits"].as_object() {
            for (space, l) in splits {
                let key = format!("split:{space}");
                if self.view_applied.contains(&key) {
                    continue;
                }
                let layout: Option<split::Layout> = serde_json::from_value(l.clone()).ok();
                let Some(layout) = layout.filter(|l| split::count(l) >= 2) else {
                    self.view_applied.insert(key);
                    continue;
                };
                if layout
                    .iter()
                    .flatten()
                    .all(|t| self.sessions.contains_key(t))
                {
                    self.view_applied.insert(key);
                    self.splits.entry(space.clone()).or_insert(layout);
                } else {
                    waiting = true;
                }
            }
        }
        if touched || !waiting || self.view_started.elapsed() > Duration::from_secs(30) {
            self.view_restore = None;
            self.view_saved = self.view_now();
            return true;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        false
    }

    /// state/ui.json: what the window remembers between runs (slim sidebar, views, the Git
    /// view's choices, the window's place, browser tabs, the version whose "what's new" was
    /// shown…).
    pub(crate) fn save_ui_state(&self) {
        if let Some(h) = &self.home {
            let dir = h.dir.join("state");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join("ui.json");
            // what isn't known yet (the window's place and view are read on the first frame)
            // keeps what was saved, not null
            let before: serde_json::Value = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let mut v = serde_json::json!({
                "sidebar_slim": self.sidebar_slim,
                "tools_height": self.tools.limit,
                "agent_setup_seen": self.agent_setup_seen,
                "panes_view": match self.panes_view { PanesView::Board => "board", PanesView::Git => "git", PanesView::Cards => "cards" },
                "git_tab": self.git.tab_name(),
                "git_lanes": self.git.lanes_name(),
                "git_split": self.git.split(),
                "git_shares": self.git.shares(),
                "seen_version": agentdeck_core::update::CURRENT,
                "notifications_paused": notify::paused(),
                "tasks_hidden": self.tasks_hidden,
                "web_tabs": self.web.saved(),
                "console_size": terminal::last_size(),
                "view": self.view_saved,
                "window": self.win_rect.map(|r| serde_json::json!({
                    "x": r[0], "y": r[1], "w": r[2], "h": r[3], "maximized": self.win_max
                })),
            });
            if v["window"].is_null() {
                v["window"] = before["window"].clone();
            }
            if v["view"].is_null() {
                v["view"] = before["view"].clone();
            }
            // written whole or not at all: a crash halfway would lose every setting in it
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, v.to_string()).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
}
