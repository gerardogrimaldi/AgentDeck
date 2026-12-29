//! The Git view of a space (Overview → View: Git): who the space acts as (its git identity, its
//! GitHub login, each pane's agent account), the files changed in its repository (staged and
//! not) with a diff of the one picked, and the actions: stage, unstage, discard, commit, switch or
//! make a branch, fetch, pull, push. The work is done by `agentdeck_core::gitview` on threads of
//! their own, so the window never waits for git.

use crate::theme;
use agentdeck_core::gitview::{self, Blamed, Change, Commit, Line, Part, Pick, Row, State};
use agentdeck_core::merge3;
use agentdeck_core::{Config, Space};
use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Shared<T> = Arc<Mutex<T>>;
/// A diff asked for: (repo, file, staged side) and its lines.
type DiffSlot = Shared<Option<((PathBuf, String, bool), Result<Arc<Vec<Line>>, String>)>>;

/// Who a space acts as, looked up off the UI thread (it reads login files).
#[derive(Clone, Default)]
struct Who {
    /// "Name <email>" its commits carry, or None when git has none set there.
    commits_as: Option<String>,
    /// The space sets it (else it is what git has for that folder).
    own_identity: bool,
    /// Who git would push as there, when the space doesn't say.
    pc_push: Option<String>,
    ssh_key: Option<String>,
    /// The GitHub CLI login of the space (its GH_CONFIG_DIR), if it has one.
    gh: Option<String>,
    /// "this repo belongs to X" when that isn't the space's GitHub account.
    owner_note: Option<String>,
    /// Each pane with an agent: (pane name, agent, account profile, who is logged in).
    panes: Vec<(String, String, String, Option<String>)>,
}

/// A change to the config the Git view asks the window to make.
pub enum GitEdit {
    /// Give a space this login (None: back to this PC's own).
    SetSpace(String, Option<agentdeck_core::model::GitIdentity>),
    /// Save a login under a name.
    Save(String, agentdeck_core::model::GitIdentity),
    /// Forget a saved login (spaces keep their copy).
    Remove(String),
}

/// The Logins window: every git login, who uses it, and adding one.
#[derive(Default)]
struct LoginsWin {
    open: bool,
    list: Vec<agentdeck_core::logins::Login>,
    pc: (Option<String>, Option<String>, Option<String>),
    at: Option<Instant>,
    name: String,
    user_name: String,
    email: String,
    ssh: bool,
    ssh_key: String,
    /// The GitHub CLI folder a sign-in was started for, and who is signed in there.
    gh_dir: Option<String>,
    gh_user: Option<String>,
    gh_at: Option<Instant>,
    save_as: Option<(usize, String)>,
}

/// Which part of the Git view is shown.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Tab {
    #[default]
    Changes,
    History,
    Stash,
}

/// The history: its commits, and their lanes laid out the way that is shown (only that one is
/// worked out; picking another lays it out again).
type Layouts = (Vec<Commit>, Vec<Row>, Lanes);
/// Kept behind an `Arc`: every frame reads it, and a frame must not copy 300 commits.
type LogSlot = Shared<Option<(PathBuf, Result<Arc<Layouts>, String>)>>;

/// How the history's lanes are given.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Lanes {
    /// As they free up, like `git log --graph`.
    #[default]
    Compact,
    /// One per branch for its whole life.
    Branch,
    /// Like VS Code's Source Control graph: lanes move left as others end, keeping their colour.
    VsCode,
}
type FilesSlot = Shared<Option<(String, Result<Vec<Change>, String>)>>;
type CommitDiffSlot = Shared<Option<((String, String), Result<Vec<Line>, String>)>>;
type BlameSlot = Shared<Option<(String, Result<Arc<Vec<Blamed>>, String>)>>;

