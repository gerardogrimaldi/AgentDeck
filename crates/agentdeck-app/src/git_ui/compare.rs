//! The Git view's Compare tab: what one branch adds to another, file by file.

use super::*;
use agentdeck_core::gitview::Comparison;

/// What was asked for: the repo, the two branches and the file picked.
#[derive(Clone, PartialEq, Eq)]
struct Ask {
    repo: PathBuf,
    base: String,
    head: String,
    file: Option<String>,
}

struct Answer {
    ask: Ask,
    found: Result<Arc<Comparison>, String>,
    diff: Option<Result<Arc<Vec<Line>>, String>>,
}

#[derive(Default)]
pub(super) struct Compare {
    /// The branches picked (none: main, and the branch that is checked out).
    base: Option<String>,
    head: Option<String>,
    file: Option<String>,
    asked: Option<(Ask, Instant)>,
    /// Only the newest ask's answer is kept.
    gen: Arc<std::sync::atomic::AtomicU64>,
    answer: Shared<Option<Arc<Answer>>>,
}

/// The branch to compare with when none was picked.
fn usual_base(branches: &[String], head: &str) -> Option<String> {
    ["main", "master"]
        .iter()
        .find_map(|n| branches.iter().find(|b| *b == n && *b != head))
        .or_else(|| branches.iter().find(|b| *b != head))
        .cloned()
}

fn branch_picker(ui: &mut egui::Ui, salt: &str, now: &str, all: &[String]) -> Option<String> {
    let mut picked = None;
    egui::ComboBox::from_id_salt(salt)
        .selected_text(format!("⎇ {now}"))
        .height((ui.ctx().content_rect().height() * 0.6).max(360.0))
        .show_glass(ui, |ui| {
            for b in all {
                if ui.pick(b == now, b).clicked() {
                    picked = Some(b.clone());
                }
            }
        });
    picked
}

