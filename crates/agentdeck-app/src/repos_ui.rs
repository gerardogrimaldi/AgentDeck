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
fn status_color(status: &str) -> Color32 {
    match status {
        "new" | "added" => theme::running(),
        "deleted" | "conflict" => theme::failed(),
        _ => theme::waiting(),
    }
}

/// "3 changed +40 −12", or "no changes".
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

/// How the repositories are shown: as cards, or on a board by state.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum ReposView {
    #[default]
    Cards,
    Board,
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

/// The "Repositories" tab of a space: its repos as cards, or on a board (with changes / clean).
pub fn tab_view(ui: &mut egui::Ui, space: &SpaceRepos, view: &mut ReposView) {
    let dirty = space
        .repos
        .iter()
        .filter(|(_, s)| s.as_ref().is_some_and(|s| !s.files.is_empty()))
        .count();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new("View").small().color(theme::muted()));
        crate::kit::segmented_small(
            ui,
            view,
            &[(ReposView::Cards, "Cards"), (ReposView::Board, "Board")],
        );
        ui.add_space(8.0);
        tag(
            ui,
            &format!("{} repositories", space.repos.len()),
            theme::muted(),
        );
        if dirty > 0 {
            tag(ui, &format!("{dirty} with changes"), theme::waiting());
        }
    });
    ui.add_space(8.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| match *view {
            ReposView::Cards => cards(ui, space),
            ReposView::Board => board(ui, space),
        });
}

/// Cards in as many columns as fit.
fn cards(ui: &mut egui::Ui, space: &SpaceRepos) {
    let n = ((ui.available_width() / 380.0).floor() as usize).clamp(1, 4);
    ui.columns(n, |cols| {
        for (i, (repo, st)) in space.repos.iter().enumerate() {
            let ui = &mut cols[i % n];
            repo_card(ui, repo, st.as_ref(), true);
            ui.add_space(8.0);
        }
    });
}

/// Three columns: with changes, clean, and the ones git could not read.
fn board(ui: &mut egui::Ui, space: &SpaceRepos) {
    let heads = [
        ("With changes", theme::waiting()),
        ("Clean", theme::running()),
        ("Can't read", theme::muted()),
    ];
    let col_of = |st: &Option<RepoStatus>| match st {
        Some(s) if !s.files.is_empty() => 0,
        Some(_) => 1,
        None => 2,
    };
    let has_unread = space.repos.iter().any(|(_, s)| s.is_none());
    let cols = if has_unread { 3 } else { 2 };
    ui.columns(cols, |uis| {
        for (c, ui) in uis.iter_mut().enumerate() {
            let (title, color) = heads[c];
            let mine: Vec<&(Repo, Option<RepoStatus>)> =
                space.repos.iter().filter(|(_, s)| col_of(s) == c).collect();
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong().color(color));
                tag(ui, &mine.len().to_string(), color);
            });
            ui.add_space(6.0);
            if mine.is_empty() {
                ui.label(RichText::new("Nothing here").small().color(theme::muted()));
            }
            for (repo, st) in mine {
                repo_card(ui, repo, st.as_ref(), false);
                ui.add_space(6.0);
            }
        }
    });
}

/// One repo as a card: its name and branch, what changed (git's colors), and, when `files`, the
/// files not committed yet on demand.
fn repo_card(ui: &mut egui::Ui, repo: &Repo, st: Option<&RepoStatus>, files: bool) {
    let stripe = match st {
        Some(s) if !s.files.is_empty() => theme::waiting(),
        Some(_) => theme::running().gamma_multiply(0.6),
        None => theme::muted(),
    };
    let r = egui::Frame::new()
        .fill(theme::card())
        .corner_radius(theme::panel_radius().min(12.0))
        .inner_margin(egui::Margin {
            left: 16,
            right: 12,
            top: 10,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&repo.name).size(theme::fs(15.0)).strong());
                if let Some(st) = st {
                    ui.label(RichText::new(&st.branch).small().color(theme::accent()));
                }
            });
            match st {
                Some(st) if st.files.is_empty() => {
                    ui.label(RichText::new("no changes").small().color(theme::muted()));
                }
                Some(st) => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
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
                    });
                    if files {
                        egui::CollapsingHeader::new(
                            RichText::new("Files").small().color(theme::muted()),
                        )
                        .id_salt(("repo-files", repo.path.display().to_string()))
                        .default_open(false)
                        .show(ui, |ui| file_list(ui, st));
                    }
                }
                None => {
                    ui.label(RichText::new("can't read it").small().color(theme::muted()));
                }
            }
        });
    // the state, as a stripe down the card's left edge
    let rect = r.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_size(rect.min, egui::vec2(4.0, rect.height())),
        4.0,
        stripe,
    );
    r.response.on_hover_text(repo.path.display().to_string());
}

fn file_list(ui: &mut egui::Ui, st: &RepoStatus) {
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
}