#[derive(Default)]
pub struct GitView {
    /// How many commits the history shows (300, more on asking).
    log_n: usize,
    lanes: Lanes,
    /// The editor files open in (Settings → Editor).
    editor: String,
    /// Diffs side by side (old on the left, new on the right), else in one column.
    split: bool,
    logins: LoginsWin,
    edit: Option<GitEdit>,
    tab: Tab,
    tab_changed: bool,
    log: LogSlot,
    log_at: Option<Instant>,
    /// The repo the history was last asked for (one ask per repo, not one per frame).
    log_repo: Option<PathBuf>,
    /// A commit went through: the message box can be emptied (only then: a failed commit
    /// keeps the message).
    committed: Arc<AtomicBool>,
    /// The commit picked in the history, its files, and the file picked in it.
    commit: Option<Commit>,
    commit_files: FilesSlot,
    commit_file: Option<String>,
    commit_diff: CommitDiffSlot,
    stashes: Shared<Vec<gitview::Stash>>,
    stash_msg: String,
    drop_ask: Option<String>,
    /// "Who changed each line" for the picked file.
    blame_on: bool,
    blame: BlameSlot,
    /// A merge stopped for conflicts.
    merging: Arc<AtomicBool>,
    /// The file in conflict being resolved: its parts and the pick for each conflict.
    resolving: Option<(String, Vec<Part>, Vec<Option<Pick>>)>,
    /// The three-way merge of the file in conflict: the file, the merge, what each range takes,
    /// and which ranges were looked at (a range both sides change needs a choice).
    merge3: Option<Merge3>,
    /// Resolve conflicts from the markers in the file instead (the simple way).
    simple_merge: bool,
    space: String,
    repos: Vec<(String, PathBuf)>,
    repos_at: Option<Instant>,
    /// Each repo's branch and changed files (when a space has several, for the repo chips).
    repo_status: Shared<std::collections::HashMap<PathBuf, agentdeck_core::repos::RepoStatus>>,
    repo: Option<PathBuf>,
    who: Shared<Option<(String, Who)>>,
    who_at: Option<(String, Instant)>,
    state: Shared<Option<(PathBuf, Result<State, String>)>>,
    state_at: Option<Instant>,
    loading: Arc<AtomicBool>,
    /// A history refresh is running.
    log_busy: Arc<AtomicBool>,
    /// The lanes layout the last history refresh was asked for.
    log_lanes: Option<Lanes>,
    /// Which diff was asked for last (older answers are dropped).
    diff_gen: Arc<std::sync::atomic::AtomicU64>,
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
    /// The tab shown, as saved in the window's state ("changes", "history", "stash").
    pub fn tab_name(&self) -> &'static str {
        match self.tab {
            Tab::Changes => "changes",
            Tab::History => "history",
            Tab::Stash => "stash",
        }
    }
    pub fn set_tab(&mut self, name: &str) {
        self.tab = match name {
            "history" => Tab::History,
            "stash" => Tab::Stash,
            _ => Tab::Changes,
        };
    }
    /// The lanes layout as saved: "compact", "branch" or "vscode".
    pub fn lanes_name(&self) -> &'static str {
        match self.lanes {
            Lanes::Compact => "compact",
            Lanes::Branch => "branch",
            Lanes::VsCode => "vscode",
        }
    }
    pub fn set_lanes(&mut self, name: &str) {
        self.lanes = match name {
            "branch" => Lanes::Branch,
            "vscode" => Lanes::VsCode,
            _ => Lanes::Compact,
        };
    }
    pub fn split(&self) -> bool {
        self.split
    }
    pub fn set_split(&mut self, on: bool) {
        self.split = on;
    }
    /// Unified | Side by side, saved like the tab.
    fn split_switch(&mut self, ui: &mut egui::Ui, right_to_left: bool) {
        let before = self.split;
        // the normal size: it sits beside normal buttons
        let mut options = [(false, "Unified"), (true, "Side by side")];
        // listed backwards in a row that runs right to left
        if right_to_left {
            options.reverse();
        }
        crate::kit::segmented(ui, &mut self.split, &options);
        if before != self.split {
            self.tab_changed = true;
        }
    }
    /// The tab was changed this frame (the window saves it).
    pub fn take_tab_changed(&mut self) -> bool {
        std::mem::take(&mut self.tab_changed)
    }

    /// An "Open in editor" button: the file of the repo in the editor, at `line`.
    fn editor_button(
        &self,
        ui: &mut egui::Ui,
        repo: &std::path::Path,
        path: &str,
        line: Option<u32>,
    ) {
        let name = agentdeck_core::editors::name_of(&self.editor);
        if crate::kit::small_button(ui, "Open in editor")
            .on_hover_text(match line {
                Some(l) => format!("Open {path} in {name}, at line {l}"),
                None => format!("Open {path} in {name}"),
            })
            .clicked()
        {
            self.open_in_editor(repo, path, line);
        }
    }

    fn open_in_editor(&self, repo: &std::path::Path, path: &str, line: Option<u32>) {
        let r =
            agentdeck_core::editors::open(&self.editor, Some(repo), Some(&repo.join(path)), line);
        if let Ok(mut n) = self.note.lock() {
            *n = Some(match r {
                Ok(said) => (said, false, Instant::now()),
                Err(e) => (format!("{e:#}"), true, Instant::now()),
            });
        }
    }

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
                self.set_repo(None);
                self.message.clear();
            }
            self.space = space.id.clone();
            self.repos = agentdeck_core::repos::find(space)
                .into_iter()
                .map(|r| (r.name, r.path))
                .collect();
            self.repos_at = Some(Instant::now());
            // several repos: each one's branch and changes for its chip, looked at in the back
            if self.repos.len() > 1 {
                let (paths, out, ctx2) = (
                    self.repos
                        .iter()
                        .map(|(_, p)| p.clone())
                        .collect::<Vec<_>>(),
                    self.repo_status.clone(),
                    ctx.clone(),
                );
                std::thread::spawn(move || {
                    let all: std::collections::HashMap<_, _> = paths
                        .into_iter()
                        .filter_map(|p| agentdeck_core::repos::status(&p).map(|s| (p, s)))
                        .collect();
                    if let Ok(mut o) = out.lock() {
                        *o = all;
                    }
                    ctx2.request_repaint();
                });
            }
        }
        if self
            .repo
            .as_ref()
            .is_none_or(|r| !self.repos.iter().any(|(_, p)| p == r))
        {
            let first = self.repos.first().map(|(_, p)| p.clone());
            self.set_repo(first);
        }
        // who the space acts as: every 30 s, and when another repo is picked
        let asked = format!("{} {:?}", space.id, self.repo);
        if self
            .who_at
            .as_ref()
            .is_none_or(|(s, t)| *s != asked || t.elapsed() > Duration::from_secs(30))
        {
            self.who_at = Some((asked, Instant::now()));
            let (space, cfg, out, ctx) =
                (space.clone(), cfg.clone(), self.who.clone(), ctx.clone());
            let repo = self.repo.clone();
            std::thread::spawn(move || {
                let w = who(&space, &cfg, repo.as_deref());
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
            // the picked file's diff too: it may have changed (an agent editing it)
            if let Some((c, staged)) = self.sel.clone().filter(|(c, _)| c.kind != "conflict") {
                self.load_diff(ctx, repo.clone(), c, staged);
            }
            let (out, busy, ctx, branches) = (
                self.state.clone(),
                self.loading.clone(),
                ctx.clone(),
                self.branches.clone(),
            );
            let (merging, stashes) = (self.merging.clone(), self.stashes.clone());
            std::thread::spawn(move || {
                let st = gitview::state(&repo).map_err(|e| format!("{e:#}"));
                merging.store(gitview::merging(&repo), Ordering::Relaxed);
                if let Ok(v) = gitview::stashes(&repo) {
                    if let Ok(mut x) = stashes.lock() {
                        *x = v;
                    }
                }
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

    /// Open another repo (or none): everything picked in the old one is dropped (a pending
    /// "throw away", a commit, blame, a merge), so nothing acts on the wrong repo.
    fn set_repo(&mut self, p: Option<PathBuf>) {
        self.repo = p;
        self.sel = None;
        self.confirm = None;
        self.drop_ask = None;
        self.commit = None;
        self.commit_file = None;
        self.blame_on = false;
        self.merge3 = None;
        self.resolving = None;
        if let Ok(mut d) = self.diff.lock() {
            *d = None;
        }
        if let Ok(mut b) = self.blame.lock() {
            *b = None;
        }
        if let Ok(mut d) = self.commit_diff.lock() {
            *d = None;
        }
        self.stale();
    }

    /// Ask for the diff of the picked file (once per pick, or after the file changed).
    fn load_diff(&self, ctx: &egui::Context, repo: PathBuf, c: Change, staged: bool) {
        let key = (repo.to_path_buf(), c.path.clone(), staged);
        let (out, ctx) = (self.diff.clone(), ctx.clone());
        // only the newest ask's answer is shown: an older diff that takes longer mustn't land
        // after it
        let gen = self.diff_gen.clone();
        let me = gen.fetch_add(1, Ordering::SeqCst) + 1;
        std::thread::spawn(move || {
            let d = gitview::diff(&repo, &c, staged).map_err(|e| format!("{e:#}"));
            if gen.load(Ordering::SeqCst) != me {
                return;
            }
            if let Ok(mut o) = out.lock() {
                *o = Some((key, d.map(Arc::new)));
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

    /// Draw the view; a config change it asks for comes back to the window.
    pub fn show(&mut self, ui: &mut egui::Ui, space: &Space, cfg: &Config) -> Option<GitEdit> {
        if self.editor != cfg.settings.editor {
            self.editor = cfg.settings.editor.clone();
        }
        self.show_inner(ui, space, cfg);
        self.logins_window(ui.ctx(), cfg);
        self.edit.take()
    }

    fn show_inner(&mut self, ui: &mut egui::Ui, space: &Space, cfg: &Config) {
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
                                    w.commits_as.clone().unwrap_or_else(|| {
                                        "nobody: git has no name set here".into()
                                    }),
                                )
                                .strong(),
                            );
                            ui.label(RichText::new("·").color(theme::muted()));
                            ui.label(RichText::new("pushes with").small().color(theme::muted()));
                            let push = match (&w.gh, &w.ssh_key) {
                                (Some(g), _) => format!("GitHub {g}"),
                                (None, Some(k)) => format!("SSH key {k}"),
                                (None, None) => match w.pc_push.as_deref() {
                                    Some("SSH") => "SSH (this PC's keys)".into(),
                                    Some(u) => format!("GitHub {u}"),
                                    None => "whichever login Windows has saved".into(),
                                },
                            };
                            ui.label(RichText::new(push).strong());
                            ui.label(
                                RichText::new(if w.own_identity {
                                    "(set by this space)"
                                } else {
                                    "(from this PC's git)"
                                })
                                .small()
                                .color(theme::muted()),
                            );
                            if crate::kit::small_button(ui, "Manage logins…")
                                .on_hover_text("Every git login, which space uses which, add one")
                                .clicked()
                            {
                                self.logins.open = true;
                                self.logins.at = None;
                            }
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
        // several repos: one chip each, with its branch and how many files changed
        if self.repos.len() > 1 {
            let statuses = self
                .repo_status
                .lock()
                .map(|m| m.clone())
                .unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                crate::kit::steady(ui);
                ui.label(RichText::new("Repos").small().color(theme::muted()));
                // the one open, then the ones with changes, then the rest; past six, a menu
                let changed = |p: &PathBuf| statuses.get(p).is_some_and(|s| !s.files.is_empty());
                let mut order: Vec<(String, PathBuf)> = self.repos.clone();
                order.sort_by_key(|(_, p)| (*p != repo, !changed(p)));
                const SHOWN: usize = 6;
                let prefix = shared_prefix(self.repos.iter().map(|(n, _)| n.as_str()));
                let rest: Vec<(String, PathBuf)> = order.iter().skip(SHOWN).cloned().collect();
                for (n, p) in order.into_iter().take(SHOWN) {
                    let on = p == repo;
                    let st = statuses.get(&p);
                    let mut job = egui::text::LayoutJob::default();
                    let f = |c: Color32, small: bool| egui::TextFormat {
                        font_id: if small {
                            egui::FontId::proportional(theme::fs(11.5))
                        } else {
                            egui::FontId::proportional(theme::fs(13.0))
                        },
                        color: c,
                        valign: egui::Align::Center,
                        ..Default::default()
                    };
                    let short = n
                        .strip_prefix(prefix.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&n);
                    job.append(
                        short,
                        0.0,
                        f(if on { theme::text() } else { theme::muted() }, false),
                    );
                    if let Some(st) = st {
                        job.append(&format!("⎇ {}", st.branch), 8.0, f(theme::muted(), true));
                        if !st.files.is_empty() {
                            job.append(
                                &format!("● {}", st.files.len()),
                                8.0,
                                f(theme::waiting(), true),
                            );
                        }
                    }
                    let b = egui::Button::new(job)
                        .fill(if on {
                            theme::accent().gamma_multiply(0.3)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .min_size(Vec2::new(
                            0.0,
                            (ui.spacing().interact_size.y * 0.85).round(),
                        ));
                    let tip = match st {
                        Some(st) if !st.files.is_empty() => format!(
                            "{n}\n{}\n{} file(s) changed (+{} −{})",
                            p.display(),
                            st.files.len(),
                            st.added,
                            st.removed
                        ),
                        _ => format!("{n}\n{}\nnothing changed", p.display()),
                    };
                    if ui.add(b).on_hover_text(tip).clicked() && !on {
                        self.set_repo(Some(p));
                    }
                }
                if !rest.is_empty() {
                    let mut pick = None;
                    egui::ComboBox::from_id_salt("git-repo-more")
                        .selected_text(format!("+{} more", rest.len()))
                        .show_ui(ui, |ui| {
                            for (n, p) in &rest {
                                let label = match statuses.get(p) {
                                    Some(st) if !st.files.is_empty() => {
                                        format!("{n}   ⎇ {}   ● {}", st.branch, st.files.len())
                                    }
                                    Some(st) => format!("{n}   ⎇ {}", st.branch),
                                    None => n.clone(),
                                };
                                if ui.selectable_label(false, label).clicked() {
                                    pick = Some(p.clone());
                                }
                            }
                        });
                    if let Some(p) = pick {
                        self.set_repo(Some(p));
                    }
                }
            });
            ui.add_space(4.0);
        }
        ui.horizontal(|ui| {
            let name = self
                .repos
                .iter()
                .find(|(_, p)| *p == repo)
                .map(|(n, _)| n.clone())
                .unwrap_or_default();
            ui.label(RichText::new(name).strong());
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
                        let others: Vec<String> = self
                            .branches
                            .lock()
                            .map(|b| b.iter().filter(|x| **x != st.branch).cloned().collect())
                            .unwrap_or_default();
                        if !others.is_empty() {
                            ui.separator();
                            ui.menu_button(format!("Merge into {}", st.branch), |ui| {
                                crate::theme::roomy_menu(ui);
                                for b in others {
                                    if crate::kit::button(ui, &b).clicked() {
                                        let (r, i, b2) =
                                            (repo.to_path_buf(), id.clone(), b.clone());
                                        self.act(&ctx, move || gitview::merge(&r, i.as_ref(), &b2));
                                        ui.close();
                                    }
                                }
                            });
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_branch)
                                    .hint_text("new branch")
                                    .desired_width(140.0),
                            );
                            if crate::kit::button(ui, "Create").clicked()
                                && !self.new_branch.trim().is_empty()
                            {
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
                        if crate::kit::button_enabled(ui, !busy, egui::Button::new(label))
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
        // nothing picked: the first changed file shows (a conflict first, then the changes)
        if self.sel.is_none() {
            let conflict = st.unstaged.iter().find(|c| c.kind == "conflict");
            self.sel = conflict
                .or(st.unstaged.first())
                .map(|c| (c.clone(), false))
                .or_else(|| st.staged.first().map(|c| (c.clone(), true)));
            if let Some((c, staged)) = self.sel.clone() {
                self.load_diff(&ctx, repo.to_path_buf(), c, staged);
            }
        }

        // a merge stopped for conflicts: say so, and how to get out
        if self.merging.load(Ordering::Relaxed) {
            let n = st.unstaged.iter().filter(|c| c.kind == "conflict").count();
            crate::kit::card().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if n > 0 {
                            format!("Merging: {n} file(s) in conflict. Click one to pick what stays, then commit.")
                        } else {
                            "Merging: no conflicts left. Commit to finish the merge.".to_string()
                        })
                        .color(theme::attention()),
                    );
                    if crate::kit::button(ui, "Abort merge").on_hover_text("Back to how it was before the merge").clicked() {
                        let r = repo.to_path_buf();
                        self.resolving = None;
                        self.merge3 = None;
                        self.act(&ctx, move || gitview::merge_abort(&r).map(|_| "merge aborted".into()));
                    }
                });
            });
        }
        // which part: the changes, the history, what is put aside
        let stash_n = self.stashes.lock().map(|s| s.len()).unwrap_or(0);
        let stash_label = if stash_n > 0 {
            format!("Stash ({stash_n})")
        } else {
            "Stash".to_string()
        };
        let before = self.tab;
        crate::kit::segmented_small(
            ui,
            &mut self.tab,
            &[
                (Tab::Changes, "Changes"),
                (Tab::History, "History"),
                (Tab::Stash, stash_label.as_str()),
            ],
        );
        self.tab_changed |= before != self.tab;
        ui.add_space(4.0);
        match self.tab {
            Tab::History => {
                self.history(ui, &ctx, &repo);
                return;
            }
            Tab::Stash => {
                self.stash_view(ui, &ctx, &repo, &st, id.as_ref(), busy);
                return;
            }
            Tab::Changes => {}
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
        // room under the list for the message box and its button, at the theme's text size
        let row = ui.text_style_height(&egui::TextStyle::Body);
        let gap = ui.spacing().item_spacing.y;
        let under = row * 2.0 + ui.spacing().interact_size.y + gap * 4.0 + 36.0;
        let list_h = (ui.available_height() - under).max(80.0);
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
                        && crate::kit::small_button(ui, "Stage all")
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
                    if crate::kit::button(ui, "Throw away").clicked() {
                        let r = repo.to_path_buf();
                        let c2 = c.clone();
                        self.confirm = None;
                        self.act(ctx, move || {
                            gitview::discard(&r, &c2).map(|_| format!("threw away {}", c2.path))
                        });
                    }
                    if crate::kit::button(ui, "Keep").clicked() {
                        self.confirm = None;
                    }
                });
            });
        }
        // the commit (the message goes once it went through; a failed one keeps it)
        if self.committed.swap(false, Ordering::Relaxed) {
            self.message.clear();
        }
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::multiline(&mut self.message)
                .hint_text("Commit message")
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        let can = !st.staged.is_empty() && !self.message.trim().is_empty() && !busy;
        if crate::kit::button_enabled(
            ui,
            can,
            egui::Button::new(
                RichText::new(format!("Commit {} file(s)", st.staged.len())).strong(),
            ),
        )
        .on_disabled_hover_text("Stage files and write a message first")
        .clicked()
        {
            let (r, i, m) = (repo.to_path_buf(), id.cloned(), self.message.clone());
            let done = self.committed.clone();
            self.act(ctx, move || {
                let r = gitview::commit(&r, i.as_ref(), &m);
                if r.is_ok() {
                    done.store(true, Ordering::Relaxed);
                }
                r
            });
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
                    if crate::kit::small_button(ui, "−")
                        .on_hover_text("Unstage")
                        .clicked()
                    {
                        let (r2, c2) = (repo.to_path_buf(), c.clone());
                        self.act(ctx, move || {
                            gitview::unstage(&r2, &c2).map(|_| format!("unstaged {}", c2.path))
                        });
                    }
                } else {
                    if crate::kit::small_button(ui, "+")
                        .on_hover_text("Stage")
                        .clicked()
                    {
                        let (r2, p) = (repo.to_path_buf(), c.path.clone());
                        self.act(ctx, move || {
                            gitview::stage(&r2, &p).map(|_| format!("staged {p}"))
                        });
                    }
                    if c.kind != "conflict"
                        && crate::kit::small_button(ui, "↶")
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
            self.blame_on = false;
            self.resolving = None;
            self.merge3 = None;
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
        if c.kind == "conflict" {
            self.conflict_view(ui, ctx, repo, &c);
            return;
        }
        if self.blame_on && c.kind != "untracked" && c.kind != "new" {
            self.blame_view(ui, ctx, repo, &c);
            return;
        }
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
        });
        // the actions on a row of their own (beside the name they covered it), wrapping in a
        // narrow panel: from the right they spilled over the file list
        ui.horizontal_wrapped(|ui| {
            if c.kind != "untracked"
                && c.kind != "new"
                && crate::kit::small_button(ui, "Who changed each line")
                    .on_hover_text("git blame: the commit, author and age of every line")
                    .clicked()
            {
                self.blame_on = true;
                if let Ok(mut b) = self.blame.lock() {
                    *b = None;
                }
            }
            self.split_switch(ui, false);
            if c.kind != "deleted" {
                self.editor_button(ui, repo, &c.path, first_line(&lines));
            }
            if crate::kit::small_button(ui, "Copy")
                .on_hover_text("Copy this diff (select lines to copy only some)")
                .clicked()
            {
                ui.ctx().copy_text(diff_text(&c.path, &lines));
            }
        });
        ui.add_space(2.0);
        draw_lines(ui, ("git-diff", &c.path, staged), &lines, self.split);
    }
}

