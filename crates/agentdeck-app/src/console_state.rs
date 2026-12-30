//! A console that can't be used just now says so: grayed with a message while AgentDeck gets it
//! back or starts it again, and with a panel at the bottom (what went wrong, Restart) once its
//! program has stopped.

use crate::{chrome, crash_code, glass, theme, App};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::time::{Duration, Instant};

/// Height of the panel under a stopped console.
pub(crate) const PANEL: f32 = 66.0;

pub(crate) enum Trouble {
    /// Its connection dropped; the program still runs.
    Reconnecting,
    /// Restarted a moment ago, and nothing of the new run is on screen yet.
    Restarting,
    Stopped {
        title: String,
        problem: String,
        failed: bool,
        /// A server that was stopped is started, anything else restarted.
        button: &'static str,
    },
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Fix {
    Restart,
    Close,
}

impl App {
    pub(crate) fn trouble(&mut self, t: &str) -> Option<Trouble> {
        let sess = self.sessions.get(t)?;
        if self.restarting.contains_key(t) {
            return Some(Trouble::Restarting);
        }
        if sess.lost() || (!sess.exited() && self.link_down.contains(t)) {
            return Some(Trouble::Reconnecting);
        }
        // a supervised program that failed keeps its console open, waiting for Enter
        let waiting = (!sess.exited() && self.crash_seen.contains(t))
            .then(|| crash_code(sess))
            .flatten();
        if !sess.exited() && waiting.is_none() {
            return None;
        }
        let pane = self.cfg.pane_at(t);
        let server = pane.is_some_and(|p| p.kind == agentdeck_core::PaneKind::Server);
        let name = pane
            .map(|p| match chrome::Glyph::of(p).agent() {
                Some(a) => a.name().to_string(),
                None if server => "The server".to_string(),
                None => p.display_name().to_string(),
            })
            .unwrap_or_else(|| "The terminal".to_string());
        let code = waiting
            .and_then(|c| c.parse().ok())
            .or_else(|| sess.activity.exit_code());
        let by_you = self.stopped_by_you.contains(t);
        let failed = !by_you && code.is_some_and(|c| c != 0);
        let title = match (failed, by_you, code) {
            (true, _, Some(c)) => format!("{name} stopped with an error ({c})"),
            (_, true, _) => format!("{name} is stopped"),
            _ => format!("{name} has finished"),
        };
        let problem = if failed {
            problem(&sess.recent_lines(60))
                .unwrap_or_else(|| "It left no message on screen.".to_string())
        } else if by_you {
            "You stopped it.".to_string()
        } else {
            "It ran to the end.".to_string()
        };
        Some(Trouble::Stopped {
            title,
            problem,
            failed,
            button: if server && !failed {
                "Start"
            } else {
                "Restart"
            },
        })
    }

    /// Forget the restarts that are over, looked at or not (their tabs spin until then).
    pub(crate) fn tick_restarting(&mut self) {
        let sessions = &self.sessions;
        self.restarting.retain(|t, since| {
            sessions.get(t).is_some_and(|s| {
                !s.exited() && still_starting(since.elapsed(), &s.recent_lines(40))
            })
        });
    }

    /// End a console and start it again in the same tab.
    pub(crate) fn restart_tab(&mut self, t: &str) {
        if let Some(s) = self.sessions.remove(t) {
            s.close();
        }
        self.close_when_done.remove(t);
        self.start(t, false);
        if self.sessions.contains_key(t) {
            self.restarting.insert(t.to_string(), Instant::now());
        }
    }

