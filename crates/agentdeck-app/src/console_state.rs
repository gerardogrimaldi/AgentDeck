//! A console that can't be used just now says so: grayed with a message while AgentDeck gets it
//! back or starts it again, and with a panel at the bottom (what went wrong, Restart) once its
//! program has stopped.

use crate::{chrome, crash_code, glass, theme, App};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::time::{Duration, Instant};

/// Height of the panel under a stopped console.
pub(crate) const PANEL: f32 = 66.0;

/// A console that can't be used: what the middle of it says, and the bar at its bottom.
pub(crate) struct Trouble {
    pub head: &'static str,
    pub note: &'static str,
    /// AgentDeck is at work on it.
    pub spin: bool,
    pub title: String,
    pub problem: String,
    pub dot: Color32,
    /// The bar's button that runs it again, if running it again makes sense now.
    pub restart: Option<&'static str>,
    pub close: &'static str,
    /// Its program has ended: the bar goes under the output, not over it.
    pub stopped: bool,
    /// The report kept of this stop, for the bar's "Open report".
    pub report: Option<std::path::PathBuf>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Fix {
    Restart,
    Close,
    Report,
}

impl App {
    pub(crate) fn trouble(&mut self, t: &str) -> Option<Trouble> {
        let sess = self.sessions.get(t)?;
        if self.restarting.contains_key(t) {
            return Some(Trouble {
                head: "Restarting…",
                note: "Starting it again in this tab.",
                spin: true,
                title: format!("Restarting {}", self.what_runs(t)),
                problem: "The last run was ended.".to_string(),
                dot: theme::waiting(),
                restart: None,
                close: "Cancel",
                stopped: false,
                report: None,
            });
        }
        // only once it has lasted: just after a real drop the host may still count the old
        // connection as watching
        let taken = self
            .elsewhere
            .get(t)
            .is_some_and(|since| since.elapsed() > Duration::from_secs(1));
        if sess.lost() && taken {
            return Some(Trouble {
                head: "In another terminal",
                note: "It comes back here when you let go there (Ctrl+\\).",
                spin: false,
                title: "Still running".to_string(),
                problem: "Close ends the program.".to_string(),
                dot: theme::waiting(),
                restart: None,
                close: "Close",
                stopped: false,
                report: None,
            });
        }
        if sess.lost() || (!sess.exited() && self.link_down.contains(t)) {
            return Some(Trouble {
                head: "Reconnecting…",
                note: "AgentDeck is getting the connection back.",
                spin: true,
                title: "The connection dropped".to_string(),
                problem: if sess.lost() {
                    "The program is still running. Restart ends it and starts again."
                } else {
                    "It keeps trying to reconnect. Restart ends it and starts again."
                }
                .to_string(),
                dot: theme::waiting(),
                restart: Some("Restart"),
                close: "Close",
                stopped: false,
                report: None,
            });
        }
        // a supervised program that failed keeps its console open, waiting for Enter; its code
        // stays the one to show when that console is then stopped
        let waiting = self
            .crash_seen
            .contains(t)
            .then(|| crash_code(sess))
            .flatten();
        if !sess.exited() && waiting.is_none() {
            return None;
        }
        let pane = self.cfg.pane_at(t);
        let server = pane.is_some_and(|p| p.kind == agentdeck_core::PaneKind::Server);
        let name = self.what_runs(t);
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
        Some(Trouble {
            head: if failed {
                "Stopped with an error"
            } else if by_you {
                "Stopped"
            } else {
                "Finished"
            },
            note: "Nothing is running in this tab.",
            spin: false,
            title,
            problem,
            // red says it failed; a plain stop or finish wears the space's color (the pane's
            // own, when it has one)
            dot: if failed {
                theme::failed()
            } else {
                pane.and_then(|p| theme::hex(p.color.as_deref()))
                    .or_else(|| {
                        let space = self.cfg.space(t.split_once('/')?.0)?;
                        theme::hex(space.color.as_deref())
                    })
                    .unwrap_or(theme::accent())
            },
            restart: Some(if server && !failed {
                "Start"
            } else {
                "Restart"
            }),
            close: "Close",
            stopped: true,
            report: failed.then(|| self.reports.get(t).cloned()).flatten(),
        })
    }