impl GitView {
    // ---------------------------------------------------------------- history
    fn history(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, repo: &std::path::Path) {
        // the last 300 commits of every branch, looked at again every 15 s
        // another lanes layout picked: lay the history out again (once: compared with the one
        // asked for, not the one shown, which a frame later is still the old one)
        let repo_changed =
            self.log_repo.as_deref() != Some(repo) || self.log_lanes != Some(self.lanes);
        // one refresh at a time (a slow `git log` didn't stop a new one starting every 15 s)
        if (self
            .log_at
            .is_none_or(|t| t.elapsed() > Duration::from_secs(15))
            || repo_changed)
            && (repo_changed || !self.log_busy.load(Ordering::Relaxed))
        {
            self.log_at = Some(Instant::now());
            self.log_repo = Some(repo.to_path_buf());
            let (r, out, ctx2) = (repo.to_path_buf(), self.log.clone(), ctx.clone());
            let busy = self.log_busy.clone();
            busy.store(true, Ordering::Relaxed);
            let n = self.log_n.max(300);
            let lanes = self.lanes;
            self.log_lanes = Some(lanes);
            std::thread::spawn(move || {
                let v = gitview::log(&r, n)
                    .map(|c| {
                        let rows = match lanes {
                            Lanes::Compact => gitview::graph(&c),
                            Lanes::Branch => gitview::graph_by_branch(&c),
                            Lanes::VsCode => gitview::graph_vscode(&c),
                        };
                        Arc::new((c, rows, lanes))
                    })
                    .map_err(|e| format!("{e:#}"));
                if let Ok(mut o) = out.lock() {
                    *o = Some((r, v));
                }
                busy.store(false, Ordering::Relaxed);
                ctx2.request_repaint();
            });
        }
        let log = self
            .log
            .lock()
            .ok()
            .and_then(|l| l.clone())
            .filter(|(p, _)| p == repo)
            .map(|(_, v)| v);
        let layouts = match log {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(theme::failed()));
                return;
            }
            Some(Ok(v)) => v,
        };
        let (commits, rows) = (&layouts.0, &layouts.1);
        // how the lanes are given: as they free up (compact), one per branch for its life, or
        // VS Code's way
        ui.horizontal(|ui| {
            ui.label(RichText::new("Lanes").small().color(theme::muted()));
            let before = self.lanes;
            crate::kit::segmented_small(
                ui,
                &mut self.lanes,
                &[
                    (Lanes::Compact, "Compact"),
                    (Lanes::Branch, "Per branch"),
                    (Lanes::VsCode, "VS Code"),
                ],
            );
            if before != self.lanes {
                self.tab_changed = true;
            }
        });
        if commits.is_empty() {
            ui.label(RichText::new("No commits yet.").color(theme::muted()));
            return;
        }
        let avail = ui.available_size();
        let left_w = (avail.x * 0.5).clamp(360.0, 760.0);
        let lane_w = 14.0;
        let row_h = 26.0;
        // ten lane colours, far enough apart that neighbours never look alike (the first is
        // the theme's accent: the main line)
        let colors = [
            theme::accent(),
            Color32::from_rgb(52, 211, 153),
            Color32::from_rgb(251, 191, 36),
            Color32::from_rgb(244, 114, 182),
            Color32::from_rgb(56, 189, 248),
            Color32::from_rgb(251, 146, 60),
            Color32::from_rgb(163, 230, 53),
            Color32::from_rgb(192, 132, 252),
            Color32::from_rgb(248, 113, 113),
            Color32::from_rgb(45, 212, 191),
        ];
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, avail.y),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    // a line under the list: the whole history, or how to see older commits
                    let shown = commits.len();
                    let more = shown >= self.log_n.max(300);
                    // the list counts its rows with this spacing: none, or it shows too few
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::ScrollArea::vertical()
                        .id_salt("git-history")
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, commits.len(), |ui, range| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            // as wide as the rows on screen need (at most 10 lanes): the subjects
                            // start in line, with no wide gap where the history is one line
                            let lanes = rows[range.clone()]
                                .iter()
                                .map(|r| r.width)
                                .max()
                                .unwrap_or(1)
                                .clamp(1, 10);
                            let graph_w = 14.0 + lanes as f32 * lane_w;
                            let at_end = range.end == commits.len();
                            for i in range {
                                let (c, r) = (&commits[i], &rows[i]);
                                let picked = self.commit.as_ref().is_some_and(|x| x.hash == c.hash);
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), row_h),
                                    Sense::click(),
                                );
                                let p = ui.painter();
                                if picked {
                                    p.rect_filled(rect, 4.0, theme::accent().gamma_multiply(0.22));
                                } else if resp.hovered() {
                                    p.rect_filled(rect, 4.0, theme::hover());
                                }
                                // the graph: each line one curve from this commit's row to the next one's
                                // (also the row above's, for the first row shown), then the dot on top
                                let x = |col: usize| rect.left() + 10.0 + col as f32 * lane_w;
                                let (top, mid, bot) = (rect.top(), rect.center().y, rect.bottom());
                                let lane = |k: usize| colors[k % colors.len()];
                                let curve = |p: &egui::Painter,
                                             from: usize,
                                             to: usize,
                                             color: usize,
                                             y0: f32| {
                                    let (a, b) =
                                        (egui::pos2(x(from), y0), egui::pos2(x(to), y0 + row_h));
                                    let col = lane(color);
                                    if from == to {
                                        p.line_segment([a, b], egui::Stroke::new(1.8, col));
                                    } else {
                                        let k = row_h * 0.55;
                                        p.add(egui::epaint::CubicBezierShape::from_points_stroke(
                                            [
                                                a,
                                                egui::pos2(a.x, a.y + k),
                                                egui::pos2(b.x, b.y - k),
                                                b,
                                            ],
                                            false,
                                            Color32::TRANSPARENT,
                                            egui::Stroke::new(1.8, col),
                                        ));
                                    }
                                };
                                let clip = egui::Rect::from_min_max(
                                    egui::pos2(rect.left(), top),
                                    egui::pos2(rect.left() + graph_w, bot),
                                );
                                let gp = p.with_clip_rect(clip);
                                if i > 0 {
                                    let up = &rows[i - 1];
                                    for (k, &(from, to)) in up.edges.iter().enumerate() {
                                        let color =
                                            up.colors.get(k).copied().unwrap_or(from.max(to));
                                        curve(&gp, from, to, color, mid - row_h);
                                    }
                                }
                                for (k, &(from, to)) in r.edges.iter().enumerate() {
                                    let color = r.colors.get(k).copied().unwrap_or(from.max(to));
                                    curve(&gp, from, to, color, mid);
                                }
                                let dot = lane(r.dot);
                                let c_pos = egui::pos2(x(r.col), mid);
                                p.circle_filled(c_pos, 4.5, dot);
                                if c.parents.len() > 1 {
                                    p.circle_stroke(c_pos, 7.0, egui::Stroke::new(1.4, dot));
                                }
                                if c.refs.contains("HEAD ->") || c.refs == "HEAD" {
                                    p.circle_filled(c_pos, 2.0, theme::panel());
                                }
                                // the commit: its branches, subject, author and age
                                let mut tx = rect.left() + graph_w + 8.0;
                                let font = egui::FontId::proportional(theme::fs(13.0));
                                for name in c.refs.split(", ").filter(|s| !s.is_empty()) {
                                    let name = name.trim_start_matches("HEAD -> ");
                                    let g = p.layout_no_wrap(
                                        name.to_string(),
                                        egui::FontId::proportional(theme::fs(11.0)),
                                        theme::text(),
                                    );
                                    let pill = egui::Rect::from_min_size(
                                        egui::pos2(tx, mid - 9.0),
                                        Vec2::new(g.size().x + 10.0, 18.0),
                                    );
                                    p.rect_filled(pill, 9.0, theme::accent().gamma_multiply(0.35));
                                    p.galley(
                                        egui::pos2(tx + 5.0, mid - g.size().y / 2.0),
                                        g,
                                        theme::text(),
                                    );
                                    tx = pill.right() + 4.0;
                                }
                                let right = format!("{} · {}", c.author, c.when);
                                let rg = p.layout_no_wrap(
                                    right,
                                    egui::FontId::proportional(theme::fs(11.5)),
                                    theme::muted(),
                                );
                                let rx = rect.right() - rg.size().x - 6.0;
                                let room = (rx - tx - 8.0).max(20.0);
                                let sg =
                                    p.layout(c.subject.clone(), font, theme::text(), f32::INFINITY);
                                let clip = egui::Rect::from_min_max(
                                    egui::pos2(tx, top),
                                    egui::pos2(tx + room, bot),
                                );
                                p.with_clip_rect(clip).galley(
                                    egui::pos2(tx, mid - sg.size().y / 2.0),
                                    sg,
                                    theme::text(),
                                );
                                p.galley(
                                    egui::pos2(rx, mid - rg.size().y / 2.0),
                                    rg,
                                    theme::muted(),
                                );
                                if resp
                                    .on_hover_text(format!(
                                        "{}\n{} <{}>",
                                        c.hash, c.author, c.email
                                    ))
                                    .clicked()
                                {
                                    self.commit = Some(c.clone());
                                    self.commit_file = None;
                                    let (r2, h, out, ctx2) = (
                                        repo.to_path_buf(),
                                        c.hash.clone(),
                                        self.commit_files.clone(),
                                        ctx.clone(),
                                    );
                                    std::thread::spawn(move || {
                                        let v = gitview::commit_files(&r2, &h)
                                            .map_err(|e| format!("{e:#}"));
                                        if let Ok(mut o) = out.lock() {
                                            *o = Some((h, v));
                                        }
                                        ctx2.request_repaint();
                                    });
                                }
                            }
                            // the end of the list, right under the last commit
                            if at_end {
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(graph_w + 8.0);
                                    if more {
                                        ui.label(
                                            RichText::new(format!("The newest {shown} commits"))
                                                .small()
                                                .color(theme::muted()),
                                        );
                                        if crate::kit::small_button(ui, "Show 300 more").clicked() {
                                            self.log_n = shown + 300;
                                            self.log_at = None;
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new(format!(
                                                "The beginning: {shown} commit{} in all",
                                                if shown == 1 { "" } else { "s" }
                                            ))
                                            .small()
                                            .color(theme::muted()),
                                        );
                                    }
                                });
                            }
                        });
                },
            );
            ui.separator();
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), avail.y),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    self.commit_view(ui, ctx, repo);
                },
            );
        });
    }

    fn commit_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, repo: &std::path::Path) {
        let Some(c) = self.commit.clone() else {
            ui.label(RichText::new("Pick a commit to see what it changed.").color(theme::muted()));
            return;
        };
        ui.label(RichText::new(&c.subject).strong());
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::Label::new(RichText::new(c.short()).monospace().color(theme::accent()))
                    .selectable(true),
            );
            ui.label(
                RichText::new(format!("{} <{}> · {}", c.author, c.email, c.when))
                    .small()
                    .color(theme::muted()),
            );
            if crate::kit::small_button(ui, "Copy hash").clicked() {
                ui.ctx().copy_text(c.hash.clone());
            }
        });
        ui.add_space(4.0);
        let files = self
            .commit_files
            .lock()
            .ok()
            .and_then(|f| f.clone())
            .filter(|(h, _)| *h == c.hash)
            .map(|(_, v)| v);
        let files = match files {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(theme::failed()));
                return;
            }
            Some(Ok(f)) => f,
        };
        egui::ScrollArea::vertical()
            .id_salt("git-commit-files")
            .max_height(140.0)
            .show(ui, |ui| {
                for f in &files {
                    let picked = self.commit_file.as_deref() == Some(f.path.as_str());
                    ui.horizontal(|ui| {
                        let (letter, col) = letter_of(f.kind);
                        ui.label(RichText::new(letter).monospace().strong().color(col));
                        if ui.selectable_label(picked, &f.path).clicked() {
                            self.commit_file = Some(f.path.clone());
                            let (r, h, p, out, ctx2) = (
                                repo.to_path_buf(),
                                c.hash.clone(),
                                f.path.clone(),
                                self.commit_diff.clone(),
                                ctx.clone(),
                            );
                            std::thread::spawn(move || {
                                let v =
                                    gitview::commit_diff(&r, &h, &p).map_err(|e| format!("{e:#}"));
                                if let Ok(mut o) = out.lock() {
                                    *o = Some(((h, p), v));
                                }
                                ctx2.request_repaint();
                            });
                        }
                    });
                }
            });
        ui.separator();
        let Some(path) = self.commit_file.clone() else {
            ui.label(
                RichText::new("Pick a file to see its diff in this commit.")
                    .small()
                    .color(theme::muted()),
            );
            return;
        };
        let d = self
            .commit_diff
            .lock()
            .ok()
            .and_then(|d| d.clone())
            .filter(|(k, _)| *k == (c.hash.clone(), path.clone()))
            .map(|(_, v)| v);
        match d {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(theme::failed()));
            }
            Some(Ok(lines)) => {
                ui.horizontal(|ui| {
                    let (a, r) = gitview::counts(&lines);
                    ui.label(RichText::new(&path).strong());
                    ui.label(RichText::new(format!("+{a}")).color(theme::running()));
                    ui.label(RichText::new(format!("−{r}")).color(theme::failed()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::kit::small_button(ui, "Copy").clicked() {
                            ui.ctx().copy_text(diff_text(&path, &lines));
                        }
                        if repo.join(&path).is_file() {
                            self.editor_button(ui, repo, &path, first_line(&lines));
                        }
                        self.split_switch(ui, true);
                    });
                });
                draw_lines(ui, ("git-commit-diff", &c.hash, &path), &lines, self.split);
            }
        }
    }

    // ---------------------------------------------------------------- stash
    fn stash_view(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        repo: &std::path::Path,
        st: &State,
        id: Option<&agentdeck_core::model::GitIdentity>,
        busy: bool,
    ) {
        ui.label(
            RichText::new(
                "Put your changes aside to work on something else, then bring them back.",
            )
            .small()
            .color(theme::muted()),
        );
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.stash_msg)
                    .hint_text("what it is (optional)")
                    .desired_width(280.0),
            );
            let n = st.staged.len() + st.unstaged.len();
            if crate::kit::button_enabled(
                ui,
                n > 0 && !busy,
                egui::Button::new(format!("Put {n} change(s) aside")),
            )
            .clicked()
            {
                let (r, i, m) = (repo.to_path_buf(), id.cloned(), self.stash_msg.clone());
                self.stash_msg.clear();
                self.act(ctx, move || gitview::stash_push(&r, i.as_ref(), &m));
            }
        });
        ui.add_space(6.0);
        let list = self.stashes.lock().map(|s| s.clone()).unwrap_or_default();
        if list.is_empty() {
            ui.label(RichText::new("Nothing put aside.").color(theme::muted()));
        }
        for st in list {
            let (entry, msg, hash) = (st.entry, st.subject, st.hash);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&entry).monospace().color(theme::muted()));
                ui.label(&msg);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::kit::small_button(ui, "Drop")
                        .on_hover_text("Throw it away")
                        .clicked()
                    {
                        self.drop_ask = Some(hash.clone());
                    }
                    if crate::kit::small_button(ui, "Apply")
                        .on_hover_text("Bring it back and keep it here too")
                        .clicked()
                    {
                        let (r, h) = (repo.to_path_buf(), hash.clone());
                        self.act(ctx, move || {
                            gitview::stash_do(&r, "apply", &h).map(|e| format!("applied {e}"))
                        });
                    }
                    if crate::kit::small_button(ui, "Pop")
                        .on_hover_text("Bring it back and take it off this list")
                        .clicked()
                    {
                        let (r, h) = (repo.to_path_buf(), hash.clone());
                        self.act(ctx, move || {
                            gitview::stash_do(&r, "pop", &h).map(|e| format!("brought back {e}"))
                        });
                    }
                });
            });
            if self.drop_ask.as_deref() == Some(hash.as_str()) {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Throw it away? It can't be brought back.")
                            .small()
                            .color(theme::attention()),
                    );
                    if crate::kit::small_button(ui, "Throw away").clicked() {
                        let (r, h) = (repo.to_path_buf(), hash.clone());
                        self.drop_ask = None;
                        self.act(ctx, move || {
                            gitview::stash_do(&r, "drop", &h).map(|e| format!("dropped {e}"))
                        });
                    }
                    if crate::kit::small_button(ui, "Keep").clicked() {
                        self.drop_ask = None;
                    }
                });
            }
        }
    }

    // ---------------------------------------------------------------- blame
    fn blame_view(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        repo: &std::path::Path,
        c: &Change,
    ) {
        let b = self.blame.lock().ok().and_then(|b| b.clone());
        let lines = match b {
            Some((p, r)) if p == c.path => r,
            _ => {
                let (r, p, out, ctx2) = (
                    repo.to_path_buf(),
                    c.path.clone(),
                    self.blame.clone(),
                    ctx.clone(),
                );
                // asked once: a placeholder keeps it from being asked every frame
                if let Ok(mut o) = self.blame.lock() {
                    *o = Some((p.clone(), Ok(Arc::new(Vec::new()))));
                }
                std::thread::spawn(move || {
                    let v = gitview::blame(&r, &p).map_err(|e| format!("{e:#}"));
                    if let Ok(mut o) = out.lock() {
                        *o = Some((p, v.map(Arc::new)));
                    }
                    ctx2.request_repaint();
                });
                ui.spinner();
                return;
            }
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(&c.path).strong());
            ui.label(
                RichText::new("who changed each line (as last committed)")
                    .small()
                    .color(theme::muted()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::kit::small_button(ui, "Back to the diff").clicked() {
                    self.blame_on = false;
                }
            });
        });
        let lines = match lines {
            Ok(l) => l,
            Err(e) => {
                ui.label(RichText::new(e).color(theme::failed()));
                return;
            }
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let font = egui::FontId::monospace(theme::fs(12.5));
        let row_h = (ui.fonts_mut(|f| f.row_height(&font)) + 3.0).round();
        // the list counts its rows with this spacing: none, or it shows too few
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::both()
            .id_salt(("git-blame", &c.path))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, lines.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut last = String::new();
                for b in &lines[range] {
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width().max(700.0), row_h),
                        Sense::hover(),
                    );
                    let p = ui.painter();
                    let first = b.hash != last;
                    last = b.hash.clone();
                    p.rect_filled(
                        egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2(rect.left() + 300.0, rect.bottom()),
                        ),
                        0.0,
                        Color32::from_rgba_unmultiplied(0, 0, 0, 40),
                    );
                    if first {
                        let who = format!(
                            "{} {} · {}",
                            &b.hash[..b.hash.len().min(7)],
                            b.author,
                            age(now.saturating_sub(b.time))
                        );
                        p.with_clip_rect(egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2(rect.left() + 292.0, rect.bottom()),
                        ))
                        .text(
                            egui::pos2(rect.left() + 6.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            who,
                            egui::FontId::proportional(theme::fs(11.5)),
                            theme::muted(),
                        );
                    }
                    p.text(
                        egui::pos2(rect.left() + 340.0, rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        b.line.to_string(),
                        font.clone(),
                        theme::muted(),
                    );
                    let tr = egui::Rect::from_min_max(
                        egui::pos2(rect.left() + 352.0, rect.top()),
                        rect.max,
                    );
                    put_left(
                        ui,
                        tr,
                        egui::Label::new(
                            RichText::new(b.text.replace('\t', "    "))
                                .font(font.clone())
                                .color(theme::text()),
                        )
                        .selectable(true)
                        .extend(),
                    );
                    resp.on_hover_text(format!("{}\n{}", b.hash, b.summary));
                }
            });
    }

    // ---------------------------------------------------------------- conflicts
    fn conflict_view(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        repo: &std::path::Path,
        c: &Change,
    ) {
        if !self.simple_merge {
            self.merge_view(ui, ctx, repo, c);
            return;
        }
        if self.resolving.as_ref().is_none_or(|(p, _, _)| *p != c.path) {
            match std::fs::read_to_string(repo.join(&c.path)) {
                Ok(t) => {
                    let parts = gitview::parse_conflicts(&t);
                    let n = parts
                        .iter()
                        .filter(|p| matches!(p, Part::Conflict { .. }))
                        .count();
                    self.resolving = Some((c.path.clone(), parts, vec![None; n]));
                }
                Err(e) => {
                    ui.label(
                        RichText::new(format!("couldn't read {}: {e}", c.path))
                            .color(theme::failed()),
                    );
                    return;
                }
            }
        }
        let Some((path, parts, picks)) = self.resolving.as_mut() else {
            return;
        };
        let total = picks.len();
        let done = picks.iter().filter(|p| p.is_some()).count();
        let mut back = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(path.as_str()).strong());
            ui.label(
                RichText::new(format!("{done} of {total} conflict(s) picked"))
                    .small()
                    .color(theme::muted()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::kit::small_button(ui, "Three-way")
                    .on_hover_text("Ours and theirs side by side, with the result under them")
                    .clicked()
                {
                    back = true;
                }
            });
        });
        if back {
            self.simple_merge = false;
            return;
        }
        let mine = Color32::from_rgba_unmultiplied(56, 139, 253, 40);
        let theirs = Color32::from_rgba_unmultiplied(163, 113, 247, 40);
        let font = egui::FontId::monospace(theme::fs(12.5));
        let mut save = false;
        egui::ScrollArea::both()
            .id_salt(("git-conflict", path.as_str()))
            .max_height(ui.available_height() - 40.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut k = 0;
                for part in parts.iter() {
                    match part {
                        Part::Same(lines) => {
                            // a long stretch both agree on: only its ends
                            let show: Vec<&String> = if lines.len() > 8 {
                                lines
                                    .iter()
                                    .take(3)
                                    .chain(lines.iter().skip(lines.len() - 3))
                                    .collect()
                            } else {
                                lines.iter().collect()
                            };
                            for (i, l) in show.iter().enumerate() {
                                if lines.len() > 8 && i == 3 {
                                    ui.label(
                                        RichText::new(format!(
                                            "… {} lines the same …",
                                            lines.len() - 6
                                        ))
                                        .small()
                                        .color(theme::muted()),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(l.as_str())
                                            .font(font.clone())
                                            .color(theme::muted()),
                                    )
                                    .selectable(true),
                                );
                            }
                        }
                        Part::Conflict {
                            ours,
                            theirs: their,
                            theirs_name,
                        } => {
                            let pick = picks[k];
                            crate::kit::card().show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(format!("Conflict {}", k + 1)).strong());
                                    for (label, p) in [
                                        ("Keep mine", Pick::Ours),
                                        ("Keep theirs", Pick::Theirs),
                                        ("Keep both", Pick::Both),
                                    ] {
                                        if ui.selectable_label(pick == Some(p), label).clicked() {
                                            picks[k] = Some(p);
                                        }
                                    }
                                });
                                let block =
                                    |ui: &mut egui::Ui,
                                     title: &str,
                                     lines: &[String],
                                     bg: Color32,
                                     faded: bool| {
                                        ui.label(
                                            RichText::new(title).small().color(theme::muted()),
                                        );
                                        egui::Frame::new()
                                            .fill(bg)
                                            .inner_margin(egui::Margin::symmetric(6, 2))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                if lines.is_empty() {
                                                    ui.label(
                                                        RichText::new("(nothing)")
                                                            .small()
                                                            .color(theme::muted()),
                                                    );
                                                }
                                                for l in lines {
                                                    let col = if faded {
                                                        theme::muted()
                                                    } else {
                                                        theme::text()
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(l.as_str())
                                                                .font(font.clone())
                                                                .color(col),
                                                        )
                                                        .selectable(true),
                                                    );
                                                }
                                            });
                                    };
                                let faded_mine = pick == Some(Pick::Theirs);
                                let faded_theirs = pick == Some(Pick::Ours);
                                block(ui, "Mine (this branch)", ours, mine, faded_mine);
                                block(
                                    ui,
                                    &format!("Theirs ({theirs_name})"),
                                    their,
                                    theirs,
                                    faded_theirs,
                                );
                            });
                            k += 1;
                        }
                    }
                }
            });
        ui.horizontal(|ui| {
            let label = if done == total {
                "Save and mark resolved"
            } else {
                "Save what's picked"
            };
            if crate::kit::button_enabled(
                ui,
                done > 0,
                egui::Button::new(RichText::new(label).strong()),
            )
            .clicked()
            {
                save = true;
            }
            if done < total {
                ui.label(
                    RichText::new("Pick every conflict to mark the file resolved.")
                        .small()
                        .color(theme::muted()),
                );
            }
        });
        if save {
            let text = gitview::resolve(parts, picks);
            let (r, p) = (repo.to_path_buf(), path.clone());
            self.resolving = None;
            self.merge3 = None;
            self.act(ctx, move || {
                gitview::save_resolved(&r, &p, &text).map(|done| {
                    if done {
                        format!("{p} resolved and staged")
                    } else {
                        format!("{p} saved; conflicts are left")
                    }
                })
            });
        }
    }
}

