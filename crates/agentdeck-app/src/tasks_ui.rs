//! Tasks in the window: the New task dialog, the merge / discard confirmations, the nested
//! row in the sidebar, and each task's changed lines (counted by git in the background).

use crate::kit::{GlassCombo, GlassUi};
use crate::theme;
use agentdeck_core::task::{self, Changes, Starter};
use agentdeck_core::{Config, Space};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct NewTaskDraft {
    pub parent: String,
    pub parent_name: String,
    pub name: String,
    /// The repositories of the space (name, folder) and the one chosen; the branches are its.
    pub repos: Vec<(String, std::path::PathBuf)>,
    pub repo: usize,
    pub branches: Vec<String>,
    pub from: usize,
    pub starter: Starter,
    /// The agent besides Claude and Codex the dialog was opened for.
    pub other: Option<agentdeck_core::setup::NewAgent>,
    pub prompt: String,
    pub shell: bool,
    /// The accounts (profiles) to choose from, and the one the space uses now (for the first line).
    pub accounts: Vec<String>,
    pub space_account: String,
    /// The account chosen for this task; None = the space's.
    pub account: Option<String>,
    pub error: Option<String>,
    focus: bool,
}

impl NewTaskDraft {
    /// For a space that has a git repository (the error says so when it has none). With several,
    /// the dialog asks which; it starts on the space's own when its folder is one.
    pub fn for_space(s: &Space, cfg: &Config) -> Result<NewTaskDraft, String> {
        let repos: Vec<(String, std::path::PathBuf)> = agentdeck_core::repos::find(s)
            .into_iter()
            .map(|r| (r.name, r.path))
            .collect();
        if repos.is_empty() {
            return Err(format!("{} has no git repository", s.display_name()));
        }
        let own = task::repo_root(s);
        let repo = own
            .and_then(|o| {
                repos
                    .iter()
                    .position(|(_, p)| agentdeck_core::repos::same_path(p, &o))
            })
            .unwrap_or(0);
        Ok(NewTaskDraft {
            parent: s.id.clone(),
            parent_name: s.display_name().to_string(),
            name: String::new(),
            branches: task::branches(&repos[repo].1),
            repos,
            repo,
            from: 0,
            starter: Starter::Claude,
            other: None,
            prompt: String::new(),
            shell: false,
            accounts: cfg.profiles.keys().cloned().collect(),
            space_account: s.profile.clone().unwrap_or_else(|| "default".into()),
            account: None,
            error: None,
            focus: true,
        })
    }
    pub fn base_branch(&self) -> &str {
        self.branches
            .get(self.from)
            .map(|s| s.as_str())
            .unwrap_or("")
    }
}

#[derive(Clone, PartialEq)]
pub enum ConfirmKind {
    Merge,
    Discard,
}

#[derive(Clone)]
pub struct Confirm {
    pub kind: ConfirmKind,
    pub task: String,
    pub title: String,
    pub text: String,
}

/// What a task's consoles are doing, for its row.
#[derive(Clone, Copy, PartialEq)]
pub enum TaskState {
    Idle,
    NeedsYou,
    Working,
    /// An agent finished and waits for the next message.
    Done,
    /// Only shells / servers running.
    Running,
}

#[derive(Default)]
pub struct TaskUi {
    pub new: Option<NewTaskDraft>,
    pub confirm: Option<Confirm>,
    changes: Arc<Mutex<HashMap<String, Changes>>>,
    /// Spaces (not tasks) in a git repo: the branch and the work not committed yet.
    working: Arc<Mutex<HashMap<String, (String, Changes)>>>,
    refreshing: Arc<AtomicBool>,
    last: Option<Instant>,
    /// Messages from work done in the background (merge, PR…), for the status line.
    pub results: Arc<Mutex<Vec<(String, bool)>>>,
}

