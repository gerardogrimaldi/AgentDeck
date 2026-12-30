//! The MCP servers and skills the agents of a space can use: read from the files Claude Code and
//! Codex read, for each agent pane's login folder and working folder. Names only: a server's
//! command, address and variables are never kept (they may carry tokens).
//!
//! It says what an agent is set up with, not what it is using at this moment. Switching something
//! off is written to the project's `.claude/settings.local.json`, with the keys Claude Code
//! documents for it (`skillOverrides`, `enabledPlugins`, `disabledMcpjsonServers`,
//! `disableClaudeAiConnectors`); nothing else there is touched.

use crate::model::{AgentKind, Config, Space};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What can be switched off for a project, and how.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Switch {
    /// Not from here (a single connector or plugin server: Claude keeps that in a file it
    /// rewrites while it runs; its own `/mcp` screen does it).
    #[default]
    No,
    /// A skill of the login or the project, by name.
    Skill(String),
    /// A whole plugin ("name@marketplace"): its skills and servers.
    Plugin(String),
    /// A server of the project's `.mcp.json`.
    ProjectServer(String),
    /// All the claude.ai connectors at once.
    Connectors,
}

/// A server or a skill.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    /// Where it comes from: "yours", "this project", "plugin postman"…
    pub from: String,
    /// The skill's own description (empty for a server).
    pub about: String,
    /// What to type to use a skill ("" where there is nothing to type).
    pub invoke: String,
    /// A skill's folder (for copying and opening).
    pub path: Option<PathBuf>,
    pub switch: Switch,
    pub off: bool,
    /// Claude noted it is waiting for a login.
    pub needs_sign_in: bool,
    /// The name its uses are counted under (see [`crate::tooluse`]).
    pub key: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    pub mcp: Vec<Item>,
    pub skills: Vec<Item>,
    /// The Claude login folders the space's agents use, and the working folders.
    pub logins: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
}

/// One agent pane: which program, its login folder (None: the default) and working folder.
struct Agent {
    codex: bool,
    login: Option<PathBuf>,
    folder: PathBuf,
}

/// What the space's agents have, each name once, in name order.
pub fn for_space(cfg: &Config, space: &Space) -> Tools {
    let Some(home) = dirs::home_dir() else {
        return Tools::default();
    };
    let mut found = Found::default();
    let (mut logins, mut folders) = (Vec::new(), Vec::new());
    for pane in &space.panes {
        let Some(a) = &pane.agent else { continue };
        // over SSH or in a container the files are over there
        if pane.remote.is_some() {
            continue;
        }
        let Ok(spec) = crate::launch::resolve(cfg, &space.id, &pane.id) else {
            continue;
        };
        let codex = matches!(a.kind, AgentKind::Codex);
        let var = if codex {
            "CODEX_HOME"
        } else {
            "CLAUDE_CONFIG_DIR"
        };
        let agent = Agent {
            codex,
            login: spec.env.get(var).map(PathBuf::from),
            folder: spec.cwd,
        };
        collect(&home, &agent, &mut found);
        if !codex {
            let login = agent.login.clone().unwrap_or_else(|| home.join(".claude"));
            if !logins.contains(&login) {
                logins.push(login);
            }
            if !folders.contains(&agent.folder) {
                folders.push(agent.folder.clone());
            }
        }
        if cfg.settings.agents_know_space {
            add(
                &mut found.mcp,
                Item {
                    name: "agentdeck".into(),
                    from: "AgentDeck".into(),
                    key: server_key("agentdeck"),
                    ..Default::default()
                },
            );
        }
    }
    Tools {
        mcp: found.mcp.into_values().collect(),
        skills: found.skills.into_values().collect(),
        logins,
        folders,
    }
}

#[derive(Default)]
struct Found {
    mcp: BTreeMap<String, Item>,
    skills: BTreeMap<String, Item>,
}