    /// The name of what a console runs, for a sentence.
    fn what_runs(&self, t: &str) -> String {
        match self.cfg.pane_at(t) {
            Some(p) => match chrome::Glyph::of(p).agent() {
                Some(a) => a.name().to_string(),
                None if p.kind == agentdeck_core::PaneKind::Server => "The server".to_string(),
                None => p.display_name().to_string(),
            },
            None => "The terminal".to_string(),
        }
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
        self.remember_closed(t);
        let done = self.temp_consoles.contains_key(t)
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

/// What the program itself wrote: without AgentDeck's own lines, which repeat the pane's
/// command and so would match a `ready.output` pattern before the program said anything.
pub(crate) fn program_output(screen: &str) -> String {
    screen
        .lines()
        .filter(|l| !l.trim_start().starts_with("[agentdeck]"))
        .collect::<Vec<_>>()
        .join("\n")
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

/// The console grayed, and in its middle what is happening to it.
pub(crate) fn veil(ui: &mut egui::Ui, area: egui::Rect, what: &Trouble) {
    // nothing typed or clicked gets to a program that is away; a stopped one's text stays
    // there to select
    if !what.stopped {
        let _ = ui.interact(
            area,
            ui.scope_id().with("trouble"),
            egui::Sense::click_and_drag(),
        );
    }
    let p = ui.painter_at(area);
    gray(&p, area, 0.6);
    let c = area.center();
    let head = p.layout_no_wrap(
        what.head.to_string(),
        egui::FontId::proportional(16.0),
        theme::text(),
    );
    let note = p.layout(
        what.note.to_string(),
        egui::FontId::proportional(13.0),
        theme::muted(),
        (area.width() - 48.0).max(120.0),
    );
    let w = note.size().x.max(32.0 + head.size().x) + 40.0;
    // a card behind, so the old output doesn't run through the words; a note that wraps in a
    // narrow split makes it taller
    let h = (66.0 + note.size().y).max(84.0);
    let card = egui::Rect::from_min_size(egui::pos2(c.x - w / 2.0, c.y - 42.0), Vec2::new(w, h));
    p.rect_filled(card, 10.0, theme::panel());
    let left = c.x - (32.0 + head.size().x) / 2.0;
    let y = c.y - 14.0;
    let mark = egui::pos2(left + 11.0, y);
    if what.spin {
        ui.put(
            egui::Rect::from_center_size(mark, Vec2::splat(22.0)),
            egui::Spinner::new().size(20.0).color(theme::text()),
        );
    } else {
        p.circle_filled(mark, 5.0, what.dot);
    }
    p.galley(
        egui::pos2(left + 32.0, y - head.size().y / 2.0),
        head,
        theme::text(),
    );
    p.galley(
        egui::pos2(c.x - note.size().x / 2.0, c.y + 8.0),
        note,
        theme::muted(),
    );
}

/// The bar at the bottom of a troubled console: the problem, and what to do about it.
pub(crate) fn panel(ui: &mut egui::Ui, rect: egui::Rect, what: &Trouble) -> Option<Fix> {
    let mut fix = None;
    // under a stopped console it is as wide as the console's frame; over one that is only
    // away it sits inside the frame
    let card = if what.stopped {
        rect.shrink2(Vec2::new(0.5, 4.0))
    } else {
        egui::Rect::from_min_max(
            rect.min + Vec2::new(10.0, -6.0),
            rect.max - Vec2::new(10.0, 10.0),
        )
    };
    // over the output when the console keeps its size: its clicks are the bar's
    let _ = ui.interact(
        card,
        ui.scope_id().with("trouble-bar"),
        egui::Sense::click(),
    );
    let p = ui.painter_at(card);
    p.rect_filled(card, theme::radius(), theme::card());
    p.circle_filled(
        egui::pos2(card.left() + 18.0, card.center().y),
        4.5,
        what.dot,
    );
    let inner = card.shrink2(Vec2::new(10.0, 0.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            // in a narrow console (a split) the message needs the room: the tab's × closes it
            let narrow = inner.width() < 420.0 && what.restart.is_some();
            if !narrow && glass::action(ui, egui::Button::new(what.close), None).clicked() {
                fix = Some(Fix::Close);
            }
            if let Some(again) = what.restart {
                if glass::action(ui, egui::Button::new(again), Some(theme::accent())).clicked() {
                    fix = Some(Fix::Restart);
                }
            }
            if what.report.is_some()
                && !narrow
                && glass::action(ui, egui::Button::new("Open report"), None)
                    .on_hover_text("What was kept about this stop")
                    .clicked()
            {
                fix = Some(Fix::Report);
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.add_space(9.0);
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(RichText::new(&what.title).strong()).truncate());
                        ui.add(
                            egui::Label::new(
                                RichText::new(&what.problem).small().color(theme::muted()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&what.problem);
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
        assert_eq!(
            program_output("[agentdeck] a/b → node -e listening\nlistening on 80\n[agentdeck] x"),
            "listening on 80"
        );
        assert!(!still_starting(s(2), "[agentdeck] a/b → claude\nWelcome"));
        assert!(!still_starting(s(9), ""));
    }
}
