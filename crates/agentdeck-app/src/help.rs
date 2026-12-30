//! The manual inside the window (F1, the ? in the top bar, or "Manual: …" in Ctrl+K): the
//! sections of docs/MANUAL.md on the left with a search box, the one picked on the right.

use crate::kit::GlassUi;
use crate::theme;
use agentdeck_core::manual::{self, Section};
use eframe::egui::{self, FontId, RichText};

#[derive(Default)]
pub struct Help {
    pub open: bool,
    query: String,
    /// The section shown (its slug); the first one when empty.
    current: String,
    focus_search: bool,
}

impl Help {
    /// Open at a section (its slug, or any word in it); "" opens at the start.
    pub fn open_at(&mut self, topic: &str) {
        self.open = true;
        self.query.clear();
        self.focus_search = true;
        self.current = if topic.is_empty() {
            String::new()
        } else {
            manual::find(topic).map(|s| s.slug()).unwrap_or_default()
        };
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let (intro, all) = manual::sections();
        let q = self.query.trim().to_lowercase();
        let shown: Vec<&Section> = all
            .iter()
            .filter(|s| {
                q.is_empty()
                    || s.title.to_lowercase().contains(&q)
                    || s.body.to_lowercase().contains(&q)
            })
            .collect();
        // the picked section, if the search still shows it; else the first one shown
        let cur = shown
            .iter()
            .find(|s| s.slug() == self.current)
            .or(shown.first())
            .copied()
            .cloned();
        let screen = ctx.content_rect();
        let h = (screen.height() * 0.85).clamp(320.0, 760.0);
        let w = (screen.width() * 0.9).clamp(480.0, 900.0);
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-manual"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("?")
                            .size(theme::fs(20.0))
                            .strong()
                            .color(theme::accent()),
                    );
                    ui.label(
                        RichText::new("Manual")
                            .font(FontId::new(
                                20.0,
                                theme::bold_family().unwrap_or(egui::FontFamily::Proportional),
                            ))
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::chrome::close_x(ui).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(10.0);
                ui.horizontal_top(|ui| {
                    // left: search and the sections
                    ui.vertical(|ui| {
                        ui.set_width(210.0);
                        let s = ui.add(
                            egui::TextEdit::singleline(&mut self.query)
                                .hint_text("Search the manual")
                                .desired_width(200.0),
                        );
                        if self.focus_search {
                            s.request_focus();
                            self.focus_search = false;
                        }
                        ui.add_space(8.0);
                        egui::ScrollArea::vertical()
                            .id_salt("manual-toc")
                            .max_height(h - 50.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.with_layout(
                                    egui::Layout::top_down_justified(egui::Align::LEFT),
                                    |ui| {
                                        if shown.is_empty() {
                                            ui.label(
                                                RichText::new("Nothing found.")
                                                    .color(theme::muted()),
                                            );
                                        }
                                        for s in &shown {
                                            let on =
                                                cur.as_ref().is_some_and(|c| c.title == s.title);
                                            if ui.pick(on, &s.title).clicked() {
                                                self.current = s.slug();
                                            }
                                        }
                                    },
                                );
                            });
                    });
                    ui.separator();
                    // right: the section
                    ui.vertical(|ui| {
                        ui.set_width(w - 240.0);
                        ui.set_min_height(h);
                        egui::ScrollArea::vertical()
                            .id_salt(("manual-page", cur.as_ref().map(|c| c.slug())))
                            .max_height(h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if q.is_empty() && self.current.is_empty() {
                                    render(ui, &intro);
                                    ui.add_space(10.0);
                                }
                                if let Some(c) = &cur {
                                    ui.label(
                                        RichText::new(&c.title)
                                            .font(FontId::new(
                                                18.0,
                                                theme::bold_family()
                                                    .unwrap_or(egui::FontFamily::Proportional),
                                            ))
                                            .strong(),
                                    );
                                    ui.add_space(6.0);
                                    render(ui, &c.body);
                                }
                            });
                    });
                });
            });
        if close || resp.should_close() {
            self.open = false;
        }
    }
}

/// Markdown as the manual uses it: paragraphs and list items wrapped over several lines,
/// numbered lists, ``` code blocks and | tables |; inline **bold**, `code`, [links](…).
fn render(ui: &mut egui::Ui, text: &str) {
    let width = ui.available_width();
    let strong = ui.visuals().strong_text_color();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let t = line.trim_end();
        if t.trim().is_empty() {
            ui.add_space(6.0);
            continue;
        }
        // code block
        if t.trim_start().starts_with("```") {
            let mut code = String::new();
            for l in lines.by_ref() {
                if l.trim_start().starts_with("```") {
                    break;
                }
                code.push_str(l);
                code.push('\n');
            }
            egui::Frame::new()
                .fill(theme::card())
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(width - 20.0);
                    egui::ScrollArea::horizontal()
                        .id_salt(code.len())
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(code.trim_end())
                                    .font(FontId::monospace(12.5))
                                    .color(theme::text()),
                            );
                        });
                });
            continue;
        }
        // table
        if t.starts_with('|') {
            let mut rows = vec![t.to_string()];
            while let Some(n) = lines.peek() {
                if n.trim_start().starts_with('|') {
                    rows.push(n.trim().to_string());
                    lines.next();
                } else {
                    break;
                }
            }
            let cells = |r: &str| -> Vec<String> {
                r.trim()
                    .trim_matches('|')
                    .split('|')
                    .map(|c| c.trim().to_string())
                    .collect()
            };
            egui::Grid::new(("manual-table", rows.len(), rows[0].len()))
                .num_columns(2)
                .spacing([18.0, 5.0])
                .striped(true)
                .show(ui, |ui| {
                    for (i, r) in rows.iter().enumerate() {
                        if r.contains("---") {
                            continue;
                        }
                        for c in cells(r) {
                            let txt = if i == 0 { format!("**{c}**") } else { c };
                            ui.label(crate::whats_new::inline(&txt, strong));
                        }
                        ui.end_row();
                    }
                });
            continue;
        }
        // a list item or paragraph, with the lines that continue it
        let trimmed = t.trim_start();
        let (marker, first) = if let Some(b) = trimmed.strip_prefix("- ") {
            (Some("•".to_string()), b)
        } else if let Some((n, rest)) = trimmed
            .split_once(". ")
            .filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        {
            (Some(format!("{n}.")), rest)
        } else {
            (None, trimmed)
        };
        let mut body = first.to_string();
        while let Some(n) = lines.peek() {
            let nt = n.trim();
            let starts_new = nt.is_empty()
                || nt.starts_with("- ")
                || nt.starts_with('|')
                || nt.starts_with("```")
                || nt
                    .split_once(". ")
                    .is_some_and(|(a, _)| !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()));
            if starts_new {
                break;
            }
            body.push(' ');
            body.push_str(nt);
            lines.next();
        }
        ui.horizontal_top(|ui| {
            let mut used = 0.0;
            if let Some(m) = &marker {
                ui.add_space(4.0);
                let r = ui.label(RichText::new(m).color(theme::muted()));
                used = 4.0 + r.rect.width() + ui.spacing().item_spacing.x;
            }
            let mut job = crate::whats_new::inline(&body, strong);
            job.wrap.max_width = (width - used - 8.0).max(100.0);
            ui.add(egui::Label::new(job).wrap());
        });
        ui.add_space(3.0);
    }
}
