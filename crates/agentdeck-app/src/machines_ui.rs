//! Saved machines: add one once, open a terminal there, and attach to what already runs in tmux.

use super::*;
use crate::kit::GlassUi;
use agentdeck_core::model::{Machine, Pane};
use agentdeck_core::remote::{self, Probe};
use agentdeck_core::util::slugify;
use std::collections::BTreeMap;
use std::sync::mpsc;

/// The probe of the machine being typed into the form (no machine can have this id).
const IN_FORM: &str = "@form";

#[derive(Default)]
pub(crate) struct Machines {
    open: bool,
    form: Option<Form>,
    /// What each machine answered; None while it is being asked.
    probes: BTreeMap<String, (Machine, Option<Probe>)>,
    answers: Option<(mpsc::Sender<Answer>, mpsc::Receiver<Answer>)>,
    /// Hosts of ~/.ssh/config, read when the window opens.
    hosts: Vec<String>,
    removing: Option<String>,
}

type Answer = (String, Machine, Probe);

#[derive(Default, Clone)]
struct Form {
    /// The id of the machine being edited; None for a new one.
    editing: Option<String>,
    name: String,
    ssh: String,
    port: String,
    identity: String,
    dir: String,
    keep: bool,
    error: String,
}

impl Form {
    fn of(m: &Machine) -> Form {
        Form {
            editing: Some(m.id.clone()),
            name: m.name.clone().unwrap_or_default(),
            ssh: m.ssh.clone(),
            port: m.port.map(|p| p.to_string()).unwrap_or_default(),
            identity: m.identity.clone().unwrap_or_default(),
            dir: m.dir.clone().unwrap_or_default(),
            keep: m.keep,
            error: String::new(),
        }
    }

    /// The machine as typed, with the id it has or would get.
    fn machine(&self, cfg: &Config) -> Result<Machine, String> {
        let opt = |s: &str| Some(s.trim().to_string()).filter(|x| !x.is_empty());
        let ssh = self.ssh.trim();
        if ssh.is_empty() || ssh.contains(char::is_whitespace) || ssh.starts_with('-') {
            return Err("Type user@host, or a name from your ssh config.".into());
        }
        let port = match self.port.trim() {
            "" => None,
            x => match x.parse::<u16>() {
                Ok(n) if n > 0 => Some(n),
                _ => return Err("The port is a number from 1 to 65535.".into()),
            },
        };
        let id = match &self.editing {
            Some(id) => id.clone(),
            None => {
                let typed = opt(&self.name).unwrap_or_else(|| ssh.to_string());
                let base = slugify(&typed);
                let base = if base.is_empty() {
                    "machine".to_string()
                } else {
                    base
                };
                let mut id = base.clone();
                let mut n = 1;
                while cfg.machine(&id).is_some() {
                    n += 1;
                    id = format!("{base}-{n}");
                }
                id
            }
        };
        Ok(Machine {
            id,
            name: opt(&self.name),
            ssh: ssh.to_string(),
            port,
            identity: opt(&self.identity),
            dir: opt(&self.dir),
            keep: self.keep,
        })
    }
}

impl Machines {
    /// A machine is being typed in (not saved yet).
    pub(crate) fn editing(&self) -> bool {
        self.open && self.form.is_some()
    }
}

enum Act {
    Terminal(String),
    Attach(String, remote::Session),
    Ask(String, Box<Machine>),
    Edit(Box<Form>),
    AskRemove(Option<String>),
    Remove(String),
}

impl App {
    pub(crate) fn open_machines(&mut self) {
        self.machines.open = true;
        self.machines.removing = None;
        self.machines.hosts = remote::ssh_hosts();
        // with none saved, the first thing to do is add one
        self.machines.form = self.cfg.machines.is_empty().then(Form::default);
        self.machines.probes.clear();
    }

    fn ask_machine(&mut self, ctx: &egui::Context, key: String, m: Machine) {
        let (tx, _) = self.machines.answers.get_or_insert_with(mpsc::channel);
        let tx = tx.clone();
        let ctx = ctx.clone();
        self.machines.probes.insert(key.clone(), (m.clone(), None));
        std::thread::spawn(move || {
            let answer = remote::probe(&m);
            let _ = tx.send((key, m, answer));
            ctx.request_repaint();
        });
    }

