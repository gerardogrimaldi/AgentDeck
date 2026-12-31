//! The "AI accounts" panel: every Claude and Codex login of this PC, with who is signed in and
//! where it is used. Name one to choose it in Edit space, sign in, add or remove.

use crate::kit::{GlassCombo, GlassUi};
use crate::theme;
use agentdeck_core::accounts::{self, Agent, Login};
use agentdeck_core::model::{AgentKind, Config};
use agentdeck_core::setup::{self, Setup};
use eframe::egui::{self, RichText};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// An agent pane and the login folder it runs on.
pub struct Use {
    agent: Agent,
    dir: PathBuf,
    /// "My space · Claude Code"
    pane: String,
    running: bool,
}

/// What the panel asks the window to do.
pub enum AccountAct {
    /// Name a login folder that is already there (None: this PC's own login).
    Name(String, Agent, Option<String>),
    /// What the wizard typed: this PC's logins, then the folders.
    NameAll(Vec<(Agent, String)>, Vec<(String, Agent, String)>),
    /// A new, empty login to sign in to.
    Add(String, Agent),
    SignIn(Agent, Option<String>),
    /// Open a terminal that says who a login is.
    Check(Agent, Option<String>),
    /// Install a tool that has no accounts to name, or sign in to it.
    SetUp(Setup),
    /// Open "Set up agents", where the other tools are installed and signed in.
    Tools,
    Remove(String, Agent),
}

#[derive(Default)]
pub struct AccountsBox {
    open: bool,
    /// The first-start questions: just a name for each login.
    wizard: bool,
    /// Folders added in the wizard because the search did not find them.
    added: Vec<(Agent, String)>,
    /// The other AI tools AgentDeck knows, and whether each is installed.
    others: Vec<(Setup, bool)>,
    /// Further tools it can only tell are there.
    also: Vec<(&'static str, bool)>,
    /// What to say about the last folder that could not be added.
    add_note: String,
    list: Vec<Login>,
    read: Option<Instant>,
    /// Names being typed for logins that have none, by folder.
    names: BTreeMap<String, String>,
    new_name: String,
    /// The tool picked under "New account" (None: Claude).
    new_tool: Option<Setup>,
}

impl AccountsBox {
    /// Ask for the names of the logins, once, when the program first finds some without.
    pub fn open_wizard(&mut self) {
        self.open();
        self.wizard = true;
    }

    pub fn open(&mut self) {
        self.wizard = false;
        self.open = true;
        self.also = setup::also_installed();
        self.others = setup::ALL
            .into_iter()
            .filter(|a| !matches!(a, Setup::Claude | Setup::Codex))
            .map(|a| (a, a.installed().is_some()))
            .collect();
        self.read = None;
    }

    /// The config changed: read the list again.
    pub fn refresh(&mut self) {
        self.read = None;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn show(&mut self, ctx: &egui::Context, cfg: &Config, uses: &[Use]) -> Option<AccountAct> {
        if !self.open {
            return None;
        }
        // somebody may be signing in: who is logged in is read again as it goes
        if self
            .read
            .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
        {
            self.read = Some(Instant::now());
            self.list = accounts::logins(cfg);
        }
        ctx.request_repaint_after(Duration::from_secs(3));
        if self.wizard {
            return self.show_wizard(ctx, cfg);
        }
        let mut act = None;
        let mut close = false;
        let height = (ctx.content_rect().height() - 260.0).clamp(220.0, 460.0);
        let resp = egui::Modal::new(egui::Id::unique("ai-accounts"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(680.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("AI accounts").size(theme::fs(18.0)).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::chrome::close_x(ui).clicked() {
                            close = true;
                        }
                    });
                });
                ui.label(
                    RichText::new(
                        "The Claude and Codex logins of this PC. Give one a name, then choose it in Edit space or Edit pane. When you save another account for a running agent, you are asked how to restart it.",
                    )
                    .small()
                    .color(theme::muted()),
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .show(ui, |ui| {
                        let none = Default::default();
                        for l in &self.list {
                            let folder = match &l.dir {
                                Some(d) => PathBuf::from(agentdeck_core::util::expand(d)),
                                None => accounts::folder_used(l.agent, &none),
                            };
                            let here: Vec<String> = uses
                                .iter()
                                .filter(|u| {
                                    u.agent == l.agent && accounts::same_folder(&u.dir, &folder)
                                })
                                .map(|u| {
                                    if u.running {
                                        format!("{} (running)", u.pane)
                                    } else {
                                        u.pane.clone()
                                    }
                                })
                                .collect();
                            row(ui, l, accounts::pc_name(cfg, l.agent), &here, &mut self.names, &mut act);
                            ui.separator();
                        }
                        other_tools(ui, &self.others, &self.also, &mut act);
                    });
                ui.add_space(6.0);
                new_account(ui, &mut self.new_name, &mut self.new_tool, &mut act);
            });
        if close || resp.should_close() {
            self.open = false;
        }
        act
    }
}

