//! The MCP servers and skills the agents of a space can use: read from the files Claude Code and
//! Codex read, for each agent pane's login folder and working folder. Names only: a server's
//! command, address and variables are never kept (they may carry tokens).
//!
//! It says what an agent is set up with, not what it is using at this moment.

use crate::model::{AgentKind, Config, Space};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A server or a skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    /// Where it comes from: "yours", "this project", "plugin postman"…
    pub from: String,
    /// The skill's own description (empty for a server).
    pub about: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    pub mcp: Vec<Item>,
    pub skills: Vec<Item>,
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
    let mut mcp = BTreeMap::new();
    let mut skills = BTreeMap::new();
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
        collect(&home, &agent, &mut mcp, &mut skills);
        if cfg.settings.agents_know_space {
            add(&mut mcp, "agentdeck", "AgentDeck", String::new());
        }
    }
    Tools {
        mcp: mcp.into_values().collect(),
        skills: skills.into_values().collect(),
    }
}

/// Keyed without case, so lists read in order; the first place a name is found wins.
fn add(into: &mut BTreeMap<String, Item>, name: &str, from: &str, about: String) {
    into.entry(name.to_lowercase()).or_insert_with(|| Item {
        name: name.to_string(),
        from: from.to_string(),
        about,
    });
}

fn json(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

fn servers(into: &mut BTreeMap<String, Item>, v: &Value, from: &str) {
    if let Some(o) = v.as_object() {
        for name in o.keys() {
            add(into, name, from, String::new());
        }
    }
}

/// Every `<dir>/<name>/SKILL.md`.
fn skills_in(into: &mut BTreeMap<String, Item>, dir: &Path, from: &str) {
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
        add(into, &e.file_name().to_string_lossy(), from, about);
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

fn collect(
    home: &Path,
    a: &Agent,
    mcp: &mut BTreeMap<String, Item>,
    skills: &mut BTreeMap<String, Item>,
) {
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
                add(mcp, name, "yours", String::new());
            }
        }
        skills_in(skills, &dir.join("skills"), "yours");
        return;
    }
    // the project's own first: it wins over the login's
    skills_in(
        skills,
        &a.folder.join(".claude").join("skills"),
        "this project",
    );
    servers(
        mcp,
        &json(&a.folder.join(".mcp.json"))["mcpServers"],
        "this project",
    );
    let dir = a.login.clone().unwrap_or_else(|| home.join(".claude"));
    // the default login keeps its .claude.json beside the folder, the others inside
    let state = match &a.login {
        Some(d) => json(&d.join(".claude.json")),
        None => json(&home.join(".claude.json")),
    };
    if let Some(projects) = state["projects"].as_object() {
        for (folder, p) in projects {
            if same_folder(folder, &a.folder) {
                servers(mcp, &p["mcpServers"], "this folder");
            }
        }
    }
    servers(mcp, &state["mcpServers"], "yours");
    if let Some(list) = state["claudeAiMcpEverConnected"].as_array() {
        for name in list.iter().filter_map(Value::as_str) {
            let name = name.strip_prefix("claude.ai ").unwrap_or(name);
            add(mcp, name, "claude.ai, connected before", String::new());
        }
    }
    skills_in(skills, &dir.join("skills"), "yours");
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
                skills_in(skills, path, "from claude.ai");
            }
        }
    }
    // the plugins switched on
    let enabled = json(&dir.join("settings.json"))["enabledPlugins"].clone();
    let installed = json(&dir.join("plugins").join("installed_plugins.json"));
    let Some(plugins) = installed["plugins"].as_object() else {
        return;
    };
    for (id, installs) in plugins {
        if enabled[id].as_bool() != Some(true) {
            continue;
        }
        let Some(path) = installs[0]["installPath"].as_str().map(PathBuf::from) else {
            continue;
        };
        let from = format!("plugin {}", id.split('@').next().unwrap_or(id));
        skills_in(skills, &path.join("skills"), &from);
        let file = json(&path.join(".mcp.json"));
        // a plugin writes its servers under "mcpServers", or bare
        let list = if file["mcpServers"].is_object() {
            &file["mcpServers"]
        } else {
            &file
        };
        servers(mcp, list, &from);
    }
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
        let (mut mcp, mut skills) = (BTreeMap::new(), BTreeMap::new());
        collect(&root, &agent, &mut mcp, &mut skills);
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