    /// A console on a saved machine: a shell, or a tmux session already there. It lives in a space
    /// of the machine's own, so it is easy to find in the sidebar.
    pub(crate) fn machine_console(&mut self, id: &str, session: Option<&remote::Session>) {
        let mut c = self.cfg.clone();
        let Some(m) = c.machine(id).cloned() else {
            return;
        };
        let attach = session.map(|s| s.name.clone());
        // attached already: show that tab
        if attach.is_some() {
            let found = c.spaces.iter().find_map(|s| {
                let p = s.panes.iter().find(|p| {
                    p.remote
                        .as_ref()
                        .is_some_and(|r| r.machine.as_deref() == Some(id) && r.attach == attach)
                })?;
                Some((s.id.clone(), p.id.clone()))
            });
            if let Some((sid, pid)) = found {
                self.start(&format!("{sid}/{pid}"), false);
                self.select(&sid);
                return;
            }
        }
        let on_it = |p: &Pane| {
            p.remote
                .as_ref()
                .is_some_and(|r| r.machine.as_deref() == Some(id))
        };
        let sid = match c
            .spaces
            .iter()
            .find(|s| !s.panes.is_empty() && s.panes.iter().all(on_it))
        {
            Some(s) => s.id.clone(),
            None => {
                let mut sid = m.id.clone();
                let mut n = 1;
                while c.space(&sid).is_some() {
                    n += 1;
                    sid = format!("{}-{n}", m.id);
                }
                c.spaces.push(Space {
                    id: sid.clone(),
                    name: Some(m.display_name().to_string()),
                    ..Default::default()
                });
                sid
            }
        };
        let Some(space) = c.space_mut(&sid) else {
            return;
        };
        let name = attach.clone().unwrap_or_else(|| "terminal".to_string());
        let slug = slugify(&name);
        let base = if slug.is_empty() {
            "terminal".to_string()
        } else {
            slug
        };
        let mut pid = base.clone();
        let mut n = 1;
        while space.panes.iter().any(|p| p.id == pid) {
            n += 1;
            pid = format!("{base}-{n}");
        }
        let mut r = m.remote();
        if let Some(a) = attach {
            r.attach = Some(a);
            r.persist = true;
            r.dir = None;
        }
        space.panes.push(Pane {
            id: pid.clone(),
            name: Some(if n > 1 { format!("{name} {n}") } else { name }),
            kind: PaneKind::Console,
            remote: Some(r),
            ..Default::default()
        });
        match self.save_config(c) {
            Ok(()) => {
                self.start(&format!("{sid}/{pid}"), false);
                self.select(&sid);
            }
            Err(e) => self.note(e.join("; "), true),
        }
    }

