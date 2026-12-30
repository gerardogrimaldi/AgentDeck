//! The "Software update" panel: this version or the new one, its release date, whether an
//! update is waiting, and what's new in it (the release notes). Opens by itself the first
//! time a new version starts, and from the version in the sidebar footer.

use crate::theme;
use crate::updater::State;
use agentdeck_core::update::{self, ReleaseInfo};
use eframe::egui::{self, text::LayoutJob, Color32, FontId, RichText, TextFormat};
use std::sync::{Arc, Mutex};

/// Notes of the version this build is, embedded at build time (works offline).
pub const NOTES: &str = include_str!(concat!(env!("OUT_DIR"), "/release-notes.md"));

#[derive(Default)]
pub struct WhatsNew {
    pub open: bool,
    /// This version's release, fetched once for its date.
    current: Arc<Mutex<Option<ReleaseInfo>>>,
    asked: bool,
}

/// What the user picked in the panel.
pub enum Action {
    Check,
    Install,
    Restart,
}

impl WhatsNew {
    pub fn show(&mut self, ctx: &egui::Context, state: &State) -> Option<Action> {
        if !self.open {
            return None;
        }
        if !self.asked {
            self.asked = true;
            let slot = self.current.clone();
            let c2 = ctx.clone();
            std::thread::spawn(move || {
                if let Ok(r) = update::release(update::CURRENT) {
                    if let Ok(mut s) = slot.lock() {
                        *s = Some(r);
                    }
                    c2.request_repaint();
                }
            });
        }
        let current = self.current.lock().ok().and_then(|c| c.clone());
        // the new version when one is waiting, else this one
        let (version, date, notes) = match state {
            State::Available(av) => (av.version.clone(), av.published.clone(), av.notes.clone()),
            _ => (
                update::CURRENT.to_string(),
                current
                    .as_ref()
                    .map(|c| c.published.clone())
                    .unwrap_or_default(),
                if NOTES.trim().is_empty() {
                    current
                        .as_ref()
                        .map(|c| c.notes.clone())
                        .unwrap_or_default()
                } else {
                    NOTES.to_string()
                },
            ),
        };
        let mut action = None;
        let mut close = false;
        // the notes give up height first, so the panel keeps a margin in a short window
        let notes_h = (ctx.content_rect().height() - 440.0).clamp(120.0, 340.0);
        let modal = egui::Modal::new(egui::Id::unique("agentdeck-whats-new"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.set_max_width(560.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("⟳")
                            .size(crate::theme::fs(20.0))
                            .color(theme::accent()),
                    );
                    ui.label(
                        RichText::new("Software update")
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
                ui.add_space(12.0);
                egui::Frame::new()
                    .fill(theme::darken(theme::accent()).gamma_multiply(0.5))
                    .stroke(egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.4)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("Version v{version}"))
                                .size(crate::theme::fs(16.0))
                                .strong(),
                        );
                    });
                if let Some(d) = pretty_date(&date) {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Released {d}")).color(theme::muted()));
                }
                ui.add_space(8.0);
                match state {
                    State::Available(_) => {
                        ui.label(
                            RichText::new(format!(
                                "A new version is ready to install. You have v{}.",
                                update::CURRENT
                            ))
                            .color(theme::accent()),
                        );
                    }
                    State::Installing(done, total) => {
                        let pct = if *total > 0 {
                            *done as f32 / *total as f32
                        } else {
                            0.0
                        };
                        ui.add(
                            egui::ProgressBar::new(pct)
                                .show_percentage()
                                .text("Updating"),
                        );
                    }
                    State::Ready(v) => {
                        ui.label(
                            RichText::new(format!("Version {v} is installed. Restart to use it."))
                                .color(theme::running()),
                        );
                    }
                    State::Checking => {
                        ui.label(RichText::new("Checking for updates…").color(theme::muted()));
                    }
                    State::Failed(e) => {
                        ui.label(
                            RichText::new(format!("Update failed: {e}")).color(theme::failed()),
                        );
                    }
                    State::UpToDate | State::Idle => {
                        ui.label(
                            RichText::new("You're on the latest version.").color(theme::running()),
                        );
                    }
                }
                ui.add_space(12.0);
                ui.label(
                    RichText::new("What's new")
                        .size(crate::theme::fs(16.0))
                        .color(theme::muted()),
                );
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(theme::chrome())
                    .corner_radius(theme::radius())
                    .inner_margin(egui::Margin::symmetric(
                        crate::theme::m(20.0),
                        crate::theme::m(16.0),
                    ))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .max_height(notes_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if notes.trim().is_empty() {
                                    ui.label(
                                        RichText::new("No notes for this version.")
                                            .color(theme::muted()),
                                    );
                                } else {
                                    markdown(ui, &notes);
                                }
                            });
                    });
                ui.add_space(10.0);
                ui.hyperlink_to(
                    RichText::new("View releases on GitHub").color(theme::accent()),
                    update::releases_page(),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let accent = |t: &str, c: Color32| {
                        egui::Button::new(RichText::new(t).strong()).fill(theme::darken(c))
                    };
                    match state {
                        State::Available(av) => {
                            if crate::glass::action(
                                ui,
                                accent(&format!("Install v{}", av.version), theme::accent()),
                                Some(theme::accent()),
                            )
                            .clicked()
                            {
                                action = Some(Action::Install);
                            }
                        }
                        State::Ready(_) => {
                            if crate::glass::action(
                                ui,
                                accent("Restart to update", theme::running()),
                                Some(theme::running()),
                            )
                            .clicked()
                            {
                                action = Some(Action::Restart);
                            }
                        }
                        State::Checking | State::Installing(..) => {}
                        _ => {
                            if crate::glass::action(
                                ui,
                                egui::Button::new("Check for updates"),
                                None,
                            )
                            .clicked()
                            {
                                action = Some(Action::Check);
                            }
                        }
                    }
                });
            });
        // Esc or a click outside closes it, as the other dialogs
        if close || modal.should_close() {
            self.open = false;
        }
        action
    }
}