impl AccountsBox {
    fn show_wizard(&mut self, ctx: &egui::Context, cfg: &Config) -> Option<AccountAct> {
        let mut act = None;
        let mut close = false;
        let height = (ctx.content_rect().height() - 260.0).clamp(220.0, 420.0);
        let resp = egui::Modal::new(egui::Id::unique("ai-accounts-wizard"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(600.0);
                ui.label(
                    RichText::new("Name your AI accounts")
                        .size(theme::fs(18.0))
                        .strong(),
                );
                let note = |ui: &mut egui::Ui, text: &str| {
                    ui.add(
                        egui::Label::new(RichText::new(text).small().color(theme::muted())).wrap(),
                    );
                };
                note(ui, "So each space can run on the account you want, AgentDeck looked for Claude and Codex logins on this PC: the usual folders, the .claude-… and .codex-… folders of your home folder, and the ones your panes use. Only the email is read.");
                note(ui, "Give each a name (work, personal); you pick it by that name. Leave a box empty to skip one.");
                note(ui, "Can't tell who one is? Check opens a terminal on that login (in Claude, type /status). One missing? Add its folder below.");
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .show(ui, |ui| {
                        for l in self.list.iter().filter(|l| l.dir.is_none()) {
                            let typed = self.names.entry(pc_key(l.agent)).or_insert_with(|| {
                                // the name its other folder would get: the same person
                                accounts::pc_name(cfg, l.agent)
                                    .map(String::from)
                                    .or_else(|| same_login_name(&self.list, l))
                                    .unwrap_or_default()
                            });
                            let who = (l.agent, l.email.clone(), None);
                            wizard_row(ui, &who, "This PC's login", typed, &mut act);
                        }
                        for l in &self.list {
                            let (None, Some(dir)) = (&l.account, &l.dir) else {
                                continue;
                            };
                            // the same login as this PC's, in another folder
                            let twin = l.email.is_some()
                                && self.list.iter().any(|x| {
                                    x.dir.is_none() && x.agent == l.agent && x.email == l.email
                                });
                            let typed = self.names.entry(dir.clone()).or_insert_with(|| {
                                // one that can't be told apart is not named for you
                                l.email
                                    .as_ref()
                                    .filter(|_| !twin)
                                    .map(|_| suggested(dir))
                                    .unwrap_or_default()
                            });
                            let place = if twin {
                                format!("{dir} · same login as this PC's: leave it empty")
                            } else {
                                dir.clone()
                            };
                            let who = (l.agent, l.email.clone(), Some(dir.clone()));
                            wizard_row(ui, &who, &place, typed, &mut act);
                        }
                        for (agent, dir) in &self.added {
                            let typed = self
                                .names
                                .entry(dir.clone())
                                .or_insert_with(|| suggested(dir));
                            let email = match agent {
                                Agent::Claude => accounts::claude_login(Some(dir.as_ref())),
                                Agent::Codex => accounts::codex_login(Some(dir.as_ref())),
                            };
                            let who = (*agent, email, Some(dir.clone()));
                            wizard_row(ui, &who, dir, typed, &mut act);
                        }
                        other_tools(ui, &self.others, &self.also, &mut act);
                    });
                if !self.add_note.is_empty() {
                    ui.label(RichText::new(&self.add_note).color(theme::attention()));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::kit::small_button(ui, "Save names").clicked() {
                        let pc = self
                            .list
                            .iter()
                            .filter(|l| l.dir.is_none())
                            .filter_map(|l| {
                                let name = self.names.get(&pc_key(l.agent))?;
                                Some((l.agent, name.trim().to_string()))
                            })
                            .collect();
                        let folders = self
                            .list
                            .iter()
                            .filter(|l| l.account.is_none())
                            .filter_map(|l| Some((l.agent, l.dir.clone()?)))
                            .chain(self.added.iter().cloned())
                            .filter_map(|(agent, dir)| {
                                let name = self.names.get(&dir)?.trim().to_string();
                                (!name.is_empty()).then_some((name, agent, dir))
                            })
                            .collect();
                        act = Some(AccountAct::NameAll(pc, folders));
                    }
                    if crate::kit::small_button(ui, "Add a folder…").clicked() {
                        if let Some(dir) = crate::pick::folder(None) {
                            match accounts::agent_of_folder(&dir) {
                                Some(agent) => {
                                    self.added.push((agent, dir.display().to_string()));
                                    self.add_note.clear();
                                }
                                None => {
                                    self.add_note =
                                        "That folder holds no Claude or Codex login.".into();
                                }
                            }
                        }
                    }
                    if crate::kit::small_button(ui, "Not now").clicked() {
                        close = true;
                    }
                });
            });
        if close || resp.should_close() {
            self.open = false;
        }
        act
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

/// Claude and Codex keep as many accounts as you name; the other tools have their own one.
fn new_account(
    ui: &mut egui::Ui,
    name: &mut String,
    picked: &mut Option<Setup>,
    act: &mut Option<AccountAct>,
) {
    let tool = picked.unwrap_or(Setup::Claude);
    let agent = match tool {
        Setup::Claude => Some(Agent::Claude),
        Setup::Codex => Some(Agent::Codex),
        _ => None,
    };
    ui.horizontal(|ui| {
        ui.label("New account");
        crate::logos::show(ui, tool, 16.0);
        egui::ComboBox::from_id_salt("new-account-tool")
            .selected_text(tool.name())
            .width(170.0)
            .show_glass(ui, |ui| {
                for t in setup::ALL {
                    if ui.pick(t == tool, t.name()).clicked() {
                        *picked = Some(t);
                    }
                }
            });
        let Some(agent) = agent else {
            let installed = tool.installed().is_some();
            let label = match (installed, tool) {
                (false, _) => "Install",
                (true, Setup::Ollama) => "Use it",
                (true, _) => "Sign in",
            };
            if crate::kit::small_button(ui, label).clicked() {
                *act = Some(AccountAct::SetUp(tool));
            }
            return;
        };
        ui.add(
            egui::TextEdit::singleline(name)
                .hint_text("name, e.g. work")
                .desired_width(150.0),
        );
        let ready = !name.trim().is_empty();
        let button = egui::Button::new("Add and sign in");
        if crate::glass::enabled_action(ui, ready, button, None).clicked() {
            *act = Some(AccountAct::Add(std::mem::take(name), agent));
        }
    });
    if agent.is_none() {
        let note = match tool {
            Setup::Ollama => "Runs models on this PC: no account needed.",
            _ => "One account, which the tool keeps itself. Sign in there after installing.",
        };
        ui.label(RichText::new(note).small().color(theme::muted()));
    }
}

/// The other AI tools: which are here. Only Claude and Codex have accounts to switch.
fn other_tools(
    ui: &mut egui::Ui,
    tools: &[(Setup, bool)],
    also: &[(&str, bool)],
    act: &mut Option<AccountAct>,
) {
    ui.add_space(6.0);
    ui.label(RichText::new("Other AI tools").strong());
    for (tool, _) in tools.iter().filter(|t| t.1) {
        ui.horizontal(|ui| {
            crate::logos::show(ui, *tool, 16.0);
            ui.label(tool.name());
            let what = match tool {
                Setup::Ollama => "installed: runs models on this PC, no account needed",
                _ => "installed: keeps its own login",
            };
            ui.label(RichText::new(what).small().color(theme::muted()));
        });
    }
    for (name, _) in also.iter().filter(|t| t.1) {
        ui.horizontal(|ui| {
            ui.label(*name);
            let what = RichText::new("installed: keeps its own login").small();
            ui.label(what.color(theme::muted()));
        });
    }
    let missing: Vec<&str> = tools
        .iter()
        .filter(|t| !t.1)
        .map(|t| t.0.name())
        .chain(also.iter().filter(|t| !t.1).map(|t| t.0))
        .collect();
    if !missing.is_empty() {
        let text = format!("Looked for, not installed: {}", missing.join(", "));
        ui.add(egui::Label::new(RichText::new(text).small().color(theme::muted())).wrap());
    }
    if crate::kit::small_button(ui, "Set up agents…").clicked() {
        *act = Some(AccountAct::Tools);
    }
}

/// Where the name typed for this PC's own login of `agent` is kept.
fn pc_key(agent: Agent) -> String {
    format!("pc:{}", agent.name())
}

/// The name offered for another folder with the same email as `of`.
fn same_login_name(list: &[Login], of: &Login) -> Option<String> {
    of.email.as_ref()?;
    list.iter().filter(|l| l.email == of.email).find_map(|l| {
        l.account
            .clone()
            .or_else(|| l.dir.as_deref().map(suggested))
    })
}

/// A login of the wizard: its logo, who it is and a Check button; where it is; and the box for
/// its name.
fn wizard_row(
    ui: &mut egui::Ui,
    login: &(Agent, Option<String>, Option<String>),
    place: &str,
    typed: &mut String,
    act: &mut Option<AccountAct>,
) {
    let (agent, email, dir) = login;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(390.0);
            ui.horizontal(|ui| {
                crate::logos::show(
                    ui,
                    match agent {
                        Agent::Claude => Setup::Claude,
                        Agent::Codex => Setup::Codex,
                    },
                    16.0,
                );
                match email {
                    Some(e) => ui.label(e),
                    None => ui.label(
                        RichText::new("Couldn't tell who this is").color(theme::attention()),
                    ),
                };
                if crate::kit::small_button(ui, "Check").clicked() {
                    *act = Some(AccountAct::Check(*agent, dir.clone()));
                }
            });
            ui.label(RichText::new(place).small().color(theme::muted()));
        });
        ui.add(
            egui::TextEdit::singleline(typed)
                .hint_text("name")
                .desired_width(160.0),
        );
    });
    ui.separator();
}

