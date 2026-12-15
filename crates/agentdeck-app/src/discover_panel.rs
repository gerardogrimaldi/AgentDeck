//! Discover panel: Claude Code / Codex sessions and Ollama models found on this PC, each
//! addable as a pane in one click (to an existing space or a new one for its folder).

use crate::editor::Outcome;
use crate::theme;
use agentdeck_core::discover::{self, Found, Source};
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
        }
    }

    pub fn set_problems(&mut self, p: Vec<String>) {
        self.problems = p;
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Outcome {
        ui.add_space(10.0);
        ui.label(RichText::new("Discover").size(18.0).strong());
        ui.label(
            RichText::new("Sessions and local models already on this PC. Add one as a pane: it resumes in its own folder, with the right Claude account.")
                .small()
                .color(theme::muted()),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("🔍 filter…")
                    .desired_width(180.0),
            );
            if ui.button("⟳").on_hover_text("Search again").clicked() {
                self.found = discover::discover(cfg);
            }
        });
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.source, None, "all");
            ui.selectable_value(&mut self.source, Some(Source::Claude), "Claude");
            ui.selectable_value(&mut self.source, Some(Source::Codex), "Codex");
            ui.selectable_value(&mut self.source, Some(Source::Ollama), "Ollama");
            ui.checkbox(&mut self.hide_used, "hide added");
        });
        ui.horizontal(|ui| {
            ui.label("Add to");
            egui::ComboBox::from_id_salt("discover-space")
                .selected_text(
                    cfg.space(&self.space)
                        .map(|s| s.display_name().to_string())
                        .unwrap_or_else(|| "(pick a space)".into()),
                )
                .width(220.0)
                .show_ui(ui, |ui| {
                    for s in &cfg.spaces {
                        ui.selectable_value(&mut self.space, s.id.clone(), s.display_name());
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
        for (i, f) in self.found.iter().enumerate() {
            if self.source.as_ref().is_some_and(|s| *s != f.source)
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
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (badge, col) = match f.source {
                            Source::Claude => ("Claude", theme::accent()),
                            Source::Codex => ("Codex", theme::running()),
                            Source::Ollama => ("Ollama", theme::waiting()),
                        };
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
                                && ui
                                    .small_button("+ new space")
                                    .on_hover_text("A new space for its folder, with this pane")
                                    .clicked()
                            {
                                action = Some((i, true));
                            }
                            if ui
                                .small_button("+ add")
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
        if ui.button("Close").clicked() {
            out = Outcome::Close;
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
