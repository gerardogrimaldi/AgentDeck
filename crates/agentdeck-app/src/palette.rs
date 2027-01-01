//! Ctrl+K command palette: fuzzy search over spaces, panes and actions.

use crate::App;
use agentdeck_core::live::PaneLive;
use agentdeck_core::Config;
use eframe::egui::{self, RichText};
use std::collections::BTreeMap;

#[derive(Clone)]
pub enum Action {
    Select(String),
    Start(String, bool),
    Stop(String),
    OpenFolder,
    NewSpace,
    Discover,
    Doctor,
    Manual(String),
    Board,
    PanesView,
    AskMany,
    Machines,
    MachineTerminal(String),
    NewTask(String),
    AiAccounts,
    GitAccounts,
}

impl Action {
    pub fn run(&self, app: &mut App) {
        match self {
            Action::Select(s) => app.select(s),
            Action::Start(t, auto) => app.start(t, *auto),
            Action::Stop(t) => app.stop(t),
            Action::OpenFolder => app.open_folder(),
            Action::NewSpace => app.new_space(),
            Action::Discover => app.open_discover(),
            Action::Doctor => app.run_doctor(),
            Action::Manual(slug) => app.help.open_at(slug),
            Action::Board => app.toggle_board(),
            Action::PanesView => app.toggle_panes_view(),
            Action::AskMany => app.open_ask(),
            Action::Machines => app.open_machines(),
            Action::MachineTerminal(id) => app.machine_console(id, None),
            Action::AiAccounts => app.ai_accounts.open(),
            Action::GitAccounts => app.git.open_accounts(),
            Action::NewTask(s) => {
                app.select(s);
                app.open_new_task(s);
            }
        }
    }
}

pub struct Item {
    pub label: String,
    pub hint: String,
    pub action: Action,
}

pub fn actions(cfg: &Config, running: &BTreeMap<String, PaneLive>) -> Vec<Item> {
    let mut v = Vec::new();
    for s in &cfg.spaces {
        let name = s.display_name();
        v.push(Item {
            label: format!("Go to {name}"),
            hint: s.id.clone(),
            action: Action::Select(s.id.clone()),
        });
        v.push(Item {
            label: format!("Start {name}"),
            hint: "whole space".into(),
            action: Action::Start(s.id.clone(), false),
        });
        v.push(Item {
            label: format!("Start autostart panes of {name}"),
            hint: s.id.clone(),
            action: Action::Start(s.id.clone(), true),
        });
        if running.keys().any(|t| t.starts_with(&format!("{}/", s.id))) {
            v.push(Item {
                label: format!("Stop {name}"),
                hint: "all its panes".into(),
                action: Action::Stop(s.id.clone()),
            });
        }
        if s.task.is_none() {
            v.push(Item {
                label: format!("New task in {name}"),
                hint: "its own copy of the repo".into(),
                action: Action::NewTask(s.id.clone()),
            });
        }
        for p in &s.panes {
            let t = format!("{}/{}", s.id, p.id);
            if running.contains_key(&t) {
                v.push(Item {
                    label: format!("Stop {name} › {}", p.display_name()),
                    hint: t.clone(),
                    action: Action::Stop(t),
                });
            } else {
                v.push(Item {
                    label: format!("Start {name} › {}", p.display_name()),
                    hint: t.clone(),
                    action: Action::Start(t, false),
                });
            }
        }
    }
    for m in &cfg.machines {
        v.push(Item {
            label: format!("Terminal on {}", m.display_name()),
            hint: "machine over ssh".into(),
            action: Action::MachineTerminal(m.id.clone()),
        });
    }
    v.push(Item {
        label: "Machines…".into(),
        hint: "add, manage, running sessions".into(),
        action: Action::Machines,
    });
    v.push(Item {
        label: "Ask several agents…".into(),
        hint: "one prompt to many, answers side by side".into(),
        action: Action::AskMany,
    });
    v.push(Item {
        label: "Board".into(),
        hint: "agents by state: needs you, working, done".into(),
        action: Action::Board,
    });
    v.push(Item {
        label: "Show panes as a board or as cards".into(),
        hint: "the Overview of a space".into(),
        action: Action::PanesView,
    });
    v.push(Item {
        label: "Diagnostics".into(),
        hint: "check this PC (doctor)".into(),
        action: Action::Doctor,
    });
    v.push(Item {
        label: "Discover sessions and models".into(),
        hint: "Claude, Codex, Ollama".into(),
        action: Action::Discover,
    });
    v.push(Item {
        label: "AI accounts…".into(),
        hint: "Claude and Codex logins".into(),
        action: Action::AiAccounts,
    });
    v.push(Item {
        label: "Git accounts…".into(),
        hint: "who commits and pushes".into(),
        action: Action::GitAccounts,
    });
    v.push(Item {
        label: "New space".into(),
        hint: "create".into(),
        action: Action::NewSpace,
    });
    v.push(Item {
        label: "Open config folder".into(),
        hint: if cfg!(windows) {
            "Documents\\AgentDeck".into()
        } else {
            "~/.config/agentdeck".into()
        },
        action: Action::OpenFolder,
    });
    // the manual, by section
    for s in agentdeck_core::manual::sections().1 {
        v.push(Item {
            label: format!("Manual: {}", s.title),
            hint: "help".into(),
            action: Action::Manual(s.slug()),
        });
    }
    v
}