/// The name offered for a login folder: ".claude-work" is "work".
fn suggested(dir: &str) -> String {
    let last = dir.rsplit(['/', '\\']).next().unwrap_or_default();
    last.split_once('-').map_or(last, |x| x.1).to_string()
}

/// One login: agent, name (or a box to give it one), who and where, and its buttons.
fn row(
    ui: &mut egui::Ui,
    l: &Login,
    pc_name: Option<&str>,
    used_by: &[String],
    names: &mut BTreeMap<String, String>,
    act: &mut Option<AccountAct>,
) {
    ui.horizontal(|ui| {
        let logo = match l.agent {
            Agent::Claude => Setup::Claude,
            Agent::Codex => Setup::Codex,
        };
        crate::logos::show(ui, logo, 18.0);
        ui.vertical(|ui| {
            match (&l.account, &l.dir) {
                (Some(name), _) => {
                    ui.label(RichText::new(name).strong());
                }
                (None, None) => {
                    ui.label(RichText::new(pc_name.unwrap_or("This PC's login")).strong());
                }
                (None, Some(dir)) => {
                    ui.label(RichText::new("No name yet").color(theme::attention()))
                        .on_hover_text(dir);
                }
            }
            match &l.email {
                Some(e) => ui.label(e),
                None => ui.label(RichText::new("not signed in").color(theme::attention())),
            };
            let folder = match &l.dir {
                Some(d) => d.clone(),
                None => "This PC's login, used when a space has no account".to_string(),
            };
            ui.label(RichText::new(folder).small().color(theme::muted()));
            let now = if used_by.is_empty() {
                "No pane uses it".to_string()
            } else {
                format!("Used by {}", used_by.join(", "))
            };
            ui.add(egui::Label::new(RichText::new(now).small()).wrap());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::kit::small_button(ui, "Sign in")
                .on_hover_text("Opens a terminal to log in (in Claude, type /login)")
                .clicked()
            {
                *act = Some(AccountAct::SignIn(l.agent, l.dir.clone()));
            }
            if l.dir.is_none() && pc_name.is_none() {
                let typed = names.entry(pc_key(l.agent)).or_default();
                if crate::kit::small_button(ui, "Save name").clicked() {
                    *act = Some(AccountAct::Name(typed.clone(), l.agent, None));
                }
                ui.add(
                    egui::TextEdit::singleline(typed)
                        .hint_text("name")
                        .desired_width(110.0),
                );
            }
            if let Some(name) = &l.account {
                if crate::kit::small_button(ui, "Remove")
                    .on_hover_text("Takes it out of AgentDeck; its folder and login stay")
                    .clicked()
                {
                    *act = Some(AccountAct::Remove(name.clone(), l.agent));
                }
            } else if let Some(dir) = &l.dir {
                let typed = names.entry(dir.clone()).or_insert_with(|| suggested(dir));
                if crate::kit::small_button(ui, "Save name").clicked() {
                    *act = Some(AccountAct::Name(typed.clone(), l.agent, Some(dir.clone())));
                }
                ui.add(egui::TextEdit::singleline(typed).desired_width(110.0));
            }
        });
    });
}