impl TaskUi {
    /// Count each task's changes again, every few seconds, off the UI thread.
    pub fn refresh(&mut self, cfg: &Config) {
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(4))
            || self.refreshing.load(Ordering::Relaxed)
        {
            return;
        }
        let spaces: Vec<Space> = cfg
            .spaces
            .iter()
            .filter(|s| s.folder.as_deref().is_some_and(|f| !f.is_empty()))
            .cloned()
            .collect();
        self.last = Some(Instant::now());
        if spaces.is_empty() {
            return;
        }
        self.refreshing.store(true, Ordering::Relaxed);
        let (out, work, flag) = (
            self.changes.clone(),
            self.working.clone(),
            self.refreshing.clone(),
        );
        std::thread::spawn(move || {
            let mut m = HashMap::new();
            let mut w = HashMap::new();
            for s in &spaces {
                if s.task.is_some() {
                    if let Some(c) = task::changes(s) {
                        m.insert(s.id.clone(), c);
                    }
                } else if let Some(x) = task::working(s) {
                    w.insert(s.id.clone(), x);
                }
            }
            if let Ok(mut o) = out.lock() {
                *o = m;
            }
            if let Ok(mut o) = work.lock() {
                *o = w;
            }
            flag.store(false, Ordering::Relaxed);
        });
    }
    /// A space's branch and the work not committed yet, when it is in a git repo.
    pub fn working(&self, id: &str) -> Option<(String, Changes)> {
        self.working.lock().ok()?.get(id).cloned()
    }
    pub fn changes(&self, id: &str) -> Option<Changes> {
        self.changes.lock().ok()?.get(id).copied()
    }
    /// Count again soon (after a commit, a merge…).
    pub fn stale(&mut self) {
        self.last = None;
    }
}

/// The New task dialog. Some(true): create; Some(false): cancel.
pub fn new_task_ui(ctx: &egui::Context, d: &mut NewTaskDraft) -> Option<bool> {
    let mut out = None;
    let resp = egui::Modal::new(egui::Id::unique("new-task"))
        .frame(theme::modal_frame())
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(
                RichText::new(format!("New task in {}", d.parent_name))
                    .size(theme::fs(19.0))
                    .strong(),
            );
            ui.label(
                RichText::new(
                    "A folder of its own on a new branch, so this agent's edits never touch the others'.",
                )
                .color(theme::muted()),
            );
            ui.add_space(12.0);
            // the fields scroll in a short window: the title and the buttons stay in it
            let fields = (ui.ctx().content_rect().height() - 230.0).max(160.0);
            let scroll = egui::ScrollArea::vertical().max_height(fields);
            let (slug, entered) = scroll.show(ui, |ui| {
            // with several repositories in the space: which one the task is made in
            if d.repos.len() > 1 {
                ui.label(RichText::new("Repository").color(theme::muted()));
                let before = d.repo;
                egui::ComboBox::from_id_salt("task-repo")
                    .width(ui.available_width())
                    .selected_text(d.repos[d.repo].0.clone())
                    .show_glass(ui, |ui| {
                        for (i, (name, path)) in d.repos.iter().enumerate() {
                            ui.pick_value(&mut d.repo, i, name.as_str())
                                .on_hover_text(path.display().to_string());
                        }
                    });
                if d.repo != before {
                    d.branches = task::branches(&d.repos[d.repo].1);
                    d.from = 0;
                }
                ui.add_space(8.0);
            }
            ui.label(RichText::new("Task name").color(theme::muted()));
            let name = ui.add(
                egui::TextEdit::singleline(&mut d.name)
                    .hint_text("fix-login")
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut d.focus) {
                name.request_focus();
            }
            // an empty name turns into "item": say nothing, and do not allow it
            let slug = if d.name.trim().is_empty() {
                String::new()
            } else {
                task::slug(&d.name)
            };
            if !slug.is_empty() {
                ui.label(
                    RichText::new(format!("Branch task/{slug}, in a folder beside the repo"))
                        .small()
                        .color(theme::muted()),
                );
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Start from").color(theme::muted()));
            let cur = d.branches.first().cloned().unwrap_or_default();
            let label = |b: &str| {
                if b == cur {
                    format!("{b} (current)")
                } else {
                    b.to_string()
                }
            };
            egui::ComboBox::from_id_salt("task-from")
                .width(ui.available_width())
                .selected_text(label(d.base_branch()))
                .show_glass(ui, |ui| {
                    for (i, b) in d.branches.iter().enumerate() {
                        ui.pick_value(&mut d.from, i, label(b));
                    }
                });
            ui.add_space(8.0);
            ui.label(RichText::new("Start in it").color(theme::muted()));
            ui.horizontal(|ui| {
                let mut starters = vec![(Starter::Claude, "Claude"), (Starter::Codex, "Codex")];
                starters.extend(d.other.map(|a| (Starter::Other(a), a.0)));
                starters.push((Starter::Shell, "Shell only"));
                let w = if starters.len() > 3 { 112.0 } else { 150.0 };
                for (s, l) in starters {
                    let on = d.starter == s;
                    let b = egui::Button::new(if on { RichText::new(l).strong() } else { RichText::new(l) })
                        .fill(if on { theme::darken(theme::accent()) } else { theme::card() })
                        .min_size(Vec2::new(w, 0.0));
                    let r = crate::glass::action(ui, b, on.then(theme::accent));
                    // the agent's logo inside its button, beside the centered name
                    let logo = match s {
                        Starter::Claude => Some(crate::chrome::Glyph::Claude),
                        Starter::Codex => Some(crate::chrome::Glyph::Codex),
                        // (a fourth button has no room beside its name for a logo)
                        Starter::Other(_) | Starter::Shell => None,
                    };
                    if let Some(g) = logo {
                        let at = egui::pos2(r.rect.left() + 22.0, r.rect.center().y);
                        crate::chrome::paint_glyph(ui.painter(), at, 16.0, g);
                    }
                    if r.clicked() {
                        d.starter = s;
                    }
                }
            });
            if matches!(d.starter, Starter::Claude | Starter::Codex) && !d.accounts.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("Account").color(theme::muted()));
                let same = format!("Same as {} ({})", d.parent_name, d.space_account);
                egui::ComboBox::from_id_salt("task-account")
                    .width(ui.available_width())
                    .selected_text(d.account.clone().unwrap_or_else(|| same.clone()))
                    .show_glass(ui, |ui| {
                        ui.pick_value(&mut d.account, None, same);
                        for a in d.accounts.clone() {
                            ui.pick_value(&mut d.account, Some(a.clone()), a);
                        }
                    });
            }
            if d.starter != Starter::Shell {
                ui.add_space(8.0);
                ui.label(RichText::new("First message (optional)").color(theme::muted()));
                ui.add(
                    egui::TextEdit::multiline(&mut d.prompt)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text("What should it do?"),
                );
                ui.checkbox(&mut d.shell, "Also open a shell in the task's folder");
            }
            if let Some(e) = &d.error {
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(theme::failed()));
            }
            let entered = name.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            (slug, entered)
            })
            .inner;
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let ok = !slug.is_empty();
                if crate::glass::enabled_action(ui, ok, egui::Button::new(RichText::new("Create task").strong())
                            .fill(theme::darken(theme::accent())), Some(crate::theme::accent()))
                    .clicked()
                    || (ok && entered)
                {
                    out = Some(true);
                }
                if crate::glass::action(ui,egui::Button::new("Cancel"),None).clicked() {
                    out = Some(false);
                }
            });
        });
    if out.is_none() && resp.should_close() {
        out = Some(false);
    }
    out
}

