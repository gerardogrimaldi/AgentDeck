//! The repositories of a space: found in the background (see `agentdeck_core::repos`), with each
//! one's branch and the files not committed yet, shown as a list on the space's Overview and as a
//! line on each pane card.

use crate::theme;
use agentdeck_core::repos::{self, Repo, RepoStatus};
use agentdeck_core::Space;
use eframe::egui::{self, text::LayoutJob, Color32, RichText, TextFormat};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
            flag.store(false, Ordering::Relaxed);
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

/// "3 changed +40 −12", or "clean".
pub fn counts_text(st: &RepoStatus) -> String {
    if st.files.is_empty() {
        return "no changes".into();
    }
    let mut s = format!("{} changed", st.files.len());
    if st.added > 0 {
        s += &format!(" +{}", st.added);
    }
    if st.removed > 0 {
        s += &format!(" −{}", st.removed);
    }
    s
}

/// A small rounded count: "6", "4 with changes".
fn tag(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.18))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().color(color));
        });
}

/// The "Repositories" section of a space's Overview: one row per repo (name, branch, counts); a
/// row opens to the files not committed yet. `collapsed` is the whole section folded.
pub fn section(ui: &mut egui::Ui, space: &SpaceRepos, collapsed: &mut bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        // quiet, like the "View" row: a small label with an arrow, then small count tags
        let arrow = if *collapsed { "▸" } else { "▾" };
        if ui
            .add(
                egui::Label::new(
                    RichText::new(format!("{arrow} Repositories"))
                        .small()
                        .color(theme::muted()),
                )
                .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *collapsed = !*collapsed;
        }
        tag(ui, &space.repos.len().to_string(), theme::muted());
        let dirty = space
            .repos
            .iter()
            .filter(|(_, s)| s.as_ref().is_some_and(|s| !s.files.is_empty()))
            .count();
        if dirty > 0 {
            tag(ui, &format!("{dirty} with changes"), theme::waiting());
        }
    });
    if *collapsed {
        return;
    }
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(theme::card())
        .corner_radius(theme::panel_radius().min(12.0))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.spacing_mut().interact_size.y = 20.0;
                    for (repo, st) in &space.repos {
                        row(ui, repo, st.as_ref());
                    }
                });
        });
}

fn row(ui: &mut egui::Ui, repo: &Repo, st: Option<&RepoStatus>) {
    let mut job = LayoutJob::default();
    let f = |color: Color32| TextFormat {
        font_id: egui::FontId::proportional(theme::fs(14.0)),
        color,
        ..Default::default()
    };
    let small = |color: Color32| TextFormat {
        font_id: egui::FontId::proportional(theme::fs(12.5)),
        color,
        ..Default::default()
    };
    job.append(&repo.name, 0.0, f(theme::text()));
    match st {
        Some(st) => {
            job.append(&format!("   {}", st.branch), 0.0, small(theme::accent()));
            // git's colors: yellow for what changed, green for added lines, red for removed ones
            if st.files.is_empty() {
                job.append("   no changes", 0.0, small(theme::muted()));
            } else {
                job.append(
                    &format!("   {} changed", st.files.len()),
                    0.0,
                    small(theme::waiting()),
                );
                if st.added > 0 {
                    job.append(&format!("  +{}", st.added), 0.0, small(theme::running()));
                }
                if st.removed > 0 {
                    job.append(&format!("  −{}", st.removed), 0.0, small(theme::failed()));
                }
            }
        }
        None => job.append("   can't read it", 0.0, small(theme::muted())),
    }
    let body = egui::CollapsingHeader::new(job)
        .id_salt(("repo-row", repo.path.display().to_string()))
        .default_open(false)
        .show(ui, |ui| {
            let Some(st) = st else { return };
            if st.files.is_empty() {
                ui.label(
                    RichText::new("Nothing to commit.")
                        .small()
                        .color(theme::muted()),
                );
                return;
            }
            for fc in st.files.iter().take(40) {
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
                    ui.label(
                        RichText::new(&fc.path)
                            .monospace()
                            .small()
                            .color(theme::text()),
                    );
                });
            }
            if st.files.len() > 40 {
                ui.label(
                    RichText::new(format!("… and {} more", st.files.len() - 40))
                        .small()
                        .color(theme::muted()),
                );
            }
        });
    body.header_response
        .on_hover_text(repo.path.display().to_string());
}