struct Merge3 {
    path: String,
    merge: Result<merge3::Merge, String>,
    states: Vec<merge3::State>,
    chosen: Vec<bool>,
    theirs_name: String,
    crlf: bool,
}

impl GitView {
    // ---------------------------------------------------------------- three-way merge
    /// A file in conflict as VS Code's merge editor shows it: each place one side or both
    /// changed, ours and theirs side by side with a box to take each, and the result under them.
    fn merge_view(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        repo: &std::path::Path,
        c: &Change,
    ) {
        if self.merge3.as_ref().is_none_or(|m| m.path != c.path) {
            let text = std::fs::read_to_string(repo.join(&c.path)).unwrap_or_default();
            let theirs_name = gitview::parse_conflicts(&text)
                .into_iter()
                .find_map(|p| match p {
                    Part::Conflict { theirs_name, .. } => Some(theirs_name),
                    _ => None,
                })
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "theirs".into());
            let merge = merge3::Merge::of_conflict(repo, &c.path).map_err(|e| format!("{e:#}"));
            let (states, chosen) = match &merge {
                Ok(m) => {
                    let st = m.initial_states();
                    let ch = m.ranges.iter().map(|r| !r.is_conflicting()).collect();
                    (st, ch)
                }
                Err(_) => (Vec::new(), Vec::new()),
            };
            self.merge3 = Some(Merge3 {
                path: c.path.clone(),
                merge,
                states,
                chosen,
                theirs_name,
                crlf: text.contains("\r\n"),
            });
        }
        let ours_name = self
            .state
            .lock()
            .ok()
            .and_then(|s| {
                s.as_ref()
                    .and_then(|(_, r)| r.as_ref().ok().map(|st| st.branch.clone()))
            })
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "this branch".into());
        let Some(m3) = self.merge3.as_mut() else {
            return;
        };
        let merge = match &m3.merge {
            Ok(m) => m,
            Err(e) => {
                ui.label(RichText::new(e).color(theme::failed()));
                if crate::kit::small_button(ui, "Simple")
                    .on_hover_text("Pick per conflict from the markers in the file instead")
                    .clicked()
                {
                    self.simple_merge = true;
                }
                return;
            }
        };
        // one side deleted the file, the other changed it: keep it or delete it, whole
        if let Some(gone) = merge.deleted {
            let (gone_name, kept_name) = if gone == merge3::Input::Ours {
                (ours_name.clone(), m3.theirs_name.clone())
            } else {
                (m3.theirs_name.clone(), ours_name.clone())
            };
            let path = m3.path.clone();
            let kept = merge.lines(gone.other()).join("\n");
            let mut pick = None;
            ui.label(RichText::new(path.as_str()).strong());
            ui.label(
                RichText::new(format!(
                    "{gone_name} deleted this file; {kept_name} changed it."
                ))
                .color(theme::waiting()),
            );
            ui.horizontal(|ui| {
                if crate::kit::button(ui, format!("Keep it, with {kept_name}'s changes")).clicked()
                {
                    pick = Some(true);
                }
                if crate::kit::button(ui, "Delete it").clicked() {
                    pick = Some(false);
                }
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("{kept_name}'s version:"))
                    .small()
                    .color(theme::muted()),
            );
            egui::ScrollArea::vertical()
                .id_salt(("git-merge3-deleted", path.as_str()))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&kept).font(egui::FontId::monospace(theme::fs(12.5))),
                        )
                        .selectable(true),
                    );
                });
            if let Some(keep) = pick {
                let r = repo.to_path_buf();
                self.merge3 = None;
                self.act(ctx, move || {
                    if keep {
                        gitview::save_resolved(&r, &path, &kept)
                            .map(|_| format!("{path} kept and staged"))
                    } else {
                        gitview::resolve_by_deleting(&r, &path).map(|_| format!("{path} deleted"))
                    }
                });
            }
            return;
        }
        let conflicts = merge.ranges.iter().filter(|r| r.is_conflicting()).count();
        let open = merge
            .ranges
            .iter()
            .zip(&m3.chosen)
            .filter(|(r, ch)| r.is_conflicting() && !**ch)
            .count();
        let mut save = false;
        let mut simple = false;
        let mut open_ed = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(m3.path.as_str()).strong());
            ui.label(
                RichText::new(if open == 0 {
                    format!("{conflicts} conflict(s), all chosen")
                } else {
                    format!("{open} of {conflicts} conflict(s) to choose")
                })
                .small()
                .color(if open == 0 {
                    theme::running()
                } else {
                    theme::waiting()
                }),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::kit::small_button(ui, "Simple")
                    .on_hover_text("Pick per conflict from the markers in the file instead")
                    .clicked()
                {
                    simple = true;
                }
                if crate::kit::small_button(ui, "Open in editor")
                    .on_hover_text("The file as it is now (with git's conflict markers), at the first conflict")
                    .clicked()
                {
                    open_ed = true;
                }
            });
        });
        let font = egui::FontId::monospace(theme::fs(12.5));
        let ours_bg = Color32::from_rgba_unmultiplied(56, 139, 253, 38);
        let theirs_bg = Color32::from_rgba_unmultiplied(163, 113, 247, 38);
        let result_bg = Color32::from_rgba_unmultiplied(46, 160, 67, 30);
        let code = |ui: &mut egui::Ui, lines: &[String], bg: Color32, faded: bool| {
            egui::Frame::new()
                .fill(bg)
                .inner_margin(egui::Margin::symmetric(6, 3))
                .corner_radius(4.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if lines.is_empty() {
                        ui.label(RichText::new("(no lines)").small().color(theme::muted()));
                    }
                    for l in lines {
                        ui.add(
                            egui::Label::new(
                                RichText::new(l.replace('\t', "    "))
                                    .font(font.clone())
                                    .color(if faded { theme::muted() } else { theme::text() }),
                            )
                            .selectable(true)
                            .extend(),
                        );
                    }
                });
        };
        let same = |ui: &mut egui::Ui, lines: &[String]| {
            // what nobody changed: a few lines at each end
            let n = lines.len();
            let show: Vec<(usize, &String)> = lines.iter().enumerate().collect();
            for (i, l) in show {
                if n > 6 && i == 2 {
                    ui.label(
                        RichText::new(format!("… {} lines the same …", n - 4))
                            .small()
                            .color(theme::muted()),
                    );
                }
                if n > 6 && i >= 2 && i < n - 2 {
                    continue;
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(l.replace('\t', "    "))
                            .font(font.clone())
                            .color(theme::muted()),
                    )
                    .selectable(true)
                    .extend(),
                );
            }
        };
        let theirs_name = m3.theirs_name.clone();
        let (states, chosen) = (&mut m3.states, &mut m3.chosen);
        egui::ScrollArea::vertical()
            .id_salt(("git-merge3", m3.path.as_str()))
            .max_height(ui.available_height() - 40.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut at = 1;
                for (i, r) in merge.ranges.iter().enumerate() {
                    same(ui, merge.base_between(at, r.base.start));
                    at = r.base.end;
                    let conflict = r.is_conflicting();
                    crate::kit::card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (title, col) = if conflict {
                                ("Both sides changed this", theme::waiting())
                            } else if r.ours_diffs.is_empty() {
                                ("Only theirs changed this: taken", theme::muted())
                            } else {
                                ("Only this branch changed this: kept", theme::muted())
                            };
                            ui.label(RichText::new(title).small().strong().color(col));
                            if conflict && !chosen[i] {
                                ui.label(
                                    RichText::new("· tick what to take")
                                        .small()
                                        .color(theme::waiting()),
                                );
                            }
                        });
                        // ours and theirs side by side, a box over each to take it
                        let half = ((ui.available_width() - 10.0) / 2.0).max(120.0);
                        ui.horizontal_top(|ui| {
                            for (input, name, bg) in [
                                (merge3::Input::Ours, ours_name.as_str(), ours_bg),
                                (merge3::Input::Theirs, theirs_name.as_str(), theirs_bg),
                            ] {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(half, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(half);
                                        let st = states[i];
                                        let mut take = st.includes(input);
                                        let changed = !r.diffs(input).is_empty();
                                        let label = if changed {
                                            format!("Take {name}")
                                        } else {
                                            format!("{name}: unchanged")
                                        };
                                        if ui
                                            .add_enabled(
                                                changed,
                                                egui::Checkbox::new(&mut take, label),
                                            )
                                            .changed()
                                        {
                                            states[i] = st.toggle(input);
                                            chosen[i] = true;
                                        }
                                        code(ui, merge.side_lines(i, input), bg, !take);
                                    },
                                );
                            }
                        });
                        // both taken: which goes first, and merging their changed words
                        if let merge3::State::Both { first, smart } = states[i] {
                            ui.horizontal(|ui| {
                                let other = if first == merge3::Input::Ours {
                                    theirs_name.as_str()
                                } else {
                                    ours_name.as_str()
                                };
                                if crate::kit::small_button(ui, format!("Put {other} first"))
                                    .clicked()
                                {
                                    states[i] = merge3::State::Both {
                                        first: first.other(),
                                        smart,
                                    };
                                }
                                if merge.can_be_combined(i) {
                                    let mut sm = smart;
                                    if ui
                                        .checkbox(
                                            &mut sm,
                                            "Merge the changed words into the same lines",
                                        )
                                        .changed()
                                    {
                                        states[i] = merge3::State::Both { first, smart: sm };
                                    }
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Result").small().color(theme::muted()));
                            if conflict
                                && !chosen[i]
                                && crate::kit::small_button(ui, "Keep neither (the original)")
                                    .clicked()
                            {
                                states[i] = merge3::State::Base;
                                chosen[i] = true;
                            }
                        });
                        code(ui, &merge.lines_for(i, states[i]), result_bg, false);
                    });
                }
                same(ui, merge.base_between(at, merge.base.len() + 1));
            });
        ui.horizontal(|ui| {
            if crate::kit::button_enabled(
                ui,
                open == 0,
                egui::Button::new("Save and mark resolved"),
            )
            .on_disabled_hover_text("Tick what to take everywhere both sides changed first")
            .clicked()
            {
                save = true;
            }
            ui.label(
                RichText::new("Writes the result to the file and stages it")
                    .small()
                    .color(theme::muted()),
            );
        });
        let text = save.then(|| {
            let t = merge.result(states).join("\n");
            if m3.crlf {
                t.replace('\n', "\r\n")
            } else {
                t
            }
        });
        let path = m3.path.clone();
        if open_ed {
            // at the first conflict marker of the file as it is now
            let line = std::fs::read_to_string(repo.join(&path))
                .ok()
                .and_then(|t| {
                    t.lines()
                        .position(|l| l.starts_with("<<<<<<<"))
                        .map(|i| i as u32 + 1)
                });
            self.open_in_editor(repo, &path, line);
        }
        if simple {
            self.simple_merge = true;
            return;
        }
        if let Some(text) = text {
            let r = repo.to_path_buf();
            self.merge3 = None;
            self.act(ctx, move || {
                gitview::save_resolved(&r, &path, &text)
                    .map(|_| format!("{path} resolved and staged"))
            });
        }
    }

    // ---------------------------------------------------------------- the Logins window
    fn logins_window(&mut self, ctx: &egui::Context, cfg: &Config) {
        if !self.logins.open {
            return;
        }
        use agentdeck_core::logins;
        let w = &mut self.logins;
        if w.at.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            w.at = Some(Instant::now());
            w.list = logins::all(cfg);
            let (n, e) = logins::pc_identity();
            w.pc = (n, e, logins::default_gh_user());
        }
        // a GitHub sign-in going on: who is signed in now (looked at every 2 s)
        if let Some(d) = w.gh_dir.clone() {
            if w.gh_at.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                w.gh_at = Some(Instant::now());
                w.gh_user = agentdeck_core::accounts::gh_login(&PathBuf::from(
                    agentdeck_core::util::expand(&d),
                ));
            }
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        let spaces: Vec<(String, String)> = cfg
            .spaces
            .iter()
            .map(|s| (s.id.clone(), s.display_name().to_string()))
            .collect();
        let mut open = true;
        let mut edit = None;
        egui::Window::new("Git logins")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(640.0)
            .default_height(560.0)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Who each space commits and pushes as. Giving a login to a space copies it there; its consoles and the Git view use it from then on.")
                        .small()
                        .color(theme::muted()),
                );
                ui.add_space(4.0);
                // what spaces without a login use
                crate::kit::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("This PC's own").strong());
                    let id = match (&w.pc.0, &w.pc.1) {
                        (Some(n), Some(e)) => format!("{n} <{e}>"),
                        (Some(n), None) => n.clone(),
                        (None, Some(e)) => e.clone(),
                        (None, None) => "no git name set".into(),
                    };
                    ui.label(
                        RichText::new(format!(
                            "commits as {id} · GitHub {}",
                            w.pc.2.clone().unwrap_or_else(|| "not signed in".into())
                        ))
                        .small()
                        .color(theme::muted()),
                    );
                    let none = logins::spaces_without(cfg);
                    if !none.is_empty() {
                        let names: Vec<&str> = none.iter().map(|(_, n)| n.as_str()).collect();
                        ui.label(RichText::new(format!("used by {}", names.join(", "))).small());
                    }
                });
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for (k, l) in w.list.clone().into_iter().enumerate() {
                        crate::kit::card().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&l.name).strong());
                                if !l.saved {
                                    ui.label(
                                        RichText::new("only in a space").small().color(theme::muted()),
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if l.saved {
                                            if crate::kit::small_button(ui, "Remove")
                                                .on_hover_text("Forget this saved login (spaces keep their copy)")
                                                .clicked()
                                            {
                                                edit = Some(GitEdit::Remove(l.name.clone()));
                                            }
                                        } else if crate::kit::small_button(ui, "Save…")
                                            .on_hover_text("Keep it under a name, to give to other spaces")
                                            .clicked()
                                        {
                                            w.save_as = Some((k, String::new()));
                                        }
                                        ui.menu_button("Use in", |ui| {
                                            crate::theme::roomy_menu(ui);
                                            for (sid, sname) in &spaces {
                                                let uses = l.spaces.iter().any(|(s, _)| s == sid);
                                                if ui.selectable_label(uses, sname).clicked() && !uses {
                                                    edit = Some(GitEdit::SetSpace(
                                                        sid.clone(),
                                                        Some(l.identity.clone()),
                                                    ));
                                                    ui.close();
                                                }
                                            }
                                        });
                                    },
                                );
                            });
                            let i = &l.identity;
                            let set = |o: &Option<String>| {
                                o.as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(String::from)
                            };
                            let who = match (set(&i.name), set(&i.email)) {
                                (Some(n), Some(e)) => format!("{n} <{e}>"),
                                (Some(n), None) => n,
                                (None, Some(e)) => e,
                                (None, None) => "this PC's name".into(),
                            };
                            let push = match (&l.gh_user, set(&i.gh_config), set(&i.ssh_key)) {
                                (Some(u), _, _) => format!("GitHub {u}"),
                                (None, Some(_), _) => "GitHub (not signed in yet)".into(),
                                (None, None, Some(k)) => format!("SSH key {k}"),
                                (None, None, None) => "this PC's login".into(),
                            };
                            ui.label(
                                RichText::new(format!("commits as {who} · pushes with {push}"))
                                    .small()
                                    .color(theme::muted()),
                            );
                            let used: Vec<&str> = l.spaces.iter().map(|(_, n)| n.as_str()).collect();
                            ui.label(
                                RichText::new(if used.is_empty() {
                                    "not used by any space".to_string()
                                } else {
                                    format!("used by {}", used.join(", "))
                                })
                                .small(),
                            );
                            if let Some((_, name)) = w.save_as.as_mut().filter(|(idx, _)| *idx == k) {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(name)
                                            .hint_text("name")
                                            .desired_width(160.0),
                                    );
                                    if crate::kit::small_button(ui, "Save").clicked() && !name.trim().is_empty() {
                                        edit = Some(GitEdit::Save(
                                            name.trim().to_string(),
                                            l.identity.clone(),
                                        ));
                                    }
                                });
                            }
                        });
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new("Add a login").strong());
                egui::Grid::new("git-login-new")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Name");
                        ui.add(
                            egui::TextEdit::singleline(&mut w.name)
                                .hint_text("work, personal…")
                                .desired_width(220.0),
                        );
                        ui.end_row();
                        ui.label("On commits");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut w.user_name)
                                    .hint_text("Your Name")
                                    .desired_width(150.0),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut w.email)
                                    .hint_text("you@example.com")
                                    .desired_width(200.0),
                            );
                        });
                        ui.end_row();
                        ui.label("Pushes with");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut w.ssh, false, "a GitHub login");
                            ui.radio_value(&mut w.ssh, true, "an SSH key");
                        });
                        ui.end_row();
                        if w.ssh {
                            ui.label("Key file");
                            ui.add(
                                egui::TextEdit::singleline(&mut w.ssh_key)
                                    .hint_text(if cfg!(windows) { "~\\.ssh\\id_ed25519_work" } else { "~/.ssh/id_ed25519_work" })
                                    .desired_width(300.0),
                            );
                            ui.end_row();
                        } else {
                            ui.label("GitHub");
                            ui.horizontal(|ui| {
                                let can = !w.name.trim().is_empty();
                                if crate::kit::button_enabled(ui, can, egui::Button::new("Sign in to GitHub…"))
                                    .on_hover_text("Opens a terminal with `gh auth login` for this login's own folder; you sign in there")
                                    .on_disabled_hover_text("Give it a name first")
                                    .clicked()
                                {
                                    let d = logins::new_gh_dir(&w.name);
                                    let _ = logins::open_gh_login(&d);
                                    w.gh_dir = Some(d);
                                    w.gh_at = None;
                                }
                                match (&w.gh_dir, &w.gh_user) {
                                    (Some(_), Some(u)) => {
                                        ui.label(
                                            RichText::new(format!("signed in as {u}"))
                                                .color(theme::running()),
                                        );
                                    }
                                    (Some(_), None) => {
                                        ui.label(
                                            RichText::new("waiting for you to sign in in the terminal…")
                                                .small()
                                                .color(theme::muted()),
                                        );
                                    }
                                    _ => {}
                                }
                            });
                            ui.end_row();
                        }
                    });
                let ready = !w.name.trim().is_empty()
                    && (!w.user_name.trim().is_empty() || !w.email.trim().is_empty())
                    && if w.ssh {
                        !w.ssh_key.trim().is_empty()
                    } else {
                        w.gh_dir.is_some()
                    };
                if crate::kit::button_enabled(ui, ready, egui::Button::new(RichText::new("Save login").strong()))
                    .on_disabled_hover_text("A name, a name or email for commits, and a GitHub sign-in or key")
                    .clicked()
                {
                    let id = agentdeck_core::model::GitIdentity {
                        name: Some(w.user_name.trim().to_string()).filter(|s| !s.is_empty()),
                        email: Some(w.email.trim().to_string()).filter(|s| !s.is_empty()),
                        ssh_key: if w.ssh {
                            Some(w.ssh_key.trim().to_string())
                        } else {
                            None
                        },
                        gh_config: if w.ssh { None } else { w.gh_dir.clone() },
                    };
                    edit = Some(GitEdit::Save(w.name.trim().to_string(), id));
                    w.name.clear();
                    w.user_name.clear();
                    w.email.clear();
                    w.ssh_key.clear();
                    w.gh_dir = None;
                    w.gh_user = None;
                }
            });
        if !open {
            self.logins.open = false;
        }
        if let Some(e) = edit {
            self.logins.at = None;
            self.logins.save_as = None;
            // who the space acts as changed: look again
            self.who_at = None;
            self.edit = Some(e);
        }
    }
}

