//! The Git view of a space (Overview → View: Git): who the space acts as (its git identity, its
//! GitHub login, each pane's agent account), the files changed in its repository (staged and
//! not) with a diff of the one picked, and the actions: stage, unstage, discard, commit, switch or
//! make a branch, fetch, pull, push. The work is done by `agentdeck_core::gitview` on threads of
//! their own, so the window never waits for git.

use crate::theme;
use agentdeck_core::gitview::{self, Change, Line, State};
use agentdeck_core::{Config, Space};
use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Shared<T> = Arc<Mutex<T>>;
/// A diff asked for: (repo, file, staged side) and its lines.
type DiffSlot = Shared<Option<((PathBuf, String, bool), Result<Vec<Line>, String>)>>;

/// Who a space acts as, looked up off the UI thread (it reads login files).
#[derive(Clone, Default)]
struct Who {
    /// "Name <email>", or None for the machine's own git identity.
    commits_as: Option<String>,
    ssh_key: Option<String>,
    /// The GitHub CLI login of the space (its GH_CONFIG_DIR), if it has one.
    gh: Option<String>,
    /// "this repo belongs to X" when that isn't the space's GitHub account.
    owner_note: Option<String>,
    /// Each pane with an agent: (pane name, agent, account profile, who is logged in).
    panes: Vec<(String, String, String, Option<String>)>,
}

#[derive(Default)]
pub struct GitView {
    space: String,
    repos: Vec<(String, PathBuf)>,
    repos_at: Option<Instant>,
    repo: Option<PathBuf>,
    who: Shared<Option<(String, Who)>>,
    who_at: Option<(String, Instant)>,
    state: Shared<Option<(PathBuf, Result<State, String>)>>,
    state_at: Option<Instant>,
    loading: Arc<AtomicBool>,
    /// The file picked: its change and whether it is the staged side.
    sel: Option<(Change, bool)>,
    diff: DiffSlot,
    branches: Shared<Vec<String>>,
    message: String,
    new_branch: String,
    /// The last action's result: (text, failed, when).
    note: Shared<Option<(String, bool, Instant)>>,
    busy: Arc<AtomicBool>,
    /// A file whose changes are about to be thrown away: waits for a yes.
    confirm: Option<Change>,
}

impl GitView {
    /// Look at the repository again soon (after an action, or when the view opens).
    fn stale(&mut self) {
        self.state_at = None;
    }

    fn refresh(&mut self, ctx: &egui::Context, space: &Space, cfg: &Config) {
        // the space's repos: every 15 s (it reads folders)
        if self.space != space.id
            || self
                .repos_at
                .is_none_or(|t| t.elapsed() > Duration::from_secs(15))
        {
            if self.space != space.id {
                self.repo = None;
                self.sel = None;
                self.message.clear();
                self.stale();
            }
            self.space = space.id.clone();
            self.repos = agentdeck_core::repos::find(space)
                .into_iter()
                .map(|r| (r.name, r.path))
                .collect();
            self.repos_at = Some(Instant::now());
        }
        if self
            .repo
            .as_ref()
            .is_none_or(|r| !self.repos.iter().any(|(_, p)| p == r))
        {
            self.repo = self.repos.first().map(|(_, p)| p.clone());
            self.sel = None;
            self.stale();
        }
        // who the space acts as: every 30 s
        if self
            .who_at
            .as_ref()
            .is_none_or(|(s, t)| *s != space.id || t.elapsed() > Duration::from_secs(30))
        {
            self.who_at = Some((space.id.clone(), Instant::now()));
            let (space, cfg, out, ctx) =
                (space.clone(), cfg.clone(), self.who.clone(), ctx.clone());
            std::thread::spawn(move || {
                let w = who(&space, &cfg);
                if let Ok(mut o) = out.lock() {
                    *o = Some((space.id.clone(), w));
                }
                ctx.request_repaint();
            });
        }
        // the repository's state: every 3 s while the view is open
        let Some(repo) = self.repo.clone() else {
            return;
        };
        if self
            .state_at
            .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
            && !self.loading.swap(true, Ordering::Relaxed)
        {
            self.state_at = Some(Instant::now());
            let (out, busy, ctx, branches) = (
                self.state.clone(),
                self.loading.clone(),
                ctx.clone(),
                self.branches.clone(),
            );
            std::thread::spawn(move || {
                let st = gitview::state(&repo).map_err(|e| format!("{e:#}"));
                if let Ok(b) = gitview::branches(&repo) {
                    if let Ok(mut x) = branches.lock() {
                        *x = b;
                    }
                }
                if let Ok(mut o) = out.lock() {
                    *o = Some((repo, st));
                }
                busy.store(false, Ordering::Relaxed);
                ctx.request_repaint();
            });
        }
        ctx.request_repaint_after(Duration::from_secs(3));
    }