/// A running agent's console and the login folder it runs on.
pub struct RanAs {
    target: String,
    agent: Agent,
    dir: PathBuf,
}

/// A running agent whose account changed: where it was and where it goes.
pub struct Switch {
    target: String,
    agent: Agent,
    from: PathBuf,
    to: PathBuf,
}

impl crate::App {
    /// Every agent pane of this PC with the login it runs on.
    fn account_uses(&self) -> Vec<Use> {
        let mut out = Vec::new();
        for space in &self.cfg.spaces {
            for pane in space.panes.iter().filter(|p| p.remote.is_none()) {
                let agent = match pane.agent.as_ref().map(|a| a.kind) {
                    Some(AgentKind::Claude | AgentKind::OllamaClaude) => Agent::Claude,
                    Some(AgentKind::Codex) => Agent::Codex,
                    _ => continue,
                };
                let Ok(spec) = agentdeck_core::launch::resolve(&self.cfg, &space.id, &pane.id)
                else {
                    continue;
                };
                let target = format!("{}/{}", space.id, pane.id);
                let running = self.sessions.get(&target).is_some_and(|s| !s.exited());
                let env = self
                    .started_env
                    .get(&target)
                    .filter(|_| running)
                    .unwrap_or(&spec.env);
                out.push(Use {
                    agent,
                    dir: accounts::folder_used(agent, env),
                    pane: format!(
                        "{} · {}",
                        space.name.as_deref().unwrap_or(&space.id),
                        pane.display_name()
                    ),
                    running,
                });
            }
        }
        out
    }