/// The letter and colour of a change kind.
fn letter_of(kind: &str) -> (&'static str, Color32) {
    match kind {
        "new" | "untracked" => ("A", theme::running()),
        "deleted" => ("D", theme::failed()),
        "renamed" => ("R", theme::accent()),
        "conflict" => ("!", theme::attention()),
        _ => ("M", theme::waiting()),
    }
}

/// "5 min", "3 days", "2 years".
fn age(secs: u64) -> String {
    match secs {
        0..=3599 => format!("{} min", (secs / 60).max(1)),
        3600..=86_399 => format!("{} h", secs / 3600),
        86_400..=2_591_999 => format!("{} days", secs / 86_400),
        2_592_000..=31_535_999 => format!("{} months", secs / 2_592_000),
        _ => format!("{} years", secs / 31_536_000),
    }
}

/// A widget in `rect`, from its left edge and centred up and down (`ui.put` centres it both
/// ways, which put the lines of a diff in the middle of their rows).
fn put_left(ui: &mut egui::Ui, rect: egui::Rect, w: impl egui::Widget) {
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            ui.add(w)
        },
    );
}

/// The start the most repo names share, up to a dash, dot or underscore ("acme-shop-dev-"),
/// when three or more have it: the chips leave it out so the names fit.
fn shared_prefix<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.collect();
    // the one the most names have, the longest of those
    let mut best = ((0, 0), String::new());
    for n in &names {
        for (i, ch) in n.char_indices() {
            if matches!(ch, '-' | '_' | '.') {
                let p = &n[..=i];
                let count = names.iter().filter(|m| m.starts_with(p)).count();
                if count >= 3 && (count, p.len()) > best.0 {
                    best = ((count, p.len()), p.to_string());
                }
            }
        }
    }
    best.1
}

