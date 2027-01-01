//! Discover panel: Claude Code / Codex sessions and Ollama models found on this PC, each
//! addable as a pane in one click (to an existing space or a new one for its folder).

use crate::editor::Outcome;
use crate::kit::{GlassCombo, GlassUi};
use crate::theme;
use agentdeck_core::discover::{self, Found, Source};
use agentdeck_core::setup::Setup;
use agentdeck_core::util::slugify;
use agentdeck_core::*;
use eframe::egui::{self, RichText};

pub struct DiscoverDraft {
    found: Vec<Found>,
    filter: String,
    source: Option<Source>,
    hide_used: bool,
    space: String,
    problems: Vec<String>,
    /// Places a console can open in: SSH hosts from ~/.ssh/config, WSL distributions,
    /// running Docker containers.
    remotes: Vec<Remote>,
    /// Show only the SSH hosts and WSL distributions.
    remote_only: bool,
}

fn remotes() -> Vec<Remote> {
    let mut v: Vec<Remote> = agentdeck_core::remote::ssh_hosts()
        .into_iter()
        .map(|h| Remote {
            ssh: Some(h),
            ..Default::default()
        })
        .collect();
    v.extend(
        agentdeck_core::remote::wsl_distros()
            .into_iter()
            .map(|d| Remote {
                wsl: Some(d),
                ..Default::default()
            }),
    );
    v.extend(
        agentdeck_core::remote::docker_containers()
            .into_iter()
            .map(|c| Remote {
                docker: Some(c),
                ..Default::default()
            }),
    );
    v
}

/// "SSH", "WSL" or "Docker", and the host, distribution or container.
fn badge_name(r: &Remote) -> (&'static str, String) {
    if let Some(c) = &r.docker {
        ("Docker", c.clone())
    } else if let Some(h) = &r.ssh {
        ("SSH", h.clone())
    } else {
        ("WSL", r.wsl.clone().unwrap_or_default())
    }
}

impl DiscoverDraft {
    pub fn new(cfg: &Config, current_space: Option<&str>) -> DiscoverDraft {
        DiscoverDraft {
            found: discover::discover(cfg),
            filter: String::new(),
            source: None,
            hide_used: false,
            space: current_space
                .map(String::from)
                .or_else(|| cfg.spaces.first().map(|s| s.id.clone()))
                .unwrap_or_default(),
            problems: vec![],
            remotes: remotes(),
            remote_only: false,
        }
    }

