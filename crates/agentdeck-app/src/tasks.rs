//! Tasks: git worktrees on their own branch, with an agent in them.

use super::*;

impl App {
    pub(crate) fn task_action(&mut self, id: &str, a: TaskAct) {
        use tasks_ui::{Confirm, ConfirmKind};
        let Some(s) = self.cfg.space(id).cloned() else {
            return;
        };
        let Some(info) = s.task.clone() else { return };
        let folder = agentdeck_core::task::folder_of(&s).unwrap_or_default();
        match a {
            TaskAct::Code => {
                let ed = self.cfg.settings.editor.clone();
                match agentdeck_core::editors::open(&ed, Some(&folder), None, None) {
                    Ok(said) => self.note(said, false),
                    Err(e) => {
                        let _ = agentdeck_core::util::open_path(std::path::Path::new(&folder));
                        self.note(format!("{e:#}: opened the folder instead"), false);
                    }
                }
            }
            TaskAct::Merge => {
                self.tasks.confirm = Some(Confirm {
                    kind: ConfirmKind::Merge,
                    task: id.into(),
                    title: format!("Merge {} into {}?", info.branch, info.base),
                    text: format!(
                        "Its commits go into {} in the repo's folder, then the task's folder and \
                         branch are removed and its consoles close. Work not committed yet stops \
                         the merge, and so do conflicts (nothing is changed then).",
                        info.base
                    ),
                });
            }
            TaskAct::Discard => {
                let lose = match agentdeck_core::task::discard_loses(&self.cfg, id) {
                    Ok((0, 0)) => "Nothing in it is lost: it has no changes.".to_string(),
                    Ok((d, c)) => format!(
                        "This throws away {d} changed file(s) and {c} commit(s) not merged. It can't be undone."
                    ),
                    Err(e) => format!(
                        "AgentDeck can't tell what would be lost ({e:#}). Look in its folder first: it can't be undone."
                    ),
                };
                self.tasks.confirm = Some(Confirm {
                    kind: ConfirmKind::Discard,
                    task: id.into(),
                    title: format!("Discard {}?", s.display_name()),
                    text: format!(
                        "Its folder and its branch {} are deleted and its consoles close. {lose}",
                        info.branch
                    ),
                });
            }
            TaskAct::Pr => {
                let (cfg, id, results) =
                    (self.cfg.clone(), id.to_string(), self.tasks.results.clone());
                self.note(
                    format!("pushing {} and opening a pull request…", info.branch),
                    false,
                );
                std::thread::spawn(move || {
                    let r = agentdeck_core::task::push_and_pr(&cfg, &id);
                    if let Ok(mut v) = results.lock() {
                        v.push(match r {
                            Ok(url) => (format!("pull request: {url}"), false),
                            Err(e) => (format!("{e:#}"), true),
                        });
                    }
                });
            }
            TaskAct::Console => {
                if s.pane("shell").is_none() {
                    let sid = id.to_string();
                    self.edit(|c| {
                        if let Some(sp) = c.space_mut(&sid) {
                            sp.panes.push(Pane {
                                id: "shell".into(),
                                ..Default::default()
                            });
                        }
                    });
                }
                self.start(&format!("{id}/shell"), false);
            }
        }
    }