    /// As the tab's ×: a finished console closes, a running one is stopped first.
    pub(crate) fn close_like_tab(&mut self, t: &str) {
        let done = self.temp_consoles.contains(t)
            || self.sessions.get(t).is_some_and(|s| s.exited())
            || self.crash_seen.contains(t);
        if done {
            self.close_tab(t);
        } else {
            self.stop(t);
            self.hurry_close(t);
            self.close_when_done.insert(t.to_string());
        }
    }
}

/// Whether a console restarted `elapsed` ago has nothing of its own to show yet.
fn still_starting(elapsed: Duration, screen: &str) -> bool {
    // long enough to be seen, and never for ever
    if elapsed < Duration::from_millis(700) {
        return true;
    }
    elapsed < Duration::from_secs(8)
        && screen
            .lines()
            .map(str::trim)
            .all(|l| l.is_empty() || l.starts_with("[agentdeck]"))
}

/// The line of a failed run that says why: the last one that reads like an error, else the last.
fn problem(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen
        .lines()
        .map(|l| l.trim().trim_start_matches("[agentdeck]").trim())
        .filter(|l| {
            !l.is_empty()
                && !l.contains("Press Enter")
                && !l.contains("exited with")
                && !l.contains(" → ")
        })
        .collect();
    let telling = lines.iter().rev().find(|l| {
        let l = l.to_lowercase();
        [
            "error",
            "failed",
            "not found",
            "not recognized",
            "refused",
            "denied",
            "panic",
        ]
        .iter()
        .any(|w| l.contains(w))
    });
    telling.or(lines.last()).map(|l| {
        let short: String = l.chars().take(160).collect();
        if short.len() < l.len() {
            format!("{short}…")
        } else {
            short
        }
    })
}

/// Gray the console in `area`, inside its rounded frame.
pub(crate) fn gray(p: &egui::Painter, area: egui::Rect, strength: f32) {
    p.rect_filled(
        area.shrink(0.5),
        theme::radius(),
        theme::chrome().gamma_multiply(strength),
    );
}

/// The console grayed, a spinner and what is happening in the middle, and one button.
/// True when the button was clicked.
pub(crate) fn veil(
    ui: &mut egui::Ui,
    area: egui::Rect,
    title: &str,
    under: &str,
    button: &str,
) -> bool {
    let _ = ui.interact(
        area,
        ui.scope_id().with("trouble"),
        egui::Sense::click_and_drag(),
    );
    let p = ui.painter_at(area);
    gray(&p, area, 0.6);
    let c = area.center();
    let head = p.layout_no_wrap(
        title.to_string(),
        egui::FontId::proportional(16.0),
        theme::text(),
    );
    let left = c.x - (22.0 + 10.0 + head.size().x) / 2.0;
    let y = c.y - 24.0;
    // a card behind, so the old output doesn't run through the words
    let under_g = p.layout(
        under.to_string(),
        egui::FontId::proportional(13.0),
        theme::muted(),
        (area.width() - 48.0).max(120.0),
    );
    let w = under_g.size().x.max(32.0 + head.size().x) + 40.0;
    let card = egui::Rect::from_center_size(egui::pos2(c.x, c.y + 14.0), Vec2::new(w, 130.0));
    p.rect_filled(card, 10.0, theme::panel());
    ui.put(
        egui::Rect::from_center_size(egui::pos2(left + 11.0, y), Vec2::splat(22.0)),
        egui::Spinner::new().size(20.0).color(theme::text()),
    );
    p.galley(
        egui::pos2(left + 32.0, y - head.size().y / 2.0),
        head,
        theme::text(),
    );
    p.galley(
        egui::pos2(c.x - under_g.size().x / 2.0, c.y - 2.0),
        under_g,
        theme::muted(),
    );
    let b = egui::Rect::from_center_size(egui::pos2(c.x, c.y + 44.0), Vec2::new(100.0, 28.0));
    crate::kit::glassed(ui, false, |ui| ui.put(b, egui::Button::new(button))).clicked()
}

/// The panel under a stopped console: what happened, the line that says why, Restart and Close.
pub(crate) fn panel(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    title: &str,
    why: &str,
    failed: bool,
    button: &str,
) -> Option<Fix> {
    let mut fix = None;
    let p = ui.painter_at(rect);
    let card = rect.shrink2(Vec2::new(4.0, 4.0));
    p.rect_filled(card, 10.0, theme::card());
    let dot: Color32 = if failed {
        theme::failed()
    } else {
        theme::stopped()
    };
    p.circle_filled(egui::pos2(card.left() + 18.0, card.center().y), 4.5, dot);
    let inner = card.shrink2(Vec2::new(10.0, 0.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            if glass::action(ui, egui::Button::new("Close"), None).clicked() {
                fix = Some(Fix::Close);
            }
            if glass::action(ui, egui::Button::new(button), Some(theme::accent())).clicked() {
                fix = Some(Fix::Restart);
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.add_space(9.0);
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                        ui.add(
                            egui::Label::new(RichText::new(why).small().color(theme::muted()))
                                .truncate(),
                        )
                        .on_hover_text(why);
                    });
                });
            });
        },
    );
    fix
}

/// Draw the terminal in `rect` only.
pub(crate) fn inside(ui: &mut egui::Ui, rect: egui::Rect, add: impl FnOnce(&mut egui::Ui)) {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add);
}

/// Gray the output of a stopped console (still selectable).
pub(crate) fn dim(ui: &egui::Ui, rect: egui::Rect) {
    gray(&ui.painter_at(rect), rect, 0.6);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_that_says_why() {
        let screen = "[agentdeck] a/b → npm run dev\n\
                      Error: listen EADDRINUSE: port 5173\n\
                      npm notice done\n\
                      [agentdeck] exited with 1. Press Enter to close this tab.\n";
        assert_eq!(
            problem(screen).unwrap(),
            "Error: listen EADDRINUSE: port 5173"
        );
        assert_eq!(problem("one\ntwo\n\n").unwrap(), "two");
        assert_eq!(
            problem("[agentdeck] error: program not found").unwrap(),
            "error: program not found"
        );
        assert!(problem("[agentdeck] exited with 1. Press Enter to close this tab.").is_none());
    }

    #[test]
    fn restarting_until_the_program_shows_something() {
        let s = Duration::from_secs;
        assert!(still_starting(Duration::from_millis(100), "hello"));
        assert!(still_starting(s(2), "[agentdeck] a/b → claude\n\n"));
        assert!(!still_starting(s(2), "[agentdeck] a/b → claude\nWelcome"));
        assert!(!still_starting(s(9), ""));
    }
}