    /// Ask for the diff of the picked file (once per pick, or after the file changed).
    fn load_diff(&self, ctx: &egui::Context, repo: PathBuf, c: Change, staged: bool) {
        let key = (repo.to_path_buf(), c.path.clone(), staged);
        let (out, ctx) = (self.diff.clone(), ctx.clone());
        std::thread::spawn(move || {
            let d = gitview::diff(&repo, &c, staged).map_err(|e| format!("{e:#}"));
            if let Ok(mut o) = out.lock() {
                *o = Some((key, d));
            }
            ctx.request_repaint();
        });
    }

    /// Run an action off the UI thread; its result shows under the buttons, and the view looks
    /// at the repository again.
    fn act(
        &mut self,
        ctx: &egui::Context,
        what: impl FnOnce() -> anyhow::Result<String> + Send + 'static,
    ) {
        if self.busy.swap(true, Ordering::Relaxed) {
            return;
        }
        let (note, busy, ctx) = (self.note.clone(), self.busy.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = what();
            if let Ok(mut n) = note.lock() {
                *n = Some(match r {
                    Ok(t) => (t, false, Instant::now()),
                    Err(e) => (format!("{e:#}"), true, Instant::now()),
                });
            }
            busy.store(false, Ordering::Relaxed);
            ctx.request_repaint();
        });
        self.stale();
        if let Ok(mut d) = self.diff.lock() {
            *d = None;
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, space: &Space, cfg: &Config) {
        let ctx = ui.ctx().clone();
        self.refresh(&ctx, space, cfg);
        let id = space.git_identity.clone();

        // ---------------------------------------------------------------- who it acts as
        let who = self
            .who
            .lock()
            .ok()
            .and_then(|w| w.clone())
            .filter(|(s, _)| *s == space.id)
            .map(|(_, w)| w);
        crate::kit::card()
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                match &who {
                    None => {
                        ui.label(
                            RichText::new("Looking up who this space acts as…")
                                .small()
                                .color(theme::muted()),
                        );
                    }
                    Some(w) => {
                        let r = ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Commits as").small().color(theme::muted()));
                            ui.label(
                                RichText::new(
                                    w.commits_as
                                        .clone()
                                        .unwrap_or_else(|| "this PC's git identity".into()),
                                )
                                .strong(),
                            );
                            ui.label(RichText::new("·").color(theme::muted()));
                            ui.label(RichText::new("pushes with").small().color(theme::muted()));
                            let push = match (&w.gh, &w.ssh_key) {
                                (Some(g), _) => format!("GitHub {g}"),
                                (None, Some(k)) => format!("SSH key {k}"),
                                (None, None) => "this PC's git login".into(),
                            };
                            ui.label(RichText::new(push).strong());
                        });
                        r.response
                            .on_hover_text("Change who it acts as: Edit space → Accounts");
                        if let Some(n) = &w.owner_note {
                            ui.label(
                                RichText::new(format!("⚠ {n}"))
                                    .small()
                                    .color(theme::attention()),
                            );
                        }
                        // the agents' accounts on one line; where to change it on hover
                        if !w.panes.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for (pane, agent, profile, login) in &w.panes {
                                    ui.label(RichText::new(pane).small().strong());
                                    ui.label(
                                        RichText::new(format!(
                                            "{agent} · {profile}{}",
                                            login
                                                .as_ref()
                                                .map(|l| format!(" ({l})"))
                                                .unwrap_or_default()
                                        ))
                                        .small()
                                        .color(theme::muted()),
                                    );
                                    ui.add_space(8.0);
                                }
                            });
                        }
                    }
                }
            });
        ui.add_space(6.0);

        if self.repos.is_empty() {
            ui.label(
                RichText::new("This space's folders aren't in a git repository.")
                    .color(theme::muted()),
            );
            return;
        }
        let Some(repo) = self.repo.clone() else {
            return;
        };

        // ---------------------------------------------------------------- repo, branch, sync
        let state = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.clone())
            .filter(|(p, _)| *p == repo)
            .map(|(_, s)| s);
        let busy = self.busy.load(Ordering::Relaxed);
        ui.horizontal(|ui| {
            if self.repos.len() > 1 {
                let cur = self
                    .repos
                    .iter()
                    .find(|(_, p)| *p == repo)
                    .map(|(n, _)| n.clone())
                    .unwrap_or_default();
                egui::ComboBox::from_id_salt("git-repo")
                    .selected_text(cur)
                    .show_ui(ui, |ui| {
                        for (n, p) in self.repos.clone() {
                            if ui.selectable_label(p == repo, n).clicked() {
                                self.repo = Some(p);
                                self.sel = None;
                                self.stale();
                            }
                        }
                    });
            } else {
                ui.label(RichText::new(&self.repos[0].0).strong());
            }
            if let Some(Ok(st)) = &state {
                let branches = self.branches.lock().map(|b| b.clone()).unwrap_or_default();
                egui::ComboBox::from_id_salt("git-branch")
                    .selected_text(format!("⎇ {}", st.branch))
                    .show_ui(ui, |ui| {
                        for b in branches {
                            if ui.selectable_label(b == st.branch, &b).clicked() && b != st.branch {
                                let (r, b2) = (repo.to_path_buf(), b.clone());
                                self.act(&ctx, move || {
                                    gitview::switch(&r, &b2).map(|_| format!("on {b2} now"))
                                });
                            }
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_branch)
                                    .hint_text("new branch")
                                    .desired_width(140.0),
                            );
                            if ui.button("Create").clicked() && !self.new_branch.trim().is_empty() {
                                let (r, b) =
                                    (repo.to_path_buf(), self.new_branch.trim().to_string());
                                self.new_branch.clear();
                                self.act(&ctx, move || {
                                    gitview::create_branch(&r, &b)
                                        .map(|_| format!("made {b} and switched to it"))
                                });
                            }
                        });
                    });
                let sync = match (&st.upstream, st.ahead, st.behind) {
                    (None, _, _) => "no upstream yet".to_string(),
                    (Some(u), 0, 0) => format!("in step with {u}"),
                    (Some(u), a, b) => format!("{a} to push, {b} to pull ({u})"),
                };
                ui.label(RichText::new(sync).small().color(theme::muted()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let has_up = st.upstream.is_some();
                    for (label, what, tip) in [
                        ("Push", "push", "Send your commits, as this space's account"),
                        (
                            "Pull",
                            "pull",
                            "Bring in new commits (only when nothing needs merging)",
                        ),
                        (
                            "Fetch",
                            "fetch",
                            "Look for new commits without changing anything",
                        ),
                    ] {
                        if ui
                            .add_enabled(!busy, egui::Button::new(label))
                            .on_hover_text(tip)
                            .clicked()
                        {
                            let (r, i) = (repo.to_path_buf(), id.clone());
                            self.act(&ctx, move || gitview::sync(&r, i.as_ref(), what, has_up));
                        }
                    }
                    if busy {
                        ui.spinner();
                    }
                });
            }
        });
        if let Some((text, failed, at)) = self.note.lock().ok().and_then(|n| n.clone()) {
            if at.elapsed() < Duration::from_secs(if failed { 20 } else { 6 }) {
                let col = if failed {
                    theme::failed()
                } else {
                    theme::running()
                };
                ui.label(RichText::new(text).small().color(col));
            }
        }
        ui.add_space(4.0);

        let st = match state {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(theme::failed()));
                return;
            }
            Some(Ok(st)) => st,
        };
        // the picked file is gone (committed, discarded): nothing picked
        if let Some((c, staged)) = &self.sel {
            let list = if *staged { &st.staged } else { &st.unstaged };
            if !list.iter().any(|x| x.path == c.path) {
                self.sel = None;
            }
        }

        // ---------------------------------------------------------------- files | diff
        let avail = ui.available_size();
        let left_w = (avail.x * 0.34).clamp(260.0, 460.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, avail.y),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| self.files(ui, &ctx, &repo, &st, id.as_ref(), busy),
            );
            ui.separator();
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), avail.y),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| self.diff_view(ui, &ctx, &repo),
            );
        });
    }

    fn files(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        repo: &std::path::Path,
        st: &State,
        id: Option<&agentdeck_core::model::GitIdentity>,
        busy: bool,
    ) {
        let list_h = (ui.available_height() - 100.0).max(160.0);
        egui::ScrollArea::vertical()
            .id_salt("git-files")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Staged ({})", st.staged.len())).strong());
                });
                if st.staged.is_empty() {
                    ui.label(
                        RichText::new("Nothing staged: stage files below to commit them.")
                            .small()
                            .color(theme::muted()),
                    );
                }
                for c in st.staged.clone() {
                    self.file_row(ui, ctx, repo, &c, true);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Changes ({})", st.unstaged.len())).strong());
                    if !st.unstaged.is_empty()
                        && ui
                            .small_button("Stage all")
                            .on_hover_text("git add -A")
                            .clicked()
                    {
                        let r = repo.to_path_buf();
                        self.act(ctx, move || {
                            gitview::stage_all(&r).map(|_| "staged everything".into())
                        });
                    }
                });
                if st.unstaged.is_empty() {
                    ui.label(
                        RichText::new("No other changes.")
                            .small()
                            .color(theme::muted()),
                    );
                }
                for c in st.unstaged.clone() {
                    self.file_row(ui, ctx, repo, &c, false);
                }
            });
        // throwing changes away asks first
        if let Some(c) = self.confirm.clone() {
            crate::kit::card().show(ui, |ui| {
                ui.label(
                    RichText::new(if c.kind == "untracked" {
                        format!(
                            "Delete {}? It was never committed: it can't be brought back.",
                            c.path
                        )
                    } else {
                        format!(
                            "Throw away your changes to {}? They can't be brought back.",
                            c.path
                        )
                    })
                    .small()
                    .color(theme::attention()),
                );
                ui.horizontal(|ui| {
                    if ui.button("Throw away").clicked() {
                        let r = repo.to_path_buf();
                        let c2 = c.clone();
                        self.confirm = None;
                        self.act(ctx, move || {
                            gitview::discard(&r, &c2).map(|_| format!("threw away {}", c2.path))
                        });
                    }
                    if ui.button("Keep").clicked() {
                        self.confirm = None;
                    }
                });
            });
        }
        // the commit
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::multiline(&mut self.message)
                .hint_text("Commit message")
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        let can = !st.staged.is_empty() && !self.message.trim().is_empty() && !busy;
        if ui
            .add_enabled(
                can,
                egui::Button::new(
                    RichText::new(format!("Commit {} file(s)", st.staged.len())).strong(),
                ),
            )
            .on_disabled_hover_text("Stage files and write a message first")
            .clicked()
        {
            let (r, i, m) = (repo.to_path_buf(), id.cloned(), self.message.clone());
            self.message.clear();
            self.act(ctx, move || gitview::commit(&r, i.as_ref(), &m));
        }
    }

    fn file_row(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        repo: &std::path::Path,
        c: &Change,
        staged: bool,
    ) {
        let picked = self
            .sel
            .as_ref()
            .is_some_and(|(s, st)| s.path == c.path && *st == staged);
        let (letter, col) = match c.kind {
            "new" | "untracked" => ("A", theme::running()),
            "deleted" => ("D", theme::failed()),
            "renamed" => ("R", theme::accent()),
            "conflict" => ("!", theme::attention()),
            _ => ("M", theme::waiting()),
        };
        let name = c.path.rsplit('/').next().unwrap_or(&c.path).to_string();
        let dir = c
            .path
            .strip_suffix(&name)
            .unwrap_or("")
            .trim_end_matches('/');
        let row = ui.horizontal(|ui| {
            ui.label(RichText::new(letter).monospace().strong().color(col));
            let r = ui.selectable_label(picked, RichText::new(&name));
            if !dir.is_empty() {
                ui.label(RichText::new(dir).small().color(theme::muted()));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if staged {
                    if ui.small_button("−").on_hover_text("Unstage").clicked() {
                        let (r2, p) = (repo.to_path_buf(), c.path.clone());
                        self.act(ctx, move || {
                            gitview::unstage(&r2, &p).map(|_| format!("unstaged {p}"))
                        });
                    }
                } else {
                    if ui.small_button("+").on_hover_text("Stage").clicked() {
                        let (r2, p) = (repo.to_path_buf(), c.path.clone());
                        self.act(ctx, move || {
                            gitview::stage(&r2, &p).map(|_| format!("staged {p}"))
                        });
                    }
                    if c.kind != "conflict"
                        && ui
                            .small_button("↶")
                            .on_hover_text(if c.kind == "untracked" {
                                "Delete this new file"
                            } else {
                                "Throw away these changes"
                            })
                            .clicked()
                    {
                        self.confirm = Some(c.clone());
                    }
                }
            });
            r
        });
        let r = row.inner.on_hover_text(match &c.from {
            Some(f) => format!("{} (was {f})", c.path),
            None => c.path.clone(),
        });
        if r.clicked() {
            self.sel = Some((c.clone(), staged));
            if let Ok(mut d) = self.diff.lock() {
                *d = None;
            }
            self.load_diff(ctx, repo.to_path_buf(), c.clone(), staged);
        }
    }

    fn diff_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, repo: &std::path::Path) {
        let Some((c, staged)) = self.sel.clone() else {
            ui.label(RichText::new("Pick a file to see its changes.").color(theme::muted()));
            return;
        };
        let key = (repo.to_path_buf(), c.path.clone(), staged);
        let d = self.diff.lock().ok().and_then(|d| d.clone());
        let lines = match d {
            Some((k, r)) if k == key => r,
            _ => {
                // the file may have changed since: ask again with the state
                if self.state_at.is_none() {
                    self.load_diff(ctx, repo.to_path_buf(), c.clone(), staged);
                }
                ui.spinner();
                return;
            }
        };
        let lines = match lines {
            Ok(l) => l,
            Err(e) => {
                ui.label(RichText::new(e).color(theme::failed()));
                return;
            }
        };
        let (added, removed) = gitview::counts(&lines);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&c.path).strong());
            ui.label(
                RichText::new(if staged { "staged" } else { "not staged" })
                    .small()
                    .color(theme::muted()),
            );
            ui.label(RichText::new(format!("+{added}")).color(theme::running()));
            ui.label(RichText::new(format!("−{removed}")).color(theme::failed()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Copy")
                    .on_hover_text("Copy this diff (select lines to copy only some)")
                    .clicked()
                {
                    ui.ctx().copy_text(diff_text(&c.path, &lines));
                }
            });
        });
        ui.add_space(2.0);
        let font = egui::FontId::monospace(theme::fs(12.5));
        let row_h = (ui.fonts_mut(|f| f.row_height(&font)) + 3.0).round();
        let green = Color32::from_rgba_unmultiplied(46, 160, 67, 40);
        let red = Color32::from_rgba_unmultiplied(248, 81, 73, 40);
        let gutter = Color32::from_rgba_unmultiplied(0, 0, 0, 40);
        egui::ScrollArea::both()
            .id_salt(("git-diff", &c.path, staged))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, lines.len(), |ui, range| {
                // one block, like an editor: no gaps between the lines
                ui.spacing_mut().item_spacing.y = 0.0;
                for l in &lines[range] {
                    let (old, new, mark, text, bg, fg) = match l {
                        Line::Hunk(h) => (
                            String::new(),
                            String::new(),
                            " ",
                            h.as_str(),
                            Color32::TRANSPARENT,
                            theme::accent(),
                        ),
                        Line::Same { old, new, text } => (
                            old.to_string(),
                            new.to_string(),
                            " ",
                            text.as_str(),
                            Color32::TRANSPARENT,
                            theme::text(),
                        ),
                        Line::Added { new, text } => (
                            String::new(),
                            new.to_string(),
                            "+",
                            text.as_str(),
                            green,
                            theme::text(),
                        ),
                        Line::Removed { old, text } => (
                            old.to_string(),
                            String::new(),
                            "−",
                            text.as_str(),
                            red,
                            theme::text(),
                        ),
                        Line::Note(n) => (
                            String::new(),
                            String::new(),
                            " ",
                            n.as_str(),
                            Color32::TRANSPARENT,
                            theme::muted(),
                        ),
                    };
                    let w = ui.available_width().max(600.0);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
                    let p = ui.painter();
                    if bg != Color32::TRANSPARENT {
                        p.rect_filled(rect, 0.0, bg);
                    }
                    // the gutter: line numbers and the mark, drawn (not part of what is copied)
                    let y = rect.center().y;
                    let at = |x: f32| egui::pos2(rect.left() + x, y);
                    p.rect_filled(
                        egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2(rect.left() + 84.0, rect.bottom()),
                        ),
                        0.0,
                        gutter,
                    );
                    p.text(
                        at(34.0),
                        egui::Align2::RIGHT_CENTER,
                        &old,
                        font.clone(),
                        theme::muted(),
                    );
                    p.text(
                        at(72.0),
                        egui::Align2::RIGHT_CENTER,
                        &new,
                        font.clone(),
                        theme::muted(),
                    );
                    p.text(at(90.0), egui::Align2::LEFT_CENTER, mark, font.clone(), fg);
                    // the text itself: real text, so it can be selected and copied
                    let text_rect = egui::Rect::from_min_max(
                        egui::pos2(rect.left() + 106.0, rect.top()),
                        rect.max,
                    );
                    ui.put(
                        text_rect,
                        egui::Label::new(
                            RichText::new(text.replace('\t', "    "))
                                .font(font.clone())
                                .color(fg),
                        )
                        .selectable(true)
                        .extend(),
                    );
                }
            });
    }
}

