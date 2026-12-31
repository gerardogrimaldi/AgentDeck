//! `agentdeck doctor`: checks what usually breaks on a new PC and says how to fix it.

use crate::launch::{build_argv, which};
use crate::model::*;
use crate::util::expand;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub level: Level,
    pub what: String,
    pub detail: String,
}

fn ok(what: impl Into<String>, detail: impl Into<String>) -> Check {
    Check {
        level: Level::Ok,
        what: what.into(),
        detail: detail.into(),
    }
}
fn warn(what: impl Into<String>, detail: impl Into<String>) -> Check {
    Check {
        level: Level::Warn,
        what: what.into(),
        detail: detail.into(),
    }
}
fn fail(what: impl Into<String>, detail: impl Into<String>) -> Check {
    Check {
        level: Level::Fail,
        what: what.into(),
        detail: detail.into(),
    }
}

/// `exe_dir`: folder of the running program (to find the CLI next to the window).
pub fn run(home: &crate::store::Home, exe_dir: Option<&Path>) -> Vec<Check> {
    let mut v = Vec::new();
    v.push(ok("AgentDeck version", crate::update::CURRENT));
    if let Some(d) = exe_dir {
        v.push(ok("Installed in", d.display().to_string()));
        for f in [crate::util::CLI_EXE, crate::util::APP_EXE] {
            if d.join(f).is_file() {
                v.push(ok(f, "present"));
            } else {
                let defender = if cfg!(windows) {
                    "; if it keeps disappearing, Windows Defender is quarantining it (Windows Security → Protection history → Restore / Allow)"
                } else {
                    ""
                };
                v.push(fail(
                    f,
                    format!("missing in {} — reinstall{defender}", d.display()),
                ));
            }
        }
    }
    v.push(ok("Config folder", home.dir.display().to_string()));
    if let Some(s) = &home.sync {
        v.push(ok(
            "Synced folder",
            format!("the config, themes and templates are in {} (shared with other PCs); state, logs and backups stay here", s.display()),
        ));
    } else if let Some(p) = crate::store::sync_pointer().filter(|p| p.is_file()) {
        // a pointer to a folder that is not there (a drive that is not connected, OneDrive not started)
        v.push(warn(
            "Synced folder",
            format!("{} names a folder that does not exist on this PC now; using the local config until it is back", p.display()),
        ));
    }
    let cfg = match home.load() {
        Ok(c) => {
            v.push(ok("Config file", "valid"));
            c
        }
        Err(e) => {
            v.push(fail("Config file", format!("{e:#}")));
            return v;
        }
    };
    if cfg!(windows)
        && (cfg.settings.open_in == OpenIn::WindowsTerminal
            || cfg
                .spaces
                .iter()
                .flat_map(|s| &s.panes)
                .any(|p| p.open_in == Some(OpenIn::WindowsTerminal)))
    {
        match which("wt", Path::new(".")) {
            Some(p) => v.push(ok("Windows Terminal", p.display().to_string())),
            None => v.push(fail("Windows Terminal", "some panes open in Windows Terminal but wt.exe was not found — install it from the Microsoft Store or set those panes to open inside AgentDeck")),
        }
    }

    // programs the panes need
    let mut seen: Vec<String> = Vec::new();
    for s in &cfg.spaces {
        for p in &s.panes {
            let Ok(argv) = build_argv(&cfg, p) else {
                continue;
            };
            let prog = argv.first().cloned().unwrap_or_default();
            if prog.is_empty() || seen.contains(&prog) {
                continue;
            }
            seen.push(prog.clone());
            let cwd = PathBuf::from(expand(
                p.cwd.as_deref().or(s.folder.as_deref()).unwrap_or("~"),
            ));
            match which(&prog, &cwd) {
                Some(path) => v.push(ok(format!("Program `{prog}`"), path.display().to_string())),
                None => {
                    let hint = match prog.to_lowercase().trim_end_matches(".exe") {
                        "claude" => "Claude Code is not installed on this PC (or not on PATH): https://claude.com/claude-code — then open a new AgentDeck",
                        "codex" => "Codex CLI is not installed on this PC (or not on PATH)",
                        "ollama" => "Ollama is not installed on this PC: https://ollama.com",
                        "npm" | "node" | "npx" => "Node.js is not installed on this PC (or not on PATH): https://nodejs.org",
                        _ => "not found on PATH — install it or put its full path in the pane",
                    };
                    v.push(fail(format!("Program `{prog}`"), hint));
                }
            }
        }
    }

    // folders, profiles
    for s in &cfg.spaces {
        if let Some(g) = &s.git_identity {
            let name = format!("Git identity of {}", s.id);
            if let Some(k) = g.ssh_key.as_deref().filter(|k| !k.trim().is_empty()) {
                if !PathBuf::from(expand(k.trim())).is_file() {
                    v.push(warn(
                        name.clone(),
                        format!(
                            "ssh_key {k} is not a file on this PC — git over SSH will not use it"
                        ),
                    ));
                }
            }
            if let Some(d) = g.gh_config.as_deref().filter(|d| !d.trim().is_empty()) {
                if !PathBuf::from(expand(d.trim())).is_dir() {
                    v.push(warn(
                        name,
                        format!("gh_config {d} does not exist yet — run `gh auth login` once in this space (GH_CONFIG_DIR is set there) to create it"),
                    ));
                }
            }
        }
        for p in &s.panes {
            let target = format!("{}/{}", s.id, p.id);
            let raw = p.cwd.as_deref().or(s.folder.as_deref()).unwrap_or("~");
            let cwd = PathBuf::from(expand(raw));
            if !cwd.is_dir() {
                v.push(fail(
                    format!("Folder of {target}"),
                    format!(
                        "{} does not exist on this PC — edit the space or pane folder",
                        cwd.display()
                    ),
                ));
            }
            if let Some(pr) = p.profile.as_ref().or(s.profile.as_ref()) {
                if let Some(dir) = cfg
                    .profiles
                    .get(pr)
                    .and_then(|vars| vars.get("CLAUDE_CONFIG_DIR"))
                {
                    let d = PathBuf::from(expand(dir));
                    if !d.is_dir() {
                        v.push(warn(
                            format!("Claude account of {target}"),
                            format!("profile `{pr}` uses {} which doesn't exist here — Claude Code will start logged out (log in once inside the pane)", d.display()),
                        ));
                    }
                }
            }
            if let Some(a) = &p.agent {
                if let Some(r) = &a.resume {
                    if looks_like_id(r) && !session_exists(a.kind, r) {
                        v.push(warn(
                            format!("Session of {target}"),
                            format!("resumes session {r}, which isn't on this PC (sessions stay on the PC where they were created) — clear `resume` in the pane, or pick a session with Discover"),
                        ));
                    }
                }
            }
        }
    }

    // recent errors
    let errors: Vec<String> = crate::log::tail(&home.dir, 300)
        .into_iter()
        .filter(|l| {
            l.to_lowercase().contains("error") || l.contains("not found") || l.contains("failed")
        })
        .collect();
    let recent = &errors[errors.len().saturating_sub(8)..];
    if recent.is_empty() {
        v.push(ok("Recent errors in the log", "none"));
    } else {
        v.push(warn("Recent errors in the log", recent.join("\n")));
    }
    v.push(ok(
        "Log file",
        crate::log::path(&home.dir).display().to_string(),
    ));
    v
}