    pub(crate) fn machines_ui(&mut self, ctx: &egui::Context) {
        if !self.machines.open {
            return;
        }
        if let Some((_, rx)) = &self.machines.answers {
            while let Ok((key, asked, answer)) = rx.try_recv() {
                // an answer for a probe that was dropped or asked again differently is left out
                if let Some((m, slot)) = self.machines.probes.get_mut(&key) {
                    if *m == asked {
                        *slot = Some(answer);
                    }
                }
            }
        }
        let mut close = false;
        let mut act = None;
        let mut save = false;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-machines"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(600.0_f32.min(ctx.content_rect().width() - 80.0));
                ui.horizontal(|ui| {
                    let title = match &self.machines.form {
                        Some(f) if f.editing.is_some() => "Edit machine",
                        Some(_) => "Add a machine",
                        None => "Machines",
                    };
                    ui.label(RichText::new(title).size(theme::fs(18.0)).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if chrome::close_x(ui).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "A VPS, a Mac mini, a box at home: AgentDeck reaches it over ssh. \
                             No passwords are saved.",
                        )
                        .small()
                        .color(theme::muted()),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                let tall = (ctx.content_rect().height() - 220.0).max(200.0);
                egui::ScrollArea::vertical()
                    .max_height(tall)
                    // without it a dialog opens at the height of its first, shorter, content
                    .min_scrolled_height(tall)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if self.machines.form.is_some() {
                            self.machine_form(ui, &mut act, &mut save);
                        } else {
                            self.machine_list(ui, &mut act);
                        }
                    });
            });
        if save {
            self.save_machine();
        }
        match act {
            Some(Act::Terminal(id)) => {
                self.machines.open = false;
                self.machine_console(&id, None);
            }
            Some(Act::Attach(id, s)) => {
                self.machines.open = false;
                self.machine_console(&id, Some(&s));
            }
            Some(Act::Ask(key, m)) => self.ask_machine(ctx, key, *m),
            Some(Act::Edit(f)) => {
                self.machines.probes.remove(IN_FORM);
                self.machines.form = Some(*f);
            }
            Some(Act::AskRemove(id)) => self.machines.removing = id,
            Some(Act::Remove(id)) => {
                self.machines.removing = None;
                self.edit(|c| c.remove_machine(&id));
            }
            None => {}
        }
        // Escape or a click outside: the form goes back to the list first
        if resp.should_close() && self.machines.form.is_some() && !self.cfg.machines.is_empty() {
            self.machines.form = None;
        } else if close || resp.should_close() {
            self.machines.open = false;
        }
    }

    fn save_machine(&mut self) {
        let Some(form) = self.machines.form.clone() else {
            return;
        };
        let result = form.machine(&self.cfg).and_then(|m| {
            let mut c = self.cfg.clone();
            match c.machines.iter_mut().find(|x| x.id == m.id) {
                Some(x) => *x = m,
                None => c.machines.push(m),
            }
            self.save_config(c).map_err(|e| e.join("; "))
        });
        match result {
            Ok(()) => self.machines.form = None,
            Err(e) => {
                if let Some(f) = &mut self.machines.form {
                    f.error = e;
                }
            }
        }
    }

    fn machine_list(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>) {
        for m in &self.cfg.machines {
            kit::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 300.0).max(120.0));
                        ui.add(
                            egui::Label::new(RichText::new(m.display_name()).strong()).truncate(),
                        );
                        let port = m.port.map(|p| format!(":{p}")).unwrap_or_default();
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{}{port}", m.ssh))
                                    .small()
                                    .color(theme::muted()),
                            )
                            .truncate(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.machines.removing.as_deref() == Some(m.id.as_str()) {
                            if kit::button(ui, "Keep it").clicked() {
                                *act = Some(Act::AskRemove(None));
                            }
                            if kit::button(ui, RichText::new("Remove").color(theme::failed()))
                                .on_hover_text("What runs on the machine keeps running")
                                .clicked()
                            {
                                *act = Some(Act::Remove(m.id.clone()));
                            }
                            return;
                        }
                        if kit::button(ui, "Remove…").clicked() {
                            *act = Some(Act::AskRemove(Some(m.id.clone())));
                        }
                        if kit::button(ui, "Edit").clicked() {
                            *act = Some(Act::Edit(Box::new(Form::of(m))));
                        }
                        if kit::button(ui, "Sessions")
                            .on_hover_text("What already runs in tmux there")
                            .clicked()
                        {
                            *act = Some(Act::Ask(m.id.clone(), Box::new(m.clone())));
                        }
                        if kit::button(ui, RichText::new("Terminal").strong()).clicked() {
                            *act = Some(Act::Terminal(m.id.clone()));
                        }
                    });
                });
                // (an edited machine drops what the old address answered)
                if let Some((_, answer)) = self.machines.probes.get(&m.id).filter(|p| p.0 == *m) {
                    ui.add_space(6.0);
                    probe_ui(ui, answer.as_ref(), Some(&m.id), act);
                }
            });
            ui.add_space(6.0);
        }
        if kit::button(ui, "+ Add machine").clicked() {
            *act = Some(Act::Edit(Box::default()));
        }
    }

    fn machine_form(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>, save: &mut bool) {
        let saved: Vec<&str> = self.cfg.machines.iter().map(|m| m.ssh.as_str()).collect();
        let Some(f) = &mut self.machines.form else {
            return;
        };
        if f.editing.is_none() {
            let hosts: Vec<&String> = self
                .machines
                .hosts
                .iter()
                .filter(|h| !saved.contains(&h.as_str()))
                .collect();
            if self.machines.hosts.is_empty() {
                ui.label(RichText::new("Your ssh config lists no hosts.").color(theme::muted()));
            } else if !hosts.is_empty() {
                ui.label(RichText::new("From your ssh config").color(theme::muted()));
                ui.horizontal_wrapped(|ui| {
                    for h in hosts {
                        kit::wrap_before(ui, h);
                        if ui.pick(&f.ssh == h, h.as_str()).clicked() {
                            f.ssh = h.clone();
                        }
                    }
                });
            }
            ui.add_space(6.0);
        }
        let field = |ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str| {
            ui.label(RichText::new(label).small().color(theme::muted()));
            ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY),
            );
        };
        field(ui, "How ssh reaches it", &mut f.ssh, "user@host");
        field(ui, "Name (optional)", &mut f.name, "like: home box");
        field(ui, "Port (optional)", &mut f.port, "22 unless you say");
        field(
            ui,
            "Key file (optional)",
            &mut f.identity,
            "like: ~/.ssh/id_ed25519",
        );
        field(ui, "Start in folder (optional)", &mut f.dir, "like: ~/app");
        ui.add_space(4.0);
        ui.checkbox(&mut f.keep, "Keep consoles running there (needs tmux)")
            .on_hover_text(
                "A dropped connection or a sleeping laptop loses the link, not the work. \
                 AgentDeck reconnects by itself.",
            );
        if !f.error.is_empty() {
            ui.label(RichText::new(&f.error).color(theme::failed()));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if kit::button(ui, RichText::new("Save").strong()).clicked() {
                *save = true;
            }
            if kit::button(ui, "Test").clicked() {
                match f.machine(&self.cfg) {
                    Ok(m) => {
                        f.error.clear();
                        *act = Some(Act::Ask(IN_FORM.into(), Box::new(m)));
                    }
                    Err(e) => f.error = e,
                }
            }
        });
        // only while what is typed is still what was tested
        let typed = f.machine(&self.cfg).ok();
        if let Some((_, answer)) = self
            .machines
            .probes
            .get(IN_FORM)
            .filter(|p| Some(&p.0) == typed.as_ref())
        {
            ui.add_space(6.0);
            probe_ui(ui, answer.as_ref(), None, act);
        }
    }
}