/// A diff as text again (for copying): "+ added", "- removed", "  same".
fn diff_text(path: &str, lines: &[Line]) -> String {
    let mut out = format!("--- {path}\n");
    for l in lines {
        match l {
            Line::Hunk(h) => out.push_str(h),
            Line::Same { text, .. } => {
                out.push(' ');
                out.push_str(text);
            }
            Line::Added { text, .. } => {
                out.push('+');
                out.push_str(text);
            }
            Line::Removed { text, .. } => {
                out.push('-');
                out.push_str(text);
            }
            Line::Note(n) => {
                out.push_str("\\ ");
                out.push_str(n);
            }
        }
        out.push('\n');
    }
    out
}

/// Who `space` acts as: its git identity, its GitHub login, the account of each agent pane.
fn who(space: &Space, cfg: &Config) -> Who {
    let gi = space.git_identity.clone().unwrap_or_default();
    let set = |o: &Option<String>| {
        o.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    let commits_as = match (set(&gi.name), set(&gi.email)) {
        (Some(n), Some(e)) => Some(format!("{n} <{e}>")),
        (Some(n), None) => Some(n),
        (None, Some(e)) => Some(format!("<{e}>")),
        (None, None) => None,
    };
    let gh = set(&gi.gh_config).and_then(|d| {
        agentdeck_core::accounts::gh_login(&PathBuf::from(agentdeck_core::util::expand(&d)))
    });
    let panes = space
        .panes
        .iter()
        .filter_map(|p| {
            let a = p.agent.as_ref()?;
            let l = agentdeck_core::accounts::label(cfg, space, Some(p));
            Some((
                p.display_name().to_string(),
                format!("{:?}", a.kind),
                l.profile,
                l.login,
            ))
        })
        .collect();
    Who {
        commits_as,
        ssh_key: set(&gi.ssh_key),
        gh,
        owner_note: agentdeck_core::accounts::owner_mismatch(space),
        panes,
    }
}