/// Merge / discard: Some(true) go ahead, Some(false) cancel.
pub fn confirm_ui(ctx: &egui::Context, c: &Confirm) -> Option<bool> {
    let mut out = None;
    let resp = egui::Modal::new(egui::Id::unique("task-confirm"))
        .frame(theme::modal_frame())
        .show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new(&c.title).size(theme::fs(17.0)).strong());
            ui.add_space(4.0);
            ui.label(&c.text);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let (label, fill) = match c.kind {
                    ConfirmKind::Merge => ("Merge", theme::darken(theme::accent())),
                    ConfirmKind::Discard => ("Discard", theme::darken(theme::failed())),
                };
                if crate::glass::action(
                    ui,
                    egui::Button::new(RichText::new(label).strong()).fill(fill),
                    Some(fill),
                )
                .clicked()
                {
                    out = Some(true);
                }
                if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                    out = Some(false);
                }
            });
        });
    if out.is_none() && resp.should_close() {
        out = Some(false);
    }
    out
}

/// A task's row under its space: indented, a branch mark, its name, its branch and changes,
/// and what its consoles are doing on the right.
#[allow(clippy::too_many_arguments)]
pub fn paint_task_row(
    ui: &egui::Ui,
    p: &egui::Painter,
    r: egui::Rect,
    s: &Space,
    selected: bool,
    hot: bool,
    state: TaskState,
    changes: Option<Changes>,
    last: bool,
) {
    let indent = 22.0;
    // the line joining the tasks to their space: through the gaps between rows too, so it
    // reads as one line (it ends at the middle of the last task)
    let gap = ui.spacing().item_spacing.y;
    let end = if last { r.center().y } else { r.bottom() + gap };
    p.line_segment(
        [
            egui::pos2(r.left() + 16.0, r.top() - gap),
            egui::pos2(r.left() + 16.0, end),
        ],
        egui::Stroke::new(2.0, theme::hover()),
    );
    // and a short tick into the task
    p.line_segment(
        [
            egui::pos2(r.left() + 16.0, r.center().y),
            egui::pos2(r.left() + 22.0, r.center().y),
        ],
        egui::Stroke::new(2.0, theme::hover()),
    );
    let row = egui::Rect::from_min_max(egui::pos2(r.left() + indent, r.top()), r.max);
    if theme::pal().glass.enabled {
        let amount = crate::glass::hover(ui, ui.make_persistent_id(("task-hover", &s.id)), hot);
        let color = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
        let base = if selected {
            theme::pal().glass.tint(theme::selected(), 1.)
        } else {
            egui::Color32::TRANSPARENT
        };
        p.rect_filled(
            row,
            theme::radius(),
            base.blend(crate::glass::wash(color, amount)),
        );
        if selected || hot {
            p.add(crate::glass::reflection(row, theme::radius(), amount));
        }
    } else if selected || hot {
        p.rect_filled(
            row,
            theme::radius(),
            if selected {
                theme::selected()
            } else {
                theme::hover()
            },
        );
    }
    let ink = if selected {
        theme::text()
    } else {
        theme::text_dim()
    };
    branch_mark(
        p,
        row.left_center() + Vec2::new(14.0, 0.0),
        if selected {
            theme::accent()
        } else {
            theme::muted()
        },
    );
    let x = row.left() + 30.0;
    let name_f = theme::fs(14.0);
    let sub_f = theme::fs(11.5);
    let max_w = (row.right() - 30.0 - x).max(20.0);
    let one_line = |job: &mut egui::text::LayoutJob| {
        job.wrap = egui::text::TextWrapping {
            max_width: max_w,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        s.display_name().to_string(),
        egui::FontId::proportional(name_f),
        ink,
    );
    one_line(&mut job);
    let name_g = ui.ctx().fonts_mut(|f| f.layout_job(job));
    // "task/x · +4 −1"
    let branch = s
        .task
        .as_ref()
        .map(|t| t.branch.clone())
        .unwrap_or_default();
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontId::proportional(sub_f);
    let fmt = |c: Color32| egui::TextFormat {
        font_id: font.clone(),
        color: c,
        ..Default::default()
    };
    job.append(&branch, 0.0, fmt(theme::muted()));
    if let Some(c) = changes.filter(|c| c.added + c.removed > 0) {
        job.append(" · ", 0.0, fmt(theme::muted()));
        job.append(&format!("+{}", c.added), 0.0, fmt(theme::running()));
        job.append(&format!(" −{}", c.removed), 0.0, fmt(theme::failed()));
    }
    one_line(&mut job);
    let sub_g = ui.ctx().fonts_mut(|f| f.layout_job(job));
    // both lines, centered in the row by their real heights (the second only if it fits)
    let (nh, sh) = (name_g.size().y, sub_g.size().y);
    if nh + sh <= row.height() - 4.0 {
        let top = row.center().y - (nh + sh) / 2.0;
        p.galley(egui::pos2(x, top), name_g, ink);
        p.galley(egui::pos2(x, top + nh), sub_g, theme::muted());
    } else {
        p.galley(egui::pos2(x, row.center().y - nh / 2.0), name_g, ink);
    }
    let c = row.right_center() - Vec2::new(16.0, 0.0);
    match state {
        TaskState::NeedsYou => {
            p.circle_filled(c, 4.5, theme::attention());
        }
        TaskState::Working => {
            p.circle_filled(c, 4.5, theme::waiting());
        }
        TaskState::Done => {
            let s = egui::Stroke::new(2.0, theme::running());
            p.line_segment([c + Vec2::new(-5.0, 0.0), c + Vec2::new(-1.5, 3.5)], s);
            p.line_segment([c + Vec2::new(-1.5, 3.5), c + Vec2::new(5.0, -4.0)], s);
        }
        TaskState::Running => {
            p.circle_filled(c, 4.0, theme::running());
        }
        TaskState::Idle => {}
    }
}

/// A small branch: two dots on a line and one off to the side.
fn branch_mark(p: &egui::Painter, c: egui::Pos2, ink: Color32) {
    let s = egui::Stroke::new(1.5, ink);
    let (a, b, d) = (
        c + Vec2::new(-4.0, -5.0),
        c + Vec2::new(-4.0, 5.0),
        c + Vec2::new(4.0, -2.0),
    );
    p.line_segment([a, b], s);
    p.line_segment([d + Vec2::new(0.0, 2.0), c + Vec2::new(-4.0, 3.0)], s);
    for q in [a, b, d] {
        p.circle_stroke(q, 2.0, s);
    }
}