/// What a diff's lines need beyond their text, worked out once per diff: the changed words
/// in each line, and the rows side by side.
#[derive(Clone)]
struct DiffExtra {
    key: u64,
    marks: std::sync::Arc<Vec<Vec<std::ops::Range<usize>>>>,
    rows: std::sync::Arc<Vec<gitview::Side>>,
}

/// A diff as an editor shows it: line numbers in a gutter, added lines green, removed red, the
/// words that changed in them brighter; one column, or old and new side by side. The text can
/// be selected and copied.
fn draw_lines(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    lines: &[Line],
    split: bool,
) {
    use std::hash::{Hash, Hasher};
    let id = egui::Id::unique(("diff-extra", &salt));
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        lines.hash(&mut h);
        h.finish()
    };
    let extra = match ui.data(|d| d.get_temp::<DiffExtra>(id)) {
        Some(e) if e.key == key => e,
        _ => {
            let e = DiffExtra {
                key,
                marks: std::sync::Arc::new(gitview::word_marks(lines)),
                rows: std::sync::Arc::new(gitview::side_rows(lines)),
            };
            ui.data_mut(|d| d.insert_temp(id, e.clone()));
            e
        }
    };
    let font = egui::FontId::monospace(theme::fs(12.5));
    let row_h = (ui.fonts_mut(|f| f.row_height(&font)) + 3.0).round();
    let st = DiffStyle {
        font,
        green: Color32::from_rgba_unmultiplied(46, 160, 67, 40),
        red: Color32::from_rgba_unmultiplied(248, 81, 73, 40),
        green_word: Color32::from_rgba_unmultiplied(46, 160, 67, 110),
        red_word: Color32::from_rgba_unmultiplied(248, 81, 73, 110),
        gutter: Color32::from_rgba_unmultiplied(0, 0, 0, 40),
    };
    // the list counts its rows with this spacing: none, or it shows too few
    ui.spacing_mut().item_spacing.y = 0.0;
    // the width the panel gives, fixed for the frame (long lines must not widen later rows)
    let panel_w = ui.available_width();
    if split {
        let rows = extra.rows.clone();
        egui::ScrollArea::vertical()
            .id_salt((&salt, "split"))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for r in &rows[range] {
                    let w = (panel_w - 14.0).max(500.0);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
                    match *r {
                        gitview::Side::Across(k) => {
                            draw_line(ui, &st, rect, &lines[k], &extra.marks[k], Half::Both);
                        }
                        gitview::Side::Pair(l, rr) => {
                            let mid = rect.center().x;
                            let left = egui::Rect::from_min_max(
                                rect.min,
                                egui::pos2(mid - 1.0, rect.max.y),
                            );
                            let right = egui::Rect::from_min_max(
                                egui::pos2(mid + 1.0, rect.min.y),
                                rect.max,
                            );
                            for (side, half, at) in [(l, Half::Old, left), (rr, Half::New, right)] {
                                match side {
                                    Some(k) => {
                                        draw_line(ui, &st, at, &lines[k], &extra.marks[k], half)
                                    }
                                    // nothing on this side: a hatched blank, like editors show
                                    None => {
                                        ui.painter().rect_filled(
                                            at,
                                            0.0,
                                            Color32::from_rgba_unmultiplied(0, 0, 0, 55),
                                        );
                                    }
                                }
                            }
                            ui.painter().vline(
                                mid,
                                rect.y_range(),
                                egui::Stroke::new(1.0, theme::muted().gamma_multiply(0.35)),
                            );
                        }
                    }
                }
            });
    } else {
        egui::ScrollArea::both()
            .id_salt(salt)
            .auto_shrink([false, false])
            .show_rows(ui, row_h, lines.len(), |ui, range| {
                // one block, like an editor: no gaps between the lines
                ui.spacing_mut().item_spacing.y = 0.0;
                for k in range {
                    let w = ui.available_width().max(600.0);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::hover());
                    draw_line(ui, &st, rect, &lines[k], &extra.marks[k], Half::Both);
                }
            });
    }
}