/// Every character of `needle` appears in order in `hay` (both lowercase).
pub fn fuzzy(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle
        .chars()
        .filter(|c| !c.is_whitespace())
        .all(|c| it.any(|h| h == c))
}

/// What the box lists for `q` (lowercase): rows that hold the typed text first, then the looser
/// letter-by-letter matches.
fn matches<'a>(items: &'a [Item], q: &str) -> Vec<&'a Item> {
    let text = |i: &Item| format!("{} {}", i.label, i.hint).to_lowercase();
    let mut hits: Vec<&Item> = items
        .iter()
        .filter(|i| q.is_empty() || fuzzy(q, &text(i)))
        .collect();
    hits.sort_by_key(|i| !text(i).contains(q));
    hits.truncate(12);
    hits
}

#[derive(Default)]
pub struct Palette {
    open: bool,
    query: String,
    cursor: usize,
    focus: bool,
}

impl Palette {
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.cursor = 0;
        self.focus = true;
    }
    pub fn toggle(&mut self) {
        if self.open {
            self.open = false;
        } else {
            self.open();
        }
    }
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Draw; returns the chosen action.
    pub fn show(&mut self, ctx: &egui::Context, items: &[Item]) -> Option<Action> {
        let q = self.query.to_lowercase();
        let hits = matches(items, &q);
        if self.cursor >= hits.len().max(1) {
            self.cursor = hits.len().saturating_sub(1);
        }
        let mut chosen = None;
        let (down, up, enter, esc) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if down && self.cursor + 1 < hits.len() {
            self.cursor += 1;
        }
        if up && self.cursor > 0 {
            self.cursor -= 1;
        }
        // pinned by its top: centered, the box jumped down as typing shortened the list
        let id = egui::Id::unique("agentdeck-palette");
        let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, [0.0, 44.0]);
        let resp = egui::Modal::new(id)
            .area(area)
            .frame(crate::theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(520.0);
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("Type a space, pane or action…")
                        .desired_width(f32::INFINITY),
                );
                if self.focus {
                    edit.request_focus();
                    self.focus = false;
                }
                ui.add_space(6.0);
                for (i, item) in hits.iter().enumerate() {
                    let sel = i == self.cursor;
                    // a long space name: one line each, the hint shortened first
                    let hint = if item.hint.chars().count() > 32 {
                        format!("{}…", item.hint.chars().take(31).collect::<String>())
                    } else {
                        item.hint.clone()
                    };
                    let r = ui.add(
                        egui::Button::selectable(sel, RichText::new(&item.label))
                            .truncate()
                            .right_text(RichText::new(hint).small().color(crate::theme::muted()))
                            .min_size(egui::vec2(ui.available_width(), 26.0)),
                    );
                    if r.clicked() {
                        chosen = Some(item.action.clone());
                    }
                }
                if hits.is_empty() {
                    ui.label(RichText::new("No matches").color(crate::theme::muted()));
                }
            });
        if enter {
            if let Some(i) = hits.get(self.cursor) {
                chosen = Some(i.action.clone());
            }
        }
        if chosen.is_some() || esc || resp.should_close() {
            self.open = false;
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fuzzy_match() {
        assert!(super::fuzzy("nyb", "start nybblestuff"));
        assert!(super::fuzzy("st api", "start web › api"));
        assert!(!super::fuzzy("zz", "start web"));
    }

    #[test]
    fn the_typed_word_wins_over_scattered_letters() {
        let item = |label: &str, hint: &str| super::Item {
            label: label.into(),
            hint: hint.into(),
            action: super::Action::Doctor,
        };
        let items = [
            item(
                "Show panes as a board or as cards",
                "the Overview of a space",
            ),
            item("Diagnostics", "check this PC (doctor)"),
        ];
        let hits = super::matches(&items, "doctor");
        assert_eq!(hits[0].label, "Diagnostics");
        assert_eq!(hits.len(), 2);
    }
}