/// "2026-12-18" → "Dec 18, 2026".
fn pretty_date(d: &str) -> Option<String> {
    let mut it = d.split('-');
    let (y, m, day) = (
        it.next()?,
        it.next()?.parse::<usize>().ok()?,
        it.next()?.parse::<u32>().ok()?,
    );
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    Some(format!("{} {day}, {y}", M.get(m.checked_sub(1)?)?))
}

/// Just enough Markdown for release notes: headings, bullets, **bold**, `code`, [links](…).
fn markdown(ui: &mut egui::Ui, text: &str) {
    let width = ui.available_width();
    for line in text.lines() {
        // the first line of the notes is for the GitHub page ("…run `agentdeck update`")
        if line.starts_with("AgentDeck offers this update") {
            continue;
        }
        let t = line.trim_end();
        if t.trim().is_empty() {
            ui.add_space(4.0);
            continue;
        }
        if let Some(h) = t.trim_start().strip_prefix('#') {
            ui.add_space(4.0);
            let fam = theme::bold_family().unwrap_or(egui::FontFamily::Proportional);
            ui.label(
                RichText::new(h.trim_start_matches('#').trim())
                    .font(FontId::new(15.0, fam))
                    .strong(),
            );
            ui.add_space(2.0);
            continue;
        }
        let trimmed = t.trim_start();
        let indent = (t.len() - trimmed.len()) as f32 * 6.0;
        let bullet = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "));
        ui.horizontal_top(|ui| {
            ui.add_space(indent);
            let body = match bullet {
                Some(b) => {
                    ui.label(RichText::new("•").color(theme::muted()));
                    b
                }
                None => trimmed,
            };
            let used = indent + if bullet.is_some() { 14.0 } else { 0.0 };
            let mut job = inline(body, ui.visuals().strong_text_color());
            job.wrap.max_width = (width - used - 8.0).max(100.0);
            ui.add(egui::Label::new(job).wrap());
        });
    }
}

/// One line with **bold**, `code` and [text](url) (links show their text).
pub(crate) fn inline(s: &str, strong: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let normal = TextFormat {
        font_id: FontId::proportional(crate::theme::fs(14.0)),
        color: theme::text(),
        ..Default::default()
    };
    // Segoe UI Bold when Windows has it, else the brighter text color
    let bold = TextFormat {
        font_id: FontId::new(
            14.0,
            theme::bold_family().unwrap_or(egui::FontFamily::Proportional),
        ),
        color: strong,
        ..Default::default()
    };
    let code = TextFormat {
        font_id: FontId::monospace(13.0),
        color: theme::accent(),
        ..Default::default()
    };
    let mut rest = s;
    let mut is_bold = false;
    while !rest.is_empty() {
        let next = [rest.find('*'), rest.find('`'), rest.find('[')]
            .into_iter()
            .flatten()
            .min();
        let Some(i) = next else {
            job.append(
                rest,
                0.0,
                if is_bold {
                    bold.clone()
                } else {
                    normal.clone()
                },
            );
            break;
        };
        if i > 0 {
            job.append(
                &rest[..i],
                0.0,
                if is_bold {
                    bold.clone()
                } else {
                    normal.clone()
                },
            );
        }
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("**") {
            is_bold = !is_bold;
            rest = r;
        } else if let Some(r) = rest.strip_prefix('*') {
            // *emphasis*: no italic face either, so just the words
            rest = r;
        } else if let Some(r) = rest.strip_prefix('`') {
            match r.find('`') {
                Some(j) => {
                    job.append(&r[..j], 0.0, code.clone());
                    rest = &r[j + 1..];
                }
                None => {
                    job.append(rest, 0.0, normal.clone());
                    break;
                }
            }
        } else {
            // [text](url) → text
            match (rest.find("]("), rest.find(')')) {
                (Some(a), Some(b)) if a < b => {
                    job.append(&rest[1..a], 0.0, code_link(&normal));
                    rest = &rest[b + 1..];
                }
                _ => {
                    job.append("[", 0.0, normal.clone());
                    rest = &rest[1..];
                }
            }
        }
    }
    job
}

fn code_link(normal: &TextFormat) -> TextFormat {
    TextFormat {
        color: theme::accent(),
        ..normal.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(pretty_date("2026-12-18").as_deref(), Some("Dec 18, 2026"));
        assert_eq!(pretty_date(""), None);
    }
}