/// Keyed without case, so lists read in order; the first place a name is found wins.
fn add(into: &mut BTreeMap<String, Item>, item: Item) {
    into.entry(item.name.to_lowercase()).or_insert(item);
}

fn json(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

/// A server's name as Claude writes it in the names of its tools (`mcp__<this>__tool`).
pub fn server_key(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

fn servers(into: &mut BTreeMap<String, Item>, v: &Value, make: impl Fn(&str) -> Item) {
    if let Some(o) = v.as_object() {
        for name in o.keys() {
            add(into, make(name));
        }
    }
}

fn server(name: &str, from: &str) -> Item {
    Item {
        name: name.to_string(),
        from: from.to_string(),
        key: server_key(name),
        ..Default::default()
    }
}

/// Every `<dir>/<name>/SKILL.md`, made into an item by `make(name, description, folder)`.
fn skills_in(
    into: &mut BTreeMap<String, Item>,
    dir: &Path,
    make: impl Fn(String, String, PathBuf) -> Item,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let Ok(text) = std::fs::read_to_string(e.path().join("SKILL.md")) else {
            continue;
        };
        let about = text
            .lines()
            .find_map(|l| l.strip_prefix("description:"))
            .map(|d| {
                d.trim()
                    .trim_matches(['"', '\''])
                    .chars()
                    .take(240)
                    .collect()
            })
            .unwrap_or_default();
        add(
            into,
            make(e.file_name().to_string_lossy().into(), about, e.path()),
        );
    }
}

/// A folder as `.claude.json` writes its projects: forward slashes, and on Windows any case.
fn same_folder(a: &str, b: &Path) -> bool {
    let clean = |s: &str| {
        let s = s.replace('\\', "/");
        let s = s.trim_end_matches('/').to_string();
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s
        }
    };
    clean(a) == clean(&b.to_string_lossy())
}