pub fn render(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|c| {
            let mark = match c.level {
                Level::Ok => "✓",
                Level::Warn => "!",
                Level::Fail => "✗",
            };
            let mut s = format!("{mark} {}: ", c.what);
            let mut lines = c.detail.lines();
            s.push_str(lines.next().unwrap_or(""));
            for l in lines {
                s.push_str(&format!("\n    {l}"));
            }
            s
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Session ids are UUID-like; names ("interviews") can't be checked.
fn looks_like_id(s: &str) -> bool {
    s.len() >= 32 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Is there a saved session with this id on this PC?
fn session_exists(kind: AgentKind, id: &str) -> bool {
    let file_has = |root: PathBuf, depth: usize| -> bool {
        let mut stack = vec![(root, 0usize)];
        while let Some((d, n)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                if p.is_dir() {
                    if n < depth {
                        stack.push((p, n + 1));
                    }
                } else if p
                    .file_name()
                    .and_then(|f| f.to_str())
                    .is_some_and(|f| f.contains(id))
                {
                    return true;
                }
            }
        }
        false
    };
    match kind {
        AgentKind::Codex => {
            dirs::home_dir().is_some_and(|h| file_has(h.join(".codex").join("sessions"), 3))
        }
        _ => crate::discover::claude_dirs()
            .into_iter()
            .any(|d| file_has(d.join("projects"), 1)),
    }
}