struct DiffStyle {
    font: egui::FontId,
    green: Color32,
    red: Color32,
    green_word: Color32,
    red_word: Color32,
    gutter: Color32,
}

/// Which numbers a line shows: both (one column), or the old or new side of a split diff.
#[derive(Clone, Copy, PartialEq)]
enum Half {
    Both,
    Old,
    New,
}

fn draw_line(
    ui: &mut egui::Ui,
    st: &DiffStyle,
    rect: egui::Rect,
    l: &Line,
    marks: &[std::ops::Range<usize>],
    half: Half,
) {
    let (old, new, mark, text, bg, word_bg, fg) = match l {
        Line::Hunk(h) => (
            String::new(),
            String::new(),
            " ",
            h.as_str(),
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            theme::accent(),
        ),
        Line::Same { old, new, text } => (
            old.to_string(),
            new.to_string(),
            " ",
            text.as_str(),
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            theme::text(),
        ),
        Line::Added { new, text } => (
            String::new(),
            new.to_string(),
            "+",
            text.as_str(),
            st.green,
            st.green_word,
            theme::text(),
        ),
        Line::Removed { old, text } => (
            old.to_string(),
            String::new(),
            "−",
            text.as_str(),
            st.red,
            st.red_word,
            theme::text(),
        ),
        Line::Note(n) => (
            String::new(),
            String::new(),
            " ",
            n.as_str(),
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            theme::muted(),
        ),
    };
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect, 0.0, bg);
    }
    // the gutter: line numbers and the mark, drawn (not part of what is copied)
    let gw = if half == Half::Both { 84.0 } else { 46.0 };
    let y = rect.center().y;
    let at = |x: f32| egui::pos2(rect.left() + x, y);
    p.rect_filled(
        egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + gw, rect.bottom())),
        0.0,
        st.gutter,
    );
    match half {
        Half::Both => {
            p.text(
                at(34.0),
                egui::Align2::RIGHT_CENTER,
                &old,
                st.font.clone(),
                theme::muted(),
            );
            p.text(
                at(72.0),
                egui::Align2::RIGHT_CENTER,
                &new,
                st.font.clone(),
                theme::muted(),
            );
        }
        Half::Old => {
            p.text(
                at(38.0),
                egui::Align2::RIGHT_CENTER,
                &old,
                st.font.clone(),
                theme::muted(),
            );
        }
        Half::New => {
            p.text(
                at(38.0),
                egui::Align2::RIGHT_CENTER,
                &new,
                st.font.clone(),
                theme::muted(),
            );
        }
    }
    p.text(
        at(gw + 6.0),
        egui::Align2::LEFT_CENTER,
        mark,
        st.font.clone(),
        fg,
    );
    // the text itself: real text, so it can be selected and copied; changed words brighter
    let mut job = egui::text::LayoutJob::default();
    let fmt = |bg: Color32| egui::TextFormat {
        font_id: st.font.clone(),
        color: fg,
        background: bg,
        ..Default::default()
    };
    let chars: Vec<char> = text.chars().collect();
    let mut at_c = 0;
    let push = |job: &mut egui::text::LayoutJob, from: usize, to: usize, bg: Color32| {
        if from < to {
            let piece: String = chars[from..to].iter().collect();
            job.append(&piece.replace('\t', "    "), 0.0, fmt(bg));
        }
    };
    for m in marks {
        let (from, to) = (m.start.min(chars.len()), m.end.min(chars.len()));
        push(&mut job, at_c, from.max(at_c), Color32::TRANSPARENT);
        push(&mut job, from.max(at_c), to, word_bg);
        at_c = at_c.max(to);
    }
    push(&mut job, at_c, chars.len(), Color32::TRANSPARENT);
    let text_rect =
        egui::Rect::from_min_max(egui::pos2(rect.left() + gw + 22.0, rect.top()), rect.max);
    put_left(
        ui,
        text_rect,
        egui::Label::new(job).selectable(true).extend(),
    );
}

