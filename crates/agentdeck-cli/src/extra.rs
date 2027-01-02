//! What the window does that had no command: saved machines, setting up agents, and the MCP
//! servers and skills of a space. The MCP server reaches all of it through its `agentdeck` tool.

use crate::{ok, out};
use agentdeck_core::model::Machine;
use agentdeck_core::remote::{self, Probe};
use agentdeck_core::setup::{self, Setup};
use agentdeck_core::tools::{self, Item, Switch};
use agentdeck_core::{live, store, Home};
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Value};
use std::io::IsTerminal;

#[derive(Args)]
pub(crate) struct MachineFields {
    /// What to call it.
    #[arg(long)]
    name: Option<String>,
    /// SSH port (0 = the usual one).
    #[arg(long)]
    port: Option<u16>,
    /// Private key file (ssh -i).
    #[arg(long)]
    identity: Option<String>,
    /// Folder new consoles start in.
    #[arg(long)]
    dir: Option<String>,
    /// Keep its consoles running in tmux there when the connection drops.
    #[arg(long)]
    keep: Option<bool>,
}

impl MachineFields {
    /// Put the given fields on `m`; an empty text takes the field away.
    fn apply(self, m: &mut Machine) {
        let text = |v: String| (!v.is_empty()).then_some(v);
        if let Some(v) = self.name {
            m.name = text(v);
        }
        if let Some(v) = self.port {
            m.port = (v != 0).then_some(v);
        }
        if let Some(v) = self.identity {
            m.identity = text(v);
        }
        if let Some(v) = self.dir {
            m.dir = text(v);
        }
        if let Some(v) = self.keep {
            m.keep = v;
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum MachineCmd {
    /// The saved machines.
    List,
    /// The hosts in your ssh config.
    Hosts,
    /// Save a machine. No password is stored.
    Add {
        id: String,
        /// A host from your ssh config, or user@host.
        ssh: String,
        #[command(flatten)]
        fields: MachineFields,
    },
    /// Change a saved machine (and every pane on it).
    Set {
        id: String,
        #[arg(long)]
        ssh: Option<String>,
        #[command(flatten)]
        fields: MachineFields,
    },
    /// Forget a machine. Its panes keep their connection.
    Rm { id: String },
    /// Sign in without asking anything, to see that it works.
    Test { id: String },
    /// The tmux sessions running on it.
    Sessions { id: String },
    /// A terminal on it, in the AgentDeck window.
    Open {
        id: String,
        /// A tmux session already there to attach to.
        #[arg(long)]
        attach: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum AgentCmd {
    /// Each agent: installed, signed in, and how it can be installed and signed into.
    List,
    /// Run the maker's installer: here, or in the AgentDeck window when this isn't a terminal.
    Install {
        /// Its program: claude, codex, agy, copilot, opencode, gemini or ollama.
        agent: String,
        /// One of the methods `agent list` gives (default: the first).
        #[arg(long)]
        method: Option<String>,
    },
    /// Sign in. You type any password yourself, in the console that opens.
    Login {
        agent: String,
        /// Which of the ways `agent list` gives, counted from 0.
        #[arg(long, default_value_t = 0)]
        how: usize,
    },
}

#[derive(Subcommand)]
pub(crate) enum ToolsCmd {
    /// The MCP servers and skills, with how often each was used in the last 30 days.
    List { space: String },
    /// Switch a skill, plugin or project server off for the space's project.
    Off { space: String, name: String },
    /// Switch it back on.
    On { space: String, name: String },
    /// Copy a skill to another Claude login folder.
    Copy {
        space: String,
        skill: String,
        /// The login folder to copy it to.
        login: std::path::PathBuf,
    },
}

pub(crate) fn usage(home: &Home, json: bool) -> Result<()> {
    let file = home.dir.join("state").join("usage.json");
    // what is left from before would pass for the answer
    let _ = std::fs::remove_file(&file);
    to_window(home, store::Request::Usage)?;
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let read = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        if let Some(v) = read {
            out(json, v.clone(), || {
                serde_json::to_string_pretty(&v).unwrap_or_default()
            });
            return Ok(());
        }
    }
    bail!("the AgentDeck window did not answer (an older version may be running)")
}

#[derive(Subcommand)]
pub(crate) enum GitAccountCmd {
    /// The saved Git accounts.
    List,
    /// Save or change one: key=value pairs of a `git_identity` (name, email, ssh_key…); an
    /// empty value takes the field away. No passwords or tokens.
    Set {
        account: String,
        #[arg(required = true)]
        fields: Vec<String>,
    },
    /// Forget one. Spaces keep the copy they were given.
    Rm { account: String },
    /// Give a space a copy of one.
    Use { account: String, space: String },
}

pub(crate) fn git_account(home: &Home, cmd: GitAccountCmd, json: bool) -> Result<()> {
    let _lock = home.lock()?;
    let mut cfg = home.load()?;
    match cmd {
        GitAccountCmd::List => out(json, serde_json::to_value(&cfg.git_logins)?, || {
            cfg.git_logins
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        }),
        GitAccountCmd::Set { account, fields } => {
            let mut v = match cfg.git_logins.get(&account) {
                Some(id) => serde_json::to_value(id)?,
                None => json!({}),
            };
            let map = v.as_object_mut().context("not a Git account")?;
            for kv in fields {
                let (k, val) = kv
                    .split_once('=')
                    .with_context(|| format!("'{kv}' is not key=value"))?;
                if val.is_empty() {
                    map.remove(k);
                } else {
                    map.insert(k.to_string(), json!(val));
                }
            }
            // an unknown key is refused here, by name
            let id = serde_json::from_value(v).context("not a Git account field")?;
            cfg.git_logins.insert(account.clone(), id);
            home.save(&cfg)?;
            ok(json, format!("saved Git account '{account}'"));
        }
        GitAccountCmd::Rm { account } => {
            cfg.git_logins
                .remove(&account)
                .with_context(|| format!("no Git account '{account}'"))?;
            home.save(&cfg)?;
            ok(json, format!("removed Git account '{account}'"));
        }
        GitAccountCmd::Use { account, space } => {
            let id = cfg
                .git_logins
                .get(&account)
                .cloned()
                .with_context(|| format!("no Git account '{account}'"))?;
            cfg.space_mut(&space)
                .with_context(|| format!("no space '{space}'"))?
                .git_identity = Some(id.for_space());
            home.save(&cfg)?;
            ok(json, format!("{space} now uses '{account}'"));
        }
    }
    Ok(())
}

/// `target` names a pane (or a temporary terminal) that exists: the window would ignore
/// anything else without a word, and a space's name would start all of it.
pub(crate) fn pane_target(home: &Home, target: &str) -> Result<()> {
    let cfg = home.load()?;
    let known = target.split_once('/').is_some_and(|(s, p)| {
        cfg.space(s)
            .is_some_and(|sp| sp.pane(p).is_some() || p.starts_with("tmp-"))
    });
    if !known {
        bail!("no pane '{target}' (give it as space/pane)");
    }
    Ok(())
}

/// The most consoles a split shows.
const SPLIT_MAX: usize = 4;

/// The sizes left out share what the given ones leave of 100 (or are their average, when
/// those already add up to it).
fn fill(sizes: &[Option<f32>]) -> Vec<f32> {
    let given: f32 = sizes.iter().flatten().sum();
    let rest = sizes.iter().filter(|x| x.is_none()).count();
    let each = if given < 100.0 {
        (100.0 - given) / rest.max(1) as f32
    } else {
        given / (sizes.len() - rest).max(1) as f32
    };
    sizes.iter().map(|x| x.unwrap_or(each)).collect()
}

/// The request for `split`: each of `columns` is "pane" or "pane,pane", each with an optional
/// "=size" (a column of one: its width; stacked panes: their heights).
/// No columns: no split.
pub(crate) fn split(
    home: &Home,
    space: &str,
    columns: &[String],
    widths: Vec<f32>,
) -> Result<store::Request> {
    let cfg = home.load()?;
    let s = cfg
        .space(space)
        .with_context(|| format!("no space '{space}'"))?;
    let size = |v: &str| -> Result<f32> {
        v.parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.0)
            .with_context(|| format!("'{v}' is not a size (a number above 0)"))
    };
    let (mut cols, mut heights, mut own_widths) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen = std::collections::HashSet::new();
    for column in columns {
        let (mut col, mut col_heights) = (Vec::new(), Vec::new());
        for part in column.split(',') {
            let (pane, n) = match part.split_once('=') {
                Some((p, n)) => (p.trim(), Some(size(n)?)),
                None => (part.trim(), None),
            };
            if s.pane(pane).is_none() {
                bail!("no pane '{pane}' in {space}");
            }
            if !seen.insert(pane.to_string()) {
                bail!("'{pane}' is there twice");
            }
            col.push(format!("{space}/{pane}"));
            col_heights.push(n);
        }
        // a pane alone in its column: its size is the column's width
        own_widths.push(if col.len() == 1 { col_heights[0] } else { None });
        cols.push(col);
        heights.push(col_heights);
    }
    if !cols.is_empty() && !(2..=SPLIT_MAX).contains(&seen.len()) {
        bail!("a split shows 2 to {SPLIT_MAX} consoles");
    }
    let widths = if !widths.is_empty() {
        if widths.len() != cols.len() || widths.iter().any(|w| !w.is_finite() || *w <= 0.0) {
            bail!("--widths takes one number above 0 for each column");
        }
        widths
    } else if own_widths.iter().any(Option::is_some) {
        fill(&own_widths)
    } else {
        Vec::new()
    };
    // weights around 1, as the window's own are
    let around_one = |v: Vec<f32>| -> Vec<f32> {
        let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
        v.iter().map(|x| x / mean).collect()
    };
    Ok(store::Request::Split {
        space: space.to_string(),
        widths: around_one(widths),
        heights: heights
            .into_iter()
            .map(|h: Vec<Option<f32>>| {
                if h.len() < 2 || h.iter().all(Option::is_none) {
                    return Vec::new();
                }
                around_one(fill(&h))
            })
            .collect(),
        columns: cols,
    })
}

/// Hand a request to the running window.
pub(crate) fn to_window(home: &Home, req: store::Request) -> Result<()> {
    if !live::app_running() {
        bail!("the AgentDeck window is not open");
    }
    home.push_request(&req)
}

fn known(cfg: &agentdeck_core::Config, id: &str) -> Result<Machine> {
    cfg.machine(id)
        .cloned()
        .with_context(|| format!("no machine '{id}' (see `agentdeck machine list`)"))
}

pub(crate) fn machine(home: &Home, cmd: MachineCmd, json: bool) -> Result<()> {
    let lock = home.lock()?;
    let mut cfg = home.load()?;
    match cmd {
        MachineCmd::List => out(json, serde_json::to_value(&cfg.machines)?, || {
            cfg.machines
                .iter()
                .map(|m| format!("{}  {}", m.id, m.ssh))
                .collect::<Vec<_>>()
                .join("\n")
        }),
        MachineCmd::Hosts => {
            let hosts = remote::ssh_hosts();
            out(json, json!(hosts), || hosts.join("\n"));
        }
        MachineCmd::Add { id, ssh, fields } => {
            if cfg.machine(&id).is_some() {
                bail!("there is a machine '{id}' already");
            }
            let mut m = Machine {
                id: id.clone(),
                ssh,
                ..Default::default()
            };
            fields.apply(&mut m);
            cfg.machines.push(m);
            home.save(&cfg)?;
            ok(json, format!("saved machine '{id}'"));
        }
        MachineCmd::Set { id, ssh, fields } => {
            let m = cfg
                .machines
                .iter_mut()
                .find(|m| m.id == id)
                .with_context(|| format!("no machine '{id}'"))?;
            if let Some(v) = ssh {
                m.ssh = v;
            }
            fields.apply(m);
            cfg.apply_machines();
            home.save(&cfg)?;
            ok(json, format!("saved machine '{id}'"));
        }
        MachineCmd::Rm { id } => {
            known(&cfg, &id)?;
            cfg.remove_machine(&id);
            home.save(&cfg)?;
            ok(json, format!("removed machine '{id}'"));
        }
        MachineCmd::Test { id } | MachineCmd::Sessions { id } => {
            drop(lock);
            let m = known(&cfg, &id)?;
            match remote::probe(&m) {
                Probe::Sessions(list) => {
                    let v: Vec<Value> = list
                        .iter()
                        .map(|s| {
                            json!({
                                "name": s.name, "attached": s.attached, "windows": s.windows,
                                "command": s.command, "path": s.path,
                            })
                        })
                        .collect();
                    out(
                        json,
                        json!({ "ok": true, "tmux": true, "sessions": v }),
                        || {
                            let mut t = format!("signed in; {} tmux session(s)", list.len());
                            for s in &list {
                                t.push_str(&format!("\n  {}  {}  {}", s.name, s.command, s.path));
                            }
                            t
                        },
                    );
                }
                Probe::NoTmux => out(
                    json,
                    json!({ "ok": true, "tmux": false, "sessions": [] }),
                    || "signed in; tmux is not installed there".to_string(),
                ),
                Probe::Failed(why) => bail!("couldn't sign in without asking: {why}"),
            }
        }
        MachineCmd::Open { id, attach } => {
            known(&cfg, &id)?;
            if !live::app_running() {
                bail!("the AgentDeck window is not open");
            }
            let (s, p) = cfg
                .machine_pane(&id, attach.as_deref())
                .context("could not make its pane")?;
            home.save(&cfg)?;
            let target = format!("{s}/{p}");
            home.push_request(&store::Request::Start {
                target: target.clone(),
                autostart_only: false,
            })?;
            ok(json, format!("opening {target}"));
        }
    }
    Ok(())
}

fn agent_named(name: &str) -> Result<Setup> {
    Setup::by_program(name).with_context(|| {
        let all: Vec<&str> = setup::ALL.iter().map(|a| a.program()).collect();
        format!("no agent '{name}' (one of: {})", all.join(", "))
    })
}

/// Run a command in this terminal and wait for it.
fn here(program: std::path::PathBuf, args: Vec<String>) -> Result<()> {
    let status = std::process::Command::new(&program)
        .args(&args)
        .current_dir(setup::home_dir())
        .status()
        .with_context(|| format!("running {}", program.display()))?;
    if !status.success() {
        bail!("it ended with {status}");
    }
    Ok(())
}

pub(crate) fn agent(home: &Home, cmd: AgentCmd, json: bool) -> Result<()> {
    match cmd {
        AgentCmd::List => {
            let list: Vec<Value> = setup::ALL
                .iter()
                .map(|a| {
                    json!({
                        "agent": a.program(),
                        "name": a.name(),
                        "installed": a.installed().is_some(),
                        "login": a.login(),
                        "methods": a.methods().iter().map(|m| json!({"name": m.name, "command": m.command})).collect::<Vec<_>>(),
                        "sign_ins": a.sign_ins().iter().map(|s| s.name).collect::<Vec<_>>(),
                        "needs_first": a.methods().is_empty().then(|| a.missing()).flatten(),
                    })
                })
                .collect();
            out(json, json!(list), || {
                setup::ALL
                    .iter()
                    .map(|a| match (a.installed(), a.login()) {
                        (None, _) => format!("{}  not installed", a.program()),
                        (_, Some(who)) => format!("{}  installed, signed in as {who}", a.program()),
                        _ => format!("{}  installed", a.program()),
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        AgentCmd::Install { agent, method } => {
            let a = agent_named(&agent)?;
            let methods = a.methods();
            let m = match &method {
                Some(name) => methods.iter().find(|m| m.name == name),
                None => methods.first(),
            }
            .with_context(|| format!("no such way to install {} here", a.name()))?;
            if std::io::stdin().is_terminal() && !json {
                println!("{}", m.command);
                let (program, args) = Setup::installer(m.command);
                here(program, args)?;
            } else {
                to_window(
                    home,
                    store::Request::AgentSetup {
                        agent: a.program().to_string(),
                        method: Some(m.name.to_string()),
                        sign_in: None,
                    },
                )?;
                ok(
                    json,
                    format!("installing in the AgentDeck window: {}", m.command),
                );
            }
        }
        AgentCmd::Login { agent, how } => {
            let a = agent_named(&agent)?;
            let way = a
                .sign_ins()
                .get(how)
                .copied()
                .with_context(|| format!("{} has no way number {how}", a.name()))?;
            if std::io::stdin().is_terminal() && !json {
                let (program, args) = a
                    .starter(&way)
                    .with_context(|| format!("{} is not installed", a.name()))?;
                if !way.hint.is_empty() {
                    println!("{}", way.hint);
                }
                here(program, args)?;
            } else {
                if a.installed().is_none() {
                    bail!("{} is not installed", a.name());
                }
                to_window(
                    home,
                    store::Request::AgentSetup {
                        agent: a.program().to_string(),
                        method: None,
                        sign_in: Some(how),
                    },
                )?;
                ok(
                    json,
                    "the person signs in, in the AgentDeck window".to_string(),
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn tools(home: &Home, cmd: ToolsCmd, json: bool) -> Result<()> {
    let cfg = home.load()?;
    let of = |space: &str| {
        cfg.space(space)
            .map(|s| tools::for_space(&cfg, s))
            .with_context(|| format!("no space '{space}'"))
    };
    let find = |items: &[Item], name: &str| items.iter().find(|i| i.name == name).cloned();
    match cmd {
        ToolsCmd::List { space } => {
            let t = of(&space)?;
            let cache = home.dir.join("state").join("tool-use.json");
            let uses = agentdeck_core::tooluse::of(&t.logins, &cache);
            let item = |i: &Item, count: Option<&u32>| {
                json!({
                    "name": i.name, "from": i.from, "off": i.off,
                    "can_switch": i.switch != Switch::No,
                    "needs_sign_in": i.needs_sign_in,
                    "uses": count.copied().unwrap_or(0),
                    "invoke": i.invoke, "path": i.path,
                })
            };
            let v = json!({
                "mcp": t.mcp.iter().map(|i| item(i, uses.servers.get(&i.key))).collect::<Vec<_>>(),
                "skills": t.skills.iter().map(|i| item(i, uses.skills.get(&i.key))).collect::<Vec<_>>(),
                "logins": t.logins,
            });
            out(json, v, || {
                let line = |i: &Item| {
                    format!(
                        "  {}{}  ({})",
                        i.name,
                        if i.off { " [off]" } else { "" },
                        i.from
                    )
                };
                let mut text = vec!["MCP servers".to_string()];
                text.extend(t.mcp.iter().map(line));
                text.push("Skills".to_string());
                text.extend(t.skills.iter().map(line));
                text.join("\n")
            });
        }
        ToolsCmd::Off {
            ref space,
            ref name,
        }
        | ToolsCmd::On {
            ref space,
            ref name,
        } => {
            let off = matches!(cmd, ToolsCmd::Off { .. });
            let t = of(space)?;
            let item = find(&t.skills, name)
                .or_else(|| find(&t.mcp, name))
                .with_context(|| format!("no skill or server '{name}' in {space}"))?;
            if item.switch == Switch::No {
                bail!("{name} is switched in Claude's own /mcp screen, not from here");
            }
            tools::set_off(&t.folders, &item.switch, off)?;
            // what was switched can be more than the one named
            let what = match &item.switch {
                Switch::Plugin(p) => format!("the whole plugin {p} (with {name})"),
                Switch::Connectors => "every claude.ai connector".to_string(),
                _ => name.clone(),
            };
            let state = if off { "off" } else { "on" };
            ok(json, format!("{what}: {state} for agents started from now"));
        }
        ToolsCmd::Copy {
            space,
            skill,
            login,
        } => {
            let t = of(&space)?;
            let from = find(&t.skills, &skill)
                .and_then(|i| i.path)
                .with_context(|| format!("no skill folder '{skill}' in {space}"))?;
            if !login.is_dir() {
                bail!("{} is not a folder", login.display());
            }
            let to = tools::copy_skill(&from, &login)?;
            ok(json, format!("copied to {}", to.display()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_left_out_take_the_rest() {
        assert_eq!(super::fill(&[Some(60.0), None]), [60.0, 40.0]);
        assert_eq!(super::fill(&[Some(150.0), None]), [150.0, 150.0]);
    }
}