    pub fn set_problems(&mut self, p: Vec<String>) {
        self.problems = p;
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Outcome {
        crate::editor::pinned_title(ui, "Discover");
        ui.label(
            RichText::new("Sessions, local models, SSH hosts (~/.ssh/config) and, on Windows, WSL distributions. Add one as a pane: sessions resume in their own folder, with the right Claude account.")
                .small()
                .color(theme::muted()),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("Filter…")
                    .desired_width(180.0),
            );
            if crate::glass::action(ui, egui::Button::new("↻"), None)
                .on_hover_text("Search again")
                .clicked()
            {
                self.found = discover::discover(cfg);
                self.remotes = remotes();
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (v, label) in [
                (None, "all"),
                (Some(Source::Claude), "Claude"),
                (Some(Source::Codex), "Codex"),
                (Some(Source::Ollama), "Ollama"),
            ] {
                let on = !self.remote_only && self.source == v;
                if ui.pick(on, label).clicked() {
                    self.source = v;
                    self.remote_only = false;
                }
            }
            if ui.pick(self.remote_only, "SSH / WSL").clicked() {
                self.remote_only = true;
                self.source = None;
            }
            ui.checkbox(&mut self.hide_used, "hide added");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Add to");
            egui::ComboBox::from_id_salt("discover-space")
                .selected_text(
                    cfg.space(&self.space)
                        .map(|s| s.display_name().to_string())
                        .unwrap_or_else(|| "(pick a space)".into()),
                )
                .width(220.0)
                .show_glass(ui, |ui| {
                    for s in &cfg.spaces {
                        ui.pick_value(&mut self.space, s.id.clone(), s.display_name());
                    }
                });
        });
        for p in &self.problems {
            ui.label(
                RichText::new(format!("• {p}"))
                    .small()
                    .color(theme::failed()),
            );
        }
        ui.separator();

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let q = self.filter.to_lowercase();
        let mut action: Option<(usize, bool)> = None; // (index, new space?)
        let mut add_remote: Option<Remote> = None;
        if self.source.is_none() {
            for r in &self.remotes {
                let label = r.label();
                if !q.is_empty() && !crate::palette::fuzzy(&q, &label.to_lowercase()) {
                    continue;
                }
                let used: Vec<String> = cfg
                    .spaces
                    .iter()
                    .flat_map(|s| {
                        s.panes
                            .iter()
                            .filter(|p| {
                                p.remote.as_ref().is_some_and(|x| {
                                    x.ssh == r.ssh && x.wsl == r.wsl && x.docker == r.docker
                                })
                            })
                            .map(move |p| format!("{}/{}", s.id, p.id))
                    })
                    .collect();
                if self.hide_used && !used.is_empty() {
                    continue;
                }
                egui::Frame::new()
                    .fill(theme::card())
                    .corner_radius(theme::radius())
                    .inner_margin(crate::theme::m(10.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (badge, name) = badge_name(r);
                            ui.label(RichText::new(badge).small().color(theme::accent()));
                            ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if crate::kit::small_button(ui, "+ add")
                                        .on_hover_text(
                                            "Add a console on it to the space chosen above",
                                        )
                                        .clicked()
                                    {
                                        add_remote = Some(r.clone());
                                    }
                                    if !used.is_empty() {
                                        ui.label(
                                            RichText::new(format!("✓ in {}", used.join(", ")))
                                                .small()
                                                .color(theme::running()),
                                        );
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }
        }
        for (i, f) in self.found.iter().enumerate() {
            if self.remote_only
                || self.source.as_ref().is_some_and(|s| *s != f.source)
                || (self.hide_used && !f.used_by.is_empty())
            {
                continue;
            }
            let hay =
                format!("{} {} {}", f.title, f.cwd.as_deref().unwrap_or(""), f.id).to_lowercase();
            if !q.is_empty() && !crate::palette::fuzzy(&q, &hay) {
                continue;
            }
            egui::Frame::new()
                .fill(theme::card())
                .corner_radius(theme::radius())
                .inner_margin(crate::theme::m(10.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (badge, col) = match f.source {
                            Source::Claude => ("Claude", theme::accent()),
                            Source::Codex => ("Codex", theme::running()),
                            Source::Ollama => ("Ollama", theme::waiting()),
                        };
                        crate::logos::show(
                            ui,
                            match f.source {
                                Source::Claude => Setup::Claude,
                                Source::Codex => Setup::Codex,
                                Source::Ollama => Setup::Ollama,
                            },
                            16.0,
                        );
                        ui.label(RichText::new(badge).small().color(col));
                        ui.add(egui::Label::new(RichText::new(&f.title).strong()).truncate());
                    });
                    let mut meta = Vec::new();
                    if f.modified > 0 {
                        meta.push(ago(now.saturating_sub(f.modified)));
                    }
                    if let Some(c) = &f.cwd {
                        meta.push(c.clone());
                    }
                    if let Some(d) = &f.config_dir {
                        meta.push(format!(
                            "account {}",
                            d.rsplit(['\\', '/']).next().unwrap_or(d)
                        ));
                    }
                    ui.label(
                        RichText::new(meta.join("  ·  "))
                            .small()
                            .color(theme::muted()),
                    );
                    ui.horizontal(|ui| {
                        if !f.used_by.is_empty() {
                            ui.label(
                                RichText::new(format!("✓ in {}", f.used_by.join(", ")))
                                    .small()
                                    .color(theme::running()),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if f.cwd.is_some()
                                && crate::kit::small_button(ui, "+ new space")
                                    .on_hover_text("A new space for its folder, with this pane")
                                    .clicked()
                            {
                                action = Some((i, true));
                            }
                            if crate::kit::small_button(ui, "+ add")
                                .on_hover_text("Add as a pane to the space chosen above")
                                .clicked()
                            {
                                action = Some((i, false));
                            }
                        });
                    });
                });
            ui.add_space(4.0);
        }
        ui.add_space(8.0);
        let mut out = Outcome::Keep;
        if crate::glass::action(ui, egui::Button::new("Close"), None).clicked() {
            out = Outcome::Close;
        }
        if let Some(r) = add_remote {
            let mut c = cfg.clone();
            let (_, name) = badge_name(&r);
            match c.space_mut(&self.space) {
                Some(sp) => {
                    let base = slugify(&name);
                    let base = if base.is_empty() {
                        "remote".to_string()
                    } else {
                        base
                    };
                    let mut id = base.clone();
                    let mut n = 2;
                    while sp.pane(&id).is_some() {
                        id = format!("{base}-{n}");
                        n += 1;
                    }
                    sp.panes.push(Pane {
                        id: id.clone(),
                        name: Some(name.clone()),
                        kind: PaneKind::Console,
                        remote: Some(r),
                        ..Default::default()
                    });
                    out = Outcome::SaveKeepOpen(c, format!("added {}/{id} — {name}", self.space));
                }
                None => self.problems = vec!["Pick a space to add it to".into()],
            }
        }
        if let Some((i, new_space)) = action {
            let f = self.found[i].clone();
            let mut c = cfg.clone();
            let space = if new_space {
                let folder = f.cwd.clone().unwrap_or_default();
                let name = folder
                    .trim_end_matches(['\\', '/'])
                    .rsplit(['\\', '/'])
                    .next()
                    .unwrap_or("space")
                    .to_string();
                let mut id = slugify(&name);
                let base = id.clone();
                let mut n = 2;
                while c.space(&id).is_some() {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                c.spaces.push(Space {
                    id: id.clone(),
                    name: Some(name),
                    folder: Some(folder),
                    ..Default::default()
                });
                id
            } else {
                self.space.clone()
            };
            match discover::add_to_space(&mut c, &f, &space) {
                Ok(pid) => {
                    self.found[i].used_by.push(format!("{space}/{pid}"));
                    out = Outcome::SaveKeepOpen(c, format!("added {space}/{pid} — {}", f.title));
                }
                Err(e) => self.problems = vec![format!("{e:#}")],
            }
        }
        out
    }
}

fn ago(secs: u64) -> String {
    match secs {
        0..=119 => "now".into(),
        120..=7199 => format!("{}m ago", secs / 60),
        7200..=172_799 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}