/// One changed file: its letter, its path (cut when long) and, when counted, the lines added
/// and removed (`Some(None)`: a binary file), all on one middle line.
pub(super) fn file_row(
    ui: &mut egui::Ui,
    c: &Change,
    lines: Option<Option<(usize, usize)>>,
    picked: bool,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    let p = ui.painter();
    if picked {
        p.rect_filled(rect, 6.0, theme::accent().gamma_multiply(0.3));
    } else if resp.hovered() {
        p.rect_filled(rect, 6.0, theme::hover());
    }
    let mid = rect.center().y;
    let font = egui::FontId::proportional(theme::fs(13.0));
    let (letter, color) = letter_of(c.kind);
    p.text(
        egui::pos2(rect.left() + 14.0, mid),
        egui::Align2::CENTER_CENTER,
        letter,
        // the names' own font: a monospace letter sat higher than them
        font.clone(),
        color,
    );
    let mut right = rect.right() - 8.0;
    let numbers = match lines {
        Some(Some((a, r))) => vec![
            (format!("−{r}"), theme::failed()),
            (format!("+{a}"), theme::running()),
        ],
        Some(None) => vec![("binary".to_string(), theme::muted())],
        None => Vec::new(),
    };
    for (text, color) in numbers {
        let at = p.text(
            egui::pos2(right, mid),
            egui::Align2::RIGHT_CENTER,
            text,
            font.clone(),
            color,
        );
        right = at.left() - 8.0;
    }
    let left = rect.left() + 28.0;
    let mut job = egui::text::LayoutJob::simple_singleline(c.path.clone(), font, theme::text());
    job.wrap.max_width = (right - left).max(20.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let g = p.layout_job(job);
    p.galley(egui::pos2(left, mid - g.size().y / 2.0), g, theme::text());
    resp
}

impl GitView {
    /// Ask git off the UI thread: when something else is picked, and every 10 s.
    fn load_compare(&mut self, ctx: &egui::Context, ask: Ask) {
        // one still on its way is waited for: asking again would drop its answer, and a slow
        // repo would never show one
        let answered = self
            .compare
            .answer
            .lock()
            .is_ok_and(|a| a.as_ref().is_some_and(|a| a.ask == ask));
        let fresh = self.compare.asked.as_ref().is_some_and(|(a, at)| {
            *a == ask && (!answered || at.elapsed() < Duration::from_secs(10))
        });
        ctx.request_repaint_after(Duration::from_secs(10));
        if fresh {
            return;
        }
        self.compare.asked = Some((ask.clone(), Instant::now()));
        let (gen, out, ctx) = (
            self.compare.gen.clone(),
            self.compare.answer.clone(),
            ctx.clone(),
        );
        let me = gen.fetch_add(1, Ordering::SeqCst) + 1;
        std::thread::spawn(move || {
            let found = gitview::compare(&ask.repo, &ask.base, &ask.head)
                .map(Arc::new)
                .map_err(|e| format!("{e:#}"));
            let diff = found.as_ref().ok().and_then(|f| {
                let file = ask.file.as_deref()?;
                let (c, _) = f.files.iter().find(|(c, _)| c.path == file)?;
                Some(
                    gitview::compare_diff(&ask.repo, &ask.base, &ask.head, c)
                        .map(Arc::new)
                        .map_err(|e| format!("{e:#}")),
                )
            });
            if gen.load(Ordering::SeqCst) != me {
                return;
            }
            if let Ok(mut o) = out.lock() {
                *o = Some(Arc::new(Answer { ask, found, diff }));
            }
            ctx.request_repaint();
        });
    }

    /// The two branches compared: the picked ones, else main and the one checked out. None
    /// when there aren't two.
    fn compare_ends(&self, st: &State) -> Option<(Vec<String>, String, String)> {
        let branches = self.branches.lock().map(|b| b.clone()).unwrap_or_default();
        // a branch picked earlier may have been deleted since
        let exists = |b: &Option<String>| b.clone().filter(|b| branches.contains(b));
        // on a detached HEAD there is no branch checked out: start from the first one
        let now = Some(st.branch.clone()).filter(|b| branches.contains(b));
        let head = exists(&self.compare.head)
            .or(now)
            .or_else(|| branches.first().cloned())?;
        let base = exists(&self.compare.base).or_else(|| usual_base(&branches, &head))?;
        Some((branches, base, head))
    }

    /// The newest answer for these two branches (the file picked in it may be on its way).
    fn compared(&self, repo: &std::path::Path, base: &str, head: &str) -> Option<Arc<Answer>> {
        self.compare
            .answer
            .lock()
            .ok()
            .and_then(|a| a.clone())
            .filter(|a| a.ask.repo == repo && a.ask.base == base && a.ask.head == head)
    }

    /// The two branches to pick, and how far apart they are.
    pub(super) fn compare_bar(&mut self, ui: &mut egui::Ui, repo: &std::path::Path, st: &State) {
        let Some((branches, base, head)) = self.compare_ends(st) else {
            return;
        };
        if let Some(b) = branch_picker(ui, "git-compare-base", &base, &branches) {
            self.compare.base = Some(b);
            self.compare.file = None;
        }
        ui.label(RichText::new("→").color(theme::muted()));
        if let Some(b) = branch_picker(ui, "git-compare-head", &head, &branches) {
            self.compare.head = Some(b);
            self.compare.file = None;
        }
        let answer = self.compared(repo, &base, &head);
        if let Some(Ok(f)) = answer.as_ref().map(|a| &a.found) {
            let mut said = format!("{} ahead, {} behind", f.ahead, f.behind);
            let dirty = head == st.branch && !(st.staged.is_empty() && st.unstaged.is_empty());
            if dirty {
                said.push_str(" · commits only");
            }
            ui.label(RichText::new(said).color(theme::muted()))
                .on_hover_text(if dirty {
                    "Commits on each side. What isn't committed yet is under Changes."
                } else {
                    "Commits on each side"
                });
        }
    }

    pub(super) fn compare_view(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        repo: &std::path::Path,
        st: &State,
    ) {
        let Some((_, base, head)) = self.compare_ends(st) else {
            ui.label(
                RichText::new("Comparing needs two branches with commits.").color(theme::muted()),
            );
            return;
        };
        let ask = Ask {
            repo: repo.to_path_buf(),
            base: base.clone(),
            head: head.clone(),
            file: self.compare.file.clone(),
        };
        self.load_compare(ctx, ask);
        let answer = self.compared(repo, &base, &head);
        ui.add_space(4.0);
        let found = match answer.as_ref().map(|a| &a.found) {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(theme::failed()));
                return;
            }
            Some(Ok(f)) => f.clone(),
        };
        if found.files.is_empty() {
            ui.label(
                RichText::new(format!("{head} changes no file that {base} doesn't have."))
                    .color(theme::muted()),
            );
            return;
        }
        let picked = self.compare.file.is_some();
        self.panes(
            ui,
            0,
            (0.34, 260.0, 460.0),
            STACK_FILES,
            (0.4, 560.0),
            picked,
            |this, ui| {
                let (a, r) = found
                    .files
                    .iter()
                    .filter_map(|(_, n)| *n)
                    .fold((0, 0), |(a, r), n| (a + n.0, r + n.1));
                ui.horizontal(|ui| {
                    let n = found.files.len();
                    let s = if n == 1 { "" } else { "s" };
                    ui.label(RichText::new(format!("{n} file{s}")).color(theme::muted()));
                    ui.label(RichText::new(format!("+{a}")).color(theme::running()));
                    ui.label(RichText::new(format!("−{r}")).color(theme::failed()));
                });
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical()
                    .id_salt("git-compare-files")
                    .auto_shrink([false, this.stacked])
                    .show_rows(ui, 28.0, found.files.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (c, n) in &found.files[range] {
                            let picked = this.compare.file.as_ref() == Some(&c.path);
                            if file_row(ui, c, Some(*n), picked)
                                .on_hover_text(&c.path)
                                .clicked()
                            {
                                this.compare.file = Some(c.path.clone());
                                ui.ctx().request_repaint();
                            }
                        }
                    });
            },
            |this, ui| {
                let Some(path) = this.compare.file.clone() else {
                    ui.label(
                        RichText::new("Pick a file to see what changed in it.")
                            .color(theme::muted()),
                    );
                    return;
                };
                let diff = answer
                    .as_ref()
                    .filter(|a| a.ask.file.as_ref() == Some(&path))
                    .and_then(|a| a.diff.clone());
                match diff {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(e).color(theme::failed()));
                    }
                    Some(Ok(lines)) => {
                        ui.horizontal_wrapped(|ui| {
                            let (a, r) = gitview::counts(&lines);
                            ui.label(RichText::new(&path).strong());
                            ui.label(RichText::new(format!("+{a}")).color(theme::running()));
                            ui.label(RichText::new(format!("−{r}")).color(theme::failed()));
                        });
                        ui.horizontal_wrapped(|ui| {
                            this.split_switch(ui, false);
                            // the file on disk is the checked out branch's
                            if head == st.branch && repo.join(&path).is_file() {
                                this.editor_button(ui, repo, &path, first_line(&lines));
                            }
                            if crate::kit::small_button(ui, "Copy").clicked() {
                                ui.ctx().copy_text(diff_text(&path, &lines));
                            }
                        });
                        draw_lines(
                            ui,
                            ("git-compare-diff", &base, &head, &path),
                            &lines,
                            this.split,
                        );
                    }
                }
            },
        );
    }
}