/// Where to open a file of a diff: its first added or changed line (in the new file), or where
/// lines were taken out.
fn first_line(lines: &[Line]) -> Option<u32> {
    let mut removed = false;
    let mut first_same = None;
    for l in lines {
        match l {
            Line::Added { new, .. } => return Some(*new),
            Line::Removed { .. } => removed = true,
            // only lines taken out: where they were
            Line::Same { new, .. } if removed => return Some(*new),
            Line::Same { new, .. } => {
                first_same.get_or_insert(*new);
            }
            _ => {}
        }
    }
    first_same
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
fn who(space: &Space, cfg: &Config, repo: Option<&Path>) -> Who {
    let gi = space.git_identity.clone().unwrap_or_default();
    let set = |o: &Option<String>| {
        o.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    // what the space doesn't set is git's own for the repo (or the space's folder)
    let folder = repo.map(Path::to_path_buf).or_else(|| {
        space
            .folder
            .as_deref()
            .map(|f| PathBuf::from(agentdeck_core::util::expand(f)))
    });
    let pc = folder
        .map(|f| agentdeck_core::logins::in_folder(&f))
        .unwrap_or_default();
    let own_identity = set(&gi.name).is_some() || set(&gi.email).is_some();
    let commits_as = match (
        set(&gi.name).or(pc.name.clone()),
        set(&gi.email).or(pc.email.clone()),
    ) {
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
        own_identity,
        pc_push: pc.push,
        ssh_key: set(&gi.ssh_key),
        gh,
        owner_note: agentdeck_core::accounts::owner_mismatch(space),
        panes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_prefix_repo_names_share() {
        let names = [
            "acme-shop-dev-cache",
            "acme-shop-dev-cache-config",
            "acme-shop-dev-orders-api",
            "acme-shop-dev-orders-api-config",
            "acme-shop-dev-orders-ui",
            "email-templates",
        ];
        assert_eq!(shared_prefix(names.into_iter()), "acme-shop-dev-");
        assert_eq!(shared_prefix(["a-x", "a-y", "b"].into_iter()), "");
    }

    #[test]
    fn opens_a_diff_at_its_first_change() {
        let same = |n: u32| Line::Same {
            old: n,
            new: n,
            text: String::new(),
        };
        let lines = vec![
            same(1),
            same(2),
            Line::Added {
                new: 3,
                text: String::new(),
            },
        ];
        assert_eq!(first_line(&lines), Some(3));
        // only taken out: the line after
        let lines = vec![
            same(1),
            Line::Removed {
                old: 2,
                text: String::new(),
            },
            same(2),
        ];
        assert_eq!(first_line(&lines), Some(2));
    }
}