/// What a machine answered. With `id`, its sessions can be attached to.
fn probe_ui(ui: &mut egui::Ui, answer: Option<&Probe>, id: Option<&str>, act: &mut Option<Act>) {
    let dim = |ui: &mut egui::Ui, text: &str| {
        ui.add(egui::Label::new(RichText::new(text).small().color(theme::text_dim())).wrap());
    };
    match answer {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                dim(ui, "Asking the machine…");
            });
        }
        Some(Probe::NoTmux) => dim(
            ui,
            "Signed in. tmux is not installed there, so consoles can't keep running \
             after the connection drops.",
        ),
        Some(Probe::Failed(why)) => {
            ui.add(egui::Label::new(RichText::new(why).small().color(theme::failed())).wrap());
            dim(
                ui,
                "To answer a password or a new host's question, open a terminal: \
                 ssh asks there.",
            );
        }
        Some(Probe::Sessions(all)) => {
            let Some(id) = id else {
                dim(
                    ui,
                    &format!("Signed in. tmux sessions there: {}.", all.len()),
                );
                return;
            };
            if all.is_empty() {
                dim(ui, "No tmux sessions running there.");
            }
            for s in all {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if kit::button(ui, "Attach").clicked() {
                            *act = Some(Act::Attach(id.to_string(), s.clone()));
                        }
                        let used = if s.attached { "  ·  in use" } else { "" };
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(format!(
                                    "{}  ·  {}  ·  {}{used}",
                                    s.name, s.command, s.path
                                ))
                                .truncate(),
                            );
                        });
                    });
                });
            }
        }
    }
}