    /// Merge or discard, after the confirmation: close its consoles, then do the git work
    /// off the UI thread (the window picks up the saved config).
    pub(crate) fn run_task_op(&mut self, c: tasks_ui::Confirm) {
        let prefix = format!("{}/", c.task);
        let open: Vec<String> = self
            .sessions
            .keys()
            .filter(|t| t.starts_with(&prefix))
            .cloned()
            .collect();
        for t in open {
            self.close_tab(&t);
        }
        if self.selected.as_deref() == Some(c.task.as_str()) {
            self.selected = self
                .cfg
                .space(&c.task)
                .and_then(|s| s.parent())
                .map(String::from);
        }
        let Some(h) = self.home.clone() else { return };
        let results = self.tasks.results.clone();
        self.note(
            match c.kind {
                tasks_ui::ConfirmKind::Merge => "merging…",
                tasks_ui::ConfirmKind::Discard => "discarding…",
            },
            false,
        );
        std::thread::spawn(move || {
            // the closed consoles let go of the folder a moment later
            let mut last = String::new();
            for attempt in 0..6 {
                std::thread::sleep(Duration::from_millis(if attempt == 0 { 600 } else { 900 }));
                let Ok(_lock) = h.lock() else { continue };
                let Ok(mut cfg) = h.load() else { continue };
                let r = match c.kind {
                    tasks_ui::ConfirmKind::Merge => agentdeck_core::task::merge(&mut cfg, &c.task),
                    tasks_ui::ConfirmKind::Discard => {
                        agentdeck_core::task::discard(&mut cfg, &c.task)
                    }
                };
                match r {
                    Ok(msg) => {
                        let saved = h.save(&cfg).map(|_| msg).map_err(|e| format!("{e:#}"));
                        if let Ok(mut v) = results.lock() {
                            v.push(match saved {
                                Ok(m) => (m, false),
                                Err(e) => (e, true),
                            });
                        }
                        return;
                    }
                    Err(e) => {
                        last = format!("{e:#}");
                        // only a folder still in use is worth another try
                        let busy = last.contains("Permission denied")
                            || last.contains("being used")
                            || last.contains("Invalid argument")
                            || last.contains("failed to delete");
                        if !busy {
                            break;
                        }
                    }
                }
            }
            if let Ok(mut v) = results.lock() {
                v.push((last, true));
            }
        });
    }

    /// Create the task from the dialog, start what it asked for, type the first message.
    pub(crate) fn create_task(&mut self) {
        let Some(mut d) = self.tasks.new.take() else {
            return;
        };
        let mut c = self.cfg.clone();
        let repo_path = d.repos.get(d.repo).map(|(_, p)| p.display().to_string());
        let made = agentdeck_core::task::create(
            &mut c,
            &agentdeck_core::task::NewTask {
                parent: &d.parent,
                name: &d.name,
                from: d.base_branch(),
                starter: d.starter,
                shell: d.shell,
                account: d.account.as_deref(),
                repo: repo_path.as_deref(),
            },
        );
        let id = match made {
            Ok(id) => id,
            Err(e) => {
                d.error = Some(format!("{e:#}"));
                self.tasks.new = Some(d);
                return;
            }
        };
        if let Err(p) = self.save_config(c) {
            self.note(format!("task not saved: {}", p.join("; ")), true);
            return;
        }
        self.select(&id);
        self.start(&id, false);
        let agent = self
            .cfg
            .space(&id)
            .and_then(|s| s.panes.iter().find(|p| p.agent.is_some()))
            .map(|p| format!("{id}/{}", p.id));
        if let (Some(t), Some(h)) = (agent, self.home.clone()) {
            self.tabs.insert(id.clone(), Some(t.clone()));
            let prompt = d.prompt.trim().to_string();
            if !prompt.is_empty() {
                let results = self.tasks.results.clone();
                std::thread::spawn(move || {
                    use agentdeck_core::console;
                    let r =
                        console::wait(&h.dir, &t, Duration::from_secs(3), Duration::from_secs(90))
                            .and_then(|_| console::send(&h.dir, &t, &prompt, true));
                    if let Err(e) = r {
                        if let Ok(mut v) = results.lock() {
                            v.push((format!("{t}: the first message wasn't sent ({e:#})"), true));
                        }
                    }
                });
            }
        }
        self.tasks.stale();
        self.note(format!("task {id} created"), false);
    }

    /// What a task's consoles are doing, for its row.
    pub(crate) fn task_state(&self, s: &Space) -> tasks_ui::TaskState {
        use tasks_ui::TaskState;
        let prefix = format!("{}/", s.id);
        if self.attention.keys().any(|t| t.starts_with(&prefix)) {
            return TaskState::NeedsYou;
        }
        let live: Vec<_> = self
            .sessions
            .iter()
            .filter(|(t, sess)| t.starts_with(&prefix) && !sess.exited())
            .collect();
        if live.is_empty() {
            TaskState::Idle
        } else if live
            .iter()
            .any(|(_, sess)| sess.activity.idle_for() < Duration::from_secs(2))
        {
            TaskState::Working
        } else if live.iter().any(|(t, _)| {
            t.split_once('/')
                .and_then(|(_, p)| s.pane(p))
                .is_some_and(|p| p.agent.is_some())
        }) {
            TaskState::Done
        } else {
            TaskState::Running
        }
    }
}
