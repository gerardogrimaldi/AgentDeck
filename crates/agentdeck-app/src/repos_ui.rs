//! The repositories of a space: found in the background (see `agentdeck_core::repos`), with each
//! one's branch and the files not committed yet, shown as a list on the space's Overview and as a
//! line on each pane card.

use crate::theme;
use agentdeck_core::repos::{self, Repo, RepoStatus};
use agentdeck_core::Space;
use eframe::egui::{self, Color32, RichText};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Sets a flag back to false when dropped, even when the thread holding it panics: a background
/// refresh that died must not stop every later one.
pub struct ResetOnDrop(pub Arc<AtomicBool>);

impl Drop for ResetOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// The repos of one space and how each stands.
#[derive(Clone, Default)]
pub struct SpaceRepos {
    pub repos: Vec<(Repo, Option<RepoStatus>)>,
}

#[derive(Default)]
pub struct ReposUi {
    cache: Arc<Mutex<HashMap<String, SpaceRepos>>>,
    last: Option<(String, Instant)>,
    refreshing: Arc<AtomicBool>,
}

impl ReposUi {
    /// Look again at the space in front every few seconds (or at once when it changed), off the
    /// UI thread.
    pub fn refresh(&mut self, space: Option<&Space>) {
        let Some(space) = space else { return };
        if self.refreshing.load(Ordering::Relaxed) {
            return;
        }
        let same = self
            .last
            .as_ref()
            .is_some_and(|(id, at)| id == &space.id && at.elapsed() < Duration::from_secs(5));
        if same {
            return;
        }
        self.last = Some((space.id.clone(), Instant::now()));
        self.refreshing.store(true, Ordering::Relaxed);
        let (cache, flag, space) = (self.cache.clone(), self.refreshing.clone(), space.clone());
        std::thread::spawn(move || {
            let _reset = ResetOnDrop(flag);
            let repos = repos::find(&space);
            let v: Vec<(Repo, Option<RepoStatus>)> = repos
                .into_iter()
                .map(|r| {
                    let st = repos::status(&r.path);
                    (r, st)
                })
                .collect();
            if let Ok(mut c) = cache.lock() {
                c.insert(space.id.clone(), SpaceRepos { repos: v });
            }
        });
    }

    pub fn get(&self, space: &str) -> Option<SpaceRepos> {
        self.cache.lock().ok()?.get(space).cloned()
    }
}

/// Git's colors: green for what is new or added, red for what is deleted, yellow for what changed.
/// Git's colors: green for what is new or added, red for what is deleted, yellow for what changed.
fn status_color(status: &str) -> Color32 {
    match status {
        "new" | "added" => theme::running(),
        "deleted" | "conflict" => theme::failed(),
        _ => theme::waiting(),
    }
}

/// The repo a pane works in, as a line on its card: the repo's name, its branch, and what is not
/// committed yet in git's colors (yellow changed, green added, red removed). Hovering lists the files.
pub fn pane_line(ui: &mut egui::Ui, name: &str, st: &RepoStatus) {
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(name).small().color(theme::text_dim()));
            ui.label(RichText::new(&st.branch).small().color(theme::accent()));
            if st.files.is_empty() {
                ui.label(RichText::new("no changes").small().color(theme::muted()));
            } else {
                ui.label(
                    RichText::new(format!("{} changed", st.files.len()))
                        .small()
                        .color(theme::waiting()),
                );
                if st.added > 0 {
                    ui.label(
                        RichText::new(format!("+{}", st.added))
                            .small()
                            .color(theme::running()),
                    );
                }
                if st.removed > 0 {
                    ui.label(
                        RichText::new(format!("−{}", st.removed))
                            .small()
                            .color(theme::failed()),
                    );
                }
            }
        })
        .response;
    if !st.files.is_empty() {
        r.on_hover_ui(|ui| {
            for fc in st.files.iter().take(20) {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(64.0, 16.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(&fc.status)
                                    .small()
                                    .color(status_color(&fc.status)),
                            );
                        },
                    );
                    ui.label(RichText::new(&fc.path).monospace().small());
                });
            }
            if st.files.len() > 20 {
                ui.label(
                    RichText::new(format!("… and {} more", st.files.len() - 20))
                        .small()
                        .color(theme::muted()),
                );
            }
        });
    }
}

/// The repo on two short lines, painted with the bottom left corner at `pos`: the repo and its
/// branch, then what is not committed yet in git's colors. For the board's narrow cards.
pub fn paint_two_lines(p: &egui::Painter, pos: egui::Pos2, size: f32, name: &str, st: &RepoStatus) {
    let font = egui::FontId::proportional(size);
    let line = |y: f32, parts: Vec<(String, Color32)>| {
        let mut x = pos.x;
        for (text, color) in parts {
            // cut with "…" at the card's edge, not mid-letter
            let room = p.clip_rect().right() - 8.0 - x;
            if room < size {
                break;
            }
            let mut job = egui::text::LayoutJob::simple_singleline(text, font.clone(), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            let g = p.layout_job(job);
            let w = g.size().x;
            p.galley(egui::pos2(x, y - g.size().y), g, color);
            x += w + 8.0;
        }
    };
    let counts = if st.files.is_empty() {
        vec![("no changes".to_string(), theme::muted())]
    } else {
        let mut v = vec![(format!("{} changed", st.files.len()), theme::waiting())];
        if st.added > 0 {
            v.push((format!("+{}", st.added), theme::running()));
        }
        if st.removed > 0 {
            v.push((format!("−{}", st.removed), theme::failed()));
        }
        v
    };
    line(pos.y, counts);
    line(
        pos.y - size - 3.0,
        vec![
            (name.to_string(), theme::text_dim()),
            (st.branch.clone(), theme::accent()),
        ],
    );
}