    pub(crate) fn running_accounts(&self) -> Vec<RanAs> {
        self.sessions
            .iter()
            .filter(|(t, s)| !s.exited() && !self.temp_consoles.contains_key(*t))
            .filter_map(|(t, _)| {
                let (sid, pid) = t.split_once('/')?;
                let pane = self.cfg.space(sid)?.pane(pid)?;
                let agent = match pane.agent.as_ref()?.kind {
                    AgentKind::Claude | AgentKind::OllamaClaude => Agent::Claude,
                    AgentKind::Codex => Agent::Codex,
                    _ => return None,
                };
                let spec = agentdeck_core::launch::resolve(&self.cfg, sid, pid).ok()?;
                Some(RanAs {
                    target: t.clone(),
                    agent,
                    dir: accounts::folder_used(agent, &spec.env),
                })
            })
            .collect()
    }

    /// Keep the login folders a console was started with (only those two variables).
    pub(crate) fn remember_login(&mut self, target: &str, env: &BTreeMap<String, String>) {
        let logins = env
            .iter()
            .filter(|(k, _)| [Agent::Claude.var(), Agent::Codex.var()].contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        self.started_env.insert(target.to_string(), logins);
        if let Some(h) = &self.home {
            let v = serde_json::to_value(&self.started_env).unwrap_or_default();
            crate::write_state(&h.dir, "console_logins.json", &v);
        }
    }

    /// Whether a running console is on another login than the config now says.
    pub(crate) fn account_pending(&self, target: &str) -> bool {
        let (Some(env), Some((sid, pid))) = (self.started_env.get(target), target.split_once('/'))
        else {
            return false;
        };
        if self.sessions.get(target).is_none_or(|s| s.exited()) {
            return false;
        }
        let kind = self
            .cfg
            .space(sid)
            .and_then(|s| s.pane(pid))
            .and_then(|p| p.agent.as_ref())
            .map(|a| a.kind);
        let agent = match kind {
            Some(AgentKind::Claude | AgentKind::OllamaClaude) => Agent::Claude,
            Some(AgentKind::Codex) => Agent::Codex,
            _ => return false,
        };
        agentdeck_core::launch::resolve(&self.cfg, sid, pid).is_ok_and(|now| {
            !accounts::same_folder(
                &accounts::folder_used(agent, env),
                &accounts::folder_used(agent, &now.env),
            )
        })
    }

    /// After a save: the agents that now have another account ask how to restart.
    pub(crate) fn ask_to_switch(&mut self, before: Vec<RanAs>) {
        let now = self.running_accounts();
        for b in before {
            // a pane that changed agent has nothing to switch: it restarts as the other one
            let Some(n) = now
                .iter()
                .find(|n| n.target == b.target && n.agent == b.agent)
            else {
                continue;
            };
            // from where it really runs, which "Not now" leaves behind the config
            let from = match self.started_env.get(&b.target) {
                Some(env) => accounts::folder_used(b.agent, env),
                None => b.dir.clone(),
            };
            let changed = !accounts::same_folder(&n.dir, &b.dir);
            if changed && !accounts::same_folder(&n.dir, &from) {
                self.account_switch.retain(|s| s.target != b.target);
                self.account_switch.push(Switch {
                    target: b.target,
                    agent: b.agent,
                    from,
                    to: n.dir.clone(),
                });
            }
        }
    }

    pub(crate) fn account_switch_box(&mut self, ctx: &egui::Context) {
        if self.account_switch.is_empty() {
            return;
        }
        // Some(true): keep the conversation; Some(false): a new one
        let mut choice = None;
        let mut close = false;
        let claude = self.account_switch.iter().any(|s| s.agent == Agent::Claude);
        let resp = egui::Modal::new(egui::Id::unique("account-switch"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    RichText::new("Restart on the new account?")
                        .size(theme::fs(18.0))
                        .strong(),
                );
                ui.add_space(4.0);
                for s in &self.account_switch {
                    ui.label(&s.target);
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(if claude {
                        "Restarting stops what they are doing now. Keeping the conversation copies it to the new account, which then sees everything said in it; Claude then asks you to confirm: choose \"Copy to … and continue\". A new one starts empty; the old one stays where it is. With \"Not now\" they stay on the old account, and start a new conversation when next restarted."
                    } else {
                        "Codex starts a new conversation on the new account."
                    })
                    .small()
                    .color(theme::muted()),
                );
                let fixed = self.account_switch.iter().any(|s| {
                    s.target.split_once('/').is_some_and(|(sid, pid)| {
                        self.cfg
                            .space(sid)
                            .and_then(|sp| sp.pane(pid))
                            .and_then(|p| p.agent.as_ref())
                            .is_some_and(|a| a.resume.is_some())
                    })
                });
                if fixed {
                    let text = "Starting a new one also clears the pane's \"resume this session\".";
                    ui.label(RichText::new(text).small().color(theme::attention()));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if claude && crate::kit::small_button(ui, "Keep the conversation").clicked() {
                        choice = Some(true);
                    }
                    if crate::kit::small_button(ui, "Start a new one").clicked() {
                        choice = Some(false);
                    }
                    if crate::kit::small_button(ui, "Not now").clicked() {
                        close = true;
                    }
                });
            });
        if let Some(keep) = choice {
            for s in std::mem::take(&mut self.account_switch) {
                self.switch_account(s, keep);
            }
        } else if close || resp.should_close() {
            self.account_switch.clear();
        }
    }

    fn switch_account(&mut self, s: Switch, keep: bool) {
        let Some((sid, pid)) = s.target.split_once('/') else {
            return;
        };
        let fixed = self
            .cfg
            .space(sid)
            .and_then(|sp| sp.pane(pid))
            .and_then(|p| p.agent.as_ref())
            .and_then(|a| a.resume.clone());
        if keep && s.agent == Agent::Claude {
            let id = fixed.or_else(|| self.claude_ids.get(&s.target).cloned());
            // a session nothing was said in was never saved: there is nothing to copy
            let id = id.filter(|id| accounts::conversation_in(&s.from, id).is_some());
            let carried = match id {
                Some(id) => accounts::carry_conversation(&s.from, &s.to, &id),
                None => {
                    self.note(
                        format!("{}: no conversation to keep, starting a new one", s.target),
                        false,
                    );
                    Ok(())
                }
            };
            // left running as it is: the conversation is not lost by a restart without it
            if let Err(e) = carried {
                self.note(format!("{}: not restarted, {e:#}", s.target), true);
                return;
            }
        } else {
            self.claude_ids.remove(&s.target);
            if fixed.is_some() {
                let mut c = self.cfg.clone();
                if let Some(a) = c
                    .space_mut(sid)
                    .and_then(|sp| sp.panes.iter_mut().find(|p| p.id == pid))
                    .and_then(|p| p.agent.as_mut())
                {
                    a.resume = None;
                }
                if self.save_config(c).is_err() {
                    return;
                }
            }
        }
        // the old login's watch would put its session back and show its usage
        self.claude_watch.remove(&s.target);
        self.codex_watch.remove(&s.target);
        self.color_sync.remove(&s.target);
        self.console_started.remove(&s.target);
        self.restart_tab(&s.target);
    }

    /// Once: the first time logins without a name are found, ask what to call them.
    pub(crate) fn offer_account_names(&mut self) {
        let Some(home) = self.home.as_ref().map(|h| h.dir.clone()) else {
            return;
        };
        let asked = home.join("state").join("accounts_asked");
        if asked.exists() || !accounts::some_unnamed(&self.cfg) {
            return;
        }
        let _ = std::fs::create_dir_all(home.join("state"));
        if std::fs::write(asked, "").is_ok() {
            self.ai_accounts.open_wizard();
        }
    }

    pub(crate) fn ai_accounts_box(&mut self, ctx: &egui::Context) {
        if !self.ai_accounts.is_open() {
            return;
        }
        let cfg = self.cfg.clone();
        let uses = self.account_uses();
        let Some(act) = self.ai_accounts.show(ctx, &cfg, &uses) else {
            return;
        };
        let mut c = cfg;
        match act {
            AccountAct::SignIn(agent, dir) => {
                let opened = match &dir {
                    Some(d) => accounts::open_login(agent, d),
                    None => accounts::open_default_login(agent),
                };
                match opened {
                    Ok(()) => self.note(
                        format!("log in to {} in the window that opened", agent.name()),
                        false,
                    ),
                    Err(e) => self.note(format!("{e:#}"), true),
                }
                return;
            }
            AccountAct::SetUp(tool) => {
                self.ai_accounts.close();
                // installed: its first way of signing in; else its first way of installing
                let sign_in = tool.installed().map(|_| 0);
                self.agent_setup_asked(tool.program(), None, sign_in);
                return;
            }
            AccountAct::Tools => {
                self.ai_accounts.close();
                self.agent_setup.show_card();
                return;
            }
            AccountAct::Check(agent, dir) => {
                if let Err(e) = accounts::open_check(agent, dir.as_deref()) {
                    self.note(format!("{e:#}"), true);
                }
                return;
            }
            AccountAct::Name(name, agent, dir) => {
                let done = match dir {
                    Some(d) => accounts::adopt(&mut c, &name, agent, &d).map(|_| ()),
                    None => accounts::name_pc_login(&mut c, agent, &name),
                };
                if let Err(e) = done {
                    return self.note(format!("{e:#}"), true);
                }
            }
            AccountAct::NameAll(pc, folders) => {
                let done = pc
                    .iter()
                    .try_for_each(|(agent, name)| accounts::name_pc_login(&mut c, *agent, name))
                    .and_then(|()| {
                        folders.iter().try_for_each(|(name, agent, dir)| {
                            accounts::adopt(&mut c, name, *agent, dir).map(|_| ())
                        })
                    });
                // the wizard stays, so the name can be changed
                if let Err(e) = done {
                    return self.note(format!("{e:#}"), true);
                }
                self.ai_accounts.close();
            }
            AccountAct::Remove(name, agent) => {
                if let Err(e) = accounts::remove(&mut c, &name, agent) {
                    return self.note(format!("{e:#}"), true);
                }
            }
            AccountAct::Add(name, agent) => match accounts::add(&mut c, &name, agent) {
                Ok((_, dir)) => {
                    if let Err(e) = accounts::open_login(agent, &dir.display().to_string()) {
                        self.note(format!("account added, but the login window: {e:#}"), true);
                    }
                }
                Err(e) => return self.note(format!("{e:#}"), true),
            },
        }
        let ran_as = self.running_accounts();
        match self.save_config(c) {
            Ok(()) => self.ask_to_switch(ran_as),
            Err(p) => self.note(p.join("; "), true),
        }
        self.acct_cache.clear();
        self.ai_accounts.refresh();
    }
}