fn collect(home: &Path, a: &Agent, found: &mut Found) {
    let Found { mcp, skills } = found;
    if a.codex {
        let dir = a.login.clone().unwrap_or_else(|| home.join(".codex"));
        let config: Option<toml::Value> = std::fs::read_to_string(dir.join("config.toml"))
            .ok()
            .and_then(|t| toml::from_str(&t).ok());
        if let Some(t) = config
            .as_ref()
            .and_then(|c| c.get("mcp_servers"))
            .and_then(|v| v.as_table())
        {
            for name in t.keys() {
                add(mcp, server(name, "yours"));
            }
        }
        skills_in(skills, &dir.join("skills"), |name, about, path| Item {
            key: name.clone(),
            name,
            about,
            path: Some(path),
            from: "yours".into(),
            ..Default::default()
        });
        return;
    }
    let dir = a.login.clone().unwrap_or_else(|| home.join(".claude"));
    // what this project switched off
    let local = json(&a.folder.join(".claude").join("settings.local.json"));
    let skill_off = |name: &str| local["skillOverrides"][name].as_str() == Some("off");
    let skill = |name: String, about: String, path: PathBuf, from: &str| Item {
        key: name.clone(),
        invoke: format!("/{name}"),
        switch: Switch::Skill(name.clone()),
        off: skill_off(&name),
        name,
        about,
        path: Some(path),
        from: from.to_string(),
        needs_sign_in: false,
    };
    // the project's own first: it wins over the login's
    skills_in(
        skills,
        &a.folder.join(".claude").join("skills"),
        |n, d, p| skill(n, d, p, "this project"),
    );
    let rejected: Vec<&str> = local["disabledMcpjsonServers"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    servers(
        mcp,
        &json(&a.folder.join(".mcp.json"))["mcpServers"],
        |name| Item {
            switch: Switch::ProjectServer(name.to_string()),
            off: rejected.contains(&name),
            ..server(name, "this project")
        },
    );
    // the default login keeps its .claude.json beside the folder, the others inside
    let state = match &a.login {
        Some(d) => json(&d.join(".claude.json")),
        None => json(&home.join(".claude.json")),
    };
    if let Some(projects) = state["projects"].as_object() {
        for (folder, p) in projects {
            if same_folder(folder, &a.folder) {
                servers(mcp, &p["mcpServers"], |n| server(n, "this folder"));
            }
        }
    }
    servers(mcp, &state["mcpServers"], |n| server(n, "yours"));
    // servers Claude noted are waiting for a login
    let waiting: Vec<String> = json(&dir.join("mcp-needs-auth-cache.json"))
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    let connectors_off = local["disableClaudeAiConnectors"].as_bool() == Some(true);
    if let Some(list) = state["claudeAiMcpEverConnected"].as_array() {
        for full in list.iter().filter_map(Value::as_str) {
            let name = full.strip_prefix("claude.ai ").unwrap_or(full);
            add(
                mcp,
                Item {
                    key: server_key(&format!("claude_ai_{name}")),
                    switch: Switch::Connectors,
                    off: connectors_off,
                    needs_sign_in: waiting.iter().any(|w| w == full),
                    ..server(name, "claude.ai, connected before")
                },
            );
        }
    }
    skills_in(skills, &dir.join("skills"), |n, d, p| {
        skill(n, d, p, "yours")
    });
    // the ones claude.ai syncs down, a folder for each account that signed in here: only the
    // signed-in one's (all of them when that can't be told)
    let ids: Vec<&str> = ["accountUuid", "organizationUuid"]
        .iter()
        .filter_map(|k| state["oauthAccount"][k].as_str())
        .collect();
    if let Ok(rd) = std::fs::read_dir(dir.join("skills").join("synced")) {
        let folders: Vec<_> = rd
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
            .filter(|(n, _)| !n.starts_with('.'))
            .collect();
        let mine = |n: &str| !ids.is_empty() && ids.iter().all(|id| n.contains(id));
        let known = folders.iter().any(|(n, _)| mine(n));
        for (name, path) in &folders {
            if !known || mine(name) {
                // (turned off on claude.ai, not from here)
                skills_in(skills, path, |n, d, p| Item {
                    switch: Switch::No,
                    off: false,
                    ..skill(n, d, p, "from claude.ai")
                });
            }
        }
    }
    // the plugins switched on for the login, and the ones this project mentions
    let enabled = json(&dir.join("settings.json"))["enabledPlugins"].clone();
    let installed = json(&dir.join("plugins").join("installed_plugins.json"));
    let Some(plugins) = installed["plugins"].as_object() else {
        return;
    };
    for (id, installs) in plugins {
        let here = local["enabledPlugins"][id].as_bool();
        if enabled[id].as_bool() != Some(true) && here != Some(true) {
            continue;
        }
        let off = here == Some(false);
        let Some(path) = installs[0]["installPath"].as_str().map(PathBuf::from) else {
            continue;
        };
        let plugin = id.split('@').next().unwrap_or(id).to_string();
        let from = format!("plugin {plugin}");
        skills_in(skills, &path.join("skills"), |n, d, p| Item {
            invoke: format!("/{plugin}:{n}"),
            switch: Switch::Plugin(id.clone()),
            off,
            ..skill(n, d, p, &from)
        });
        let file = json(&path.join(".mcp.json"));
        // a plugin writes its servers under "mcpServers", or bare
        let list = if file["mcpServers"].is_object() {
            &file["mcpServers"]
        } else {
            &file
        };
        servers(mcp, list, |name| Item {
            key: server_key(&format!("plugin_{plugin}_{name}")),
            switch: Switch::Plugin(id.clone()),
            off,
            needs_sign_in: waiting
                .iter()
                .any(|w| *w == format!("plugin:{plugin}:{name}")),
            ..server(name, &from)
        });
    }
}

/// Switch something off (or back on) for the agents that work in `folders`.
pub fn set_off(folders: &[PathBuf], what: &Switch, off: bool) -> Result<()> {
    if *what == Switch::No {
        bail!("that one is switched off in Claude's own /mcp screen");
    }
    for folder in folders {
        let path = folder.join(".claude").join("settings.local.json");
        let mut v: Value = match std::fs::read_to_string(&path) {
            Ok(t) if !t.trim().is_empty() => serde_json::from_str(&t)
                .with_context(|| format!("{} isn't valid JSON: left as it is", path.display()))?,
            Ok(_) => Value::Object(Default::default()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Default::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let Some(all) = v.as_object_mut() else {
            bail!("{} isn't a settings object: left as it is", path.display());
        };
        match what {
            Switch::No => {}
            Switch::Connectors => {
                if off {
                    all.insert("disableClaudeAiConnectors".into(), true.into());
                } else {
                    all.remove("disableClaudeAiConnectors");
                }
            }
            Switch::Skill(name) => {
                entry(all, "skillOverrides", name, off.then(|| Value::from("off")))
            }
            Switch::Plugin(id) => entry(all, "enabledPlugins", id, off.then(|| false.into())),
            Switch::ProjectServer(name) => {
                let mut list: Vec<Value> = all
                    .get("disabledMcpjsonServers")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                list.retain(|v| v.as_str() != Some(name));
                if off {
                    list.push(name.as_str().into());
                }
                if list.is_empty() {
                    all.remove("disabledMcpjsonServers");
                } else {
                    all.insert("disabledMcpjsonServers".into(), list.into());
                }
            }
        }
        std::fs::create_dir_all(folder.join(".claude"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&v)?)?;
        std::fs::rename(&tmp, &path).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// Set or take out `all[map][name]`, without leaving an empty map behind.
fn entry(all: &mut serde_json::Map<String, Value>, map: &str, name: &str, value: Option<Value>) {
    let mut m = all
        .get(map)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    match value {
        Some(v) => {
            m.insert(name.into(), v);
        }
        None => {
            m.remove(name);
        }
    }
    if m.is_empty() {
        all.remove(map);
    } else {
        all.insert(map.into(), m.into());
    }
}

/// Copy a skill's folder into another login's skills. Never over one that is there.
pub fn copy_skill(skill: &Path, login: &Path) -> Result<PathBuf> {
    let name = skill.file_name().context("no skill folder")?;
    let to = login.join("skills").join(name);
    if to.exists() {
        bail!("{} has a skill of that name already", login.display());
    }
    fn copy(from: &Path, to: &Path) -> Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let kind = e.file_type()?;
            // (a link is left out: it may lead anywhere)
            if kind.is_dir() {
                copy(&e.path(), &to.join(e.file_name()))?;
            } else if kind.is_file() {
                std::fs::copy(e.path(), to.join(e.file_name()))?;
            }
        }
        Ok(())
    }
    copy(skill, &to)?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn what_a_claude_login_and_folder_have() {
        let root = std::env::temp_dir().join(format!("agentdeck-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let login = root.join("login");
        let folder = root.join("work");
        let plugin = login.join("plugins").join("cache").join("p");
        write(
            login.join(".claude.json"),
            &serde_json::json!({
                "mcpServers": {"mine": {"command": "secret-command"}},
                "claudeAiMcpEverConnected": ["claude.ai Gmail"],
                "oauthAccount": {"accountUuid": "a1", "organizationUuid": "o1"},
                "projects": {
                    folder.to_string_lossy().replace('\\', "/"): {"mcpServers": {"db": {}}},
                    "C:/elsewhere": {"mcpServers": {"not-this": {}}}
                }
            })
            .to_string(),
        );
        write(folder.join(".mcp.json"), r#"{"mcpServers":{"team":{}}}"#);
        write(
            login.join("skills").join("own").join("SKILL.md"),
            "---\nname: own\ndescription: \"Does a thing\"\n---\n",
        );
        write(
            login
                .join("skills")
                .join(".trash")
                .join("old")
                .join("SKILL.md"),
            "x",
        );
        write(
            login
                .join("skills")
                .join("synced")
                .join("a1_o1")
                .join("docs")
                .join("SKILL.md"),
            "x",
        );
        // another account's, left from before
        write(
            login
                .join("skills")
                .join("synced")
                .join("a2_o2")
                .join("old-one")
                .join("SKILL.md"),
            "x",
        );
        write(
            login.join("settings.json"),
            r#"{"enabledPlugins":{"p@m":true,"off@m":false}}"#,
        );
        write(
            login.join("plugins").join("installed_plugins.json"),
            &serde_json::json!({"plugins": {
                "p@m": [{"installPath": plugin.to_string_lossy()}],
                "off@m": [{"installPath": plugin.to_string_lossy()}]
            }})
            .to_string(),
        );
        write(plugin.join("skills").join("built").join("SKILL.md"), "x");
        write(plugin.join(".mcp.json"), r#"{"remote":{"url":"x"}}"#);

        let agent = Agent {
            codex: false,
            login: Some(login),
            folder,
        };
        let mut found = Found::default();
        collect(&root, &agent, &mut found);
        // switched off for the project, and back
        let off = |what: &Switch, off| set_off(std::slice::from_ref(&agent.folder), what, off);
        off(&Switch::Skill("own".into()), true).unwrap();
        off(&Switch::Plugin("p@m".into()), true).unwrap();
        off(&Switch::ProjectServer("team".into()), true).unwrap();
        off(&Switch::Connectors, true).unwrap();
        let mut now = Found::default();
        collect(&root, &agent, &mut now);
        for name in ["own", "built"] {
            assert!(now.skills[name].off, "{name}");
        }
        for name in ["team", "gmail", "remote"] {
            assert!(now.mcp[name].off, "{name}");
        }
        assert!(!now.mcp["mine"].off && !now.skills["docs"].off);
        for what in [
            Switch::Skill("own".into()),
            Switch::Plugin("p@m".into()),
            Switch::ProjectServer("team".into()),
            Switch::Connectors,
        ] {
            off(&what, false).unwrap();
        }
        let file = agent.folder.join(".claude").join("settings.local.json");
        assert_eq!(json(&file), serde_json::json!({}));
        // other settings stay, and a file that isn't JSON is left alone
        std::fs::write(&file, r#"{"permissions":{"allow":["x"]}}"#).unwrap();
        off(&Switch::Skill("own".into()), true).unwrap();
        assert_eq!(json(&file)["permissions"]["allow"][0], "x");
        std::fs::write(&file, "not json").unwrap();
        assert!(off(&Switch::Skill("own".into()), true).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "not json");
        assert!(off(&Switch::No, true).is_err());
        // a skill copied to another login, never over one that is there
        let other = root.join("other");
        let from = found.skills["own"].path.clone().unwrap();
        assert!(copy_skill(&from, &other)
            .unwrap()
            .join("SKILL.md")
            .is_file());
        assert!(copy_skill(&from, &other).is_err());
        assert_eq!(found.skills["built"].invoke, "/p:built");
        assert_eq!(found.mcp["remote"].key, "plugin_p_remote");
        let (mcp, skills) = (found.mcp, found.skills);
        let list = |m: BTreeMap<String, Item>| -> Vec<(String, String)> {
            m.into_values().map(|i| (i.name, i.from)).collect()
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(skills["own"].about, "Does a thing");
        assert_eq!(
            list(mcp),
            [
                pair("db", "this folder"),
                pair("Gmail", "claude.ai, connected before"),
                pair("mine", "yours"),
                pair("remote", "plugin p"),
                pair("team", "this project"),
            ]
        );
        assert_eq!(
            list(skills),
            [
                pair("built", "plugin p"),
                pair("docs", "from claude.ai"),
                pair("own", "yours"),
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
